//! Exercise the real DSP graph, WAV writer and atomic directory publication.
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, GroupRouting, ParameterAddress, ProjectDocument,
    ProjectSnapshot, SendTap, TrackControlParameter, TrackId,
};
use studio_graph_compiler::{
    RenderOptions, RenderTail, RenderWindow, render_stems, render_with_options, stem_count,
};
use studio_media::{Dither, WavEncoding, decode_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, ProjectRevision};

const RATE: u32 = 8_000;
const LENGTH: usize = 2_403;
static ID: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    dir: PathBuf,
    snapshot: ProjectSnapshot,
    key: TrackId,
    group: TrackId,
    bus: TrackId,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn fixture() -> Fixture {
    let dir = std::env::temp_dir().join(format!(
        "studio-stems-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed),
    ));
    fs::create_dir(&dir).unwrap();
    let mut d = ProjectDocument::new("Somme au master");
    let repo = DirectoryRepository::new();
    let mut ids = Vec::new();
    for (i, name) in ["../Clé \"A\" / B", "Signal", "Signal"].iter().enumerate() {
        let samples: Vec<_> = (0..LENGTH)
            .map(|n| {
                let x = match i {
                    0 => {
                        if n % 601 < 230 {
                            0.875
                        } else {
                            0.0
                        }
                    }
                    1 => 0.25,
                    _ => {
                        if n % 13 == 0 {
                            -0.3
                        } else {
                            0.02
                        }
                    }
                };
                [x, -x * 0.625]
            })
            .collect();
        let source = dir.join(format!("signal-{i}.wav"));
        studio_media::write_wav(&source, RATE, &samples).unwrap();
        let asset = repo.import_wav(&dir, &source).unwrap();
        let clip = d
            .import_audio(asset, (*name).into(), BeatTime::ZERO)
            .unwrap();
        ids.push(d.placement(clip).unwrap().track());
    }
    let key = ids[0];
    let target = ids[1];
    let compressor = d
        .add_effect(
            target,
            EffectProgram::Compressor {
                threshold_db: -26.0,
                ratio: 6.0,
                attack_ms: 1.0,
                release_ms: 65.0,
                makeup_db: 0.0,
                lookahead_ms: 5.0,
                mix: 1.0,
            },
        )
        .unwrap();
    d.set_sidechain(compressor, Some(key), 0.8, SendTap::PreFader)
        .unwrap();
    d.set_automation(
        ParameterAddress::TrackControl {
            track: key,
            parameter: TrackControlParameter::Gain,
        },
        true,
        AutomationInterpolation::Linear,
        vec![
            AutomationPointInput {
                id: None,
                position: BeatTime::ZERO,
                value: 3.0,
            },
            AutomationPointInput {
                id: None,
                position: BeatTime::from_frames(1_701, RATE, 120_000),
                value: 0.35,
            },
        ],
    )
    .unwrap();
    let group = d
        .create_track_group(
            "Groupe".into(),
            vec![target, ids[2]],
            GroupRouting::RouteMemberMains { group_output: None },
        )
        .unwrap();
    d.set_track_mix(group, 0.83, -0.4, false).unwrap();
    let bus = d.create_bus_track("Retour partagé".into()).unwrap();
    d.add_send(key, bus, 0.3, SendTap::PreFader).unwrap();
    d.add_send(target, bus, 0.5, SendTap::PostFader).unwrap();
    d.add_effect(
        bus,
        EffectProgram::Delay {
            time_ms: 37.0,
            feedback: 0.35,
            mix: 1.0,
        },
    )
    .unwrap();
    d.validate().unwrap();
    Fixture {
        dir,
        snapshot: ProjectSnapshot {
            revision: ProjectRevision(17),
            document: d,
        },
        key,
        group,
        bus,
    }
}

fn options() -> RenderOptions {
    RenderOptions {
        sample_rate: RATE,
        encoding: WavEncoding::Pcm24,
        dither: Dither::Tpdf { seed: 33 },
        ..RenderOptions::default()
    }
}

