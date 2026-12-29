//! The first V1 task: original media -> ordered delay/reverb -> clip copy/move
//! -> independent treatment when requested -> durable reopen -> real PCM export.
use std::path::{Path, PathBuf};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::{DeviceKind, ProjectDocument, ProjectSnapshot};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch, TICKS_PER_BEAT};

const RATE: u32 = 48_000;
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn prepare_fixture() -> (Fixture, PathBuf, DirectoryRepository, ProjectController) {
    let root = std::env::temp_dir().join(format!(
        "studio-first-v1-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let source = root.join("source.wav");
    let frames: Vec<_> = (0..9600)
        .map(|n| {
            let v = if n == 0 {
                0.2
            } else {
                (n as f32 * std::f32::consts::TAU * 733.0 / RATE as f32).sin() * 0.06
            };
            [v, -v * 0.6]
        })
        .collect();
    studio_media::write_wav(&source, RATE, &frames).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&project, &source).unwrap();
    let mut controller =
        ProjectController::new(ProjectDocument::new("Premier parcours V1")).unwrap();
    controller
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Sample original".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let receipt = repo.save(&project, controller.snapshot()).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.revision, controller.snapshot().revision);
    (Fixture(root), project, repo, controller)
}
fn signal(snapshot: &ProjectSnapshot, dir: &Path, quantum: usize) -> Vec<[f32; 2]> {
    let plan = studio_graph_compiler::compile(snapshot, dir, RATE, EngineEpoch(1)).unwrap();
    let length = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut result = Vec::with_capacity(length);
    let mut left = vec![0.0; quantum];
    let mut right = vec![0.0; quantum];
    while result.len() < length {
        let n = quantum.min(length - result.len());
        engine.process(&mut left[..n], &mut right[..n]);
        result.extend((0..n).map(|i| [left[i], right[i]]));
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    result
}
fn difference(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .flat_map(|(a, b)| (0..2).map(move |ch| f64::from((a[ch] - b[ch]).abs())))
        .fold(0.0, f64::max)
}

#[test]
fn first_v1_sample_delay_reverb_copy_move_save_reopen_and_pcm_export_are_one_real_pipeline() {
    let (fixture, project, repo, mut c) = prepare_fixture();
    let source = fixture.0.join("source.wav");
    let original_bytes = std::fs::read(&source).unwrap();
    let original_hash = studio_media::content_hash(&source).unwrap();
    let original = c.snapshot().document.clips()[0].id();
    let track = c.snapshot().document.placement(original).unwrap().track();
    let asset = c
        .snapshot()
        .document
        .clip(original)
        .unwrap()
        .asset()
        .unwrap();
    let delay = EffectProgram::Delay {
        time_ms: 90.0,
        feedback: 0.45,
        mix: 0.35,
    };
    let reverb = EffectProgram::Reverb {
        room_size: 0.55,
        damping: 0.5,
        mix: 0.3,
    };
    for program in [delay, reverb] {
        c.execute(EditCommand::AddEffect { track, program })
            .unwrap();
        let receipt = repo.append_snapshot(&project, c.snapshot()).unwrap();
        assert!(receipt.durable);
        assert_eq!(receipt.revision, c.snapshot().revision);
    }
    let effects = c
        .snapshot()
        .document
        .track(track)
        .unwrap()
        .effects()
        .to_vec();
    assert_eq!(effects.len(), 2);
    for (id, expected) in effects.iter().zip([delay, reverb]) {
        assert_eq!(
            c.snapshot().document.device(*id).unwrap().kind(),
            &DeviceKind::Effect {
                program: expected,
                bypassed: false
            }
        );
    }
    c.execute(EditCommand::DuplicateClip {
        clip: original,
        start: beat(1),
    })
    .unwrap();
    let copy = c
        .snapshot()
        .document
        .clips()
        .iter()
        .find(|v| v.id() != original)
        .unwrap()
        .id();
    assert_ne!(original, copy);
    assert_eq!(
        c.snapshot().document.clip(copy).unwrap().asset(),
        Some(asset)
    );
    assert_eq!(
        c.snapshot().document.placement(copy).unwrap().track(),
        track
    );
    assert_eq!(
        c.snapshot().document.track(track).unwrap().effects(),
        effects
    );
    c.execute(EditCommand::MoveClip {
        clip: copy,
        start: beat(3),
    })
    .unwrap();
    assert_eq!(
        c.snapshot().document.placement(copy).unwrap().start(),
        beat(3)
    );
    assert!(c.undo());
    assert_eq!(
        c.snapshot().document.placement(copy).unwrap().start(),
        beat(1)
    );
    assert!(c.redo());
    assert_eq!(
        c.snapshot().document.placement(copy).unwrap().start(),
        beat(3)
    );
    let shared = signal(c.snapshot(), &project, 257);
    c.execute(EditCommand::IsolateAudioClip { clip: copy })
        .unwrap();
    let isolated = c.snapshot().document.placement(copy).unwrap().track();
    assert_ne!(track, isolated);
    let copied_effects = c
        .snapshot()
        .document
        .track(isolated)
        .unwrap()
        .effects()
        .to_vec();
    for (old, new) in effects.iter().zip(&copied_effects) {
        assert_ne!(old, new);
        assert_eq!(
            c.snapshot().document.device(*old).unwrap().kind(),
            c.snapshot().document.device(*new).unwrap().kind()
        );
    }
    // These fixed-parameter effects are linear: splitting their input sum across
    // identical independent chains preserves the sound within float roundoff.
    assert!(difference(&shared, &signal(c.snapshot(), &project, 137)) < 1e-6);
    let changed_delay = EffectProgram::Delay {
        time_ms: 120.0,
        feedback: 0.4,
        mix: 0.45,
    };
    c.execute(EditCommand::SetEffect {
        device: copied_effects[0],
        program: changed_delay,
        bypassed: false,
    })
    .unwrap();
    assert_eq!(
        c.snapshot().document.device(effects[0]).unwrap().kind(),
        &DeviceKind::Effect {
            program: delay,
            bypassed: false
        }
    );
    c.execute(EditCommand::SetClipProperties {
        clip: copy,
        gain: 0.65,
        reverse: false,
    })
    .unwrap();
    assert_eq!(c.snapshot().document.clip(original).unwrap().gain(), 1.0);
    let expected = c.snapshot().clone();
    let wet = signal(&expected, &project, 137);
    assert!(wet.iter().flatten().all(|v| v.is_finite() && v.abs() < 1.0));
    assert!(wet.iter().flatten().any(|v| v.abs() > 0.01));
    let musical_end = expected
        .document
        .end()
        .to_frames(RATE, expected.document.tempo_milli_bpm()) as usize;
    assert!(wet.len() > musical_end);
    assert!(
        wet[musical_end..].iter().flatten().any(|v| v.abs() > 1e-5),
        "delay/reverb tail absent"
    );
    for quantum in [64, 257, 4096] {
        assert!(
            difference(&wet, &signal(&expected, &project, quantum)) < 1e-7,
            "physical block changed audio at quantum{quantum}"
        );
    }
    let mut dry_document = expected.document.clone();
    for id in effects.iter().chain(&copied_effects) {
        let program = match dry_document.device(*id).unwrap().kind() {
            DeviceKind::Effect { program, .. } => *program,
            _ => unreachable!("fixture effects"),
        };
        dry_document.set_effect(*id, program, true).unwrap();
    }
    let mut dry = signal(
        &ProjectSnapshot {
            document: dry_document,
            revision: expected.revision,
        },
        &project,
        257,
    );
    // Bypassed effects announce no audible tail; compare on the wet range
    // with explicit silence after the dry musical span.
    assert_eq!(dry.len(), musical_end);
    dry.resize(wet.len(), [0.0, 0.0]);
    assert!(difference(&wet, &dry) > 0.01, "chain has no audible effect");
    let receipt = repo.append_snapshot(&project, &expected).unwrap();
    assert!(receipt.durable);
    assert_eq!(repo.recover(&project).unwrap().snapshot, expected);
    let saved = repo.save(&project, &expected).unwrap();
    assert!(saved.durable);
    assert_eq!(repo.load(&project).unwrap(), expected);
    assert_eq!(std::fs::read(&source).unwrap(), original_bytes);
    assert_eq!(studio_media::content_hash(&source).unwrap(), original_hash);
    for media in expected.document.assets() {
        assert_eq!(
            studio_media::content_hash(&project.join(media.relative_path())).unwrap(),
            media.hash()
        );
    }
    let output = fixture.0.join("result.wav");
    let receipt = studio_graph_compiler::render(&expected, &project, &output, RATE).unwrap();
    assert_eq!(receipt.revision, expected.revision.0);
    assert_eq!(receipt.frames, wet.len());
    assert!(!receipt.clipped);
    let decoded = studio_media::decode_wav(&output).unwrap();
    assert_eq!(decoded.sample_rate, RATE);
    assert_eq!(decoded.channels, 2);
    // PCM16 quantisation is the only allowed difference from the same DSP engine.
    assert!(difference(&decoded.frames, &wet) <= 1.1 / 32768.0);
    let bytes = std::fs::read(&output).unwrap();
    assert!(studio_graph_compiler::render(&expected, &project, &output, RATE).is_err());
    assert_eq!(std::fs::read(&output).unwrap(), bytes);
    std::fs::rename(&source, fixture.0.join("original-unavailable.wav")).unwrap();
    let moved = fixture.0.join("moved-project");
    std::fs::rename(&project, &moved).unwrap();
    let reopened = repo.load(&moved).unwrap();
    assert_eq!(reopened, expected);
    assert!(source.try_exists().is_ok_and(|v| !v));
    let reopened_output = fixture.0.join("after-move.wav");
    studio_graph_compiler::render(&reopened, &moved, &reopened_output, RATE).unwrap();
    assert_eq!(std::fs::read(&reopened_output).unwrap(), bytes);
}
