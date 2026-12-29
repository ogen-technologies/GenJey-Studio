//! Public factory regressions for the wet paths. Allocation tests share the
//! instrumented allocator of tests/effects.rs.
use studio_dsp::prepare_effect;
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EffectProgram, EngineFrame, Event, MAX_BLOCK_FRAMES,
    ProcessContext, ProcessStatus, RtNoteHandle, TransportPosition,
};

const RATE: u32 = 48_000;
type Frame = [f32; 2];

fn ping(spread: f32, damping: f32) -> EffectProgram {
    EffectProgram::PingPong {
        time_ms: 10.0,
        feedback: 0.5,
        damping,
        spread,
        mix: 1.0,
    }
}

fn long_ping(feedback: f32, damping: f32, spread: f32) -> EffectProgram {
    EffectProgram::PingPong {
        time_ms: 1_000.0,
        feedback,
        damping,
        spread,
        mix: 1.0,
    }
}

fn room(predelay_ms: f32, width: f32, low_cut_hz: f32) -> EffectProgram {
    EffectProgram::Space {
        room_size: 0.8,
        damping: 0.3,
        predelay_ms,
        width,
        low_cut_hz,
        mix: 1.0,
    }
}

fn context(rate: u32, at: usize) -> ProcessContext {
    ProcessContext {
        sample_rate: rate,
        transport: TransportPosition(at as i64),
        engine_frame: EngineFrame(at as u64),
    }
}

fn render(
    rate: u32,
    program: EffectProgram,
    input: &[Frame],
    mix: &[f32],
    block: usize,
) -> Vec<Frame> {
    let mut fx = prepare_effect(rate, program).unwrap();
    let mut left: Vec<_> = input.iter().map(|f| f[0]).collect();
    let mut right: Vec<_> = input.iter().map(|f| f[1]).collect();
    for at in (0..input.len()).step_by(block) {
        let end = (at + block).min(input.len());
        let mut audio = AudioBlock {
            left: &mut left[at..end],
            right: &mut right[at..end],
        };
        let status = if mix.is_empty() {
            fx.processor.process(&context(rate, at), &mut audio, &[])
        } else {
            fx.processor
                .process_automated(&context(rate, at), &mut audio, None, &mix[at..end])
        };
        assert_eq!(status, ProcessStatus::Ok);
    }
    left.into_iter().zip(right).map(|(l, r)| [l, r]).collect()
}

#[test]
fn ping_pong_alternates_mono_repeats_and_damps_only_the_feedback() {
    let mut input = [[0.0; 2]; 2_400];
    input[0] = [1.0; 2];
    let wet = render(RATE, ping(1.0, 0.0), &input, &[], 257);
    assert_eq!(wet[480], [1.0, 0.0]);
    assert_eq!(wet[960], [0.0, 0.5]);
    assert_eq!(wet[1440], [0.25, 0.0]);
    assert_eq!(wet[1920], [0.0, 0.125]);
    assert_eq!(wet.iter().filter(|&&f| f != [0.0; 2]).count(), 4);
    let dark = render(RATE, ping(1.0, 1.0), &input, &[], 71);
    assert_eq!(dark[..960], wet[..960]);
    assert!((0.0..0.1).contains(&dark[960][1]));
    assert!(dark[961][1] > 0.0 && dark[961][1] < dark[960][1]);
    let second_area: f32 = dark[960..1440].iter().map(|s| s[1]).sum();
    assert!((second_area - 0.5).abs() < 1e-6);
    input[0] = [1.0, -1.0];
    let independent = render(RATE, ping(0.0, 0.0), &input, &[], 41);
    assert_eq!(independent[480], input[0]);
    assert_eq!(independent[960], [0.5, -0.5]);
    let wide = render(RATE, ping(1.0, 0.0), &input, &[], 53);
    assert_eq!(wide[480], [0.0, -0.5]);
    assert_eq!(wide[960], [-0.25, 0.0]);
    for source in [[1.0, 0.0], [0.0, 1.0]] {
        input[0] = source;
        let mono = render(RATE, ping(1.0, 0.0), &input, &[], 59);
        assert!(mono[480][0] + mono[480][1] > 0.0);
    }
}

