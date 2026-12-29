use std::path::PathBuf;
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::ProjectDocument;
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn setup() -> (Fixture, DirectoryRepository, ProjectController) {
    let root = std::env::temp_dir().join(format!(
        "studio-fx-disk-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("source.wav");
    let frames: Vec<_> = (0..4800)
        .map(|i| {
            let v = if i == 0 {
                0.5
            } else {
                (i as f32 * std::f32::consts::TAU * 5000.0 / 48000.0).sin() * 0.15
            };
            [v, v * 0.6]
        })
        .collect();
    studio_media::write_wav(&source, 48000, &frames).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&root, &source).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("FX disque")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset,
        name: "Sample".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    (Fixture(root), repo, c)
}
fn signal(c: &ProjectController, root: &std::path::Path) -> Vec<[f32; 2]> {
    let plan = studio_graph_compiler::compile(c.snapshot(), root, 48000, EngineEpoch(1)).unwrap();
    let end = plan.end_frame() as usize;
    let mut e = AudioEngine::new(plan);
    e.play(true);
    let mut out = Vec::with_capacity(end);
    let mut l = [0.; 137];
    let mut r = [0.; 137];
    while out.len() < end {
        let n = (end - out.len()).min(137);
        e.process(&mut l[..n], &mut r[..n]);
        out.extend((0..n).map(|i| [l[i], r[i]]));
    }
    assert_eq!(e.metrics().invalid_blocks, 0);
    out
}
#[test]
fn track_inserts_change_real_samples_undo_save_recover_and_export_without_mutating_media() {
    let (f, repo, mut c) = setup();
    let track = c.snapshot().document.tracks()[0].id();
    let original = std::fs::read(f.0.join("source.wav")).unwrap();
    let dry = signal(&c, &f.0);
    for program in [
        EffectProgram::LowPass { cutoff_hz: 500.0 },
        EffectProgram::Drive {
            amount: 4.0,
            mix: 0.7,
        },
        EffectProgram::Delay {
            time_ms: 25.0,
            feedback: 0.5,
            mix: 0.6,
        },
    ] {
        c.execute(EditCommand::AddEffect { track, program })
            .unwrap();
        let wet = signal(&c, &f.0);
        let rms = (dry
            .iter()
            .zip(&wet)
            .map(|(a, b)| (a[0] - b[0]).powi(2) as f64)
            .sum::<f64>()
            / dry.len() as f64)
            .sqrt();
        assert!(rms > 0.025, "inaudible change: {program:?}, RMSdiff={rms}");
        assert!(wet.iter().all(|a| a.iter().all(|v| v.is_finite())));
        repo.append_snapshot(&f.0, c.snapshot()).unwrap();
        assert_eq!(repo.recover(&f.0).unwrap().snapshot, *c.snapshot());
        repo.save(&f.0, c.snapshot()).unwrap();
        assert_eq!(repo.load(&f.0).unwrap(), *c.snapshot());
        let reopened = ProjectController::from_snapshot(repo.load(&f.0).unwrap()).unwrap();
        assert_eq!(signal(&reopened, &f.0), wet);
        let out = f.0.join(format!("wet-{}.wav", c.snapshot().revision.0));
        studio_graph_compiler::render(c.snapshot(), &f.0, &out, 48000).unwrap();
        let pcm = studio_media::decode_wav(&out).unwrap();
        assert_eq!(pcm.frames.len(), wet.len());
        for (a, b) in pcm.frames.iter().zip(&wet) {
            for ch in 0..2 {
                assert!((a[ch] - b[ch]).abs() < 0.00005);
            }
        }
        assert!(c.undo());
        assert_eq!(signal(&c, &f.0), dry);
        assert!(c.redo());
        assert_eq!(signal(&c, &f.0), wet);
        assert!(c.undo());
    }
    assert_eq!(std::fs::read(f.0.join("source.wav")).unwrap(), original);
    for a in c.snapshot().document.assets() {
        assert_eq!(
            studio_media::content_hash(&f.0.join(a.relative_path())).unwrap(),
            a.hash()
        );
    }
}
#[test]
fn isolate_sample_and_visual_order_keep_sound_then_solo_and_independent_fx_apply() {
    let (f, _, mut c) = setup();
    let clip = c.snapshot().document.clips()[0].id();
    let first = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::DuplicateClip {
        clip,
        start: BeatTime::ZERO,
    })
    .unwrap();
    c.execute(EditCommand::AddEffect {
        track: first,
        program: EffectProgram::Drive {
            amount: 3.0,
            mix: 0.5,
        },
    })
    .unwrap();
    // Nonlinear processing proves sum-before-insert. Isolating a simultaneous
    // clip changes which sum feeds saturation; test unchanged isolation on a
    // linear filter, then the independent edits below.
    let fx = c.snapshot().document.tracks()[0].effects()[0];
    c.execute(EditCommand::SetEffect {
        device: fx,
        program: EffectProgram::LowPass { cutoff_hz: 900.0 },
        bypassed: false,
    })
    .unwrap();
    let before = signal(&c, &f.0);
    c.execute(EditCommand::IsolateAudioClip { clip }).unwrap();
    let isolated = c.snapshot().document.placement(clip).unwrap().track();
    assert_ne!(isolated, first);
    let after = signal(&c, &f.0);
    assert_eq!(before.len(), after.len());
    for (a, b) in before.iter().zip(&after) {
        assert!((a[0] - b[0]).abs() < 1e-6);
    }
    c.execute(EditCommand::MoveTrack {
        track: isolated,
        before: Some(first),
    })
    .unwrap();
    assert_eq!(signal(&c, &f.0), after);
    c.execute(EditCommand::SetTrackSolo {
        track: isolated,
        solo: true,
    })
    .unwrap();
    let solo = signal(&c, &f.0);
    assert!(
        solo.iter()
            .zip(&after)
            .all(|(a, b)| (a[0] * 2.0 - b[0]).abs() < 1e-6)
    );
    assert!(!c.snapshot().document.track(first).unwrap().muted());
    let own = c.snapshot().document.track(isolated).unwrap().effects()[0];
    assert_ne!(own, fx);
    c.execute(EditCommand::SetEffect {
        device: own,
        program: EffectProgram::Drive {
            amount: 4.0,
            mix: 0.8,
        },
        bypassed: false,
    })
    .unwrap();
    assert_ne!(signal(&c, &f.0), solo);
    assert!(c.undo());
    assert_eq!(signal(&c, &f.0), solo);
    c.execute(EditCommand::RemoveTrack { track: isolated })
        .unwrap();
    assert_eq!(c.snapshot().document.assets().len(), 1);
    assert!(signal(&c, &f.0).iter().any(|v| v[0] != 0.0));
    assert!(c.undo());
    assert_eq!(signal(&c, &f.0), solo);
}

