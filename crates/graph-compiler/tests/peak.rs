//! Exercise the real DSP graph, the published WAV and the second pass.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController};
use studio_domain::ProjectDocument;
use studio_graph_compiler::{
    RenderOptions, RenderTail, RenderWindow, render_with_options, render_with_peak_ceiling,
};
use studio_media::{Dither, WavEncoding, decode_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup(gain: f32) -> (Fixture, ProjectController) {
    static ID: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "studio-peak-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    let f = Fixture(path);
    let source = f.0.join("original.wav");
    let mut frames = [[0.0, 0.0]; 1600];
    frames[173] = [0.25, -0.9375];
    frames[1409] = [-0.125, 0.0625];
    studio_media::write_wav(&source, 8000, &frames).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Crêtes stéréo")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new()
            .import_wav(&f.0, &source)
            .unwrap(),
        name: "Impulsions".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::SetTrackMix {
        track,
        gain,
        pan: 0.0,
        muted: false,
    })
    .unwrap();
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::Delay {
            time_ms: 50.0,
            feedback: 0.3,
            mix: 0.125,
        },
    })
    .unwrap();
    (f, c)
}

fn float_options() -> RenderOptions {
    RenderOptions {
        sample_rate: 8000,
        encoding: WavEncoding::Float32,
        ..RenderOptions::default()
    }
}

