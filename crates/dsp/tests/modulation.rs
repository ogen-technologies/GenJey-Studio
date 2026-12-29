//! Signal, state and callback checks through the public factory.
use studio_dsp::{PreparedEffectProcessor, prepare_effect};
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EffectProgram, EngineFrame, Event, MAX_BLOCK_FRAMES,
    ProcessContext, ProcessStatus, TransportPosition,
};

const RATE: u32 = 48_000;

fn chorus(rate_hz: f32, depth: f32, width: f32, mix: f32) -> EffectProgram {
    EffectProgram::Chorus {
        rate_hz,
        depth,
        width,
        mix,
    }
}
fn phaser(rate_hz: f32, depth: f32, feedback: f32, mix: f32) -> EffectProgram {
    EffectProgram::Phaser {
        rate_hz,
        depth,
        feedback,
        mix,
    }
}

fn context(rate: u32, start: usize) -> ProcessContext {
    ProcessContext {
        sample_rate: rate,
        engine_frame: EngineFrame(start as u64),
        transport: TransportPosition(start as i64),
    }
}

fn run(
    fx: &mut PreparedEffectProcessor,
    rate: u32,
    input: &[f32],
    mix: &[f32],
    block_size: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut left = input.to_vec();
    let mut right = input.to_vec();
    for start in (0..input.len()).step_by(block_size) {
        let end = (start + block_size).min(input.len());
        let mut block = AudioBlock {
            left: &mut left[start..end],
            right: &mut right[start..end],
        };
        let ctx = context(rate, start);
        let status = if mix.is_empty() {
            fx.processor.process(&ctx, &mut block, &[])
        } else {
            fx.processor
                .process_automated(&ctx, &mut block, None, &mix[start..end])
        };
        assert_eq!(status, ProcessStatus::Ok);
    }
    (left, right)
}

#[test]
fn chorus_has_two_distinct_taps_and_width_changes_only_stereo_movement() {
    let mut impulse = vec![0.0; 3200];
    impulse[0] = 1.0;
    let mut fixed = prepare_effect(RATE, chorus(0.7, 0.0, 1.0, 1.0)).unwrap();
    let (l, r) = run(&mut fixed, RATE, &impulse, &[], 73);
    let mut expected = vec![0.0; impulse.len()];
    expected[13 * 48] = 0.5;
    expected[19 * 48] = 0.5;
    assert_eq!(l, expected);
    assert_eq!(l, r);
    let mut narrow = prepare_effect(RATE, chorus(1.0, 0.65, 0.0, 1.0)).unwrap();
    let mut wide = prepare_effect(RATE, chorus(1.0, 0.65, 1.0, 1.0)).unwrap();
    let mono = run(&mut narrow, RATE, &impulse, &[], 257);
    let stereo = run(&mut wide, RATE, &impulse, &[], 257);
    assert_eq!(mono.0, mono.1);
    assert_eq!(mono.0, stereo.0);
    assert_ne!(stereo.0, stereo.1);
    let end = wide.tail_frames as usize + 1;
    assert!(
        stereo.0[end..]
            .iter()
            .chain(&stereo.1[end..])
            .all(|&x| x == 0.0)
    );
}

#[test]
fn phaser_six_stages_produce_a_moving_notch_and_preserve_wet_energy() {
    let tone: Vec<_> = (0..12_000)
        .map(|i| (std::f64::consts::TAU * 760.0 * i as f64 / f64::from(RATE)).sin() as f32)
        .collect();
    let mut fixed = prepare_effect(RATE, phaser(1.0, 0.0, 0.0, 0.5)).unwrap();
    let mut moving = prepare_effect(RATE, phaser(1.0, 1.0, 0.0, 0.5)).unwrap();
    let notch = run(&mut fixed, RATE, &tone, &[], 512).0;
    assert!(notch[2048..].iter().all(|v| v.abs() < 1.0e-5));
    let sweep = run(&mut moving, RATE, &tone, &[], 512).0;
    assert!(sweep[2048..].iter().any(|v| v.abs() > 0.25));
    let mut impulse = vec![0.0; 4096];
    impulse[0] = 1.0;
    fixed.processor.reset();
    let wet = run(&mut fixed, RATE, &impulse, &[1.0; 4096], 257).0;
    let energy: f64 = wet.iter().map(|&x| f64::from(x).powi(2)).sum();
    assert!((energy - 1.0).abs() < 1.0e-6);
}