#[test]
fn capped_ping_pong_eases_the_last_repeats_to_zero_at_the_render_boundary() {
    let second = 8_000;
    let last = second / 10 - 1;
    let mut input = vec![[0.0; 2]; 10 * second];
    input[..=last].fill([1.0; 2]);
    for damping in [0.0, 1.0] {
        let program = long_ping(0.85, damping, 1.0);
        let wet = render(second as u32, program, &input, &[], 137);
        assert!(wet == render(second as u32, program, &input, &[], MAX_BLOCK_FRAMES));
        let repeat = |n: usize| wet[last + n * second][(n - 1) % 2];
        for n in 1..=5 {
            assert!((repeat(n) - 0.85_f32.powi(n as i32 - 1)).abs() < 1e-6);
        }
        assert!(repeat(6) > 0.0 && repeat(6) < 0.85 * repeat(5));
        assert!(repeat(7) > 0.0 && repeat(7) < 0.85 * repeat(6));
        let edge = last + 8 * second;
        assert!(wet[edge - 8..edge].iter().flatten().all(|v| v.abs() < 1e-6));
        assert!(wet[edge..].iter().all(|f| *f == [0.0; 2]));
    }

    // A natural seven-second decay keeps its original feedback throughout.
    let short = render(second as u32, long_ping(0.2, 0.0, 1.0), &input, &[], 257);
    assert!((short[last + 7 * second][0] - 0.2_f32.powi(6)).abs() < 1e-8);
}

#[test]
fn capped_ping_pong_restores_feedback_smoothly_on_either_input() {
    let second = 8_000;
    let mut input = vec![[0.0; 2]; 9 * second];
    // Independent channels let us monitor the fading left repeat while a
    // single right impulse reopens the feedback loop halfway through the fade.
    input[..second].fill([0.75, 0.0]);
    let restart = 6 * second + second / 2;
    input[restart][1] = 1.0;
    let wet = render(second as u32, long_ping(0.85, 0.0, 0.0), &input, &[], 53);
    let echo = restart + second;
    let ramp = &wet[echo - 1..=echo + second / 100];
    assert!(ramp.last().unwrap()[0] > 1.8 * ramp[0][0]);
    assert!(ramp.windows(2).all(|p| (p[1][0] - p[0][0]).abs() < 0.01));
    assert_eq!(wet[echo][1], 1.0);
    assert_eq!(wet[echo + second][1], 0.85);

    // Even very quiet live input on one side must keep both loops active.
    for frame in &mut input {
        frame[1] = 1e-8;
    }
    let live = render(second as u32, long_ping(0.85, 0.0, 0.0), &input, &[], 59);
    assert!((live[8 * second][0] - 0.75 * 0.85_f32.powi(7)).abs() < 1e-6);
}

#[test]
fn space_predelay_moves_only_the_wet_path_and_width_preserves_the_mono_sum() {
    let mut input = vec![[0.0; 2]; 24_000];
    input[0] = [1.0, 0.0];
    let wide = render(RATE, room(0.0, 1.0, 80.0), &input, &[], 67);
    assert!(wide.iter().any(|f| f[1].abs() > 0.001));
    assert!(wide.iter().any(|f| (f[0] - f[1]).abs() > 0.001));
    let mono = render(RATE, room(0.0, 0.0, 80.0), &input, &[], 509);
    for (m, w) in mono.iter().zip(&wide) {
        assert_eq!(m[0], m[1]);
        assert!((m[0] - 0.5 * (w[0] + w[1])).abs() < 1e-7);
    }

    let prepared = prepare_effect(RATE, room(0.0, 1.0, 80.0)).unwrap();
    let delayed = prepare_effect(RATE, room(37.5, 1.0, 80.0)).unwrap();
    assert_eq!(delayed.latency_frames, 0);
    assert_eq!(delayed.tail_frames - prepared.tail_frames, 1_800);
    assert_eq!(delayed.memory_bytes - prepared.memory_bytes, 1_800 * 16);
    let late = render(RATE, room(37.5, 1.0, 80.0), &input, &[], 137);
    assert!(late[..1800].iter().all(|f| *f == [0.0; 2]));
    assert!(late[1800..] == wide[..wide.len() - 1800]);
    let half = render(
        RATE,
        room(37.5, 1.0, 80.0),
        &input,
        &vec![0.5; input.len()],
        11,
    );
    assert_eq!(half[0], [0.5, 0.0]);
}

