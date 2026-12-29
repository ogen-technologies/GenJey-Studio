use std::path::Path;
use studio_application::{EditCommand, ProjectController};
use studio_audio_engine::{AudioEngine, RenderPlan, engine_pair};
use studio_domain::{ProjectDocument, SynthParameters, SynthWaveform};
use studio_realtime_contracts::{BeatTime, EngineEpoch, ProjectRevision, TICKS_PER_BEAT};
fn beat(ticks: i64) -> BeatTime {
    BeatTime::from_ticks(ticks)
}
fn musical_project() -> ProjectController {
    let mut controller = ProjectController::new(ProjectDocument::new("Synth fixture")).unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Sine".into(),
            start: BeatTime::ZERO,
            length: beat(TICKS_PER_BEAT * 2),
            params: SynthParameters {
                waveform: SynthWaveform::Sine,
                attack_ms: 0.5,
                decay_ms: 0.5,
                sustain: 1.0,
                release_ms: 5.0,
                cutoff_hz: 20000.0,
                gain: 0.2,
            },
        })
        .unwrap();
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 69,
            velocity: 64,
            start: beat(TICKS_PER_BEAT / 4),
            length: beat(TICKS_PER_BEAT),
        })
        .unwrap();
    controller
}
fn plan(controller: &ProjectController) -> RenderPlan {
    studio_graph_compiler::compile(controller.snapshot(), Path::new("."), 48000, EngineEpoch(1))
        .unwrap()
}
fn play(plan: RenderPlan, quantum: usize) -> Vec<[f32; 2]> {
    let end = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut left = vec![0.0; quantum];
    let mut right = left.clone();
    let mut output = Vec::with_capacity(end);
    while output.len() < end {
        let n = quantum.min(end - output.len());
        engine.process(&mut left[..n], &mut right[..n]);
        output.extend((0..n).map(|i| [left[i], right[i]]));
    }
    output
}
#[test]
fn canonical_notes_render_at_exact_frames_independent_of_quantum() {
    let controller = musical_project();
    let expected = play(plan(&controller), 137);
    assert_eq!(expected.len(), 48000);
    assert!(expected[..6000].iter().flatten().all(|v| *v == 0.0));
    let peak = expected[7000..29000]
        .iter()
        .flatten()
        .fold(0.0_f32, |a, b| a.max(b.abs()));
    assert!((0.05..0.15).contains(&peak), "peak {peak}");
    assert!(expected[31000..].iter().flatten().all(|v| *v == 0.0));
    for quantum in [1, 256, 4096] {
        assert_eq!(
            play(plan(&controller), quantum),
            expected,
            "quantum {quantum}"
        );
    }
}
#[test]
fn excessive_event_density_never_publishes_a_successful_export_or_changes_notes() {
    let mut controller = musical_project();
    let clip = controller.snapshot().document.clips()[0].id();
    // 482 events inside one prepared window exceed the published 480 budget.
    // This is rejected during preparation, before any destination is created.
    for i in 0..241 {
        controller
            .execute(EditCommand::AddNote {
                clip,
                key: 60,
                velocity: 100,
                start: beat(i * TICKS_PER_BEAT / 4800),
                length: beat(TICKS_PER_BEAT / 4800),
            })
            .unwrap();
    }
    let before = controller.snapshot().clone();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "studio-export-density-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let marker = dir.join("user.wav");
    std::fs::write(&marker, b"user data preserved").unwrap();
    let output = dir.join("dense.wav");
    let error =
        studio_graph_compiler::render(controller.snapshot(), &dir, &output, 48000).unwrap_err();
    assert!(error.contains("480"), "{error}");
    assert!(!output.exists());
    assert_eq!(std::fs::read(&marker).unwrap(), b"user data preserved");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(controller.snapshot(), &before);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn clip_gain_is_per_note_and_does_not_quantize_velocity() {
    let mut controller = musical_project();
    let before = play(plan(&controller), 137);
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::SetClipProperties {
            clip,
            gain: 0.37,
            reverse: false,
        })
        .unwrap();
    let after = play(plan(&controller), 137);
    assert_eq!(
        controller
            .snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .notes()[0]
            .velocity(),
        64
    );
    for (a, b) in before.iter().zip(after) {
        for i in 0..2 {
            assert!((a[i] * 0.37 - b[i]).abs() < 0.000001);
        }
    }
    let track = controller.snapshot().document.tracks()[0].id();
    controller
        .execute(EditCommand::SetTrackMix {
            track,
            gain: 1.0,
            pan: 0.0,
            muted: true,
        })
        .unwrap();
    assert!(
        play(plan(&controller), 137)
            .iter()
            .flatten()
            .all(|v| *v == 0.0)
    );
}
#[test]
fn editing_a_future_note_preserves_current_instrument_phase() {
    let mut controller = musical_project();
    let clip = controller.snapshot().document.clips()[0].id();
    let (mut control, mut live) = engine_pair(plan(&controller));
    let mut reference = AudioEngine::new(plan(&controller));
    reference.play(true);
    live.play(true);
    let mut l = [0.0; 4096];
    let mut r = [0.0; 4096];
    for _ in 0..2 {
        live.process(&mut l, &mut r);
        reference.process(&mut l, &mut r);
    }
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 72,
            velocity: 100,
            start: beat(TICKS_PER_BEAT * 3 / 2),
            length: beat(TICKS_PER_BEAT / 4),
        })
        .unwrap();
    control.publish(plan(&controller)).unwrap();
    let mut expected_l = [0.0; 137];
    let mut expected_r = [0.0; 137];
    reference.process(&mut expected_l, &mut expected_r);
    live.process(&mut l[..137], &mut r[..137]);
    assert_eq!(live.revision(), ProjectRevision(3));
    assert_eq!(l[..137], expected_l);
    assert_eq!(r[..137], expected_r);
    control.collect_retired();
}

