use studio_dsp::synth::{SubtractiveSynth, SynthConfig, SynthWaveform};
use studio_realtime_contracts::{
    AudioBlock, EngineFrame, Event, ProcessContext, ProcessStatus, RtNoteHandle, RtProcessor,
    TransportPosition,
};

fn config(waveform: SynthWaveform) -> SynthConfig {
    SynthConfig {
        waveform,
        attack_ms: 0.5,
        decay_ms: 0.5,
        sustain: 1.0,
        release_ms: 1.0,
        cutoff_hz: 20_000.0,
        gain: 0.5,
    }
}
fn id(note: u64) -> RtNoteHandle {
    RtNoteHandle { clip: 1, note }
}
fn on(offset: u32, note: u64, key: u8, velocity: u8, gain: f32) -> Event {
    Event::NoteOn {
        offset,
        id: id(note),
        key,
        velocity,
        gain,
    }
}
fn offset(event: Event) -> u32 {
    match event {
        Event::NoteOn { offset, .. }
        | Event::NoteOff { offset, .. }
        | Event::AllNotesOff { offset } => offset,
    }
}
fn move_event(event: Event, position: u32) -> Event {
    match event {
        Event::NoteOn {
            id,
            key,
            velocity,
            gain,
            ..
        } => Event::NoteOn {
            offset: position,
            id,
            key,
            velocity,
            gain,
        },
        Event::NoteOff { id, .. } => Event::NoteOff {
            offset: position,
            id,
        },
        Event::AllNotesOff { .. } => Event::AllNotesOff { offset: position },
    }
}
fn render(config: SynthConfig, events: &[Event], frames: usize, block: usize) -> Vec<f32> {
    let mut synth = SubtractiveSynth::prepare(48_000, config).unwrap();
    let mut result = Vec::with_capacity(frames);
    for start in (0..frames).step_by(block) {
        let count = block.min(frames - start);
        let events: Vec<_> = events
            .iter()
            .copied()
            .filter(|e| (start..start + count).contains(&(offset(*e) as usize)))
            .map(|e| move_event(e, offset(e) - start as u32))
            .collect();
        let mut left = vec![0.0; count];
        let mut right = vec![0.0; count];
        let ctx = ProcessContext {
            engine_frame: EngineFrame(start as u64),
            transport: TransportPosition(start as i64),
            sample_rate: 48_000,
        };
        assert_eq!(
            synth.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &events
            ),
            ProcessStatus::Ok
        );
        assert_eq!(left, right);
        result.extend(left);
    }
    result
}

#[test]
fn silence_fundamental_stereo_and_waveforms_are_real_signals() {
    for wave in [
        SynthWaveform::Sine,
        SynthWaveform::Saw,
        SynthWaveform::Square,
    ] {
        assert_eq!(render(config(wave), &[], 4097, 256), vec![0.0; 4097]);
        let samples = render(config(wave), &[on(137, 1, 69, 127, 1.0)], 4800, 513);
        assert!(samples[..137].iter().all(|s| *s == 0.0));
        assert!(samples.iter().all(|s| s.is_finite() && s.abs() <= 0.51));
        let signal = &samples[400..];
        let crossings = signal
            .windows(2)
            .filter(|p| p[0] <= 0.0 && p[1] > 0.0)
            .count();
        let frequency = crossings as f64 * 48_000.0 / signal.len() as f64;
        assert!((frequency - 440.0).abs() < 12.0, "{wave:?}: {frequency}");
        assert!(signal.iter().map(|s| s * s).sum::<f32>() / signal.len() as f32 > 0.02);
    }
}