#[test]
fn modulation_dry_automation_keeps_history_and_reset_is_quantum_independent() {
    let input: Vec<_> = (0..8993).map(|n| 0.25 * (0.17 * n as f32).sin()).collect();
    let mut mix = vec![0.0; input.len()];
    mix[4000..].fill(1.0);
    for program in [chorus(0.7, 0.8, 0.9, 0.0), phaser(1.8, 1.0, -0.5, 0.0)] {
        assert_eq!(program.automation_parameter(), EffectControlParameter::Mix);
        let mut fx = prepare_effect(RATE, program).unwrap();
        assert_eq!(fx.tail_frames, 0);
        assert!(fx.automated_tail_frames > 0);
        let dry = run(&mut fx, RATE, &input, &[], 256);
        assert_eq!(dry.0, input);
        fx.processor.reset();
        let wet = run(&mut fx, RATE, &input, &vec![1.0; input.len()], 113);
        fx.processor.reset();
        let auto = run(&mut fx, RATE, &input, &mix, MAX_BLOCK_FRAMES);
        assert_eq!(&auto.0[..4000], &input[..4000]);
        assert_eq!(&auto.0[4000..], &wet.0[4000..]);
        assert_eq!(&auto.1[4000..], &wet.1[4000..]);
        fx.processor.reset();
        assert_eq!(run(&mut fx, RATE, &input, &mix, 1), auto);
    }
}

#[test]
fn initial_silence_after_reset_preserves_phase_and_mix_sample_offsets() {
    let lead = 737;
    let mut input = vec![0.0; lead + 2048];
    input[lead] = 0.5;
    let mix: Vec<_> = (0..input.len())
        .map(|i| i as f32 / input.len() as f32)
        .collect();
    for program in [chorus(3.0, 0.8, 0.9, 1.0), phaser(1.8, 1.0, -0.5, 1.0)] {
        let mut fx = prepare_effect(RATE, program).unwrap();
        let expected = run(&mut fx, RATE, &input[lead..], &mix[lead..], 113);
        assert!(expected.0[1..].iter().any(|v| v.abs() > 1.0e-5));

        fx.processor.reset();
        let (left, right) = run(&mut fx, RATE, &input, &mix, 256);
        assert!(left[..lead].iter().chain(&right[..lead]).all(|&x| x == 0.0));
        assert_eq!(&left[lead..], expected.0.as_slice());
        assert_eq!(&right[lead..], expected.1.as_slice());
    }
}

#[test]
fn extreme_sweeps_stay_finite_and_decay_within_the_declared_tail() {
    for rate in [8_000, 44_100, 384_000] {
        for program in [
            chorus(8.0, 1.0, 1.0, 1.0),
            phaser(0.05, 1.0, 0.85, 1.0),
            phaser(8.0, 1.0, -0.85, 1.0),
        ] {
            let mut fx = prepare_effect(rate, program).unwrap();
            assert_eq!(fx.latency_frames, 0);
            assert!(fx.tail_frames > 0 && fx.tail_frames < u64::from(rate));
            let stop = 8192;
            let mut input = vec![0.0; stop + fx.tail_frames as usize + 256];
            for (i, sample) in input[..stop].iter_mut().enumerate() {
                *sample = if (i / 7) % 2 == 0 { 1.0 } else { -1.0 };
            }
            let (l, r) = run(&mut fx, rate, &input, &[], 137);
            for channel in [l, r] {
                assert!(channel.iter().all(|v| v.is_finite() && v.abs() < 16.0));
                assert!(
                    channel[stop + fx.tail_frames as usize..]
                        .iter()
                        .all(|v| v.abs() < 1.0e-4)
                );
            }
        }
    }
}

#[test]
fn modulation_refuses_bad_programs_and_silences_invalid_blocks_without_leaking_history() {
    for bad in [
        chorus(f32::NAN, 0.5, 0.5, 0.5),
        chorus(0.04, 1.0, 0.0, 1.0),
        chorus(1.0, 1.0, 1.01, 0.5),
        phaser(8.01, 0.5, 0.5, 0.5),
        phaser(8.0, 0.9, -0.86, 0.1),
        phaser(0.5, 0.5, 0.5, f32::INFINITY),
    ] {
        assert!(prepare_effect(RATE, bad).is_err());
    }
    for program in [chorus(1.0, 1.0, 1.0, 1.0), phaser(1.0, 1.0, 0.8, 1.0)] {
        let mut fx = prepare_effect(RATE, program).unwrap();
        let ctx = context(RATE, 0);
        for case in 0..5 {
            run(&mut fx, RATE, &[0.5; 2000], &[], 256);
            let mut left = [0.2; 8];
            let mut right = [0.2; 8];
            if case == 0 {
                left[3] = f32::NAN;
            }
            let mut block = AudioBlock {
                left: &mut left,
                right: &mut right,
            };
            let status = match case {
                1 => fx
                    .processor
                    .process(&ctx, &mut block, &[Event::AllNotesOff { offset: 0 }]),
                2 => fx
                    .processor
                    .process_automated(&ctx, &mut block, None, &[0.0; 7]),
                3 => fx
                    .processor
                    .process_automated(&ctx, &mut block, None, &[f32::INFINITY; 8]),
                4 => fx.processor.process(&context(44100, 0), &mut block, &[]),
                _ => fx.processor.process(&ctx, &mut block, &[]),
            };
            assert_eq!(status, ProcessStatus::InvalidBlock);
            assert_eq!((left, right), ([0.0; 8], [0.0; 8]));
            let silent = run(&mut fx, RATE, &[0.; 2048], &[], 1024);
            assert!(silent.0.iter().chain(&silent.1).all(|&v| v == 0.0));
        }
    }
}