#[test]
fn space_high_pass_attenuates_bass_on_the_return() {
    let energy = |hz: f32, cutoff| {
        let input: Vec<_> = (0..32_000)
            .map(|n| [(std::f32::consts::TAU * hz * n as f32 / RATE as f32).sin(); 2])
            .collect();
        let wet = render(RATE, room(0.0, 1.0, cutoff), &input, &[], 312);
        wet[16_000..]
            .iter()
            .flatten()
            .map(|&x| f64::from(x).powi(2))
            .sum::<f64>()
    };
    assert!(energy(90.0, 1_000.0) < energy(90.0, 20.0) * 0.02);
    assert!(energy(6_000.0, 1_000.0) > energy(6_000.0, 20.0) * 0.90);
}

#[test]
fn wet_automation_preserves_the_tail_through_dry_segments_at_any_block_size() {
    let mut input = vec![[0.0; 2]; 13_400];
    input[0] = [0.8, 0.4];
    input[127] = [0.3, -0.4];
    for program in [ping(0.86, 0.45), room(89.0, 0.76, 80.0)] {
        assert_eq!(program.automation_parameter(), EffectControlParameter::Mix);
        let wet = render(RATE, program, &input, &[], 128);
        let mix: Vec<_> = (0..input.len())
            .map(|i| (i as f32 - 200.0).clamp(0.0, 500.0) / 500.0)
            .collect();
        let expected = render(RATE, program, &input, &mix, 1);
        assert!(expected[..200] == input[..200]);
        assert!(expected[700..] == wet[700..]);
        assert!(expected[700..].iter().flatten().any(|&v| v.abs() > 0.001));
        for block in [7, 257, MAX_BLOCK_FRAMES] {
            assert!(render(RATE, program, &input, &mix, block) == expected);
            assert!(render(RATE, program, &input, &[], block) == wet);
        }
    }
}

#[test]
fn spatial_invalid_inputs_silence_the_block_and_do_not_leak_old_tails() {
    for program in [ping(1.0, 0.5), room(4.0, 0.9, 20.0)] {
        let mut fx = prepare_effect(RATE, program).unwrap();
        let mut l = [0.0; 4_096];
        let mut r = l;
        let mut audio = AudioBlock {
            left: &mut l,
            right: &mut r,
        };
        let ctx = context(RATE, 0);
        for case in 0..5 {
            audio.left.fill(1.0);
            audio.right.fill(-0.2);
            assert_eq!(
                fx.processor.process(&ctx, &mut audio, &[]),
                ProcessStatus::Ok
            );
            let result = match case {
                0 => fx
                    .processor
                    .process_automated(&ctx, &mut audio, None, &[0.5]),
                1 => fx
                    .processor
                    .process_automated(&ctx, &mut audio, None, &[1.1; 4_096]),
                2 => fx.processor.process(&context(44_100, 0), &mut audio, &[]),
                3 => fx.processor.process(
                    &ctx,
                    &mut audio,
                    &[Event::NoteOff {
                        offset: 0,
                        id: RtNoteHandle { clip: 1, note: 1 },
                    }],
                ),
                _ => {
                    audio.right[2] = f32::NAN;
                    fx.processor.process(&ctx, &mut audio, &[])
                }
            };
            assert_eq!(result, ProcessStatus::InvalidBlock);
            for _ in 0..2 {
                assert!(
                    audio
                        .left
                        .iter()
                        .chain(audio.right.iter())
                        .all(|&x| x == 0.0)
                );
                assert_eq!(
                    fx.processor.process(&ctx, &mut audio, &[]),
                    ProcessStatus::Ok
                );
            }
        }
    }
}

