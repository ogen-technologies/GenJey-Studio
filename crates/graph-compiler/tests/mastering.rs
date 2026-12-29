//! Offline mastering must survive edits, peaks and sample rate changes.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController};
use studio_domain::ProjectDocument;
use studio_graph_compiler::{
    RenderOptions,
    mastering::{Preview, Profile, Request, analyze, render},
    render_at_rate,
};
use studio_media::{WavEncoding, decode_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(f: impl Fn(usize) -> [f32; 2]) -> (Scratch, ProjectController) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "studio-master-check-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    let dir = Scratch(path);
    let wav = dir.0.join("signal.wav");
    let samples = (0..48000).map(f).collect::<Vec<_>>();
    studio_media::write_wav(&wav, 48000, &samples).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Validation mastering")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new().import_wav(&dir.0, &wav).unwrap(),
        name: "Contrôle".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    (dir, c)
}
fn input(i: usize) -> [f32; 2] {
    let v = (std::f32::consts::TAU * 1000. * i as f32 / 48000.).sin() * 0.1;
    [v, v]
}
// Only used for the short, one-second fixtures.
fn read_preview(preview: &Preview) -> Vec<[f32; 4]> {
    assert!(!preview.is_empty());
    let mut frames = vec![[0.; 4]; preview.len()];
    preview.read(0, &mut frames).unwrap();
    frames
}

