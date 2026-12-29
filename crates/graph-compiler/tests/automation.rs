//! The exact same prepared project is edited, rendered, saved and relocated.
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, ParameterAddress, ProjectDocument,
    TrackControlParameter,
};
use studio_graph_compiler::{RenderOptions, render_with_options};
use studio_media::{Dither, WavEncoding};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch};
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn audio(c: &ProjectController, dir: &Path, quantum: usize) -> Vec<[f32; 2]> {
    let plan = studio_graph_compiler::compile(c.snapshot(), dir, 48000, EngineEpoch(1)).unwrap();
    let end = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut out = Vec::with_capacity(end);
    let mut l = vec![0.0; quantum];
    let mut r = l.clone();
    while out.len() < end {
        let n = (end - out.len()).min(quantum);
        engine.process(&mut l[..n], &mut r[..n]);
        out.extend((0..n).map(|i| [l[i], r[i]]));
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    out
}
#[test]
fn curve_with_real_delay_reverb_undo_save_portable_reopen_and_pcm24_export_matches_the_common_engine()
 {
    let fixture = Fixture(std::env::temp_dir().join(format!(
            "studio-auto-integration-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("source.wav");
    let frames: Vec<_> = (0..4800)
        .map(|i| {
            let v = (i as f32 * std::f32::consts::TAU * 220.0 / 48000.0).sin() * 0.25;
            [v, v * 0.7]
        })
        .collect();
    studio_media::write_wav(&source, 48000, &frames).unwrap();
    let original = std::fs::read(&source).unwrap();
    let dir = fixture.0.join("project");
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&dir, &source).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Courbes sonores")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset,
        name: "Sample".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    for program in [
        EffectProgram::Delay {
            time_ms: 2.0,
            feedback: 0.3,
            mix: 0.4,
        },
        EffectProgram::Reverb {
            room_size: 0.3,
            damping: 0.5,
            mix: 0.25,
        },
    ] {
        c.execute(EditCommand::AddEffect { track, program })
            .unwrap();
    }
    let dry = audio(&c, &dir, 137);
    c.execute(EditCommand::SetAutomation {
        address: ParameterAddress::TrackControl {
            track,
            parameter: TrackControlParameter::Gain,
        },
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![(0, 0.0), (192000, 1.0), (384000, 0.0)]
            .into_iter()
            .map(|(ticks, value)| AutomationPointInput {
                id: None,
                position: BeatTime::from_ticks(ticks),
                value,
            })
            .collect(),
    })
    .unwrap();
    let rendered = audio(&c, &dir, 257);
    for (i, (expected, actual)) in dry.iter().zip(&rendered).enumerate() {
        let gain = if i < 4800 {
            i as f64 / 4800.0
        } else if i < 9600 {
            (9600 - i) as f64 / 4800.0
        } else {
            0.0
        };
        for channel in 0..2 {
            assert!(
                (actual[channel] - expected[channel] * gain as f32).abs() < 2e-7,
                "sample{i}"
            );
        }
    }
    assert!(rendered.iter().any(|s| s[0].abs() > 0.02));
    assert!(rendered[9600..].iter().all(|s| *s == [0.0; 2]));
    assert!(c.undo());
    assert_eq!(audio(&c, &dir, 64), dry);
    assert!(c.redo());
    assert_eq!(audio(&c, &dir, 4096), rendered);
    repo.save(&dir, c.snapshot()).unwrap();
    let snapshot = repo.load(&dir).unwrap();
    assert_eq!(snapshot, *c.snapshot());
    let copy = fixture.0.join("portable");
    let receipt = repo
        .prepare_portable_copy(&dir, &snapshot, &copy, &AtomicBool::new(false), |_, _| {})
        .unwrap();
    assert_eq!(receipt.revision, snapshot.revision);
    std::fs::rename(&dir, fixture.0.join("unavailable-source")).unwrap();
    let reopened = ProjectController::from_snapshot(repo.load(&copy).unwrap()).unwrap();
    assert_eq!(audio(&reopened, &copy, 137), rendered);
    let output = fixture.0.join("mix24.wav");
    let receipt = render_with_options(
        reopened.snapshot(),
        &copy,
        &output,
        &RenderOptions {
            encoding: WavEncoding::Pcm24,
            dither: Dither::None,
            ..RenderOptions::default()
        },
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap();
    let decoded = studio_media::decode_wav(&output).unwrap();
    assert_eq!(receipt.frames, rendered.len());
    assert_eq!(decoded.frames.len(), rendered.len());
    for (actual, expected) in decoded.frames.iter().zip(&rendered) {
        for channel in 0..2 {
            assert!((actual[channel] - expected[channel]).abs() <= 1.0 / 8_388_608.0);
        }
    }
    assert_eq!(std::fs::read(&source).unwrap(), original);
    // Isolation must preserve the complete source sound, including its curve.
    let mut isolated = ProjectController::from_snapshot(snapshot).unwrap();
    let clip = isolated.snapshot().document.clips()[0].id();
    isolated
        .execute(EditCommand::IsolateAudioClip { clip })
        .unwrap();
    assert_eq!(audio(&isolated, &copy, 137), rendered);
}