#[test]
fn peak_ceiling_attenuates_the_whole_stereo_mix_once_including_delays_and_tails() {
    let (f, c) = setup(4.0);
    let raw = f.0.join("raw.wav");
    let cancel = AtomicBool::new(false);
    let old = render_with_options(
        c.snapshot(),
        &f.0,
        &raw,
        &float_options(),
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(old.gain_db, 0.);
    assert!(old.peak > 1.);
    let input = decode_wav(&raw).unwrap().frames;
    assert_eq!(input[173][1], -old.peak);
    assert!(input[1809][0].abs() > 0.001);
    let target = 10_f64.powf(-1.0 / 20.);
    let factor = target / f64::from(old.peak);
    for (encoding, dither) in [
        (WavEncoding::Float32, Dither::None),
        (WavEncoding::Pcm16, Dither::Tpdf { seed: 345 }),
        (WavEncoding::Pcm24, Dither::Tpdf { seed: 27 }),
    ] {
        let path = f.0.join(format!("{encoding:?}.wav"));
        let mut progress = Vec::new();
        let receipt = render_with_peak_ceiling(
            c.snapshot(),
            &f.0,
            &path,
            &RenderOptions {
                encoding,
                dither,
                ..float_options()
            },
            &cancel,
            |done, total| progress.push((done, total)),
        )
        .unwrap();
        assert_eq!(receipt.frames, old.frames);
        assert_eq!(receipt.revision, old.revision);
        assert_eq!(receipt.encoding, encoding);
        assert_eq!(receipt.dither, dither);
        assert!(!receipt.clipped);
        assert!((f64::from(receipt.gain_db) - 20. * factor.log10()).abs() < 0.00001);
        assert!(f64::from(receipt.peak) <= target);
        assert!((f64::from(receipt.peak) - target).abs() < 1e-7);
        let total = 2 * old.frames as u64;
        assert_eq!(progress.first(), Some(&(0, 0)));
        assert_eq!(progress.last(), Some(&(total, total)));
        assert!(progress.contains(&(total / 2, total)));
        assert!(progress[1..].iter().all(|p| p.1 == total));
        assert!(progress.windows(2).all(|p| p[0].0 <= p[1].0));
        let result = decode_wav(&path).unwrap().frames;
        assert_eq!(result.len(), input.len());
        // TPDF contributes less than one LSB before rounding (half an LSB).
        let tolerance = match encoding {
            WavEncoding::Float32 => 1e-7,
            _ => 1.5 / 2_f64.powi(i32::from(encoding.bits_per_sample()) - 1) + 1e-7,
        };
        for (&before, &after) in input.iter().flatten().zip(result.iter().flatten()) {
            assert!((f64::from(before) * factor - f64::from(after)).abs() <= tolerance);
        }
    }
}

#[test]
fn peak_window_excludes_hot_prefix_but_preserves_its_echo_and_dither_position() {
    let (f, c) = setup(4.);
    let cancel = AtomicBool::new(false);
    let full = f.0.join("full.wav");
    let cfg = RenderOptions {
        encoding: WavEncoding::Pcm24,
        dither: Dither::Tpdf { seed: 5 },
        ..float_options()
    };
    let original =
        render_with_options(c.snapshot(), &f.0, &full, &cfg, &cancel, |_, _| {}).unwrap();
    assert!(original.clipped);
    let window = RenderWindow {
        start_frame: 319,
        end_frame: 1155,
    };
    let path = f.0.join("slice.wav");
    let result = render_with_peak_ceiling(
        c.snapshot(),
        &f.0,
        &path,
        &RenderOptions {
            window: Some(window),
            ..cfg
        },
        &cancel,
        |_, total| assert!(total == 0 || total == 2 * window.end_frame),
    )
    .unwrap();
    assert_eq!(result.start_frame, 319);
    assert_eq!(result.gain_db, 0.);
    assert!(!result.clipped && result.peak > 0.1);
    let expected = decode_wav(&full).unwrap().frames;
    assert!(expected[573][1] < -0.1);
    assert_eq!(decode_wav(&path).unwrap().frames, expected[319..1155]);
}

#[test]
fn peak_protection_never_boosts_silence_or_quiet_audio_with_fixed_release() {
    for gain in [0., 0.25] {
        let (f, c) = setup(gain);
        let cancel = AtomicBool::new(false);
        let old = f.0.join("original-mix.wav");
        let new = f.0.join("protected-mix.wav");
        let cfg = RenderOptions {
            tail: RenderTail::FixedFrames(329),
            ..float_options()
        };
        let normal =
            render_with_options(c.snapshot(), &f.0, &old, &cfg, &cancel, |_, _| {}).unwrap();
        let protected =
            render_with_peak_ceiling(c.snapshot(), &f.0, &new, &cfg, &cancel, |_, _| {}).unwrap();
        assert_eq!(protected.frames, 1929);
        assert_eq!(protected.peak, normal.peak);
        assert_eq!(protected.peak == 0., gain == 0.);
        assert_eq!(protected.gain_db, 0.);
        assert_eq!(fs::read(old).unwrap(), fs::read(new).unwrap());
    }
}

#[test]
fn peak_cancel_during_either_pass_and_destination_race_never_publish() {
    let (f, c) = setup(4.);
    let path = f.0.join("protected.wav");
    let config = RenderOptions {
        window: Some(RenderWindow {
            start_frame: 205,
            end_frame: 1002,
        }),
        ..float_options()
    };
    let count = || fs::read_dir(&f.0).unwrap().count();
    let before = count();
    for at in [0, 256, 1002, 1258, 2004] {
        let cancel = AtomicBool::new(false);
        let error =
            render_with_peak_ceiling(c.snapshot(), &f.0, &path, &config, &cancel, |done, _| {
                if done == at {
                    cancel.store(true, Ordering::Release);
                }
            })
            .unwrap_err();
        assert!(error.contains("annulée"), "{error}");
        assert!(!path.exists());
        assert_eq!(count(), before);
    }
    let cancel = AtomicBool::new(false);
    let invalid = RenderOptions {
        window: Some(RenderWindow {
            start_frame: 0,
            end_frame: u64::MAX,
        }),
        ..config
    };
    assert!(
        render_with_peak_ceiling(
            c.snapshot(),
            &f.0,
            &path,
            &invalid,
            &cancel,
            |_, _| panic!()
        )
        .is_err()
    );
    assert_eq!(count(), before);
    for protected in [false, true] {
        let path = f.0.join(format!("collision-{protected}.wav"));
        let before = count();
        let render = if protected {
            render_with_peak_ceiling
        } else {
            render_with_options
        };
        let result = render(
            c.snapshot(),
            &f.0,
            &path,
            &config,
            &cancel,
            |done, total| {
                if total > 0 && done == total {
                    fs::write(&path, b"existing").unwrap();
                }
            },
        );
        assert!(result.is_err());
        assert!(
            render_with_peak_ceiling(c.snapshot(), &f.0, &path, &config, &cancel, |_, _| panic!())
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), b"existing");
        assert_eq!(count(), before + 1);
    }
}

