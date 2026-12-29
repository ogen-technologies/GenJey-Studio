//! Exercise the real insert path from validated edits to playback and float WAV.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, DeviceKind, EffectControlParameter,
    ParameterAddress, ProjectDocument, ProjectSnapshot, TrackKind,
};
use studio_graph_compiler::{RenderOptions, compile, freeze_track, render_with_options};
use studio_media::{WavEncoding, decode_wav, write_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch};

const RATE: u32 = 16_000;
const FRAMES: usize = 1_600;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup(label: &str) -> (Fixture, ProjectController) {
    let root = std::env::temp_dir().join(format!("studio-fx-{label}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let fixture = Fixture(root);
    let source = fixture.0.join("burst.wav");
    let frames: Vec<_> = (0..FRAMES)
        .map(|i| {
            let phase = std::f32::consts::TAU * i as f32 / RATE as f32;
            [0.2 * (379.0 * phase).sin(), 0.1 * (911.0 * phase).cos()]
        })
        .collect();
    write_wav(&source, RATE, &frames).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new(label)).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new()
            .import_wav(&fixture.0.join("project"), &source)
            .unwrap(),
        name: "Stereo".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    (fixture, c)
}

fn playback(snapshot: &ProjectSnapshot, dir: &Path) -> Vec<[f32; 2]> {
    let plan = compile(snapshot, dir, RATE, EngineEpoch(1)).unwrap();
    assert_eq!(plan.master_latency_frames(), 0);
    let end = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut output = Vec::with_capacity(end);
    let mut left = [0.; 137];
    let mut right = left;
    while output.len() < end {
        let n = (end - output.len()).min(left.len());
        engine.process(&mut left[..n], &mut right[..n]);
        output.extend((0..n).map(|i| [left[i], right[i]]));
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    assert_eq!(engine.metrics().missing_frames, 0);
    assert!(output.iter().flatten().all(|sample| sample.is_finite()));
    output
}

fn space(mix: f32) -> EffectProgram {
    EffectProgram::Space {
        room_size: 0.25,
        damping: 0.4,
        predelay_ms: 7.5,
        width: 0.75,
        low_cut_hz: 180.0,
        mix,
    }
}

fn programs(mix: f32) -> [EffectProgram; 5] {
    [
        EffectProgram::Chorus {
            rate_hz: 2.0,
            depth: 0.7,
            width: 0.6,
            mix,
        },
        EffectProgram::Phaser {
            rate_hz: 1.3,
            depth: 0.8,
            feedback: -0.5,
            mix,
        },
        EffectProgram::PingPong {
            time_ms: 11.0,
            feedback: 0.35,
            damping: 0.4,
            spread: 0.9,
            mix,
        },
        space(mix),
        EffectProgram::Reverb2(studio_realtime_contracts::ReverbSettings {
            mix,
            ..Default::default()
        }),
    ]
}

#[test]
fn each_mix_curve_matches_dry_and_wet_references_then_exports_identically_from_journal() {
    let (fixture, mut c) = setup("mix");
    let dir = fixture.0.join("project");
    let repo = DirectoryRepository::new();
    let track = c.snapshot().document.tracks()[0].id();
    let dry = playback(c.snapshot(), &dir);
    assert_eq!(dry.len(), FRAMES);
    for (program, dry_base) in programs(1.0).into_iter().zip(programs(0.0)) {
        c.execute(EditCommand::AddEffect { track, program })
            .unwrap();
        let device = c.snapshot().document.tracks()[0].effects()[0];
        let wet = playback(c.snapshot(), &dir);
        assert!(
            wet.iter()
                .zip(&dry)
                .any(|(a, b)| (a[0] - b[0]).abs() > 0.01),
            "{program:?}"
        );

        assert!(wet.iter().flatten().any(|s| s.abs() > 1e-4), "{program:?}");

        // Automation must open a fully dry insert and reserve its natural tail.
        c.execute(EditCommand::SetEffect {
            device,
            program: dry_base,
            bypassed: false,
        })
        .unwrap();
        // Neither end of the ramp coincides with a playback block boundary.
        let tempo = c.snapshot().document.tempo_milli_bpm();
        c.execute(EditCommand::SetAutomation {
            address: ParameterAddress::EffectControl {
                track,
                device,
                parameter: EffectControlParameter::Mix,
            },
            enabled: true,
            interpolation: AutomationInterpolation::Linear,
            points: [(0, 0.0), (257, 0.0), (787, 1.0)]
                .into_iter()
                .map(|(frame, value)| AutomationPointInput {
                    id: None,
                    position: BeatTime::from_frames(frame, RATE, tempo),
                    value,
                })
                .collect(),
        })
        .unwrap();
        let live = playback(c.snapshot(), &dir);
        assert!(
            live.len() >= wet.len() && wet.len() >= FRAMES,
            "{program:?}"
        );
        for i in 0..FRAMES {
            let mix = ((i as f32 - 257.0) / 530.0).clamp(0.0, 1.0);
            for channel in 0..2 {
                let expected = dry[i][channel] * (1.0 - mix) + wet[i][channel] * mix;
                assert!(
                    (live[i][channel] - expected).abs() < 1e-6,
                    "{program:?} frame {i}, channel {channel}"
                );
            }
        }
        if matches!(
            program,
            EffectProgram::Space { .. }
                | EffectProgram::PingPong { .. }
                | EffectProgram::Reverb2(_)
        ) {
            assert!(
                live[FRAMES..].iter().flatten().any(|s| s.abs() > 1e-5),
                "{program:?}"
            );
        }
        repo.append_snapshot(&dir, c.snapshot()).unwrap();
        let recovered = repo.recover(&dir).unwrap();
        assert_eq!(&recovered.snapshot, c.snapshot());
        let wav = fixture
            .0
            .join(format!("mix-{}.wav", recovered.snapshot.revision.0));
        let receipt = render_with_options(
            &recovered.snapshot,
            &dir,
            &wav,
            &RenderOptions {
                sample_rate: RATE,
                encoding: WavEncoding::Float32,
                ..RenderOptions::default()
            },
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(receipt.frames, live.len());
        assert!(decode_wav(&wav).unwrap().frames == live, "{program:?}");

        assert!(
            c.execute(EditCommand::MoveReverbToReturn { track, device })
                .is_err()
        );
        assert_eq!(&recovered.snapshot, c.snapshot());
        assert!(c.undo());
        assert!(playback(c.snapshot(), &dir)[..FRAMES] == dry[..]);
        assert!(c.undo());
        assert!(playback(c.snapshot(), &dir) == wet);
        assert!(c.undo());
        assert!(playback(c.snapshot(), &dir) == dry);
    }
}

#[test]
fn space_freezes_once_and_thaws_in_a_portable_copy_before_moving_to_a_wet_return() {
    freeze_and_restore("space", 13, space);
}

#[test]
fn reverb2_freeze_and_portable_copy_keep_the_entire_long_tail_and_return() {
    freeze_and_restore("long-room", 14, |mix| {
        EffectProgram::Reverb2(studio_realtime_contracts::ReverbSettings {
            decay_s: 12.0,
            mix,
            ..Default::default()
        })
    });
}

fn freeze_and_restore(label: &str, schema: u32, room: fn(f32) -> EffectProgram) {
    let (fixture, mut c) = setup(label);
    let dir = fixture.0.join("project");
    let repo = DirectoryRepository::new();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: room(0.5),
    })
    .unwrap();
    let device = c.snapshot().document.tracks()[0].effects()[0];
    let insert = playback(c.snapshot(), &dir);
    if schema == 14 {
        assert!(insert.len() > FRAMES + 12 * RATE as usize);
    }
    let cancel = AtomicBool::new(false);
    let asset = freeze_track(
        c.snapshot(),
        &dir,
        track,
        RATE,
        &cancel,
        |_, _| {},
        |temp| {
            repo.publish_recorded_wav(&dir, temp)
                .map_err(|e| e.to_string())
        },
    )
    .unwrap();
    assert_eq!(asset.frames().0, insert.len() as u64);
    c.execute(EditCommand::FreezeTrack { track, asset })
        .unwrap();
    assert_eq!(c.snapshot().document.version(), schema);
    assert!(
        c.execute(EditCommand::MoveReverbToReturn { track, device })
            .is_err()
    );

    let copy = fixture.0.join("copy");
    repo.save(&dir, c.snapshot()).unwrap();
    repo.prepare_portable_copy(&dir, c.snapshot(), &copy, &cancel, |_, _| {})
        .unwrap();
    fs::rename(&dir, fixture.0.join("offline")).unwrap();
    let mut reopened = ProjectController::from_snapshot(repo.load(&copy).unwrap()).unwrap();
    assert_eq!(reopened.snapshot(), c.snapshot());
    assert!(playback(reopened.snapshot(), &copy) == insert);
    reopened
        .execute(EditCommand::UnfreezeTrack { track })
        .unwrap();
    assert!(playback(reopened.snapshot(), &copy) == insert);

    reopened
        .execute(EditCommand::MoveReverbToReturn { track, device })
        .unwrap();
    repo.save(&copy, reopened.snapshot()).unwrap();
    let routed = repo.load(&copy).unwrap();
    assert_eq!(&routed, reopened.snapshot());
    assert!(routed.document.track(track).unwrap().effects().is_empty());
    let bus = &routed.document.tracks()[1];
    assert_eq!(bus.kind(), TrackKind::Bus);
    assert_eq!(bus.effects(), &[device]);
    assert_eq!(
        routed.document.device(device).unwrap().kind(),
        &DeviceKind::Effect {
            program: room(1.0),
            bypassed: false,
        }
    );
    let returned = playback(&routed, &copy);
    assert_eq!(returned.len(), insert.len());
    // Unity direct + unity wet must equal twice the 50/50 insert, including its tail.
    for (a, b) in returned.iter().flatten().zip(insert.iter().flatten()) {
        assert!((*a - 2.0 * *b).abs() < 1e-6);
    }
    assert!(reopened.undo());
    assert!(playback(reopened.snapshot(), &copy) == insert);
}

#[test]
fn a_long_return_releases_from_its_own_final_clip_without_padding_later_dry_tracks() {
    let (fixture, mut c) = setup("room-bounds");
    let dir = fixture.0.join("project");
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::Reverb2(studio_realtime_contracts::ReverbSettings {
            decay_s: 12.0,
            ..Default::default()
        }),
    })
    .unwrap();
    let device = c.snapshot().document.tracks()[0].effects()[0];
    c.execute(EditCommand::MoveReverbToReturn { track, device })
        .unwrap();
    let end = |c: &ProjectController| {
        compile(c.snapshot(), &dir, RATE, EngineEpoch(1))
            .unwrap()
            .end_frame()
    };
    let original = end(&c);
    assert!(original > 12 * i64::from(RATE));
    for seconds in [3, 20] {
        let start = seconds * i64::from(RATE);
        c.execute(EditCommand::ImportAudio {
            asset: DirectoryRepository::new()
                .import_wav(&dir, &fixture.0.join("burst.wav"))
                .unwrap(),
            name: "Dry".into(),
            start: BeatTime::from_frames(start, RATE, c.snapshot().document.tempo_milli_bpm()),
        })
        .unwrap();
        assert_eq!(end(&c), original.max(start + FRAMES as i64));
    }
}
