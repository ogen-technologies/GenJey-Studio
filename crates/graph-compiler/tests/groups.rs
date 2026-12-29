//! Real hierarchy commands, processors, routing and durable projects together.
use std::path::{Path, PathBuf};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::{
    GroupRouting, ProjectDocument, SendTap, SynthParameters, SynthWaveform, TrackId,
};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch, TICKS_PER_BEAT};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn setup() -> (Fixture, ProjectController, [TrackId; 3]) {
    let dir = std::env::temp_dir().join(format!(
        "studio-group-audio-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Groupes sonores")).unwrap();
    let mut ids = Vec::new();
    for (name, key) in [("A", 69), ("B", 64), ("Extérieur", 57)] {
        c.execute(EditCommand::CreateInstrumentClip {
            name: name.into(),
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(TICKS_PER_BEAT / 2),
            params: SynthParameters {
                waveform: SynthWaveform::Sine,
                attack_ms: 0.5,
                decay_ms: 0.5,
                sustain: 1.0,
                release_ms: 5.0,
                cutoff_hz: 20000.0,
                gain: 0.1,
            },
        })
        .unwrap();
        let track = c.snapshot().document.tracks().last().unwrap().id();
        ids.push(track);
        let clip = c.snapshot().document.clips().last().unwrap().id();
        c.execute(EditCommand::AddNote {
            clip,
            key,
            velocity: 100,
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(TICKS_PER_BEAT / 4),
        })
        .unwrap();
    }
    (Fixture(dir), c, ids.try_into().unwrap())
}
fn audio(c: &ProjectController, dir: &Path, quantum: usize) -> Vec<[f32; 2]> {
    let plan = studio_graph_compiler::compile(c.snapshot(), dir, 48000, EngineEpoch(1)).unwrap();
    let end = plan.end_frame() as usize;
    let mut e = AudioEngine::new(plan);
    e.play(true);
    let (mut l, mut r) = (vec![0.0; quantum], vec![0.0; quantum]);
    let mut out = Vec::with_capacity(end);
    while out.len() < end {
        let n = quantum.min(end - out.len());
        e.process(&mut l[..n], &mut r[..n]);
        out.extend((0..n).map(|i| [l[i], r[i]]));
    }
    assert_eq!(e.metrics().invalid_blocks, 0);
    assert_eq!(e.metrics().effect_failures, 0);
    out
}
fn group(c: &mut ProjectController, members: Vec<TrackId>, routing: GroupRouting) -> TrackId {
    let previous: Vec<_> = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .map(|t| t.id())
        .collect();
    c.execute(EditCommand::CreateTrackGroup {
        name: "Groupe".into(),
        members,
        routing,
    })
    .unwrap();
    c.snapshot()
        .document
        .tracks()
        .iter()
        .find(|t| !previous.contains(&t.id()))
        .unwrap()
        .id()
}
fn mute(c: &mut ProjectController, track: TrackId, muted: bool) {
    let t = c.snapshot().document.track(track).unwrap();
    c.execute(EditCommand::SetTrackMix {
        track,
        gain: t.gain(),
        pan: t.pan(),
        muted,
    })
    .unwrap();
}
#[test]
fn visual_groups_are_bit_transparent_and_move_dissolve_undo_reopen_preserve_sound_and_identity() {
    let (f, mut c, [a, b, outside]) = setup();
    let baseline = audio(&c, &f.0, 137);
    let g = group(&mut c, vec![a, b], GroupRouting::Preserve);
    assert_eq!(audio(&c, &f.0, 257), baseline);
    c.execute(EditCommand::MoveTrack {
        track: g,
        before: None,
    })
    .unwrap();
    assert_eq!(c.snapshot().document.tracks()[0].id(), outside);
    assert_eq!(audio(&c, &f.0, 1), baseline);
    c.execute(EditCommand::DissolveTrackGroup { group: g })
        .unwrap();
    assert_eq!(
        c.snapshot().document.track(g).unwrap().kind(),
        studio_domain::TrackKind::Bus
    );
    assert_eq!(audio(&c, &f.0, 4096), baseline);
    assert!(c.undo());
    assert_eq!(audio(&c, &f.0, 64), baseline);
    assert!(c.redo());
    assert_eq!(audio(&c, &f.0, 256), baseline);
    let repo = DirectoryRepository::new();
    repo.save(&f.0, c.snapshot()).unwrap();
    let reopened = ProjectController::from_snapshot(repo.load(&f.0).unwrap()).unwrap();
    assert_eq!(audio(&reopened, &f.0, 137), baseline);
}
#[test]
fn group_mute_cuts_child_main_prefader_send_and_sidechain_without_rewriting_child_controls() {
    let (f, mut c, [a, b, outside]) = setup();
    c.execute(EditCommand::CreateBusTrack {
        name: "Retour".into(),
    })
    .unwrap();
    let ret = c.snapshot().document.tracks().last().unwrap().id();
    c.execute(EditCommand::AddSend {
        track: a,
        bus: ret,
        gain: 0.4,
        tap: SendTap::PreFader,
    })
    .unwrap();
    let compressor = EffectProgram::Compressor {
        threshold_db: -36.0,
        ratio: 10.0,
        attack_ms: 0.1,
        release_ms: 100.0,
        makeup_db: 0.0,
        lookahead_ms: 0.0,
        mix: 1.0,
    };
    c.execute(EditCommand::AddEffect {
        track: outside,
        program: compressor,
    })
    .unwrap();
    let device = c.snapshot().document.track(outside).unwrap().effects()[0];
    c.execute(EditCommand::SetSidechain {
        device,
        source: Some(a),
        gain: 1.0,
        tap: SendTap::PreFader,
    })
    .unwrap();
    let g = group(&mut c, vec![a, b], GroupRouting::Preserve);
    let mut expected = ProjectController::from_snapshot(c.snapshot().clone()).unwrap();
    mute(&mut expected, a, true);
    mute(&mut expected, b, true);
    let reference = audio(&expected, &f.0, 137);
    mute(&mut c, g, true);
    assert!(!c.snapshot().document.track(a).unwrap().muted());
    assert!(!c.snapshot().document.track(b).unwrap().muted());
    assert_eq!(audio(&c, &f.0, 257), reference);
    assert!(
        reference.iter().flatten().any(|v| v.abs() > 0.01),
        "outside instrument remains audible"
    );
    assert!(c.undo());
    assert_ne!(
        audio(&c, &f.0, 137),
        reference,
        "source detector and prefader send restored"
    );
}
#[test]
fn group_bus_effects_solo_external_feeds_and_pdc_use_real_connections_and_reopen_exactly() {
    let (f, mut c, [a, b, outside]) = setup();
    let g = group(
        &mut c,
        vec![a, b],
        GroupRouting::RouteMemberMains { group_output: None },
    );
    // Outside is not a visual member, but its send is a real input to this bus.
    c.execute(EditCommand::AddSend {
        track: outside,
        bus: g,
        gain: 0.25,
        tap: SendTap::PreFader,
    })
    .unwrap();
    c.execute(EditCommand::AddEffect {
        track: g,
        program: EffectProgram::LowPass { cutoff_hz: 200.0 },
    })
    .unwrap();
    c.execute(EditCommand::AddEffect {
        track: g,
        program: EffectProgram::Compressor {
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 1.0,
            release_ms: 80.0,
            makeup_db: 0.0,
            lookahead_ms: 5.0,
            mix: 1.0,
        },
    })
    .unwrap();
    c.execute(EditCommand::SetTrackSolo {
        track: g,
        solo: true,
    })
    .unwrap();
    let gates = c.snapshot().document.audible_connections();
    assert!(gates.contains(&studio_domain::ConnectionId::Main(a)));
    assert!(gates.contains(&studio_domain::ConnectionId::Main(b)));
    assert!(
        !gates.contains(&studio_domain::ConnectionId::Main(outside)),
        "external dry main is not implicitly enabled"
    );
    let plan = studio_graph_compiler::compile(c.snapshot(), &f.0, 48000, EngineEpoch(1)).unwrap();
    assert_eq!(plan.master_latency_frames(), 240);
    let effected = audio(&c, &f.0, 137);
    assert_eq!(effected, audio(&c, &f.0, 4096));
    assert!(effected.iter().flatten().any(|v| v.abs() > 0.01));
    let before = c.snapshot().document.clone();
    c.execute(EditCommand::DissolveTrackGroup { group: g })
        .unwrap_err();
    assert_eq!(before, c.snapshot().document);
    c.execute(EditCommand::SetTrackSolo {
        track: g,
        solo: false,
    })
    .unwrap();
    let unsolo = audio(&c, &f.0, 257);
    let effects = c.snapshot().document.track(g).unwrap().effects().to_vec();
    c.execute(EditCommand::DissolveTrackGroup { group: g })
        .unwrap();
    assert_eq!(c.snapshot().document.track(g).unwrap().effects(), effects);
    assert_eq!(audio(&c, &f.0, 137), unsolo);
    let repo = DirectoryRepository::new();
    repo.save(&f.0, c.snapshot()).unwrap();
    let reopened = ProjectController::from_snapshot(repo.load(&f.0).unwrap()).unwrap();
    assert_eq!(audio(&reopened, &f.0, 257), unsolo);
}
