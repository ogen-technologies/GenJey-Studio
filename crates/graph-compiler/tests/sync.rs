//! Two different source rates, a downbeat overlap, a pitch change and a cut
//! must survive a cold reload without losing the source phase.
use std::path::{Path, PathBuf};
use studio_application::{
    BeatAnchor, EditCommand, ProjectController, ProjectRepository, SyncTransition,
};
use studio_audio_engine::AudioEngine;
use studio_domain::ProjectDocument;
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EngineEpoch, SourceFrame, TICKS_PER_BEAT};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn mixed(c: &ProjectController, project: &Path) -> Vec<[f32; 2]> {
    let plan =
        studio_graph_compiler::compile(c.snapshot(), project, 48000, EngineEpoch(1)).unwrap();
    let mut left = [0.; 173];
    let mut right = [0.; 173];
    let n = plan.end_frame() as usize;
    let mut result = Vec::with_capacity(n);
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    while result.len() < n {
        let count = left.len().min(n - result.len());
        engine.process(&mut left[..count], &mut right[..count]);
        result.extend((0..count).map(|i| [left[i], right[i]]));
    }
    result
}
fn same(a: &[[f32; 2]], b: &[[f32; 2]]) {
    assert_eq!(a.len(), b.len());
    assert_eq!(a.iter().zip(b).position(|(x, y)| x != y), None);
}
#[test]
fn sync_pitch_and_cut_keep_the_same_pcm_after_reopen() {
    let dir = std::env::temp_dir().join(format!("studio-transition-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let _owned = Fixture(dir.clone());
    let repo = DirectoryRepository::new();
    let mut d = ProjectDocument::new("Transition");
    let mut create = |rate: u32, bpm_milli| {
        let file = dir.join(format!("input-{rate}.wav"));
        let frames: Vec<_> = (0..rate * 4)
            .map(|i| {
                let x = (i as f32 * std::f32::consts::TAU * 531. / rate as f32).sin() * 0.13;
                [x, -0.5 * x]
            })
            .collect();
        studio_media::write_wav(&file, rate, &frames).unwrap();
        let asset = repo.import_wav(&dir, &file).unwrap();
        let hash = studio_media::content_hash(&file).unwrap();
        let clip = d
            .import_audio(asset, format!("Test {rate}"), BeatTime::ZERO)
            .unwrap();
        (
            BeatAnchor {
                clip,
                bpm_milli,
                cue: SourceFrame(0),
            },
            file,
            hash,
        )
    };
    let (a, orig_a, hash_a) = create(48000, 120000);
    let (b, orig_b, hash_b) = create(44100, 125000);
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::Synchronize(SyncTransition {
        reference: a,
        incoming: b,
        overlap: BeatTime::from_ticks(TICKS_PER_BEAT * 4),
        offset: BeatTime::ZERO,
        equal_power: true,
    }))
    .unwrap();
    let clean = mixed(&c, &dir);
    assert_eq!(clean.len(), 296000);
    let retained =
        studio_graph_compiler::compile(c.snapshot(), &dir, 48000, EngineEpoch(1)).unwrap();
    c.execute(EditCommand::PitchClip {
        clip: b.clip,
        cents: 350,
    })
    .unwrap();
    let pitched = mixed(&c, &dir);
    assert_eq!(pitched.len(), clean.len());
    same(&clean[..96000], &pitched[..96000]);
    assert!(
        clean[96000..]
            .iter()
            .zip(&pitched[96000..])
            .any(|(x, y)| (x[0] - y[0]).abs() > 0.05)
    );
    drop(retained);
    c.execute(EditCommand::SplitClip {
        clip: b.clip,
        at: BeatTime::from_ticks(6 * TICKS_PER_BEAT + 185),
    })
    .unwrap();
    same(&pitched, &mixed(&c, &dir));
    repo.save(&dir, c.snapshot()).unwrap();
    let reopened = ProjectController::from_snapshot(repo.load(&dir).unwrap()).unwrap();
    same(&pitched, &mixed(&reopened, &dir));
    assert!(c.undo() && c.undo());
    same(&clean, &mixed(&c, &dir));
    assert_eq!(studio_media::content_hash(&orig_a).unwrap(), hash_a);
    assert_eq!(studio_media::content_hash(&orig_b).unwrap(), hash_b);
}

#[test]
#[ignore = "requires private storage for full inputs and intermediate PCM"]
fn two_eight_minute_stereo_sources_with_an_eight_bar_overlap() {
    capacity(480);
}

#[test]
#[ignore = "two 600 s inputs, scratch copies and a 549 MiB temporary stereo cache"]
fn two_ten_minute_stereo_sources_with_an_eight_bar_overlap() {
    capacity(600);
}

/// Dedicated capacity exercise only. Keep the source files, copies
/// and partial output on a private temporary volume, away from user projects.
fn capacity(seconds: u64) {
    use studio_graph_compiler::{RenderOptions, RenderWindow, render_with_options};
    use studio_media::{WavEncoding, WavStreamWriter};
    let dir =
        std::env::temp_dir().join(format!("studio-capacity-{seconds}-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let _owned = Fixture(dir.clone());
    let mut document = ProjectDocument::new("Capacité");
    let repo = DirectoryRepository::new();
    let mut make = |rate: u32, bpm_milli| {
        let path = dir.join(format!("stereo-{rate}.wav"));
        let mut writer = WavStreamWriter::create_new(&path, rate).unwrap();
        let frequency = if rate == 48000 && seconds == 600 {
            451.
        } else {
            337.
        };
        let left: Vec<_> = (0..rate)
            .map(|i| (i as f32 * std::f32::consts::TAU * frequency / rate as f32).sin() * 0.2)
            .collect();
        let right: Vec<_> = left.iter().map(|x| -x * 0.4).collect();
        for _ in 0..seconds {
            writer.write_stereo(&left, &right).unwrap();
        }
        assert_eq!(writer.finish().unwrap(), seconds * u64::from(rate));
        let asset = repo.import_wav(&dir, &path).unwrap();
        let clip = document
            .import_audio(asset, format!("Test {rate}"), BeatTime::ZERO)
            .unwrap();
        BeatAnchor {
            clip,
            bpm_milli,
            cue: SourceFrame(0),
        }
    };
    let a = make(44100, 120000);
    let b = make(48000, 128000);
    let mut launcher = document.clone();
    let mut c = ProjectController::new(document).unwrap();
    c.execute(EditCommand::Synchronize(SyncTransition {
        reference: a,
        incoming: b,
        overlap: BeatTime::from_ticks(32 * TICKS_PER_BEAT),
        offset: BeatTime::ZERO,
        equal_power: true,
    }))
    .unwrap();
    assert_eq!(
        c.snapshot()
            .document
            .placement(b.clip)
            .unwrap()
            .start()
            .ticks(),
        (seconds as i64 - 16) * 2 * TICKS_PER_BEAT
    );
    c.execute(EditCommand::SplitClip {
        clip: b.clip,
        at: BeatTime::from_ticks(51 * TICKS_PER_BEAT),
    })
    .unwrap();
    repo.save(&dir, c.snapshot()).unwrap();
    let reopened = repo.load(&dir).unwrap();
    let options = RenderOptions {
        window: Some(RenderWindow {
            start_frame: (seconds - 18) * 48000,
            end_frame: (seconds + 2) * 48000,
        }),
        encoding: WavEncoding::Float32,
        ..RenderOptions::default()
    };
    let output = dir.join("overlap.wav");
    let receipt =
        render_with_options(&reopened, &dir, &output, &options, &false.into(), |_, _| {}).unwrap();
    assert_eq!(receipt.frames, 20 * 48000);
    assert!((0.1..0.8).contains(&receipt.peak));
    eprintln!(
        "LONG_SYNC_PASS frames={} peak={} hash={}",
        receipt.frames,
        receipt.peak,
        studio_media::content_hash(&output).unwrap()
    );
    // Both transformed sources exceed the old 512 MiB resident limit at
    // 10 minutes. Additional cuts reuse their one reader and filter pass.
    launcher
        .set_audio_timing(a.clip, 1_250_000, None, None)
        .unwrap();
    launcher
        .set_audio_timing(b.clip, 1_250_000, None, None)
        .unwrap();
    let first = ProjectController::new(launcher.clone()).unwrap();
    studio_graph_compiler::validate_capture_memory(&launcher, 48000).unwrap();
    let mut engine = AudioEngine::new(
        studio_graph_compiler::compile(first.snapshot(), &dir, 48000, EngineEpoch(2)).unwrap(),
    );
    engine.play(true);
    let cancel = false.into();
    let mut left = [0.; 509];
    let mut right = [0.; 509];
    for jump in 0..100u64 {
        let start = 48000 * ((jump * 101 + 3) % (seconds * 5 / 4 - 2)) + 4095;
        engine.seek(studio_realtime_contracts::TransportPosition(start as i64));
        engine.wait_for_media(509, &cancel).unwrap();
        engine.process(&mut left, &mut right);
        assert!(left.iter().any(|v| v.abs() > 0.05));
        assert!(right.iter().all(|v| v.is_finite()));
    }
    assert_eq!(engine.metrics().missing_frames, 0);
    // Keep the first engine alive during the launcher compilation. A second
    // pair of temporary files could not fit in the 640 MiB cache.
    let scene = launcher
        .create_scene(
            "Test".into(),
            studio_realtime_contracts::LaunchQuantization::Immediate,
        )
        .unwrap();
    launcher.move_clip_to_launcher(b.clip, scene).unwrap();
    let local = ProjectController::new(launcher).unwrap();
    let plan =
        studio_graph_compiler::compile(local.snapshot(), &dir, 48000, EngineEpoch(2)).unwrap();
    assert_eq!(plan.musical_end_frame(), seconds as i64 * 60000);
    assert_eq!(plan.page_pool_bytes(), studio_audio_engine::PAGE_POOL_BYTES);
    eprintln!(
        "LONG_SLOT_PASS stretch=125% tracks=2 pcm_bytes={} page_pool_bytes={} seeks=100 misses={}",
        seconds * 60000 * 16,
        plan.page_pool_bytes(),
        engine.metrics().missing_frames
    );
}
