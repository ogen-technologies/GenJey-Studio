//! Real offline engine + container tests, not a second implementation of DSP.
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController};
use studio_domain::ProjectDocument;
use studio_graph_compiler::{RenderOptions, RenderTail, RenderWindow, render_with_options};
use studio_media::{Dither, WavEncoding};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch};

static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn setup() -> (Fixture, ProjectController) {
    let root = std::env::temp_dir().join(format!(
        "studio-render-options-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("original.wav");
    let samples: Vec<_> = (0..1600)
        .map(|i| {
            let value = if i == 0 {
                0.8
            } else {
                (i as f32 * 0.3).sin() * 0.1
            };
            [value, -value * 0.7]
        })
        .collect();
    studio_media::write_wav(&source, 8000, &samples).unwrap();
    let asset = DirectoryRepository::new()
        .import_wav(&root, &source)
        .unwrap();
    let mut controller =
        ProjectController::new(ProjectDocument::new("Fenêtre Delay + Reverb")).unwrap();
    controller
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Source".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let track = controller.snapshot().document.tracks()[0].id();
    for program in [
        EffectProgram::Delay {
            time_ms: 37.0,
            feedback: 0.6,
            mix: 0.5,
        },
        EffectProgram::Reverb {
            room_size: 0.6,
            damping: 0.4,
            mix: 0.45,
        },
    ] {
        controller
            .execute(EditCommand::AddEffect { track, program })
            .unwrap();
    }
    (Fixture(root), controller)
}
fn options() -> RenderOptions {
    RenderOptions {
        sample_rate: 8000,
        ..RenderOptions::default()
    }
}
fn filenames(f: &Fixture) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = std::fs::read_dir(&f.0)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn output_window_matches_full_mix_with_delay_reverb_and_seeded_dither() {
    let (f, c) = setup();
    for (encoding, dither) in [
        (WavEncoding::Pcm16, Dither::None),
        (WavEncoding::Pcm24, Dither::Tpdf { seed: 42 }),
        (WavEncoding::Float32, Dither::None),
    ] {
        let full_path = f.0.join(format!("full-{encoding:?}.wav"));
        let config = RenderOptions {
            encoding,
            dither,
            ..options()
        };
        let full = render_with_options(
            c.snapshot(),
            &f.0,
            &full_path,
            &config,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(full.encoding, encoding);
        assert_eq!(full.dither, dither);
        assert_eq!(full.start_frame, 0);
        let decoded = studio_media::decode_wav(&full_path).unwrap();
        let window = RenderWindow {
            start_frame: 983,
            end_frame: full.frames as u64 - 147,
        };
        assert!(
            decoded.frames[1600..]
                .iter()
                .flatten()
                .any(|v| v.abs() > 1e-5)
        );
        let path = f.0.join(format!("window-{encoding:?}.wav"));
        let mut progress = Vec::new();
        let receipt = render_with_options(
            c.snapshot(),
            &f.0,
            &path,
            &RenderOptions {
                window: Some(window),
                ..config
            },
            &AtomicBool::new(false),
            |done, total| progress.push((done, total)),
        )
        .unwrap();
        assert_eq!(receipt.start_frame, 983);
        assert_eq!(receipt.frames as u64, window.end_frame - window.start_frame);
        assert_eq!(receipt.sample_rate, 8000);
        assert_eq!(receipt.revision, c.snapshot().revision.0);
        let actual = studio_media::decode_wav(&path).unwrap();
        assert_eq!(
            actual.frames,
            decoded.frames[window.start_frame as usize..window.end_frame as usize],
            "encoding {encoding:?}"
        );
        if encoding == WavEncoding::Float32 {
            let before = filenames(&f);
            let preview = studio_graph_compiler::render_preview(
                c.snapshot(),
                &f.0,
                config.sample_rate,
                window,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(preview, actual.frames);
            assert!(
                studio_graph_compiler::render_preview(
                    c.snapshot(),
                    &f.0,
                    config.sample_rate,
                    window,
                    &AtomicBool::new(true),
                )
                .is_err()
            );
            assert_eq!(filenames(&f), before);
        }
        assert_eq!(progress.first(), Some(&(0, 0)));
        assert_eq!(progress.last(), Some(&(window.end_frame, window.end_frame)));
        assert!(progress.windows(2).all(|w| w[0].0 <= w[1].0));
        assert!(
            progress
                .iter()
                .any(|&(done, total)| total > 0 && done > 0 && done < window.start_frame)
        );
    }
}

#[test]
fn fixed_release_is_measured_from_musical_end_and_can_replace_natural_tail() {
    let (f, c) = setup();
    let plan = studio_graph_compiler::compile(c.snapshot(), &f.0, 8000, EngineEpoch(1)).unwrap();
    let musical_end = plan.musical_end_frame() as u64;
    let natural_end = plan.end_frame() as u64;
    assert!(natural_end > musical_end + 137);
    let limit = 60 * u64::from(options().sample_rate);
    assert!(
        RenderOptions {
            tail: RenderTail::FixedFrames(limit + 1),
            ..options()
        }
        .validate()
        .is_err()
    );
    for tail in [0, 137, natural_end - musical_end + 97, limit] {
        let path = f.0.join(format!("release-{tail}.wav"));
        let receipt = render_with_options(
            c.snapshot(),
            &f.0,
            &path,
            &RenderOptions {
                tail: RenderTail::FixedFrames(tail),
                ..options()
            },
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(receipt.frames as u64, musical_end + tail);
        assert_eq!(
            studio_media::decode_wav(&path).unwrap().frames.len(),
            receipt.frames
        );
    }
}

#[test]
fn invalid_and_ambiguous_options_never_create_output_or_temporary() {
    let (f, c) = setup();
    let before = filenames(&f);
    let invalid = [
        RenderOptions {
            sample_rate: 0,
            ..options()
        },
        RenderOptions {
            encoding: WavEncoding::Float32,
            dither: Dither::Tpdf { seed: 0 },
            ..options()
        },
        RenderOptions {
            window: Some(RenderWindow {
                start_frame: 10,
                end_frame: 10,
            }),
            ..options()
        },
        RenderOptions {
            window: Some(RenderWindow {
                start_frame: 11,
                end_frame: 10,
            }),
            ..options()
        },
        RenderOptions {
            window: Some(RenderWindow {
                start_frame: 0,
                end_frame: 100,
            }),
            tail: RenderTail::FixedFrames(0),
            ..options()
        },
        RenderOptions {
            window: Some(RenderWindow {
                start_frame: 0,
                end_frame: u64::MAX,
            }),
            ..options()
        },
        RenderOptions {
            tail: RenderTail::FixedFrames(u64::MAX),
            ..options()
        },
        RenderOptions {
            sample_rate: 192000,
            encoding: WavEncoding::Float32,
            window: Some(RenderWindow {
                start_frame: 0,
                end_frame: WavEncoding::Float32.max_frames() + 1,
            }),
            ..options()
        },
        RenderOptions {
            sample_rate: 192000,
            encoding: WavEncoding::Pcm24,
            window: Some(RenderWindow {
                start_frame: 0,
                end_frame: WavEncoding::Pcm24.max_frames() + 1,
            }),
            ..options()
        },
    ];
    for (index, config) in invalid.into_iter().enumerate() {
        let path = f.0.join(format!("invalid-{index}.wav"));
        assert!(
            render_with_options(
                c.snapshot(),
                &f.0,
                &path,
                &config,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err(),
            "config {config:?}"
        );
        assert!(!path.exists());
        assert_eq!(filenames(&f), before);
    }
}

#[test]
fn cancellation_during_discarded_prefix_removes_only_owned_temporary() {
    let (f, c) = setup();
    let before = filenames(&f);
    let original = studio_media::content_hash(&f.0.join("original.wav")).unwrap();
    let token = AtomicBool::new(false);
    let path = f.0.join("cancelled.wav");
    let config = RenderOptions {
        window: Some(RenderWindow {
            start_frame: 8192,
            end_frame: 9000,
        }),
        ..options()
    };
    let error = render_with_options(c.snapshot(), &f.0, &path, &config, &token, |done, total| {
        if total > 0 && done >= 512 {
            token.store(true, Ordering::Release);
        }
    })
    .unwrap_err();
    assert!(error.contains("annulée"), "{error}");
    assert!(!path.exists());
    assert_eq!(filenames(&f), before);
    assert_eq!(
        studio_media::content_hash(&f.0.join("original.wav")).unwrap(),
        original
    );
}

#[test]
fn configurable_export_preserves_existing_destination_and_commit_race() {
    for at_commit in [false, true] {
        let (f, c) = setup();
        let path = f.0.join("user.wav");
        if !at_commit {
            std::fs::write(&path, b"original user audio").unwrap();
        }
        let error = render_with_options(
            c.snapshot(),
            &f.0,
            &path,
            &RenderOptions {
                encoding: WavEncoding::Float32,
                ..options()
            },
            &AtomicBool::new(false),
            |done, total| {
                if at_commit && total > 0 && done == total {
                    std::fs::write(&path, b"original user audio").unwrap();
                }
            },
        );
        assert!(error.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original user audio");
        assert!(
            !filenames(&f)
                .iter()
                .any(|name| name.to_string_lossy().ends_with(".partial"))
        );
    }
}

#[test]
fn defaults_are_exactly_the_legacy_export_including_pcm16_rounding() {
    let (f, c) = setup();
    let old = f.0.join("legacy.wav");
    let new = f.0.join("default.wav");
    let legacy = studio_graph_compiler::render(c.snapshot(), &f.0, &old, 48000).unwrap();
    let configured = render_with_options(
        c.snapshot(),
        &f.0,
        &new,
        &RenderOptions::default(),
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(legacy.frames, configured.frames);
    assert_eq!(legacy.peak, configured.peak);
    assert_eq!(std::fs::read(old).unwrap(), std::fs::read(new).unwrap());
}

#[test]
fn converted_pcm_uses_file_frames_for_dither_tail_and_cancellation() {
    use studio_graph_compiler::render_at_rate;
    let (f, c) = setup();
    let config = RenderOptions {
        sample_rate: 44_100,
        encoding: WavEncoding::Pcm24,
        tail: RenderTail::FixedFrames(2_179),
        dither: Dither::Tpdf { seed: 754 },
        ..options()
    };
    let run = |name: &str, options: &RenderOptions, stop: bool| {
        let path = f.0.join(name);
        let cancel = AtomicBool::new(false);
        render_at_rate(
            c.snapshot(),
            &f.0,
            &path,
            8_000,
            options,
            &cancel,
            |n, total| {
                if stop && n > 0 && n < total {
                    cancel.store(true, Ordering::Release);
                }
            },
        )
    };
    assert_eq!(
        run("fixed.wav", &config, false).unwrap().frames,
        8_820 + 2_179
    );
    let slice = RenderOptions {
        window: Some(RenderWindow {
            start_frame: 6_193,
            end_frame: 10_115,
        }),
        tail: RenderTail::Natural,
        ..config
    };
    run("slice.wav", &slice, false).unwrap();
    let full = studio_media::decode_wav(&f.0.join("fixed.wav")).unwrap();
    let part = studio_media::decode_wav(&f.0.join("slice.wav")).unwrap();
    assert_eq!(part.frames, full.frames[6_193..10_115]);
    let before = filenames(&f);
    assert!(
        run("cancel.wav", &slice, true)
            .unwrap_err()
            .contains("annul")
    );
    assert_eq!(filenames(&f), before);
}