fn reference(f: &Fixture, options: RenderOptions) -> Vec<[f32; 2]> {
    let path = f.dir.join("mix.wav");
    let receipt = render_with_options(
        &f.snapshot,
        &f.dir,
        &path,
        &RenderOptions {
            encoding: WavEncoding::Float32,
            dither: Dither::None,
            ..options
        },
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap();
    let signal = decode_wav(&path).unwrap().frames;
    assert_eq!(signal.len(), receipt.frames);
    signal
}

fn names(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    files.sort();
    files
}

/// All comparisons use exact float samples. No normalization or tolerance.
fn check_bundle(
    f: &Fixture,
    label: &str,
    config: RenderOptions,
    expected: &[TrackId],
) -> Vec<[f32; 2]> {
    let output = f.dir.join(label);
    let mut progress = Vec::new();
    let count = render_stems(
        &f.snapshot,
        &f.dir,
        &output,
        &config,
        &AtomicBool::new(false),
        |done, total| {
            assert!(!output.exists());
            progress.push((done, total));
        },
    )
    .unwrap();
    assert_eq!(count, stem_count(&f.snapshot.document));
    assert_eq!(count, expected.len());
    assert_eq!(names(&output).len(), count + 1);
    assert_eq!(
        fs::metadata(&output).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let index: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("stems.json")).unwrap()).unwrap();
    assert_eq!(index["sample_rate"], RATE);
    assert_eq!(index["encoding"], "float32");
    assert_eq!(index["dither"], false);
    assert_eq!(index["revision"], "17");
    let start = index["start_frame"].as_u64().unwrap();
    let end = index["end_frame"].as_u64().unwrap();
    assert_eq!(start, config.window.map_or(0, |w| w.start_frame));
    assert_eq!(progress.first(), Some(&(0, 0)));
    assert_eq!(progress.last(), Some(&(end, end)));
    assert_eq!(progress.len() as u64, 2 + end.div_ceil(256));
    let mut sum = vec![[0.0; 2]; (end - start) as usize];
    let stems = index["stems"].as_array().unwrap();
    assert_eq!(stems.len(), count);
    for (entry, id) in stems.iter().zip(expected) {
        assert_eq!(entry["id"], id.get().to_string());
        assert_eq!(
            entry["name"],
            f.snapshot.document.track(*id).unwrap().name()
        );
        let file = entry["file"].as_str().unwrap();
        assert_eq!(Path::new(file).components().count(), 1);
        assert!(file.is_ascii() && file.ends_with(".wav") && !file.contains(".."));
        let path = output.join(file);
        assert_eq!(fs::metadata(&path).unwrap().len(), (end - start) * 8 + 68);
        let stem = decode_wav(&path).unwrap();
        assert_eq!(
            (stem.sample_rate, stem.channels, stem.frames.len()),
            (RATE, 2, sum.len())
        );
        assert!(stem.frames.iter().flatten().any(|x| *x != 0.0));
        if *id == f.key && start == 0 {
            // 5 ms compressor on the other route delays this direct track too.
            assert!(stem.frames[..40].iter().flatten().all(|x| *x == 0.0));
            assert!(stem.frames[40][0] > 1.0);
            assert!(stem.frames[40][0] > stem.frames[641][0]);
        }
        for (sum, frame) in sum.iter_mut().zip(stem.frames) {
            sum[0] += frame[0];
            sum[1] += frame[1];
        }
    }
    sum
}

#[test]
fn sum_matches_master_with_group_shared_return_detector_automation_pdc_range_and_release() {
    let f = fixture();
    let expected = [f.key, f.group, f.bus];
    let mix = reference(&f, options());
    assert!(mix[LENGTH..].iter().flatten().any(|x| x.abs() > 0.001));
    assert_eq!(check_bundle(&f, "full", options(), &expected), mix);
    let fixed = RenderOptions {
        tail: RenderTail::FixedFrames(137),
        ..options()
    };
    assert_eq!(
        check_bundle(&f, "fixed", fixed, &expected),
        mix[..LENGTH + 137]
    );
    let window = RenderOptions {
        window: Some(RenderWindow {
            start_frame: 711,
            end_frame: 2_677,
        }),
        ..options()
    };
    assert_eq!(
        check_bundle(&f, "window", window, &expected),
        mix[711..2_677]
    );
}