#[test]
fn displaced_mix_temporaries_never_publish_or_remove_the_replacement() {
    for protected in [false, true] {
        for symlink in [false, true] {
            for cancelled in [false, true] {
                let (fixture, controller) = setup(4.);
                let dir = &fixture.0;
                let output = dir.join("mix.wav");
                let moved = dir.join("moved.partial");
                let cancel = AtomicBool::new(false);
                let mut replaced = None;
                let substitute = |done: u64, _total: u64| {
                    if done == 0 || replaced.is_some() {
                        return;
                    }
                    let temp = fs::read_dir(dir)
                        .unwrap()
                        .map(|entry| entry.unwrap().path())
                        .find(|path| path.extension().is_some_and(|ext| ext == "partial"))
                        .expect("staged mix");
                    fs::rename(&temp, &moved).unwrap();
                    if symlink {
                        // metadata() would mistakenly match the staged inode.
                        std::os::unix::fs::symlink(&moved, &temp).unwrap();
                    } else {
                        fs::write(&temp, b"other writer").unwrap();
                    }
                    replaced = Some(temp);
                    cancel.store(cancelled, Ordering::Release);
                };
                let render = if protected {
                    render_with_peak_ceiling
                } else {
                    render_with_options
                };
                let error = render(
                    controller.snapshot(),
                    dir,
                    &output,
                    &float_options(),
                    &cancel,
                    substitute,
                )
                .unwrap_err();
                let temp = replaced.unwrap();
                assert!(
                    error.contains(if cancelled { "annulée" } else { "remplacé" }),
                    "{error}"
                );
                assert!(fs::symlink_metadata(&output).is_err());
                assert!(moved.is_file());
                if symlink {
                    assert_eq!(fs::read_link(temp).unwrap(), moved);
                } else {
                    assert_eq!(fs::read(temp).unwrap(), b"other writer");
                }
            }
        }
    }
}

#[test]
fn ceiling_measures_the_converted_window_and_preserves_a_single_stereo_gain() {
    let (f, c) = setup(4.0);
    let cancel = AtomicBool::new(false);
    let config = RenderOptions {
        sample_rate: 44_100,
        window: Some(RenderWindow {
            start_frame: 9,
            end_frame: 14983,
        }),
        ..float_options()
    };
    let raw = f.0.join("converted.wav");
    let bounded = f.0.join("bounded.wav");
    let original = studio_graph_compiler::render_at_rate(
        c.snapshot(),
        &f.0,
        &raw,
        8000,
        &config,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    let mut progress = Vec::new();
    let result = studio_graph_compiler::render_with_peak_ceiling_at_rate(
        c.snapshot(),
        &f.0,
        &bounded,
        8000,
        &config,
        &cancel,
        |n, total| progress.push((n, total)),
    )
    .unwrap();
    assert_eq!(progress.last(), Some(&(2 * 14983, 2 * 14983)));
    assert!(original.peak > 1. && result.gain_db < 0.);
    assert!((result.peak - 0.891_250_9).abs() < 1e-6);
    let factor = result.peak / original.peak;
    let a = decode_wav(&raw).unwrap();
    let b = decode_wav(&bounded).unwrap();
    assert_eq!(a.frames.len(), b.frames.len());
    for (x, y) in a.frames.iter().flatten().zip(b.frames.iter().flatten()) {
        assert!((x * factor - y).abs() < 1e-6);
    }
}