#[test]
fn empty_pattern_keeps_its_full_arrangement_span_in_compilation_and_real_wav() {
    let (f, _, _) = setup();
    let mut c = ProjectController::new(ProjectDocument::new("Silence musical explicite")).unwrap();
    c.execute(EditCommand::CreateInstrumentClip {
        name: "Pattern vide".into(),
        start: BeatTime::ZERO,
        length: BeatTime::from_ticks(100 * studio_realtime_contracts::TICKS_PER_BEAT),
        params: studio_domain::SynthParameters::default(),
    })
    .unwrap();
    let plan = studio_graph_compiler::compile(c.snapshot(), &f.0, 8000, EngineEpoch(1)).unwrap();
    assert_eq!(plan.end_frame(), 400000); // 100 beats at120BPM, 50 seconds.
    let output = f.0.join("empty-pattern.wav");
    let r = studio_graph_compiler::render(c.snapshot(), &f.0, &output, 8000).unwrap();
    assert_eq!(r.frames, 400000);
    let wav = studio_media::decode_wav(&output).unwrap();
    assert_eq!(wav.frames.len(), 400000);
    assert!(wav.frames.iter().all(|v| *v == [0.0, 0.0]));
}

#[test]
fn freeze_does_not_store_trailing_silence_from_a_longer_track() {
    let (f, repo, mut c) = setup();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::ImportAudio {
        asset: repo.import_wav(&f.0, &f.0.join("source.wav")).unwrap(),
        name: "Later entrance".into(),
        start: BeatTime::from_ticks(16 * studio_realtime_contracts::TICKS_PER_BEAT),
    })
    .unwrap();
    let plan = studio_graph_compiler::compile(c.snapshot(), &f.0, 48000, EngineEpoch(1)).unwrap();
    assert!(plan.end_frame() > 48000);
    assert_eq!(plan.freeze_frames(track.get()), Some(4800));
    let asset = studio_graph_compiler::freeze_track(
        c.snapshot(),
        &f.0,
        track,
        48000,
        &false.into(),
        |_, _| {},
        |temp| {
            repo.publish_recorded_wav(&f.0, temp)
                .map_err(|e| e.to_string())
        },
    )
    .unwrap();
    assert_eq!(asset.frames().0, 4800);
}