fn request() -> Request {
    Request {
        rate: 48000,
        mix_rate: 48000,
        target: -14.,
        ceiling: -1.,
        profile: Profile::Balanced,
        cursor: 0,
    }
}
#[test]
fn master_preview_and_published_float_match_the_same_graph_with_a_split_delay_and_conversion() {
    let (dir, mut c) = fixture(input);
    let clip = c.snapshot().document.clips()[0].id();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::SplitClip {
        clip,
        at: BeatTime::from_ticks(studio_realtime_contracts::TICKS_PER_BEAT),
    })
    .unwrap();
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::Delay {
            time_ms: 120.,
            feedback: 0.31,
            mix: 0.34,
        },
    })
    .unwrap();
    let snapshot = c.snapshot().clone();
    let cancel = AtomicBool::new(false);
    let mut fraction = 0.;
    let result = analyze(
        c.snapshot(),
        &dir.0,
        Request {
            rate: 44100,
            ..request()
        },
        &cancel,
        |n, t| {
            assert!(n <= t && t > 0);
            let x = n as f64 / t as f64;
            assert!(x >= fraction);
            fraction = x;
        },
    )
    .unwrap();
    assert_eq!(fraction, 1.);
    let r = &result.report;
    assert_eq!(r["active"], 1);
    assert_eq!(r["sources"][0]["uses"], 2);
    assert_eq!(r["sources"][0]["signal"]["frames"], 48000);
    assert_eq!(r["tracks"][0]["effects"][0]["program"]["kind"], "Delay");
    assert!(r["before"]["lufs"].as_f64().unwrap() < -18.);
    assert!((r["after"]["lufs"].as_f64().unwrap() + 14.).abs() < 0.1);
    let format = RenderOptions {
        sample_rate: 44100,
        encoding: WavEncoding::Float32,
        ..Default::default()
    };
    let raw = dir.0.join("raw.wav");
    let path = dir.0.join("master.wav");
    render_at_rate(
        c.snapshot(),
        &dir.0,
        &raw,
        48000,
        &format,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    let receipt = render(
        c.snapshot(),
        &dir.0,
        &path,
        &format,
        &result.plan,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    let before = decode_wav(&raw).unwrap();
    let after = decode_wav(&path).unwrap();
    assert!(receipt.frames > 44100);
    assert_eq!(receipt.frames, after.frames.len());
    assert_eq!(before.frames.len(), after.frames.len());
    let mut rms = [0.; 2];
    assert_eq!(result.preview.len(), receipt.frames);
    for (i, &[al, ar, bl, br]) in read_preview(&result.preview).iter().enumerate() {
        assert_eq!([al, ar], before.frames[i]);
        assert_eq!([bl, br], after.frames[i]);
        rms[0] += f64::from(al * al + ar * ar) * f64::from(result.audition[0]).powi(2);
        rms[1] += f64::from(bl * bl + br * br) * f64::from(result.audition[1]).powi(2);
    }
    assert!((rms[0] / rms[1] - 1.).abs() < 1e-5);
    assert_eq!(snapshot, *c.snapshot());
}

#[test]
fn preview_beyond_eight_seconds_preserves_audible_end_and_whole_mix_waveform() {
    let (dir, mut c) = fixture(input);
    let clip = c.snapshot().document.clips()[0].id();
    c.execute(EditCommand::MoveClip {
        clip,
        start: BeatTime::from_ticks(20 * studio_realtime_contracts::TICKS_PER_BEAT),
    })
    .unwrap();
    let cancel = AtomicBool::new(false);
    let result = analyze(
        c.snapshot(),
        &dir.0,
        Request {
            cursor: u64::MAX,
            ..request()
        },
        &cancel,
        |_, _| {},
    )
    .unwrap();
    let n = result.preview.len();
    assert!(n > 9 * 48000);
    assert_eq!(result.report["frames"], n);
    assert_eq!(result.report["previewFrames"], n);
    assert_eq!(result.report["start"], n - 1);
    assert!(result.report["previewError"].is_null());
    let path = dir.0.join("long.wav");
    let format = RenderOptions {
        encoding: WavEncoding::Float32,
        ..Default::default()
    };
    render(
        c.snapshot(),
        &dir.0,
        &path,
        &format,
        &result.plan,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    let wav = decode_wav(&path).unwrap();
    assert_eq!(wav.frames.len(), n);
    let mut block = [[0.; 4]; 537];
    result.preview.read(n - block.len(), &mut block).unwrap();
    assert!(block.iter().any(|f| f[0].abs() > 0.01 && f[2].abs() > 0.01));
    assert!(result.preview.read(n - 1, &mut block).is_err());
    result.preview.read(0, &mut block).unwrap();
    assert_eq!(block, [[0.; 4]; 537]);

    let mut peaks = vec![[0_f32; 2]; 2048];
    for start in (0..n).step_by(block.len()) {
        let count = block.len().min(n - start);
        result.preview.read(start, &mut block[..count]).unwrap();
        for (i, &[a, b, c, d]) in block[..count].iter().enumerate() {
            assert_eq!(wav.frames[start + i], [c, d]);
            let bin = &mut peaks[(start + i) * 2048 / n];
            bin[0] = bin[0].max(a.abs()).max(b.abs());
            bin[1] = bin[1].max(c.abs()).max(d.abs());
        }
    }
    assert_eq!(result.report["waveform"], serde_json::json!(peaks));
}

#[test]
fn transient_safety_beats_the_loudness_target_and_latency_does_not_move_the_peak() {
    let (dir, c) = fixture(|i| {
        if i == 23711 {
            [0.98, -0.98]
        } else {
            input(i).map(|v| v * 0.05)
        }
    });
    let cancel = AtomicBool::new(false);
    let m = analyze(
        c.snapshot(),
        &dir.0,
        Request {
            target: -9.,
            ceiling: -2.,
            ..request()
        },
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert!(m.report["after"]["tp"].as_f64().unwrap() <= -2.);
    assert!(m.report["after"]["lufs"].as_f64().unwrap() < -10.);
    assert!(m.report["limiting"].as_f64().unwrap() > 0.);
    let frames = read_preview(&m.preview);
    let peak = frames
        .iter()
        .enumerate()
        .max_by(|a, b| a.1[2].abs().total_cmp(&b.1[2].abs()))
        .unwrap();
    assert_eq!(peak.0, 23711);
    assert!(peak.1[2].abs() < 0.795);
}
#[test]
fn stale_plans_cancellation_and_existing_files_publish_nothing() {
    let (dir, mut c) = fixture(input);
    let cancel = AtomicBool::new(false);
    let m = analyze(c.snapshot(), &dir.0, request(), &cancel, |_, _| {}).unwrap();
    let path = dir.0.join("master.wav");
    let options = RenderOptions::default();
    let baseline = fs::read_dir(&dir.0).unwrap().count();
    let interrupted = render(
        c.snapshot(),
        &dir.0,
        &path,
        &options,
        &m.plan,
        &cancel,
        |n, _| {
            if n > 512 {
                cancel.store(true, Ordering::Release)
            }
        },
    );
    assert!(interrupted.is_err() && !path.exists());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), baseline);
    cancel.store(false, Ordering::Release);
    fs::write(&path, b"existing").unwrap();
    assert!(
        render(
            c.snapshot(),
            &dir.0,
            &path,
            &options,
            &m.plan,
            &cancel,
            |_, _| {}
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    let id = c.snapshot().document.tracks()[0].id();
    let new = dir.0.join("new.wav");
    let previous = c.snapshot().revision;
    c.execute(EditCommand::SetTrackMix {
        track: id,
        gain: 0.33,
        pan: 0.,
        muted: false,
    })
    .unwrap();
    assert!(
        render(
            c.snapshot(),
            &dir.0,
            &new,
            &options,
            &m.plan,
            &cancel,
            |_, _| {}
        )
        .is_err()
    );
    let mut other = c.snapshot().clone();
    other.revision = previous;
    assert!(render(&other, &dir.0, &new, &options, &m.plan, &cancel, |_, _| {}).is_err());
    assert!(!new.exists());
}
#[test]
fn rejects_empty_or_silent_mix_invalid_targets_and_cancelled_analysis() {
    let (dir, c) = fixture(|_| [0., 0.]);
    let cancel = AtomicBool::new(false);
    assert!(analyze(c.snapshot(), &dir.0, request(), &cancel, |_, _| {}).is_err());
    for req in [
        Request {
            target: f64::NAN,
            ..request()
        },
        Request {
            ceiling: 0.,
            ..request()
        },
        Request {
            rate: 12,
            ..request()
        },
    ] {
        assert!(req.validate().is_err());
    }
    let stopped = AtomicBool::new(true);
    assert!(analyze(c.snapshot(), &dir.0, request(), &stopped, |_, _| {}).is_err());
}

#[test]
fn solo_keeps_other_tracks_inspectable_without_changing_the_master() {
    let (dir, mut c) = fixture(input);
    let cancel = AtomicBool::new(false);
    let baseline = analyze(c.snapshot(), &dir.0, request(), &cancel, |_, _| {}).unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    let other = dir.0.join("other.wav");
    let samples = (0..48000)
        .map(|i| [(i as f32 * 0.008).sin().signum() * 0.99; 2])
        .collect::<Vec<_>>();
    studio_media::write_wav(&other, 48000, &samples).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new()
            .import_wav(&dir.0, &other)
            .unwrap(),
        name: "Hors mix".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    c.execute(EditCommand::SetTrackSolo { track, solo: true })
        .unwrap();
    let solo = analyze(c.snapshot(), &dir.0, request(), &cancel, |_, _| {}).unwrap();
    assert_eq!(solo.report["sources"][1]["routed"], false);
    assert_eq!(solo.report["tracks"][1]["routed"], false);
    assert_eq!(solo.report["denseSources"], baseline.report["denseSources"]);
    assert_eq!(read_preview(&solo.preview), read_preview(&baseline.preview));
}

#[test]
fn external_compression_follows_the_real_detector_tap_and_bypass() {
    use studio_domain::SendTap;
    let (dir, mut c) = fixture(|i| input(i).map(|v| v * 0.1));
    let target = c.snapshot().document.tracks()[0].id();
    let wav = dir.0.join("detector.wav");
    let samples = (0..48000)
        .map(|i| input(i).map(|v| v * 6.))
        .collect::<Vec<_>>();
    studio_media::write_wav(&wav, 48000, &samples).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new().import_wav(&dir.0, &wav).unwrap(),
        name: "Commande".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let source = c.snapshot().document.tracks()[1].id();
    c.execute(EditCommand::SetTrackMix {
        track: source,
        gain: 0.,
        pan: 0.,
        muted: false,
    })
    .unwrap();
    let program = EffectProgram::Compressor {
        threshold_db: -24.,
        ratio: 6.,
        attack_ms: 1.,
        release_ms: 140.,
        makeup_db: 0.,
        lookahead_ms: 5.,
        mix: 1.,
    };
    c.execute(EditCommand::AddEffect {
        track: target,
        program,
    })
    .unwrap();
    let device = c.snapshot().document.track(target).unwrap().effects()[0];
    let route = |tap| EditCommand::SetSidechain {
        device,
        source: Some(source),
        gain: 1.,
        tap,
    };
    let read = |project: &ProjectController| {
        analyze(
            project.snapshot(),
            &dir.0,
            request(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap()
        .report
    };
    c.execute(route(SendTap::PreFader)).unwrap();
    let pre = read(&c);
    assert!(pre["tracks"][0]["signal"]["peak"].as_f64().unwrap() < -24.);
    let side = &pre["tracks"][0]["effects"][0]["sidechain"];
    assert_eq!(side["source"], "Commande");
    assert!((side["peak"].as_f64().unwrap() + 4.437).abs() < 0.02);
    assert!(pre["existingCompression"].as_f64().unwrap() > 0.7);
    c.execute(route(SendTap::PostFader)).unwrap();
    let post = read(&c);
    assert_eq!(post["tracks"][0]["effects"][0]["sidechain"]["silent"], true);
    assert_eq!(post["existingCompression"], 0.);
    c.execute(route(SendTap::PreFader)).unwrap();
    c.execute(EditCommand::SetEffect {
        device,
        program,
        bypassed: true,
    })
    .unwrap();
    let bypass = read(&c);
    assert_eq!(bypass["existingCompression"], 0.);
    assert_eq!(bypass["bypassed"], 1);
}

#[test]
fn multiband_eq_survives_undo_reopen_and_matches_master_input_sample_for_sample() {
    use studio_application::ProjectRepository;
    use studio_realtime_contracts::{EQ_BANDS, EqBand, EqShape};
    let (dir, mut c) = fixture(input);
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::ParametricEq {
            frequency_hz: 4000.,
            gain_db: 1.5,
            q: 0.707,
        },
    })
    .unwrap();
    let device = c.snapshot().document.tracks()[0].effects()[0];
    let mut bands = [None; EQ_BANDS];
    let mut bell = EqBand {
        shape: EqShape::Bell,
        frequency_hz: 4000.,
        gain_db: 1.5,
        q: 0.707,
        enabled: true,
    };
    bands[0] = Some(bell);
    bell.frequency_hz = 1000.;
    bell.gain_db = -6.;
    bands[6] = Some(bell);
    c.execute(EditCommand::SetEffect {
        device,
        program: EffectProgram::MultiEq { bands },
        bypassed: false,
    })
    .unwrap();
    assert_eq!(c.snapshot().document.version(), 15);
    assert!(c.undo());
    assert_eq!(c.snapshot().document.version(), 12);
    assert!(c.redo());
    let repo = DirectoryRepository::new();
    repo.save(&dir.0, c.snapshot()).unwrap();
    let snapshot = repo.load(&dir.0).unwrap();
    assert_eq!(snapshot, *c.snapshot());
    let cancel = AtomicBool::new(false);
    let path = dir.0.join("eq.wav");
    let format = RenderOptions {
        sample_rate: 48000,
        encoding: WavEncoding::Float32,
        ..Default::default()
    };
    render_at_rate(&snapshot, &dir.0, &path, 48000, &format, &cancel, |_, _| {}).unwrap();
    let wav = decode_wav(&path).unwrap();
    assert!(
        (0.045..0.06).contains(
            &wav.frames[12000..24000]
                .iter()
                .map(|s| s[0].abs())
                .fold(0., f32::max)
        )
    );
    let master = analyze(&snapshot, &dir.0, request(), &cancel, |_, _| {}).unwrap();
    assert!(master.preview.len() >= 48000);
    assert_eq!(master.preview.len(), wav.frames.len());
    for (sample, mix) in wav.frames.iter().zip(read_preview(&master.preview)) {
        assert_eq!(*sample, [mix[0], mix[1]]);
    }
}
