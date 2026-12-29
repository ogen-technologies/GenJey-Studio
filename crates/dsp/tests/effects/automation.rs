//! Exercise the real trait object with the allocator observer in this test binary.
use super::*;

fn programs() -> [EffectProgram; 6] {
    [
        EffectProgram::LowPass { cutoff_hz: 1234.5 },
        EffectProgram::ParametricEq {
            frequency_hz: 790.0,
            q: 1.8,
            gain_db: 5.1,
        },
        compressor(2.0, 1.0),
        EffectProgram::Drive {
            amount: 5.3,
            mix: 0.37,
        },
        EffectProgram::Delay {
            time_ms: 3.0,
            feedback: 0.5,
            mix: 0.35,
        },
        EffectProgram::Reverb {
            room_size: 0.72,
            damping: 0.25,
            mix: 0.4,
        },
    ]
}

fn signal() -> Vec<[f32; 2]> {
    (0..8317)
        .map(|i| {
            [
                0.2 * (0.103 * i as f32).sin(),
                0.1 * (0.27 * i as f32).cos(),
            ]
        })
        .collect()
}

pub(super) fn run(
    program: EffectProgram,
    input: &[[f32; 2]],
    values: &[f32],
    detector: Option<&[f32]>,
    blocks: &[usize],
) -> Vec<[f32; 2]> {
    let mut prepared = prepare_effect(RATE, program).unwrap();
    let mut left: Vec<_> = input.iter().map(|x| x[0]).collect();
    let mut right: Vec<_> = input.iter().map(|x| x[1]).collect();
    let mut begin = 0;
    for &frames in blocks.iter().cycle() {
        let end = (begin + frames).min(input.len());
        let status = rt_scope(|| {
            prepared.processor.process_automated(
                &ProcessContext {
                    engine_frame: EngineFrame(begin as u64),
                    transport: TransportPosition(begin as i64),
                    sample_rate: RATE,
                },
                &mut AudioBlock {
                    left: &mut left[begin..end],
                    right: &mut right[begin..end],
                },
                detector.map(|x| SidechainBlock {
                    left: &x[begin..end],
                    right: &x[begin..end],
                }),
                if values.is_empty() {
                    &[]
                } else {
                    &values[begin..end]
                },
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
        begin = end;
        if end == input.len() {
            break;
        }
    }
    left.into_iter().zip(right).map(|(l, r)| [l, r]).collect()
}

#[test]
fn six_controls_preserve_base_and_are_independent_of_callback_boundaries() {
    let input = signal();
    for program in programs() {
        let base = render(program, &input, 257);
        let constant = vec![program.automation_value(); input.len()];
        assert!(
            run(program, &input, &[], None, &[17, 512]) == base,
            "{program:?}"
        );
        assert!(
            run(program, &input, &constant, None, &[137]) == base,
            "{program:?}"
        );

        let (lo, hi) = program.automation_parameter().range();
        let ramp: Vec<_> = (0..input.len())
            .map(|i| lo + (hi - lo) * (i % 1025) as f32 / 1024.0)
            .collect();
        let result = run(
            program,
            &input,
            &ramp,
            None,
            &[1, 17, 257, MAX_BLOCK_FRAMES],
        );
        assert!(
            result == run(program, &input, &ramp, None, &[1]),
            "{program:?}"
        );
        assert!(result.iter().flatten().all(|v| v.is_finite()));
        assert!(
            result
                .iter()
                .flatten()
                .zip(base.iter().flatten())
                .any(|(x, y)| (x - y).abs() > 0.01),
            "{program:?}"
        );
    }
}

#[test]
fn interpolated_coefficients_follow_a_reprepared_static_insert() {
    let input = signal();
    let targets = [
        EffectProgram::LowPass { cutoff_hz: 2837.21 },
        EffectProgram::ParametricEq {
            frequency_hz: 790.0,
            q: 1.8,
            gain_db: 16.7,
        },
        EffectProgram::Compressor {
            threshold_db: -34.56,
            ratio: 4.0,
            attack_ms: 2.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            lookahead_ms: 2.0,
            mix: 1.0,
        },
    ];
    for (program, target) in programs().into_iter().zip(targets) {
        let values = vec![target.automation_value(); input.len()];
        let result = run(program, &input, &values, None, &[128]);
        let reference = render(target, &input, 137);
        for (x, y) in result.iter().flatten().zip(reference.iter().flatten()) {
            assert!((x - y).abs() < 0.00002, "{program:?}: {x} vs {y}");
        }
    }
}

#[test]
fn mix_does_not_suspend_delay_or_reverb_memory() {
    let mut input = vec![[0.0; 2]; 4096];
    input[0] = [1.0, -0.5];
    let mut values = vec![1.0; input.len()];
    values[..128].fill(0.0);
    for program in &programs()[4..] {
        let result = run(*program, &input, &values, None, &[47, 321]);
        let wet = run(*program, &input, &vec![1.0; input.len()], None, &[128]);
        assert_eq!(result[0], input[0]);
        assert!(result[128..] == wet[128..]);
        assert!(result[128..].iter().flatten().any(|v| v.abs() > 1e-4));
    }
}

#[test]
fn threshold_step_respects_external_detector_and_lookahead() {
    let input = [[0.5, -0.25]; 512];
    let mut db = [0.0; 512];
    db[211..].fill(-40.0);
    let render_sidechain = |gain| {
        run(
            compressor(2.0, 1.0),
            &input,
            &db,
            Some(&[gain; 512]),
            &[97, 128],
        )
    };
    let dry = render_sidechain(0.0);
    let compressed = render_sidechain(1.0);
    assert_eq!(dry[..96], [[0.0; 2]; 96]);
    assert_eq!(dry[96..], input[..416]);
    assert_eq!(compressed[..211], dry[..211]);
    assert!((0.0..0.02).contains(&compressed[211][0]));
    assert_eq!(compressed[211][1], -0.5 * compressed[211][0]);
}

#[test]
fn malformed_controls_silence_the_block_and_reset_history() {
    for program in programs().into_iter().chain([multi_eq::seven_points()]) {
        let mut prepared = prepare_effect(RATE, program).unwrap();
        let mut process = |value, values: &[f32], expected| {
            let mut left = [value; 2048];
            let mut right = left;
            let status = rt_scope(|| {
                prepared.processor.process_automated(
                    &context(),
                    &mut AudioBlock {
                        left: &mut left,
                        right: &mut right,
                    },
                    None,
                    values,
                )
            });
            assert_eq!(status, expected, "{program:?}");
            if value == 0.0 || expected != ProcessStatus::Ok {
                assert!(left.iter().chain(&right).all(|&x| x == 0.0), "{program:?}");
            }
        };
        let (lo, hi) = program.automation_parameter().range();
        for bad in [f32::NAN, f32::INFINITY, lo - 1.0, hi + 1.0] {
            let mut values = [program.automation_value(); 2048];
            process(0.5, &values, ProcessStatus::Ok);
            values[2047] = bad;
            process(0.5, &values, ProcessStatus::InvalidBlock);
            process(0.0, &[], ProcessStatus::Ok);
        }
        process(0.5, &[lo; 2047], ProcessStatus::InvalidBlock);
        process(0.5, &[hi; 2049], ProcessStatus::InvalidBlock);
    }
}

#[test]
fn flat_eq_needs_a_tail_only_when_automated() {
    let prepare = |gain_db| {
        prepare_effect(
            RATE,
            EffectProgram::ParametricEq {
                frequency_hz: 75.0,
                q: 18.0,
                gain_db,
            },
        )
        .unwrap()
    };
    let flat = prepare(0.0);
    assert_eq!(flat.tail_frames, 0);
    for gain in [-24.0, -3.1, 5.7, 24.0] {
        let eq = prepare(gain);
        assert!(eq.tail_frames > 0 && eq.tail_frames <= flat.automated_tail_frames);
        assert_eq!(eq.automated_tail_frames, flat.automated_tail_frames);
    }
}

#[test]
fn lowpass_respects_rate_cap_even_while_cutoff_is_automated() {
    let mut prepared = prepare_effect(8000, EffectProgram::LowPass { cutoff_hz: 123.0 }).unwrap();
    let mut left = [1.0, 0.0, 0.0, 0.0];
    let mut right = left;
    let status = rt_scope(|| {
        prepared.processor.process_automated(
            &ProcessContext {
                sample_rate: 8000,
                ..context()
            },
            &mut AudioBlock {
                left: &mut left,
                right: &mut right,
            },
            None,
            &[20_000.0, 3600.0, 19_347.3, 3999.0],
        )
    });
    assert_eq!(status, ProcessStatus::Ok);
    let pole = (-std::f32::consts::TAU * 3600.0 / 8000.0).exp();
    let mut expected = 1.0 - pole;
    assert_eq!(left, right);
    for x in left {
        assert_eq!(x, expected);
        expected *= pole;
    }
}

#[test]
fn delay_rejects_feedback_overflow_while_mix_is_zero() {
    let mut prepared = prepare_effect(RATE, programs()[4]).unwrap();
    let mut left = [f32::MAX; 512];
    let mut right = [0.0; 512];
    for (mix, expected) in [(0.0, ProcessStatus::InvalidBlock), (1.0, ProcessStatus::Ok)] {
        let status = rt_scope(|| {
            prepared.processor.process_automated(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right,
                },
                None,
                &[mix; 512],
            )
        });
        assert_eq!(status, expected);
        assert!(left.iter().chain(&right).all(|x| *x == 0.0));
    }
}
