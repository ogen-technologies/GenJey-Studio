//! Detach/undo/redo uses real domain commands and live plan publication.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController};
use studio_audio_engine::{AudioEngine, engine_pair};
use studio_domain::{
    DrumPadImport, ProjectDocument, SampleParameters, SynthParameters, SynthWaveform,
};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{
    BeatTime, EngineEpoch, LaunchQuantization, PlaybackAction, PlaybackRequest, TICKS_PER_BEAT,
};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "studio-live-note-identity-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn controller(temp: &Temp, kind: u32) -> ProjectController {
    let mut d = ProjectDocument::new("Détachement en lecture");
    let clip = if kind == 0 {
        d.create_instrument_clip(
            "Synthé".into(),
            BeatTime::ZERO,
            beat(4),
            SynthParameters {
                waveform: SynthWaveform::Sine,
                attack_ms: 40.0,
                decay_ms: 0.5,
                sustain: 1.0,
                release_ms: 5.0,
                ..SynthParameters::default()
            },
        )
        .unwrap()
    } else {
        let source = temp.0.join("original.wav");
        let frames: Vec<_> = (0..257)
            .map(|i| {
                let s = (i as f32 * 0.13).sin() * 0.4;
                [s, -s]
            })
            .collect();
        studio_media::write_wav(&source, 48000, &frames).unwrap();
        let asset = DirectoryRepository::new()
            .import_wav(&temp.0, &source)
            .unwrap();
        let params = SampleParameters {
            root_key: 60,
            looping: true,
            attack_ms: 40.0,
            release_ms: 5.0,
            ..SampleParameters::default()
        };
        if kind == 1 {
            d.create_sampler_clip(asset, "Sampler".into(), BeatTime::ZERO, beat(4), params)
                .unwrap()
        } else {
            d.create_drum_rack_clip(
                vec![DrumPadImport {
                    note: 60,
                    name: "Pad".into(),
                    asset,
                    params,
                }],
                "Rack".into(),
                BeatTime::ZERO,
                beat(4),
            )
            .unwrap()
        }
    };
    for _ in 0..2 {
        d.add_note(clip, 60, 100, BeatTime::from_ticks(137), beat(2))
            .unwrap();
    }
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::DuplicateClipLinked {
        clip,
        start: BeatTime::ZERO,
    })
    .unwrap();
    c
}
fn compare(a: &mut AudioEngine, b: &mut AudioEngine) {
    let (mut l, mut r, mut x, mut y) = ([0.0; 137], [0.0; 137], [0.0; 137], [0.0; 137]);
    a.process(&mut l, &mut r);
    b.process(&mut x, &mut y);
    assert_eq!(l, x);
    assert_eq!(r, y);
}
#[test]
fn domain_detachment_undo_redo_and_paused_adoption_preserve_exact_live_audio_then_noteoffs() {
    for kind in 0..3 {
        let temp = Temp::new();
        let mut c = controller(&temp, kind);
        let compile = |c: &ProjectController| {
            studio_graph_compiler::compile(c.snapshot(), &temp.0, 48000, EngineEpoch(1)).unwrap()
        };
        let (mut control, mut engine) = engine_pair(compile(&c));
        let mut reference = AudioEngine::new(compile(&c));
        engine.play(true);
        reference.play(true);
        for _ in 0..12 {
            compare(&mut engine, &mut reference);
        }
        let linked = c.snapshot().document.clips()[1].id();
        c.execute(EditCommand::MakeClipIndependent { clip: linked })
            .unwrap();
        control.publish(compile(&c)).unwrap();
        for _ in 0..4 {
            compare(&mut engine, &mut reference);
        }
        control.collect_retired();
        assert!(c.undo());
        control.publish(compile(&c)).unwrap();
        compare(&mut engine, &mut reference);
        control.collect_retired();
        engine.play(false);
        reference.play(false);
        assert!(c.redo());
        control.publish(compile(&c)).unwrap();
        engine.process(&mut [], &mut []);
        for _ in 0..4 {
            compare(&mut engine, &mut reference);
        }
        engine.play(true);
        reference.play(true);
        for _ in 0..400 {
            compare(&mut engine, &mut reference);
        }
        control.collect_retired();
        let (mut l, mut r) = ([1.0; 137], [1.0; 137]);
        engine.process(&mut l, &mut r);
        assert!(
            l.iter().chain(&r).all(|s| *s == 0.0),
            "kind{kind} left held notes after their scheduled end"
        );
        assert_eq!(engine.metrics().invalid_blocks, 0);
        assert_eq!(engine.metrics().sequence_overflows, 0);
    }
}

#[test]
fn active_launcher_clip_retains_phase_and_voice_identity_when_its_pattern_detaches() {
    for kind in 0..3 {
        let temp = Temp::new();
        let mut c = controller(&temp, kind);
        c.execute(EditCommand::CreateScene {
            name: "Lecture locale".into(),
            quantization: LaunchQuantization::Immediate,
        })
        .unwrap();
        let scene = c.snapshot().document.scenes()[0].id();
        let clip = c.snapshot().document.clips()[1].id();
        let track = c.snapshot().document.placement(clip).unwrap().track();
        c.execute(EditCommand::MoveClipToLauncher { clip, scene })
            .unwrap();
        let slot = c.snapshot().document.launcher_slots()[0].id();
        let compile = |c: &ProjectController| {
            studio_graph_compiler::compile(c.snapshot(), &temp.0, 48000, EngineEpoch(1)).unwrap()
        };
        let (mut control, mut engine) = engine_pair(compile(&c));
        let mut reference = AudioEngine::new(compile(&c));
        for target in [&mut engine, &mut reference] {
            let request = PlaybackRequest::new(
                1,
                target.playback_scope(),
                PlaybackAction::Launch {
                    track: track.get(),
                    slot: slot.get(),
                    clip: clip.get(),
                },
                LaunchQuantization::Immediate,
            )
            .unwrap();
            target.request_playback(request).unwrap();
            target.play(true);
        }
        for _ in 0..12 {
            compare(&mut engine, &mut reference);
        }
        c.execute(EditCommand::MakeClipIndependent { clip })
            .unwrap();
        control.publish(compile(&c)).unwrap();
        for _ in 0..8 {
            compare(&mut engine, &mut reference);
        }
        control.collect_retired();
        assert!(c.undo());
        control.publish(compile(&c)).unwrap();
        for _ in 0..8 {
            compare(&mut engine, &mut reference);
        }
        control.collect_retired();
        assert_eq!(engine.metrics().invalid_blocks, 0);
    }
}
