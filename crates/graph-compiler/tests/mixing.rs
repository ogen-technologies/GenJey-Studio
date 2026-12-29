use std::path::{Path, PathBuf};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::{ProjectDocument, SendTap};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch};
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn setup() -> (Fixture, ProjectController) {
    let dir = std::env::temp_dir().join(format!(
        "studio-mix-contract-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::new(ProjectDocument::new("Mix réel")).unwrap();
    for (name, detector) in [("Batterie", true), ("Basse", false)] {
        let frames: Vec<_> = (0..12000)
            .map(|i| {
                let value = if detector {
                    if i % 6000 < 2500 { 0.7 } else { 0.0 }
                } else {
                    0.1 * (std::f32::consts::TAU * 220.0 * i as f32 / 48000.0).sin()
                };
                [value, value * 0.8]
            })
            .collect();
        let source = dir.join(format!("{name}.wav"));
        studio_media::write_wav(&source, 48000, &frames).unwrap();
        let asset = repo.import_wav(&dir, &source).unwrap();
        c.execute(EditCommand::ImportAudio {
            asset,
            name: name.into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    }
    (Fixture(dir), c)
}
fn signal(c: &ProjectController, dir: &Path, q: usize) -> Vec<[f32; 2]> {
    let p = studio_graph_compiler::compile(c.snapshot(), dir, 48000, EngineEpoch(1)).unwrap();
    let end = p.end_frame() as usize;
    let mut e = AudioEngine::new(p);
    e.play(true);
    let mut l = vec![0.0; q];
    let mut r = l.clone();
    let mut out = Vec::with_capacity(end);
    while out.len() < end {
        let n = q.min(end - out.len());
        e.process(&mut l[..n], &mut r[..n]);
        out.extend((0..n).map(|i| [l[i], r[i]]));
    }
    assert_eq!(e.metrics().invalid_blocks, 0);
    out
}
#[test]
fn real_mix_fx_detector_undo_durable_roundtrip_and_portable_render_preserve_original_wavs() {
    let (f, mut c) = setup();
    let repo = DirectoryRepository::new();
    let source = c.snapshot().document.tracks()[0].id();
    let target = c.snapshot().document.tracks()[1].id();
    c.execute(EditCommand::AddEffect {
        track: target,
        program: EffectProgram::ParametricEq {
            frequency_hz: 220.0,
            q: 1.0,
            gain_db: -6.0,
        },
    })
    .unwrap();
    c.execute(EditCommand::AddEffect {
        track: target,
        program: EffectProgram::Compressor {
            threshold_db: -24.0,
            ratio: 6.0,
            attack_ms: 1.0,
            release_ms: 120.0,
            makeup_db: 0.0,
            lookahead_ms: 5.0,
            mix: 1.0,
        },
    })
    .unwrap();
    let device = c.snapshot().document.track(target).unwrap().effects()[1];
    let command = EditCommand::SetSidechain {
        device,
        source: Some(source),
        gain: 0.8,
        tap: SendTap::PreFader,
    };
    // Recoverable data command, no closure or native handle in its serialization.
    let encoded = serde_json::to_string(&command).unwrap();
    let decoded: EditCommand = serde_json::from_str(&encoded).unwrap();
    c.execute(decoded).unwrap();
    c.execute(EditCommand::CreateBusTrack {
        name: "Réverbération".into(),
    })
    .unwrap();
    let bus = c.snapshot().document.tracks().last().unwrap().id();
    c.execute(EditCommand::AddEffect {
        track: bus,
        program: EffectProgram::Reverb {
            room_size: 0.4,
            damping: 0.5,
            mix: 1.0,
        },
    })
    .unwrap();
    c.execute(EditCommand::AddSend {
        track: target,
        bus,
        gain: 0.25,
        tap: SendTap::PostFader,
    })
    .unwrap();
    let p = studio_graph_compiler::compile(c.snapshot(), &f.0, 48000, EngineEpoch(1)).unwrap();
    assert_eq!(p.master_latency_frames(), 240);
    let wet = signal(&c, &f.0, 137);
    assert!(wet.iter().flatten().any(|v| v.abs() > 0.01));
    assert_eq!(wet, signal(&c, &f.0, 4096));
    repo.save(&f.0, c.snapshot()).unwrap();
    let original = c.snapshot().clone();
    let saved = repo.load(&f.0).unwrap();
    assert_eq!(saved, original);
    let json = serde_json::to_vec(&saved).unwrap();
    let typed: studio_domain::ProjectSnapshot = serde_json::from_slice(&json).unwrap();
    assert_eq!(typed, saved);
    c.execute(EditCommand::SetSidechain {
        device,
        source: None,
        gain: 1.0,
        tap: SendTap::PreFader,
    })
    .unwrap();
    let changed = signal(&c, &f.0, 256);
    assert_ne!(wet, changed);
    let durable = repo.append_snapshot(&f.0, c.snapshot()).unwrap();
    assert!(durable.durable);
    assert_eq!(repo.recover(&f.0).unwrap().snapshot, *c.snapshot());
    assert!(c.undo());
    assert_eq!(c.snapshot().document, original.document);
    assert_eq!(wet, signal(&c, &f.0, 64));
    repo.append_snapshot(&f.0, c.snapshot()).unwrap();
    assert_eq!(repo.recover(&f.0).unwrap().snapshot, *c.snapshot());
    repo.save(&f.0, c.snapshot()).unwrap();
    let moved = f.0.join("autonome");
    std::fs::create_dir(&moved).unwrap();
    std::fs::create_dir(moved.join("media")).unwrap();
    std::fs::copy(f.0.join("project.json"), moved.join("project.json")).unwrap();
    for a in saved.document.assets() {
        std::fs::copy(f.0.join(a.relative_path()), moved.join(a.relative_path())).unwrap();
        assert_eq!(
            studio_media::content_hash(&f.0.join(a.relative_path())).unwrap(),
            a.hash()
        );
    }
    let reopened = repo.load(&moved).unwrap();
    assert_eq!(reopened.document, c.snapshot().document);
    let out = moved.join("mix.wav");
    studio_graph_compiler::render(&reopened, &moved, &out, 48000).unwrap();
    let pcm = studio_media::decode_wav(&out).unwrap();
    assert_eq!(pcm.frames.len(), wet.len());
    assert!(
        pcm.frames
            .iter()
            .flatten()
            .zip(wet.iter().flatten())
            .all(|(a, b)| (a - b).abs() <= 1.1 / 32768.0)
    );
}
#[test]
fn sidechain_solo_uses_detector_without_summing_it_into_the_mix() {
    let (f, mut c) = setup();
    let source = c.snapshot().document.tracks()[0].id();
    let target = c.snapshot().document.tracks()[1].id();
    let p = EffectProgram::Compressor {
        threshold_db: -24.0,
        ratio: 6.0,
        attack_ms: 1.0,
        release_ms: 120.0,
        makeup_db: 0.0,
        lookahead_ms: 0.0,
        mix: 1.0,
    };
    c.execute(EditCommand::AddEffect {
        track: target,
        program: p,
    })
    .unwrap();
    let device = c.snapshot().document.track(target).unwrap().effects()[0];
    c.execute(EditCommand::SetSidechain {
        device,
        source: Some(source),
        gain: 1.0,
        tap: SendTap::PreFader,
    })
    .unwrap();
    c.execute(EditCommand::SetTrackSolo {
        track: target,
        solo: true,
    })
    .unwrap();
    let duck = signal(&c, &f.0, 256);
    c.execute(EditCommand::SetTrackMix {
        track: source,
        gain: 1.0,
        pan: 0.0,
        muted: true,
    })
    .unwrap();
    let dry = signal(&c, &f.0, 137);
    let energy = |v: &[[f32; 2]]| v[500..2500].iter().flatten().map(|v| v * v).sum::<f32>();
    assert!(energy(&duck) < energy(&dry) * 0.1);
    assert!(c.undo());
    assert_eq!(duck, signal(&c, &f.0, 4096));
}