#[test]
fn freeze_is_after_inserts_before_mix_and_compensates_lookahead_once() {
    let (f, repo, mut c) = setup();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::Compressor {
            threshold_db: -25.0,
            ratio: 4.0,
            attack_ms: 5.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            lookahead_ms: 3.0,
            mix: 1.0,
        },
    })
    .unwrap();
    c.execute(EditCommand::SetTrackMix {
        track,
        gain: 0.5,
        pan: 0.3,
        muted: false,
    })
    .unwrap();
    let before = signal(&c, &f.0);
    let freeze = |c: &ProjectController, cancel: bool| {
        studio_graph_compiler::freeze_track(
            c.snapshot(),
            &f.0,
            track,
            48000,
            &cancel.into(),
            |_, _| {},
            |temp| {
                repo.publish_recorded_wav(&f.0, temp)
                    .map_err(|e| e.to_string())
            },
        )
    };
    assert!(freeze(&c, true).is_err());
    let asset = freeze(&c, false).unwrap();
    c.execute(EditCommand::FreezeTrack { track, asset })
        .unwrap();
    let frozen = signal(&c, &f.0);
    assert_eq!(&frozen[..4656], &before[144..4800]);
    assert!(frozen.iter().any(|v| v[0].abs() > 0.01));
    assert!(!std::fs::read_dir(&f.0).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".partial")
    }));
    repo.save(&f.0, c.snapshot()).unwrap();
    assert_eq!(repo.load(&f.0).unwrap(), *c.snapshot());
    c.execute(EditCommand::SetTrackMix {
        track,
        gain: 0.25,
        pan: 0.3,
        muted: false,
    })
    .unwrap();
    assert!(
        signal(&c, &f.0)
            .iter()
            .zip(&frozen)
            .all(|(a, b)| a[0] == b[0] * 0.5)
    );
    assert!(c.undo());
    c.execute(EditCommand::UnfreezeTrack { track }).unwrap();
    assert_eq!(signal(&c, &f.0), before);
}

#[test]
fn take_plays_only_its_interval_at_recorded_phase_then_releases_arrangement() {
    let (f, _, c) = setup();
    let mut d = c.snapshot().document.clone();
    let original = signal(&c, &f.0);
    let track = d.tracks()[0].id();
    let clip = d.clips()[0].id();
    let scene = d
        .create_scene(
            "Test".into(),
            studio_realtime_contracts::LaunchQuantization::Immediate,
        )
        .unwrap();
    let slot = d.duplicate_clip_to_launcher(clip, track, scene).unwrap();
    let launch = d.launcher_slot(slot).unwrap().clip();
    let time = |n| BeatTime::from_frames(n, 48000, d.tempo_milli_bpm());
    let region = |clip, start, end, phase| studio_domain::PerformanceRegionInput {
        track,
        clip,
        start: time(start),
        end: time(end),
        phase: time(phase),
        enabled: true,
    };
    let regions = vec![region(launch, 314, 700, 221), region(None, 700, 910, 0)];
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::CommitPerformance { regions })
        .unwrap();
    let s = signal(&c, &f.0);
    assert_eq!(&s[..314], &original[..314]);
    assert_eq!(&s[314..700], &original[221..607]);
    assert!(s[700..910].iter().all(|v| *v == [0.; 2]));
    assert_eq!(&s[910..], &original[910..]);
    c.execute(EditCommand::SetPerformanceEnabled { enabled: false })
        .unwrap();
    assert_eq!(signal(&c, &f.0), original);
}