#[test]
fn spatial_extremes_remain_finite_and_announce_bounded_tails() {
    for rate in [8_000, 48_000, 384_000] {
        let input = vec![[1.0, -0.25]; rate as usize / 3];
        let short = EffectProgram::PingPong {
            time_ms: 1.0,
            feedback: 0.85,
            spread: 1.0,
            damping: 1.0,
            mix: 1.0,
        };
        let delay = prepare_effect(rate, long_ping(0.85, 1.0, 1.0)).unwrap();
        assert_eq!(delay.tail_frames, 8 * u64::from(rate));
        assert_eq!(
            delay.memory_bytes - prepare_effect(rate, short).unwrap().memory_bytes,
            (rate as usize - rate as usize / 1000) * 16
        );
        let large = EffectProgram::Space {
            room_size: 1.0,
            damping: 1.0,
            predelay_ms: 200.0,
            width: 1.0,
            low_cut_hz: 1500.0,
            mix: 1.0,
        };
        for program in [short, large] {
            let fx = prepare_effect(rate, program).unwrap();
            assert!(fx.tail_frames > 0 && fx.tail_frames <= u64::from(rate) * 8);
            assert_eq!(fx.tail_frames, fx.automated_tail_frames);
            assert_eq!(fx.latency_frames, 0);
            let output = render(rate, program, &input, &[], MAX_BLOCK_FRAMES);
            assert!(
                output
                    .iter()
                    .flatten()
                    .all(|s| s.is_finite() && s.abs() <= 7.0)
            );
            assert!(output.iter().flatten().any(|s| s.abs() > 0.0001));
        }
    }
}

// Estimate RT60 by integrating the impulse response backwards and
// extrapolating the -5 to -35 dB interval (Schroeder energy decay).
fn measure_decay(rate: u32, program: EffectProgram) -> f64 {
    let n = prepare_effect(rate, program).unwrap().tail_frames as usize;
    let mut input = vec![[0.0; 2]; n + 64];
    input[0] = [1.0; 2];
    let wet = render(rate, program, &input, &[], 509);
    estimate_rt60(rate, program, &wet)
}

fn estimate_rt60(rate: u32, program: EffectProgram, wet: &[Frame]) -> f64 {
    assert!(wet.iter().flatten().all(|v| v.is_finite()));
    let mut energy = Vec::with_capacity(wet.len());
    let mut total = 0.0;
    for &[l, r] in wet.iter().rev() {
        total += f64::from(l).powi(2) + f64::from(r).powi(2);
        energy.push(total);
    }
    let at = |db: f64| energy.partition_point(|x| *x < total * 10.0_f64.powf(db / 10.0));
    let seconds = 2.0 * (at(-5.0) - at(-35.0)) as f64 / f64::from(rate);
    println!("RT60 {seconds:.3} s, wet energy {total:.4}, Fs {rate}, {program:?}");
    seconds
}

#[test]
fn decay_in_seconds_is_independent_of_room_geometry_and_sample_rate() {
    use studio_realtime_contracts::ReverbSettings;
    let legacy = measure_decay(
        48_000,
        EffectProgram::Reverb {
            room_size: 1.0,
            damping: 0.35,
            mix: 1.0,
        },
    );
    assert!(legacy < 3.0);
    for (rate, room_size, decay_s) in [
        (48_000, 0.05, 4.0),
        (48_000, 1.0, 4.0),
        (16_000, 0.1, 20.0),
        (16_000, 1.0, 20.0),
        (44_100, 0.72, 12.0),
    ] {
        let p = ReverbSettings {
            room_size,
            decay_s,
            early: 0.0,
            damping: 0.0,
            mod_depth: 0.0,
            mix: 1.0,
            ..Default::default()
        };
        let measured = measure_decay(rate, EffectProgram::Reverb2(p));
        assert!((measured / f64::from(decay_s) - 1.0).abs() < 0.05);
    }
    let p = ReverbSettings {
        decay_s: 20.0,
        mix: 1.0,
        ..Default::default()
    };
    let typical = measure_decay(48_000, EffectProgram::Reverb2(p));
    assert!(typical > 14.0 && typical < 21.0);
}

