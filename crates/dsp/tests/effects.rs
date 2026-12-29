//! Signal and temporal fixtures run through the public effect factory.
#[path = "effects/automation.rs"]
mod automation;
#[path = "effects/multi_eq.rs"]
mod multi_eq;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use studio_dsp::prepare_effect;
use studio_realtime_contracts::{
    AudioBlock, EffectProgram, EngineFrame, Event, MAX_BLOCK_FRAMES, ProcessContext, ProcessStatus,
    SidechainBlock, TransportPosition,
};

thread_local! {
    static IN_RT: Cell<bool> = const {Cell::new(false)};
    static ALLOCS: Cell<usize> = const {Cell::new(0)};
    static FREES: Cell<usize> = const {Cell::new(0)};
    static MEASURE_PREPARE: Cell<bool> = const {Cell::new(false)};
    static PREPARED_BYTES: Cell<usize> = const {Cell::new(0)};
}

fn compressor(lookahead_ms: f32, mix: f32) -> EffectProgram {
    EffectProgram::Compressor {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 2.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        lookahead_ms,
        mix,
    }
}
fn render_mix(
    rate: u32,
    program: EffectProgram,
    input: &[[f32; 2]],
    detector: Option<&[[f32; 2]]>,
    block: usize,
) -> Vec<[f32; 2]> {
    let mut prepared = prepare_effect(rate, program).unwrap();
    let mut result = input.to_vec();
    let mut left = vec![0.0; block];
    let mut right = vec![0.0; block];
    let mut detector_left = vec![0.0; block];
    let mut detector_right = vec![0.0; block];
    let mut position = 0;
    for chunk in result.chunks_mut(block) {
        for (index, sample) in chunk.iter().enumerate() {
            left[index] = sample[0];
            right[index] = sample[1];
            if let Some(detector) = detector {
                detector_left[index] = detector[position + index][0];
                detector_right[index] = detector[position + index][1];
            }
        }
        let status = rt_scope(|| {
            prepared.processor.process_with_sidechain(
                &ProcessContext {
                    engine_frame: EngineFrame(position as u64),
                    transport: TransportPosition(position as i64),
                    sample_rate: rate,
                },
                &mut AudioBlock {
                    left: &mut left[..chunk.len()],
                    right: &mut right[..chunk.len()],
                },
                &[],
                detector.map(|_| SidechainBlock {
                    left: &detector_left[..chunk.len()],
                    right: &detector_right[..chunk.len()],
                }),
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
        for (index, sample) in chunk.iter_mut().enumerate() {
            *sample = [left[index], right[index]];
        }
        position += chunk.len();
    }
    result
}

#[test]
fn peaking_eq_matches_center_gain_and_stereo_channels() {
    let input: Vec<_> = (0..48_000)
        .map(|n| {
            [
                0.1 * (std::f32::consts::TAU * 1_000.0 * n as f32 / RATE as f32).sin(),
                0.1 * (std::f32::consts::TAU * 100.0 * n as f32 / RATE as f32).sin(),
            ]
        })
        .collect();
    for gain_db in [-24.0, -12.0, 0.0, 12.0, 24.0] {
        let program = EffectProgram::ParametricEq {
            frequency_hz: 1_000.0,
            q: 2.0,
            gain_db,
        };
        let result = render_mix(RATE, program, &input, None, 257);
        let rms = |signal: &[[f32; 2]], ch: usize| {
            (signal[4096..]
                .iter()
                .map(|x| f64::from(x[ch]).powi(2))
                .sum::<f64>()
                / (signal.len() - 4096) as f64)
                .sqrt()
        };
        let center_db = 20.0 * (rms(&result, 0) / rms(&input, 0)).log10();
        let low_db = 20.0 * (rms(&result, 1) / rms(&input, 1)).log10();
        assert!(
            (center_db - f64::from(gain_db)).abs() < 0.002,
            "center response {center_db} vs {gain_db}"
        );
        assert!(low_db.abs() < 0.2, "out-of-band response {low_db}");
        if gain_db == 0.0 {
            assert_eq!(result, input);
        }
    }
}

#[test]
fn peaking_boost_then_cut_restores_signal_with_f32_quantization_tolerance() {
    let mut input = vec![[0.0; 2]; 12_000];
    input[0] = [0.5, -0.3];
    for (n, sample) in input.iter_mut().enumerate().skip(1) {
        *sample = [
            0.05 * (n as f32 * 0.11).sin(),
            0.04 * (n as f32 * 0.37).cos(),
        ];
    }
    for q in [0.1, 1.0, 18.0] {
        let boost = render_mix(
            RATE,
            EffectProgram::ParametricEq {
                frequency_hz: 731.0,
                q,
                gain_db: 24.0,
            },
            &input,
            None,
            257,
        );
        let restored = render_mix(
            RATE,
            EffectProgram::ParametricEq {
                frequency_hz: 731.0,
                q,
                gain_db: -24.0,
            },
            &boost,
            None,
            113,
        );
        for (actual, expected) in restored.iter().zip(&input) {
            for channel in 0..2 {
                assert!(
                    (actual[channel] - expected[channel]).abs() < 0.000_002,
                    "f32 inter-insert quantization"
                );
            }
        }
    }
}

#[test]
fn peaking_rate_extremes_high_q_and_frequency_clamp_stay_finite() {
    let mut input = vec![[0.0; 2]; 20_000];
    input[0] = [1.0, -1.0];
    for rate in [8_000, 44_100, 48_000, 96_000, 384_000] {
        for frequency_hz in [20.0, 20_000.0] {
            for q in [0.1, 18.0] {
                for gain_db in [-24.0, 24.0] {
                    let program = EffectProgram::ParametricEq {
                        frequency_hz,
                        q,
                        gain_db,
                    };
                    let output = render_mix(rate, program, &input, None, 4096);
                    assert!(
                        output
                            .iter()
                            .flatten()
                            .all(|x| x.is_finite() && x.abs() < 16.0)
                    );
                    assert_eq!(output, render_mix(rate, program, &input, None, 257));
                }
            }
        }
        let high = EffectProgram::ParametricEq {
            frequency_hz: 20_000.0,
            q: 1.0,
            gain_db: 12.0,
        };
        let clamped = EffectProgram::ParametricEq {
            frequency_hz: 20_000.0_f32.min(rate as f32 * 0.45),
            q: 1.0,
            gain_db: 12.0,
        };
        assert_eq!(
            render_mix(rate, high, &input, None, 4096),
            render_mix(rate, clamped, &input, None, 4096)
        );
    }
}

#[test]
fn compressor_hard_knee_ratio_is_linked_between_stereo_channels() {
    let input = vec![[1.0, 0.25]; 48_000];
    let output = render_mix(RATE, compressor(0.0, 1.0), &input, None, 257);
    // 0dB input, -20dB threshold, 4:1 -> -15dB gain reduction.
    let expected = 10.0_f32.powf(-15.0 / 20.0);
    assert!((output[47_999][0] - expected).abs() < 0.000_001);
    assert!((output[47_999][1] - expected * 0.25).abs() < 0.000_001);
    let quiet = vec![[0.05, -0.025]; 12_000];
    assert_eq!(
        render_mix(RATE, compressor(0.0, 1.0), &quiet, None, 113),
        quiet
    );
    let unity = EffectProgram::Compressor {
        ratio: 1.0,
        makeup_db: 6.0,
        threshold_db: -60.0,
        attack_ms: 0.1,
        release_ms: 10.0,
        lookahead_ms: 0.0,
        mix: 1.0,
    };
    let output = render_mix(RATE, unity, &quiet, None, 7);
    let makeup = 10.0_f32.powf(6.0 / 20.0);
    for sample in output {
        assert!((sample[0] - quiet[0][0] * makeup).abs() < 0.000_000_1);
    }
}

#[test]
fn compressor_attack_release_matches_time_constant_and_recovers() {
    let input = vec![[0.05, -0.025]; 48_000];
    let mut detector = vec![[0.0; 2]; 48_000];
    detector[..4_800].fill([1.0, 0.0]);
    let program = EffectProgram::Compressor {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 10.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        lookahead_ms: 0.0,
        mix: 1.0,
    };
    let output = render_mix(RATE, program, &input, Some(&detector), 257);
    let envelope = 1.0_f64 - (-1.0_f64).exp(); // exactly one attack time constant
    let expected = 0.05 * (envelope / 0.1).powf(-0.75);
    assert!((f64::from(output[479][0]) - expected).abs() < 1.0e-7);
    let peak_at_release = 1.0_f64 - (-10.0_f64).exp();
    let expected_release = 0.05 * (peak_at_release * (-1.0_f64).exp() / 0.1).powf(-0.75);
    assert!((f64::from(output[9_599][0]) - expected_release).abs() < 1.0e-7);
    assert_eq!(output[47_999], input[47_999]);
    assert!(output[0][0] > output[479][0]);
    assert!(output[9_599][0] > output[4_799][0]);
}

#[test]
fn external_silent_detector_does_not_fall_back_to_input() {
    let input = vec![[1.0, -0.5]; 12_000];
    let silence = vec![[0.0; 2]; input.len()];
    let dry = render_mix(RATE, compressor(0.0, 1.0), &input, Some(&silence), 257);
    assert_eq!(dry, input);
    let internal = render_mix(RATE, compressor(0.0, 1.0), &input, None, 257);
    assert!(internal[11_999][0] < 0.18);
    let low_audio = vec![[0.01, -0.005]; 12_000];
    let sidechain = vec![[0.0, 1.0]; 12_000];
    let ducked = render_mix(
        RATE,
        compressor(0.0, 1.0),
        &low_audio,
        Some(&sidechain),
        257,
    );
    assert!((ducked[11_999][0] - 0.01 * 10.0_f32.powf(-15.0 / 20.0)).abs() < 1.0e-8);
}

#[test]
fn compressor_lookahead_uses_future_detector_to_reduce_first_delayed_transient() {
    let input = vec![[1.0, -0.5]; 4_000];
    let program = EffectProgram::Compressor {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 10.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        lookahead_ms: 20.0,
        mix: 1.0,
    };
    let ahead = render_mix(RATE, program, &input, None, 257);
    let immediate = render_mix(
        RATE,
        EffectProgram::Compressor {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            lookahead_ms: 0.0,
            mix: 1.0,
        },
        &input,
        None,
        257,
    );
    assert_eq!(immediate[0], [1.0, -0.5]);
    assert!(ahead[..960].iter().all(|sample| *sample == [0.0; 2]));
    let envelope = 1.0 - (-(961.0 / 480.0_f64)).exp();
    let expected = (envelope / 0.1).powf(-0.75);
    assert!((f64::from(ahead[960][0]) - expected).abs() < 1.0e-7);
    assert!(ahead[960][0] < 0.21);
    assert_eq!(ahead[960][1], ahead[960][0] * -0.5);
}

#[test]
fn compressor_lookahead_delays_both_mix_paths_sample_exactly() {
    for rate in [8_000, 44_100, 48_000, 96_000, 384_000] {
        for lookahead_ms in [0.0, 0.017, 3.0, 20.0] {
            let latency = (f64::from(rate) * f64::from(lookahead_ms) / 1000.0).round() as usize;
            let mut input = vec![[0.0; 2]; latency + 800];
            input[0] = [0.05, -0.025];
            input[13] = [-0.03, 0.04];
            for mix in [0.0, 0.5, 1.0] {
                let program = compressor(lookahead_ms, mix);
                let effect = prepare_effect(rate, program).unwrap();
                assert_eq!(effect.latency_frames, latency as u32);
                assert_eq!(effect.tail_frames, 0); // algorithmic delay is reported separately
                assert!(effect.memory_bytes >= latency * 8);
                let result = render_mix(rate, program, &input, None, 257);
                assert!(result[..latency].iter().all(|x| *x == [0.0; 2]));
                assert_eq!(result[latency], [0.05, -0.025]);
                assert_eq!(result[latency + 13], [-0.03, 0.04]);
                assert_eq!(&result[latency..], &input[..input.len() - latency]);
            }
        }
    }
    let input = vec![[1.0, 0.5]; 8_000];
    let silence = vec![[0.0; 2]; input.len()];
    let loud = vec![[1.0; 2]; input.len()];
    let internal = render_mix(RATE, compressor(3.0, 0.25), &input, None, 1);
    for block in [7, 128, 257, 4096] {
        assert_eq!(
            render_mix(RATE, compressor(3.0, 0.25), &input, None, block),
            internal
        );
        for detector in [&silence, &loud] {
            assert_eq!(
                render_mix(RATE, compressor(3.0, 0.25), &input, Some(detector), block),
                render_mix(RATE, compressor(3.0, 0.25), &input, Some(detector), 1)
            );
        }
    }
}

#[test]
fn reverb_impulse_produces_stereo_diffusion_and_decaying_tail() {
    let mut input = vec![[0.0; 2]; RATE as usize * 5];
    input[0] = [1.0; 2];
    let program = EffectProgram::Reverb {
        room_size: 1.0,
        damping: 0.5,
        mix: 1.0,
    };
    let effect = prepare_effect(RATE, program).unwrap();
    assert!(effect.tail_frames <= u64::from(RATE) * 8);
    assert!(effect.memory_bytes > 48_000 && effect.memory_bytes < 200_000);
    assert_eq!(effect.latency_frames, 0);
    let result = render_mix(RATE, program, &input, None, 257);
    assert!(result[..1426].iter().all(|x| *x == [0.0; 2]));
    assert!(
        result[1426..4_800]
            .iter()
            .flatten()
            .any(|x| x.abs() > 0.001)
    );
    assert!(result.iter().any(|x| (x[0] - x[1]).abs() > 0.001));
    let energy = |samples: &[[f32; 2]]| {
        samples
            .iter()
            .flatten()
            .map(|x| f64::from(*x).powi(2))
            .sum::<f64>()
    };
    assert!(energy(&result[RATE as usize * 4..]) < energy(&result[..RATE as usize]) / 1000.0);
    assert!(
        result
            .iter()
            .flatten()
            .all(|x| x.is_finite() && x.abs() < 1.0)
    );
    for block in [1, 7, 128, 4096] {
        assert_eq!(
            render_mix(RATE, program, &input[..9_000], None, block),
            result[..9_000]
        );
    }
}

#[test]
fn reverb_room_and_damping_change_measurable_impulse_energy() {
    let mut input = vec![[0.0; 2]; 48_000];
    input[0] = [1.0; 2];
    let small = render_mix(
        RATE,
        EffectProgram::Reverb {
            room_size: 0.0,
            damping: 0.0,
            mix: 1.0,
        },
        &input,
        None,
        257,
    );
    let large = render_mix(
        RATE,
        EffectProgram::Reverb {
            room_size: 1.0,
            damping: 0.0,
            mix: 1.0,
        },
        &input,
        None,
        257,
    );
    let damped = render_mix(
        RATE,
        EffectProgram::Reverb {
            room_size: 1.0,
            damping: 1.0,
            mix: 1.0,
        },
        &input,
        None,
        257,
    );
    let energy = |samples: &[[f32; 2]]| {
        samples
            .iter()
            .flatten()
            .map(|x| f64::from(*x).powi(2))
            .sum::<f64>()
    };
    assert!(energy(&large[24_000..]) > energy(&small[24_000..]) * 100.0);
    assert!(energy(&damped) < energy(&large));
    assert_ne!(large, damped);
    assert_eq!(
        render_mix(
            RATE,
            EffectProgram::Reverb {
                room_size: 1.0,
                damping: 1.0,
                mix: 0.0
            },
            &input,
            None,
            257
        ),
        input
    );
    let half = render_mix(
        RATE,
        EffectProgram::Reverb {
            room_size: 1.0,
            damping: 0.0,
            mix: 0.5,
        },
        &input,
        None,
        257,
    );
    for ((sample, original), wet) in half.iter().zip(&input).zip(&large) {
        for ch in 0..2 {
            assert!((sample[ch] - (0.5 * original[ch] + 0.5 * wet[ch])).abs() < 1.0e-8);
        }
    }
}

#[test]
fn reverb_all_rate_and_parameter_extremes_are_finite_under_sustained_signal() {
    let input: Vec<_> = (0..24_000)
        .map(|n| [(n as f32 * 0.15).sin(), (n as f32 * 0.03).cos()])
        .collect();
    for rate in [8_000, 44_100, 48_000, 96_000, 384_000] {
        for room_size in [0.0, 1.0] {
            for damping in [0.0, 1.0] {
                let program = EffectProgram::Reverb {
                    room_size,
                    damping,
                    mix: 1.0,
                };
                let result = render_mix(rate, program, &input, None, 4096);
                assert!(
                    result
                        .iter()
                        .flatten()
                        .all(|x| x.is_finite() && x.abs() < 2.0)
                );
                assert_eq!(render_mix(rate, program, &input, None, 113), result);
            }
        }
    }
}

fn studio_processors() -> [EffectProgram; 4] {
    [
        EffectProgram::Chorus {
            rate_hz: 8.0,
            depth: 1.0,
            width: 1.0,
            mix: 1.0,
        },
        EffectProgram::Phaser {
            rate_hz: 8.0,
            depth: 1.0,
            feedback: 0.85,
            mix: 1.0,
        },
        EffectProgram::PingPong {
            time_ms: 1000.0,
            feedback: 0.85,
            damping: 1.0,
            spread: 1.0,
            mix: 1.0,
        },
        EffectProgram::Space {
            room_size: 1.0,
            damping: 1.0,
            predelay_ms: 200.0,
            width: 1.0,
            low_cut_hz: 1500.0,
            mix: 1.0,
        },
    ]
}

#[test]
fn new_effect_error_paths_and_constant_work_resets_have_no_rt_heap_operations() {
    for program in [
        multi_eq::seven_points(),
        EffectProgram::ParametricEq {
            frequency_hz: 20.0,
            q: 18.0,
            gain_db: 24.0,
        },
        compressor(20.0, 1.0),
        EffectProgram::Reverb2(Default::default()),
        EffectProgram::Reverb {
            room_size: 1.0,
            damping: 1.0,
            mix: 1.0,
        },
    ]
    .into_iter()
    .chain(studio_processors())
    {
        let mut effect = prepare_effect(384_000, program).unwrap();
        let mut ctx = context();
        ctx.sample_rate = 384_000;
        let mut left = [1.0; 4096];
        let mut right = [-1.0; 4096];
        // Populate the longest one-second ring, then reset without clearing it.
        for _ in 0..if program.requires_schema_13() { 96 } else { 10 } {
            left.fill(1.0);
            right.fill(-1.0);
            assert_eq!(
                rt_scope(|| effect.processor.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left,
                        right: &mut right
                    },
                    &[]
                )),
                ProcessStatus::Ok
            );
        }
        rt_scope(|| effect.processor.reset());
        left.fill(0.0);
        right.fill(0.0);
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[]
            )),
            ProcessStatus::Ok
        );
        assert_eq!(left, [0.0; 4096]);
        assert_eq!(right, [0.0; 4096]);
        for _ in 0..10 {
            assert_eq!(
                rt_scope(|| effect.processor.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left,
                        right: &mut right
                    },
                    &[]
                )),
                ProcessStatus::Ok
            );
            assert_eq!(left, [0.0; 4096]);
            assert_eq!(right, [0.0; 4096]);
        }
        for mode in 0..5 {
            let mut left = vec![1.0; 100_000];
            let mut right = vec![1.0; 100_000];
            let (length, right_length, events) = match mode {
                0 => (100_000, 100_000, &[][..]),
                1 => (20, 19, &[][..]),
                2 => (20, 20, &[][..]),
                3 => (20, 20, &[Event::AllNotesOff { offset: 0 }][..]),
                _ => (20, 20, &[][..]),
            };
            let mut fault = ctx;
            if mode == 2 {
                left[19] = f32::INFINITY;
            }
            if mode == 4 {
                fault.sample_rate = 0;
            }
            assert_eq!(
                rt_scope(|| effect.processor.process(
                    &fault,
                    &mut AudioBlock {
                        left: &mut left[..length],
                        right: &mut right[..right_length]
                    },
                    events
                )),
                ProcessStatus::InvalidBlock
            );
            assert!(
                left[..length.min(MAX_BLOCK_FRAMES)]
                    .iter()
                    .all(|x| *x == 0.0)
            );
            assert!(left[MAX_BLOCK_FRAMES..].iter().all(|x| *x == 1.0));
        }
    }
    let mut effect = prepare_effect(RATE, compressor(3.0, 1.0)).unwrap();
    let detector = [1.0; 100_000];
    let mut left = [1.0; 20];
    let mut right = [1.0; 20];
    for signal in [
        SidechainBlock {
            left: &detector,
            right: &detector,
        },
        SidechainBlock {
            left: &detector[..20],
            right: &detector[..19],
        },
        SidechainBlock {
            left: &[f32::NAN; 20],
            right: &detector[..20],
        },
    ] {
        assert_eq!(
            rt_scope(|| effect.processor.process_with_sidechain(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[],
                Some(signal)
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(left, [0.0; 20]);
        assert_eq!(right, [0.0; 20]);
    }
}

#[test]
fn overflowing_boosts_fail_with_bounded_silence_and_reset() {
    for program in [
        EffectProgram::ParametricEq {
            frequency_hz: 10_000.0,
            q: 0.1,
            gain_db: 24.0,
        },
        EffectProgram::Compressor {
            threshold_db: 0.0,
            ratio: 1.0,
            attack_ms: 0.1,
            release_ms: 10.0,
            makeup_db: 24.0,
            lookahead_ms: 0.0,
            mix: 1.0,
        },
    ] {
        let mut effect = prepare_effect(RATE, program).unwrap();
        let mut left = [f32::MAX; 32];
        let mut right = [f32::MAX; 32];
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[]
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(left, [0.0; 32]);
        assert_eq!(right, [0.0; 32]);
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[]
            )),
            ProcessStatus::Ok
        );
        assert_eq!(left, [0.0; 32]);
    }
}
struct Observer;
unsafe impl GlobalAlloc for Observer {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        MEASURE_PREPARE.with(|scope| {
            if scope.get() {
                PREPARED_BYTES.with(|bytes| bytes.set(bytes.get() + layout.size()));
            }
        });
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: forward the caller's exact valid layout.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        MEASURE_PREPARE.with(|scope| {
            if scope.get() {
                PREPARED_BYTES.with(|bytes| bytes.set(bytes.get() + layout.size()));
            }
        });
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: forward the caller's exact valid layout.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        MEASURE_PREPARE.with(|scope| {
            if scope.get() {
                PREPARED_BYTES.with(|bytes| bytes.set(bytes.get() - layout.size() + size));
            }
        });
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
                FREES.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: caller guarantees the old allocation and new size are valid.
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        IN_RT.with(|scope| {
            if scope.get() {
                FREES.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: caller guarantees ptr/layout identify the live allocation.
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Observer = Observer;
struct RtGuard;
impl Drop for RtGuard {
    fn drop(&mut self) {
        IN_RT.with(|scope| scope.set(false));
    }
}
fn rt_scope<T>(run: impl FnOnce() -> T) -> T {
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    IN_RT.with(|scope| scope.set(true));
    let guard = RtGuard;
    let result = run();
    drop(guard);
    assert_eq!(ALLOCS.with(Cell::get), 0, "RT Rust allocations");
    assert_eq!(FREES.with(Cell::get), 0, "RT Rust frees");
    result
}

const RATE: u32 = 48_000;
fn context() -> ProcessContext {
    ProcessContext {
        engine_frame: EngineFrame(0),
        transport: TransportPosition(0),
        sample_rate: RATE,
    }
}
fn render(program: EffectProgram, input: &[[f32; 2]], block: usize) -> Vec<[f32; 2]> {
    let mut effect = prepare_effect(RATE, program).unwrap();
    let mut result = input.to_vec();
    let mut left = vec![0.0; block];
    let mut right = vec![0.0; block];
    for chunk in result.chunks_mut(block) {
        for (n, sample) in chunk.iter().enumerate() {
            left[n] = sample[0];
            right[n] = sample[1];
        }
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut left[..chunk.len()],
                    right: &mut right[..chunk.len()]
                },
                &[]
            )),
            ProcessStatus::Ok
        );
        for (n, sample) in chunk.iter_mut().enumerate() {
            *sample = [left[n], right[n]];
        }
    }
    result
}
#[test]
fn lowpass_attenuates_high_frequency_without_changing_stereo_channels() {
    let program = EffectProgram::LowPass { cutoff_hz: 1200.0 };
    let input: Vec<_> = (0..48_000)
        .map(|n| {
            [
                (2.0 * std::f32::consts::PI * 100.0 * n as f32 / RATE as f32).sin(),
                (2.0 * std::f32::consts::PI * 6000.0 * n as f32 / RATE as f32).sin(),
            ]
        })
        .collect();
    let output = render(program, &input, 257);
    let rms = |channel: usize| {
        (output[4096..]
            .iter()
            .map(|s| s[channel] * s[channel])
            .sum::<f32>()
            / (output.len() - 4096) as f32)
            .sqrt()
    };
    assert!((rms(0) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    assert!(rms(1) < 0.16);
    assert!(rms(1) > 0.13);
    for block in [1, 7, 128, 4096] {
        assert_eq!(render(program, &input[..9000], block), output[..9000]);
    }
}
#[test]
fn drive_formula_preserves_dry_when_mix_zero_and_saturates_symmetrically() {
    let input = [[-4.0, 4.0], [-0.25, 0.25], [0.0, 0.0], [0.125, -0.125]];
    assert_eq!(
        render(
            EffectProgram::Drive {
                amount: 16.0,
                mix: 0.0
            },
            &input,
            4
        ),
        input
    );
    let saturated = render(
        EffectProgram::Drive {
            amount: 4.0,
            mix: 1.0,
        },
        &input,
        1,
    );
    assert_eq!(saturated[0], [-1.0, 1.0]);
    assert_eq!(saturated[1], [-1.0_f32.tanh(), 1.0_f32.tanh()]);
    assert_eq!(saturated[2], [0.0, 0.0]);
    let mixed = render(
        EffectProgram::Drive {
            amount: 4.0,
            mix: 0.5,
        },
        &input,
        3,
    );
    for i in 0..input.len() {
        for ch in 0..2 {
            assert_eq!(mixed[i][ch], 0.5 * input[i][ch] + 0.5 * saturated[i][ch]);
        }
    }
}
#[test]
fn stereo_delay_has_sample_exact_echoes_feedback_and_block_independence() {
    let mut input = vec![[0.0; 2]; 800];
    input[0][0] = 1.0;
    input[13][1] = -0.5;
    let program = EffectProgram::Delay {
        time_ms: 3.0,
        feedback: 0.5,
        mix: 0.75,
    };
    let expected = render(program, &input, 1);
    assert_eq!(expected[0], [0.25, 0.0]);
    assert_eq!(expected[13], [0.0, -0.125]);
    assert_eq!(expected[144], [0.75, 0.0]);
    assert_eq!(expected[157], [0.0, -0.375]);
    assert_eq!(expected[288], [0.375, 0.0]);
    assert!(expected[1..13].iter().all(|s| *s == [0.0; 2]));
    for block in [7, 64, 128, 257, 4096] {
        assert_eq!(render(program, &input, block), expected);
    }
}
#[test]
fn effect_reset_and_invalid_dimensions_are_bounded_without_heap_operations() {
    for program in [
        EffectProgram::LowPass { cutoff_hz: 20.0 },
        EffectProgram::Drive {
            amount: 16.0,
            mix: 1.0,
        },
        EffectProgram::Delay {
            time_ms: 1000.0,
            feedback: 0.75,
            mix: 1.0,
        },
    ] {
        let mut effect = prepare_effect(RATE, program).unwrap();
        assert!(effect.tail_frames <= u64::from(RATE) * 8);
        let mut l = [1.0; 4096];
        let mut r = [-1.0; 4096];
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[]
            )),
            ProcessStatus::Ok
        );
        rt_scope(|| effect.processor.reset());
        l.fill(0.0);
        r.fill(0.0);
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[]
            )),
            ProcessStatus::Ok
        );
        assert_eq!(l, [0.0; 4096]);
        assert_eq!(r, [0.0; 4096]);
        let mut l = vec![7.0; 100_000];
        let mut r = vec![9.0; 110_000];
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[]
            )),
            ProcessStatus::InvalidBlock
        );
        assert!(l[..MAX_BLOCK_FRAMES].iter().all(|x| *x == 0.0));
        assert!(l[MAX_BLOCK_FRAMES..].iter().all(|x| *x == 7.0));
        let mut l = [f32::NAN];
        let mut r = [1.0];
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[]
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(l, [0.0]);
        l = [1.0];
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[Event::AllNotesOff { offset: 0 }]
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(l, [0.0]);
        let mut wrong = context();
        wrong.sample_rate = 44100;
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &wrong,
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[]
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(
            rt_scope(|| effect.processor.process(
                &context(),
                &mut AudioBlock {
                    left: &mut [],
                    right: &mut []
                },
                &[]
            )),
            ProcessStatus::Ok
        );
    }
}
#[test]
fn invalid_programs_and_rates_fail_before_audio_ownership() {
    for rate in [0, 7999, 384001, u32::MAX] {
        assert!(
            prepare_effect(
                rate,
                EffectProgram::Drive {
                    amount: 1.0,
                    mix: 0.0
                }
            )
            .is_err()
        );
    }
    for p in [
        EffectProgram::LowPass {
            cutoff_hz: f32::NAN,
        },
        EffectProgram::LowPass { cutoff_hz: 19.0 },
        EffectProgram::Drive {
            amount: 0.99,
            mix: 0.5,
        },
        EffectProgram::Drive {
            amount: 17.0,
            mix: 0.5,
        },
        EffectProgram::Delay {
            time_ms: 1001.0,
            feedback: 0.5,
            mix: 0.5,
        },
        EffectProgram::Delay {
            time_ms: 1.0,
            feedback: 0.751,
            mix: 0.5,
        },
        EffectProgram::ParametricEq {
            frequency_hz: 20.0,
            q: 0.09,
            gain_db: 0.0,
        },
        EffectProgram::ParametricEq {
            frequency_hz: 20.0,
            q: 1.0,
            gain_db: f32::NAN,
        },
        EffectProgram::Compressor {
            threshold_db: -61.0,
            ratio: 4.0,
            attack_ms: 1.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            lookahead_ms: 0.0,
            mix: 1.0,
        },
        EffectProgram::Compressor {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 1.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            lookahead_ms: f32::INFINITY,
            mix: 1.0,
        },
        EffectProgram::Reverb {
            room_size: 1.01,
            damping: 0.0,
            mix: 1.0,
        },
        EffectProgram::Reverb {
            room_size: 0.0,
            damping: f32::NAN,
            mix: 1.0,
        },
    ] {
        assert!(prepare_effect(RATE, p).is_err());
    }
}