#[test]
fn manual_gestures_are_heard_then_released_at_the_reported_audio_frame() {
    use studio_audio_engine::{ControlTarget, Gesture};
    use studio_domain::{
        AutomationInterpolation, AutomationPointInput, ParameterAddress, TrackControlParameter,
    };
    let (f, _, mut c) = setup();
    let track = c.snapshot().document.tracks()[0].id();
    let clip = c.snapshot().document.clips()[0].id();
    let dry = signal(&c, &f.0);
    let gain = TrackControlParameter::Gain;
    c.execute(EditCommand::SetAutomation {
        address: ParameterAddress::ClipControl {
            track,
            clip,
            parameter: gain,
        },
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![AutomationPointInput {
            id: None,
            position: BeatTime::ZERO,
            value: 0.5,
        }],
    })
    .unwrap();
    let mut plan =
        studio_graph_compiler::compile(c.snapshot(), &f.0, 48000, EngineEpoch(1)).unwrap();
    let mut port = plan.gesture_port();
    let mut e = AudioEngine::new(plan);
    e.play(true);
    let mut l = [0.; 137];
    let mut r = l;
    for (i, (target, value, factor)) in [
        (ControlTarget::Track(track.get(), gain), Some(0.5), 0.25),
        (ControlTarget::Track(track.get(), gain), None, 0.5),
        (ControlTarget::Clip(clip.get(), gain), Some(1.0), 1.0),
        (ControlTarget::Clip(clip.get(), gain), None, 0.5),
    ]
    .into_iter()
    .enumerate()
    {
        port.send(Gesture {
            target,
            value,
            token: i as u64,
        })
        .unwrap();
        e.process(&mut l, &mut r);
        let receipt = port.take().unwrap();
        assert!(receipt.accepted && receipt.playing);
        assert_eq!(receipt.position, i as i64 * 137);
        for j in 0..137 {
            assert_eq!(l[j], dry[i * 137 + j][0] * factor);
        }
    }
}

#[test]
fn sequencer_writes_only_the_explicit_external_port_and_sustain_releases_in_order() {
    use studio_audio_engine::SequenceMessage as M;
    let mut d = ProjectDocument::new("CC");
    let time = |n| BeatTime::from_frames(n, 48000, 120000);
    let id = d
        .create_instrument_clip("Test".into(), time(0), time(4096), Default::default())
        .unwrap();
    let track = d.placement(id).unwrap().track();
    d.add_note(id, 45, 87, time(67), time(111)).unwrap();
    for (n, v) in [(25, 127), (321, 0)] {
        d.set_controller(
            id,
            None,
            studio_domain::ControllerInput {
                position: time(n),
                channel: 0,
                controller: 64,
                value: v,
            },
        )
        .unwrap();
    }
    let c = ProjectController::new(d).unwrap();
    let mut plan = studio_graph_compiler::compile(
        c.snapshot(),
        std::path::Path::new("."),
        48000,
        EngineEpoch(1),
    )
    .unwrap();
    let mut port = plan.sequence_port();
    let mut e = AudioEngine::new(plan);
    e.play(true);
    let mut l = [0.; 137];
    let mut r = l;
    e.process(&mut l, &mut r);
    assert!(port.take().is_none());
    e.seek(studio_realtime_contracts::TransportPosition(0));
    port.select(track.get());
    for _ in 0..3 {
        e.process(&mut l, &mut r);
    }
    let actual = std::iter::from_fn(|| port.take())
        .filter(|p| p.message != M::Panic)
        .map(|p| (p.frame - 137, p.message))
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            (
                25,
                M::Controller {
                    controller: 64,
                    value: 127
                }
            ),
            (
                67,
                M::On {
                    key: 45,
                    velocity: 87
                }
            ),
            (
                321,
                M::Controller {
                    controller: 64,
                    value: 0
                }
            ),
            (321, M::Off { key: 45 })
        ]
    );
    e.play(false);
    assert_eq!(port.take().unwrap().message, M::Panic);
}