#[test]
fn reverb2_reflections_width_predelay_automation_and_explicit_tail_are_stable() {
    use studio_realtime_contracts::ReverbSettings;
    let rate = 16_000;
    let p = ReverbSettings {
        decay_s: 0.5,
        predelay_ms: 0.0,
        mod_depth: 0.0,
        mix: 1.0,
        ..Default::default()
    };
    let size = prepare_effect(rate, EffectProgram::Reverb2(p))
        .unwrap()
        .tail_frames as usize;
    let mut input = vec![[0.0; 2]; size + 321];
    input[0] = [1.0, -0.5];
    let baseline = render(rate, EffectProgram::Reverb2(p), &input, &[], 103);
    assert_eq!(
        baseline,
        render(rate, EffectProgram::Reverb2(p), &input, &[], 4096)
    );
    assert!(baseline[size..].iter().all(|f| *f == [0.0; 2]));
    assert!(baseline[..size].iter().any(|f| f[0] != f[1]));
    let change = |settings| render(rate, EffectProgram::Reverb2(settings), &input, &[], 256);
    let shifted = change(ReverbSettings {
        predelay_ms: 20.0,
        ..p
    });
    assert_eq!(shifted[320..], baseline[..size + 1]);
    let mono = change(ReverbSettings { width: 0.0, ..p });
    let early = change(ReverbSettings { late: 0.0, ..p });
    let late = change(ReverbSettings { early: 0.0, ..p });
    assert!(early.iter().flatten().any(|x| x.abs() > 0.01));
    assert!(late[1500..].iter().flatten().any(|x| x.abs() > 0.0001));
    for (i, sample) in baseline.iter().enumerate() {
        assert_eq!(mono[i][0], mono[i][1]);
        for (c, v) in sample.iter().enumerate() {
            assert!((v - early[i][c] - late[i][c]).abs() < 1e-6);
        }
    }
    let mut mix = vec![1.0; input.len()];
    mix[..1800].fill(0.0);
    let automated = render(
        rate,
        EffectProgram::Reverb2(ReverbSettings { mix: 0.0, ..p }),
        &input,
        &mix,
        71,
    );
    assert_eq!(automated[..1800], input[..1800]);
    assert_eq!(automated[1800..], baseline[1800..]);
}

#[test]
fn reverb2_limits_and_maximum_decay_do_not_resize_the_network() {
    use studio_realtime_contracts::{MAX_RELEASE_SECONDS, ReverbSettings};
    let p = ReverbSettings {
        predelay_ms: 500.0,
        room_size: 1.0,
        mod_depth: 1.0,
        mod_rate_hz: 4.0,
        bass_ratio: 2.0,
        decay_s: 20.0,
        ..Default::default()
    };
    for rate in [8000, 44_100, 96_000, 384_000] {
        let full = prepare_effect(rate, EffectProgram::Reverb2(p)).unwrap();
        let short = prepare_effect(
            rate,
            EffectProgram::Reverb2(ReverbSettings { decay_s: 0.2, ..p }),
        )
        .unwrap();
        assert_eq!(short.memory_bytes, full.memory_bytes);
        assert!(full.tail_frames > u64::from(rate) * 40);
        assert!(full.tail_frames < u64::from(rate * MAX_RELEASE_SECONDS));
        assert_eq!(full.latency_frames, 0);
    }
    for bad in [
        ReverbSettings {
            decay_s: 20.01,
            ..p
        },
        ReverbSettings { decay_s: 0.0, ..p },
        ReverbSettings {
            mod_depth: f32::NAN,
            ..p
        },
        ReverbSettings {
            bass_ratio: 2.001,
            ..p
        },
        ReverbSettings {
            early: f32::INFINITY,
            ..p
        },
    ] {
        assert!(prepare_effect(RATE, EffectProgram::Reverb2(bad)).is_err());
    }
}

#[test]
fn bass_multiplier_can_reach_forty_seconds_and_damping_targets_the_high_band() {
    use studio_realtime_contracts::ReverbSettings;
    let rate = 8000;
    let probe = |hz: f64, settings: ReverbSettings| {
        let program = EffectProgram::Reverb2(settings);
        let n = prepare_effect(rate, program).unwrap().tail_frames as usize;
        let mut input = vec![[0.0; 2]; n + 800];
        for (i, f) in input[..800].iter_mut().enumerate() {
            let t = i as f64 / 800.0;
            let envelope = (std::f64::consts::PI * t).sin().powi(2);
            *f = [(envelope * (std::f64::consts::TAU * hz * 0.1 * t).sin()) as f32; 2];
        }
        let wet = render(rate, program, &input, &[], 256);
        estimate_rt60(rate, program, &wet[800..])
    };
    let p = ReverbSettings {
        decay_s: 20.0,
        early: 0.0,
        bass_ratio: 2.0,
        crossover_hz: 1000.0,
        low_cut_hz: 20.0,
        damping: 0.0,
        mod_depth: 0.0,
        mix: 1.0,
        ..Default::default()
    };
    assert!((37.0..41.5).contains(&probe(60.0, p)));
    let dark = ReverbSettings {
        decay_s: 3.0,
        bass_ratio: 1.0,
        damping: 1.0,
        ..p
    };
    assert!(probe(3000.0, dark) < probe(60.0, dark) * 0.4);
}