#[test]
fn memory_receipts_match_actual_requested_rust_allocations() {
    for rate in [8_000, 48_000, 384_000] {
        for program in [
            multi_eq::seven_points(),
            EffectProgram::LowPass { cutoff_hz: 20.0 },
            EffectProgram::Drive {
                amount: 1.0,
                mix: 0.0,
            },
            EffectProgram::Delay {
                time_ms: 1000.0,
                feedback: 0.75,
                mix: 1.0,
            },
            EffectProgram::ParametricEq {
                frequency_hz: 20.0,
                q: 18.0,
                gain_db: 24.0,
            },
            compressor(0.0, 1.0),
            compressor(20.0, 1.0),
            EffectProgram::Reverb {
                room_size: 1.0,
                damping: 1.0,
                mix: 1.0,
            },
        ]
        .into_iter()
        .chain(studio_processors())
        {
            PREPARED_BYTES.with(|bytes| bytes.set(0));
            MEASURE_PREPARE.with(|scope| scope.set(true));
            let prepared = prepare_effect(rate, program);
            MEASURE_PREPARE.with(|scope| scope.set(false));
            let prepared = prepared.unwrap();
            assert_eq!(
                prepared.memory_bytes,
                PREPARED_BYTES.with(Cell::get),
                "rate {rate}, program {program:?}; requested bytes exclude system allocator overhead"
            );
            assert_eq!(prepared.latency_frames, program.latency_frames(rate));
        }
    }
}

#[test]
fn effect_allocator_observer_detects_real_allocations_and_frees() {
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    IN_RT.with(|scope| scope.set(true));
    let guard = RtGuard;
    let value = std::hint::black_box(vec![1.0_f32; 37]);
    std::hint::black_box(&value);
    drop(value);
    drop(guard);
    assert_eq!(ALLOCS.with(Cell::get), 1);
    assert_eq!(FREES.with(Cell::get), 1);
}