#[test]
fn note_off_is_identity_based_and_gain_keeps_full_velocity_precision() {
    let both = render(
        config(SynthWaveform::Sine),
        &[
            on(0, 1, 69, 127, 0.37),
            on(0, 2, 69, 63, 0.83),
            Event::NoteOff {
                offset: 500,
                id: id(1),
            },
        ],
        1800,
        256,
    );
    let first = render(
        config(SynthWaveform::Sine),
        &[
            on(0, 1, 69, 127, 0.37),
            Event::NoteOff {
                offset: 500,
                id: id(1),
            },
        ],
        1800,
        127,
    );
    let second = render(
        config(SynthWaveform::Sine),
        &[on(0, 2, 69, 63, 0.83)],
        1800,
        513,
    );
    for n in 0..1800 {
        assert!((both[n] - first[n] - second[n]).abs() < 2.0e-7);
    }
    assert!(first[548..].iter().all(|s| *s == 0.0));
    assert!(second[548..].iter().any(|s| s.abs() > 0.1));
    let unity = render(
        config(SynthWaveform::Sine),
        &[on(0, 1, 69, 127, 1.0)],
        1000,
        64,
    );
    let scaled = render(
        config(SynthWaveform::Sine),
        &[on(0, 1, 69, 63, 0.37)],
        1000,
        256,
    );
    for n in 0..1000 {
        assert!((scaled[n] - unity[n] * (63.0 / 127.0) * 0.37).abs() < 1.0e-7);
    }
}

#[test]
fn offsets_envelopes_reset_and_blocks_are_deterministic() {
    let events = [
        on(31, 1, 48, 100, 1.0),
        on(44, 2, 72, 73, 0.61),
        Event::NoteOff {
            offset: 401,
            id: id(1),
        },
        Event::NoteOff {
            offset: 401,
            id: id(2),
        },
        on(401, 3, 67, 127, 1.0),
        Event::AllNotesOff { offset: 733 },
    ];
    let reference = render(config(SynthWaveform::Saw), &events, 1100, 1);
    for block in [7, 64, 128, 256, 513, 4096] {
        assert_eq!(
            render(config(SynthWaveform::Saw), &events, 1100, block),
            reference
        );
    }
    assert!(reference[..31].iter().all(|s| *s == 0.0));
    assert!(reference[733..].iter().all(|s| *s == 0.0));
    let envelope = render(
        SynthConfig {
            attack_ms: 10.0,
            decay_ms: 10.0,
            sustain: 0.2,
            ..config(SynthWaveform::Square)
        },
        &[on(0, 1, 69, 127, 1.0)],
        1800,
        256,
    );
    let early = envelope[24..120].iter().map(|s| s.abs()).sum::<f32>() / 96.0;
    let peak = envelope[384..480].iter().map(|s| s.abs()).sum::<f32>() / 96.0;
    let sustain = envelope[1200..1680].iter().map(|s| s.abs()).sum::<f32>() / 480.0;
    assert!(peak > early * 2.0 && sustain < peak * 0.4);
}

#[test]
fn preparation_and_invalid_events_are_explicit_and_clear_voices() {
    assert!(SubtractiveSynth::prepare(192_001, config(SynthWaveform::Sine)).is_err());
    for value in [f32::NAN, f32::INFINITY, -1.0, 1.1] {
        assert!(
            SubtractiveSynth::prepare(
                48_000,
                SynthConfig {
                    gain: value,
                    ..config(SynthWaveform::Sine)
                }
            )
            .is_err()
        );
    }
    let ctx = ProcessContext {
        engine_frame: EngineFrame(0),
        transport: TransportPosition(0),
        sample_rate: 48_000,
    };
    for events in [
        vec![on(64, 1, 69, 127, 1.0)],
        vec![on(0, 1, 69, 0, 1.0)],
        vec![on(0, 1, 255, 127, 1.0)],
        vec![on(0, 1, 69, 127, f32::NAN)],
        vec![on(0, 1, 69, 127, 4.01)],
        vec![on(0, 0, 69, 127, 1.0)],
        vec![
            on(0, 1, 69, 127, 1.0),
            Event::NoteOff {
                offset: 0,
                id: id(1),
            },
        ],
    ] {
        let mut synth = SubtractiveSynth::prepare(48_000, config(SynthWaveform::Sine)).unwrap();
        let mut left = [0.0; 64];
        let mut right = [0.0; 64];
        assert_eq!(
            synth.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[on(0, 1, 69, 127, 1.0)]
            ),
            ProcessStatus::Ok
        );
        assert_eq!(
            synth.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &events
            ),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(left, [0.0; 64]);
        assert_eq!(
            synth.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[]
            ),
            ProcessStatus::Ok
        );
        assert_eq!(left, [0.0; 64]);
    }
}
