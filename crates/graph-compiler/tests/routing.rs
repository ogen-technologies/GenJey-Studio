use std::path::{Path, PathBuf};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::{ProjectDocument, SendTap, TrackId};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{
    AudioBlock, BeatTime, EffectProgram, EngineEpoch, EngineFrame, ProcessContext,
    TransportPosition,
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn setup() -> (Fixture, ProjectController) {
    let root = std::env::temp_dir().join(format!(
        "studio-routing-disk-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("source.wav");
    let frames: Vec<_> = (0..4800)
        .map(|n| {
            let v = (n as f32 * 0.15).sin() * 0.2;
            [v, v * 0.6]
        })
        .collect();
    studio_media::write_wav(&source, 48000, &frames).unwrap();
    let a = DirectoryRepository::new()
        .import_wav(&root, &source)
        .unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Routage disque")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: a,
        name: "Source".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    (Fixture(root), c)
}
fn signal(c: &ProjectController, dir: &Path, quantum: usize) -> Vec<[f32; 2]> {
    let plan = studio_graph_compiler::compile(c.snapshot(), dir, 48000, EngineEpoch(1)).unwrap();
    assert_eq!(plan.master_latency_frames(), 0);
    let end = plan.end_frame() as usize;
    let mut e = AudioEngine::new(plan);
    e.play(true);
    let mut l = vec![0.; quantum];
    let mut r = l.clone();
    let mut out = Vec::with_capacity(end);
    while out.len() < end {
        let n = (end - out.len()).min(quantum);
        e.process(&mut l[..n], &mut r[..n]);
        out.extend((0..n).map(|i| [l[i], r[i]]));
    }
    assert_eq!(e.metrics().invalid_blocks, 0);
    out
}
fn bus(c: &mut ProjectController, name: &str) -> TrackId {
    c.execute(EditCommand::CreateBusTrack { name: name.into() })
        .unwrap();
    c.snapshot().document.tracks().last().unwrap().id()
}
fn mix(c: &mut ProjectController, track: TrackId, gain: f32, muted: bool) {
    c.execute(EditCommand::SetTrackMix {
        track,
        gain,
        pan: 0.,
        muted,
    })
    .unwrap();
}
fn close(a: &[[f32; 2]], b: &[[f32; 2]]) {
    assert_eq!(a.len(), b.len());
    assert!(
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(a, b)| (a - b).abs() < 2e-7)
    );
}

#[test]
fn bus_sums_before_nonlinear_inserts_and_real_disk_export_preserves_routing_and_media() {
    let (f, mut c) = setup();
    let source = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::DuplicateTrack { track: source })
        .unwrap();
    let second = c.snapshot().document.tracks()[1].id();
    let dry = signal(&c, &f.0, 137);
    c.execute(EditCommand::RouteTrackMains {
        members: vec![source, second],
        destination: None,
        new_bus: Some("Somme".into()),
        replace_inputs: false,
    })
    .unwrap();
    let b = c.snapshot().document.tracks()[2].id();
    close(&dry, &signal(&c, &f.0, 256));
    let program = EffectProgram::Drive {
        amount: 4.,
        mix: 0.7,
    };
    c.execute(EditCommand::AddEffect { track: b, program })
        .unwrap();
    let wet = signal(&c, &f.0, 137);
    let mut dsp = studio_dsp::prepare_effect(48000, program)
        .unwrap()
        .processor;
    let mut l: Vec<_> = dry.iter().map(|v| v[0]).collect();
    let mut r: Vec<_> = dry.iter().map(|v| v[1]).collect();
    for start in (0..l.len()).step_by(256) {
        let end = (start + 256).min(l.len());
        dsp.process(
            &ProcessContext {
                sample_rate: 48000,
                engine_frame: EngineFrame(start as u64),
                transport: TransportPosition(start as i64),
            },
            &mut AudioBlock {
                left: &mut l[start..end],
                right: &mut r[start..end],
            },
            &[],
        );
    }
    close(
        &wet,
        &l.iter().zip(&r).map(|(l, r)| [*l, *r]).collect::<Vec<_>>(),
    );
    let repo = DirectoryRepository::new();
    repo.save(&f.0, c.snapshot()).unwrap();
    let saved = repo.load(&f.0).unwrap();
    assert_eq!(saved, *c.snapshot());
    let out = f.0.join("bus.wav");
    studio_graph_compiler::render(&saved, &f.0, &out, 48000).unwrap();
    let pcm = studio_media::decode_wav(&out).unwrap();
    assert_eq!(pcm.frames.len(), wet.len());
    assert!(
        pcm.frames
            .iter()
            .flatten()
            .zip(wet.iter().flatten())
            .all(|(a, b)| (a - b).abs() <= 1.1 / 32768.)
    );
    for a in saved.document.assets() {
        assert_eq!(
            studio_media::content_hash(&f.0.join(a.relative_path())).unwrap(),
            a.hash()
        );
    }
    assert!(c.undo());
    close(&dry, &signal(&c, &f.0, 128));
    assert!(c.redo());
    close(&wet, &signal(&c, &f.0, 4096));
}

#[test]
fn sends_pre_post_mute_bus_solo_and_undo_control_actual_samples() {
    let (f, mut c) = setup();
    let source = c.snapshot().document.tracks()[0].id();
    let dry = signal(&c, &f.0, 137);
    let b = bus(&mut c, "Auxiliaire");
    c.execute(EditCommand::AddSend {
        track: source,
        bus: b,
        gain: 0.25,
        tap: SendTap::PostFader,
    })
    .unwrap();
    let id = c
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap()
        .id();
    close(
        &dry.iter()
            .map(|s| [s[0] * 1.25, s[1] * 1.25])
            .collect::<Vec<_>>(),
        &signal(&c, &f.0, 137),
    );
    c.execute(EditCommand::SetTrackSolo {
        track: b,
        solo: true,
    })
    .unwrap();
    close(
        &dry.iter()
            .map(|s| [s[0] * 0.25, s[1] * 0.25])
            .collect::<Vec<_>>(),
        &signal(&c, &f.0, 256),
    );
    mix(&mut c, source, 0., false);
    assert!(signal(&c, &f.0, 128).iter().flatten().all(|v| *v == 0.));
    c.execute(EditCommand::SetSend {
        id,
        gain: 0.5,
        tap: SendTap::PreFader,
    })
    .unwrap();
    close(
        &dry.iter()
            .map(|s| [s[0] * 0.5, s[1] * 0.5])
            .collect::<Vec<_>>(),
        &signal(&c, &f.0, 128),
    );
    mix(&mut c, source, 0., true);
    assert!(signal(&c, &f.0, 128).iter().flatten().all(|v| *v == 0.));
    assert!(c.undo());
    assert!(
        signal(&c, &f.0, 128)
            .iter()
            .flatten()
            .any(|v| v.abs() > 0.01)
    );
    mix(&mut c, b, 1., true);
    assert!(signal(&c, &f.0, 128).iter().flatten().all(|v| *v == 0.));
    assert!(c.undo());
    c.execute(EditCommand::RemoveSend { id }).unwrap();
    assert!(signal(&c, &f.0, 128).iter().flatten().all(|v| *v == 0.));
    assert!(c.undo());
    assert!(
        signal(&c, &f.0, 128)
            .iter()
            .flatten()
            .any(|v| v.abs() > 0.01)
    );
}