#[test]
fn solo_keeps_detector_and_shared_return_but_excludes_inactive_mains() {
    let mut f = fixture();
    let target = f.snapshot.document.track_group_descendants(f.group)[0];
    f.snapshot.document.set_track_solo(target, true).unwrap();
    let mix = reference(&f, options());
    assert_eq!(check_bundle(&f, "solo", options(), &[f.group, f.bus]), mix);
    f.snapshot
        .document
        .set_track_mix(f.group, 1.0, 0.0, true)
        .unwrap();
    assert_eq!(stem_count(&f.snapshot.document), 1);
    f.snapshot
        .document
        .set_track_mix(f.bus, 1.0, 0.0, true)
        .unwrap();
    assert_eq!(stem_count(&f.snapshot.document), 0);
    let before = names(&f.dir);
    assert!(
        render_stems(
            &f.snapshot,
            &f.dir,
            &f.dir.join("empty"),
            &options(),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .is_err()
    );
    assert_eq!(names(&f.dir), before);
}

#[test]
fn cancellation_before_preparation_during_prefix_or_at_completion_leaves_no_temporary() {
    let f = fixture();
    let mine = f.dir.join(".studio-stems-user.partial");
    fs::create_dir(&mine).unwrap();
    fs::write(mine.join("keep"), b"original").unwrap();
    let before = names(&f.dir);
    let config = RenderOptions {
        window: Some(RenderWindow {
            start_frame: 1_003,
            end_frame: 2_025,
        }),
        ..options()
    };
    for at in [0, 256, 1_536, 2_025] {
        let cancel = AtomicBool::new(at == 0);
        let error = render_stems(
            &f.snapshot,
            &f.dir,
            &f.dir.join("cancelled"),
            &config,
            &cancel,
            |done, _| {
                if done == at {
                    cancel.store(true, Ordering::Release);
                }
            },
        )
        .unwrap_err();
        assert!(error.contains("annul"), "{error}");
        assert_eq!(names(&f.dir), before);
        assert_eq!(fs::read(mine.join("keep")).unwrap(), b"original");
    }
}

#[test]
fn collisions_including_late_empty_directory_and_symlink_are_never_overwritten() {
    let f = fixture();
    let cancel = AtomicBool::new(false);
    let file = f.dir.join("user");
    fs::write(&file, b"existing").unwrap();
    let existing = f.dir.join("empty");
    fs::create_dir(&existing).unwrap();
    let dangling = f.dir.join("link");
    symlink(f.dir.join("missing"), &dangling).unwrap();
    let link = f.dir.join("parent");
    symlink(&existing, &link).unwrap();
    let before = names(&f.dir);
    for output in [
        file.clone(),
        existing.clone(),
        dangling,
        link.join("child"),
        f.dir.join("empty/../child"),
    ] {
        assert!(
            render_stems(&f.snapshot, &f.dir, &output, &options(), &cancel, |_, _| {}).is_err()
        );
    }
    assert_eq!(names(&f.dir), before);
    assert_eq!(fs::read(&file).unwrap(), b"existing");
    assert!(names(&existing).is_empty());
    let late = f.dir.join("late");
    let result = render_stems(
        &f.snapshot,
        &f.dir,
        &late,
        &options(),
        &cancel,
        |done, total| {
            if done == total && total > 0 {
                fs::create_dir(&late).unwrap();
            }
        },
    );
    assert!(result.is_err());
    assert!(names(&late).is_empty());
    assert_eq!(names(&f.dir).len(), before.len() + 1);
}

#[test]
fn converted_bus_return_and_detector_sum_to_the_same_converted_master() {
    let f = fixture();
    let config = RenderOptions {
        sample_rate: 11_025,
        encoding: WavEncoding::Float32,
        dither: Dither::None,
        window: Some(RenderWindow {
            start_frame: 19,
            end_frame: 5401,
        }),
        ..options()
    };
    let cancel = false.into();
    let mix = f.dir.join("converted.wav");
    let stems = f.dir.join("converted");
    studio_graph_compiler::render_at_rate(
        &f.snapshot,
        &f.dir,
        &mix,
        RATE,
        &config,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    let count = studio_graph_compiler::render_stems_at_rate(
        &f.snapshot,
        &f.dir,
        &stems,
        RATE,
        &config,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(count, 3);
    let delivered = decode_wav(&mix).unwrap();
    let mut sum = vec![[0.; 2]; delivered.frames.len()];
    let index: serde_json::Value =
        serde_json::from_slice(&fs::read(stems.join("stems.json")).unwrap()).unwrap();
    assert_eq!(index["sample_rate"], config.sample_rate);
    assert_eq!(index["mix_rate"], RATE);
    for stem in index["stems"].as_array().unwrap() {
        let wav = decode_wav(&stems.join(stem["file"].as_str().unwrap())).unwrap();
        assert_eq!(wav.frames.len(), sum.len());
        for (frame, x) in sum.iter_mut().zip(wav.frames) {
            frame[0] += x[0];
            frame[1] += x[1];
        }
    }
    for (a, b) in sum.iter().flatten().zip(delivered.frames.iter().flatten()) {
        assert!((a - b).abs() < 1e-6);
    }
}