#[test]
fn device_program_edit_changes_audio_rechases_only_that_device_and_undo_is_bit_exact() {
    let mut controller = musical_project();
    let first = controller.snapshot().document.tracks()[0].id();
    let device = controller.snapshot().document.tracks()[0].device().unwrap();
    controller
        .execute(EditCommand::SetTrackMix {
            track: first,
            gain: 1.0,
            pan: -1.0,
            muted: false,
        })
        .unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Unchanged right device".into(),
            start: BeatTime::ZERO,
            length: beat(2 * TICKS_PER_BEAT),
            params: SynthParameters::default(),
        })
        .unwrap();
    let second = controller.snapshot().document.tracks()[1].id();
    let second_clip = controller.snapshot().document.clips()[1].id();
    controller
        .execute(EditCommand::AddNote {
            clip: second_clip,
            key: 71,
            velocity: 96,
            start: BeatTime::ZERO,
            length: beat(2 * TICKS_PER_BEAT),
        })
        .unwrap();
    controller
        .execute(EditCommand::SetTrackMix {
            track: second,
            gain: 1.0,
            pan: 1.0,
            muted: false,
        })
        .unwrap();
    let original_audio = play(plan(&controller), 137);
    let original_document = controller.snapshot().document.clone();
    let (mut control, mut live) = engine_pair(plan(&controller));
    let mut reference = AudioEngine::new(plan(&controller));
    live.play(true);
    reference.play(true);
    let mut left = [0.0; 4096];
    let mut right = [0.0; 4096];
    for _ in 0..2 {
        live.process(&mut left, &mut right);
        reference.process(&mut left, &mut right);
    }
    controller
        .execute(EditCommand::SetSynthParameters {
            device,
            params: SynthParameters {
                waveform: SynthWaveform::Square,
                cutoff_hz: 1200.25,
                gain: 0.35,
                ..SynthParameters::default()
            },
        })
        .unwrap();
    let edited_audio = play(plan(&controller), 256);
    assert!(
        original_audio
            .iter()
            .zip(&edited_audio)
            .any(|(a, b)| (a[0] - b[0]).abs() > 0.01)
    );
    assert!(
        original_audio
            .iter()
            .zip(&edited_audio)
            .all(|(a, b)| a[1] == b[1])
    );
    let mut restarted = AudioEngine::new(plan(&controller));
    restarted.seek(studio_realtime_contracts::TransportPosition(8192));
    restarted.play(true);
    control.publish(plan(&controller)).unwrap();
    let mut expected_l = [0.0; 137];
    let mut expected_r = [0.0; 137];
    reference.process(&mut expected_l, &mut expected_r);
    let old_left = expected_l;
    restarted.process(&mut expected_l, &mut [0.0; 137]);
    live.process(&mut left[..137], &mut right[..137]);
    assert_eq!(
        right[..137],
        expected_r,
        "unchanged device lost its phase/filter state"
    );
    assert_eq!(
        left[..137],
        expected_l,
        "changed device must restart and chase at current position"
    );
    assert_ne!(left[..137], old_left);
    assert_eq!(live.revision(), controller.snapshot().revision);
    control.collect_retired();
    assert!(controller.undo());
    assert_eq!(controller.snapshot().document, original_document);
    assert_eq!(play(plan(&controller), 4096), original_audio);
}

#[test]
fn note_ending_at_project_limit_keeps_its_bounded_release() {
    let mut controller = ProjectController::new(ProjectDocument::new("End boundary")).unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Sine".into(),
            start: BeatTime::ZERO,
            length: beat(7200 * TICKS_PER_BEAT),
            params: SynthParameters {
                waveform: SynthWaveform::Sine,
                attack_ms: 0.5,
                decay_ms: 0.5,
                sustain: 1.0,
                release_ms: 5.0,
                cutoff_hz: 20000.0,
                gain: 0.2,
            },
        })
        .unwrap();
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 69,
            velocity: 100,
            start: beat(7199 * TICKS_PER_BEAT),
            length: beat(TICKS_PER_BEAT),
        })
        .unwrap();
    for rate in [8000, 44100, 48000, 192000] {
        let plan = studio_graph_compiler::compile(
            controller.snapshot(),
            Path::new("."),
            rate,
            EngineEpoch(1),
        )
        .unwrap();
        let release = (f64::from(rate) * 0.005).ceil() as i64;
        assert_eq!(plan.end_frame(), i64::from(rate) * 3600 + release + 2);
        let mut engine = AudioEngine::new(plan);
        engine.seek(studio_realtime_contracts::TransportPosition(
            i64::from(rate) * 3600 - 10,
        ));
        engine.play(true);
        let mut left = [0.0; 1024];
        let mut right = [0.0; 1024];
        engine.process(&mut left, &mut right);
        assert!(left[..200].iter().any(|v| *v != 0.0));
        assert!(left[(release + 11) as usize..].iter().all(|v| *v == 0.0));
    }
}
