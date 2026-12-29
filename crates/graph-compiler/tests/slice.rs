use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_audio_engine::{AudioEngine, RenderPlan};
use studio_domain::{AssetId, MediaAsset, ProjectDocument, ProjectSnapshot};
use studio_media::{content_hash, write_wav};
use studio_realtime_contracts::{
    BeatTime, EngineEpoch, ProjectRevision, SourceFrame, TICKS_PER_BEAT,
};
static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture(rate: u32) -> (Fixture, ProjectDocument) {
    fixture_with_length(rate, rate)
}
fn fixture_with_length(rate: u32, length: u32) -> (Fixture, ProjectDocument) {
    let p = std::env::temp_dir().join(format!(
        "studio-slice-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&p).unwrap();
    std::fs::create_dir(p.join("media")).unwrap();
    let path = p.join("original.wav");
    let frames: Vec<_> = (0..length)
        .map(|i| {
            let v = ((i * 17 % 997) as f32 / 997.0 - 0.5) * 0.8;
            [v, -v]
        })
        .collect();
    write_wav(&path, rate, &frames).unwrap();
    let hash = content_hash(&path).unwrap();
    let relative = format!("media/{hash}.wav");
    std::fs::copy(path, p.join(&relative)).unwrap();
    let asset = MediaAsset::new(
        AssetId::new(0),
        hash,
        relative,
        rate,
        2,
        SourceFrame(u64::from(length)),
    )
    .unwrap();
    let mut d = ProjectDocument::new("Fixture");
    d.set_tempo(137125).unwrap();
    d.import_audio(asset, "Audio".into(), BeatTime::ZERO)
        .unwrap();
    (Fixture(p), d)
}
fn rendered(fixture: &Fixture, document: &ProjectDocument, rate: u32) -> Vec<[f32; 2]> {
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(1),
        document: document.clone(),
    };
    signal(studio_graph_compiler::compile(&snapshot, &fixture.0, rate, EngineEpoch(1)).unwrap())
}
fn signal(plan: RenderPlan) -> Vec<[f32; 2]> {
    let end = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut result = Vec::new();
    let mut l = [0.; 137];
    let mut r = [0.; 137];
    while result.len() < end {
        let n = (end - result.len()).min(137);
        engine.process(&mut l[..n], &mut r[..n]);
        result.extend((0..n).map(|i| [l[i], r[i]]));
    }
    result
}
#[test]
fn consecutive_splits_keep_the_exact_resampling_phase() {
    for src in [8000, 44100, 48000] {
        let (f, d) = fixture(src);
        for engine_rate in [44100, 48000, 192000] {
            for start in [17, TICKS_PER_BEAT / 4, TICKS_PER_BEAT / 2] {
                let mut before = d.clone();
                let id = before.clips()[0].id();
                before.move_clip(id, BeatTime::from_ticks(start)).unwrap();
                let snap = ProjectSnapshot {
                    revision: ProjectRevision(0),
                    document: before.clone(),
                };
                let expected = signal(
                    studio_graph_compiler::compile(&snap, &f.0, engine_rate, EngineEpoch(1))
                        .unwrap(),
                );
                let right = before
                    .split_clip(id, BeatTime::from_ticks(TICKS_PER_BEAT / 4))
                    .unwrap();
                before
                    .split_clip(right, BeatTime::from_ticks(TICKS_PER_BEAT / 8))
                    .unwrap();
                before.validate().unwrap();
                let snap = ProjectSnapshot {
                    revision: ProjectRevision(1),
                    document: before,
                };
                let actual = signal(
                    studio_graph_compiler::compile(&snap, &f.0, engine_rate, EngineEpoch(1))
                        .unwrap(),
                );
                assert_eq!(
                    expected, actual,
                    "source {src}, engine {engine_rate}, start {start}"
                );
            }
        }
    }
}

#[test]
fn cropped_moved_and_recut_audio_is_sample_exact_in_both_directions() {
    for (source, output, frames, cut) in [
        (8_000, 44_100, 8_000, 40),
        (44_100, 48_000, 44_100, 130),
        (48_000, 44_100, 48_000, 80),
        (44_100, 192_000, 7_217, 89),
        (192_000, 8_000, 4_097, 164),
        (48_000, 48_000, 4_787, 7),
    ] {
        let (f, initial) = fixture_with_length(source, frames);
        let id = initial.clips()[0].id();
        let at = |n| BeatTime::from_frames(n, source, 137_125);
        for reverse in [false, true] {
            let mut trimmed = initial.clone();
            trimmed.set_clip_properties(id, 0.7, reverse).unwrap();
            trimmed.trim_clip(id, at(cut), at(17)).unwrap();
            trimmed.set_fades(id, at(31), at(73)).unwrap();
            // Project zero is especially sensitive to re-rounding the cropped
            // source origin when compiling the second piece.
            for start in [0, 17, TICKS_PER_BEAT / 4 + 21] {
                let mut d = trimmed.clone();
                d.move_clip(id, BeatTime::from_ticks(start)).unwrap();
                let before = rendered(&f, &d, output);
                let mut right = id;
                for interval in [137, 277, 311, 457] {
                    right = d.split_clip(right, at(interval)).unwrap();
                }
                d.split_clip(id, at(53)).unwrap();
                let after = rendered(&f, &d, output);
                assert_eq!(after.len(), before.len());
                assert_eq!(
                    before.iter().zip(&after).position(|(a, b)| a != b),
                    None,
                    "first changed frame, {source} → {output}, reverse={reverse}, start={start}"
                );
            }
        }
    }
}

#[test]
fn cutting_at_both_fade_boundaries_preserves_the_exact_envelope() {
    // At 8 → 44.1 kHz, the last 40 source frames cover 220 output
    // frames whereas rounding the duration in isolation yields 221.
    let (f, initial) = fixture(8_000);
    let at = |n| BeatTime::from_frames(n, 8_000, 137_125);
    for reverse in [false, true] {
        let mut d = initial.clone();
        let id = d.clips()[0].id();
        d.set_clip_properties(id, 0.8, reverse).unwrap();
        d.set_fades(id, at(40), at(40)).unwrap();
        let before = rendered(&f, &d, 44_100);
        d.split_clip(id, at(7_960)).unwrap();
        d.split_clip(id, at(40)).unwrap();
        let after = rendered(&f, &d, 44_100);
        assert_eq!(after.len(), before.len());
        assert_eq!(before.iter().zip(&after).position(|(a, b)| a != b), None);
    }
}

#[test]
fn a_reverse_slice_with_no_output_frames_is_rejected_before_playback() {
    let (f, mut document) = fixture_with_length(192_000, 480);
    let id = document.clips()[0].id();
    document.set_clip_properties(id, 1.0, true).unwrap();
    document
        .split_clip(id, BeatTime::from_frames(1, 192_000, 137_125))
        .unwrap();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(1),
        document,
    };
    let reason =
        studio_graph_compiler::compile(&snapshot, &f.0, 8_000, EngineEpoch(1)).unwrap_err();
    assert!(reason.contains("trame"), "{reason}");
}

#[test]
fn reverse_trims_and_export_follow_the_absolute_source_raster() {
    for (source, output, frames) in [
        (8_000, 44_100, 8_000),
        (44_100, 48_000, 5_005),
        (48_000, 8_000, 6_017),
    ] {
        let (f, mut d) = fixture_with_length(source, frames);
        let id = d.clips()[0].id();
        let start = BeatTime::from_ticks(37);
        let at = |n| BeatTime::from_frames(n, source, 137_125);
        d.move_clip(id, start).unwrap();
        d.set_clip_properties(id, 1.0, true).unwrap();
        d.trim_clip(id, at(13), at(17)).unwrap();
        d.trim_clip(id, at(27), at(73)).unwrap();
        // Independent oracle: resample the complete immutable file once,
        // project both source endpoints and reverse the resulting sub-slice.
        let source_path = f.0.join(d.assets()[0].relative_path());
        let audio = studio_media::decode_wav(&source_path).unwrap();
        let all = studio_media::resample_linear(&audio, output);
        let map = |n: u32| {
            ((u64::from(n) * u64::from(output) + u64::from(source / 2)) / u64::from(source))
                as usize
        };
        let high = map(frames - 40);
        let origin = BeatTime::from_ticks(start.ticks() + at(i64::from(frames)).ticks());
        let onset = origin.to_frames(output, 137_125) as usize - high;
        let mut expected = vec![[0.0; 2]; onset];
        expected.extend(all[map(90)..high].iter().rev().copied());
        let end = expected
            .len()
            .max(d.end().to_frames(output, 137_125) as usize);
        expected.resize(end, [0.0; 2]);
        let unsplit = rendered(&f, &d, output);
        assert_eq!(unsplit.len(), expected.len());
        assert_eq!(
            unsplit.iter().zip(&expected).position(|(a, b)| a != b),
            None
        );
        let right = d.split_clip(id, at(101)).unwrap();
        d.split_clip(right, at(127)).unwrap();
        let snapshot = ProjectSnapshot {
            revision: ProjectRevision(2),
            document: d,
        };
        let out = f.0.join("reverse.wav");
        let reference = f.0.join("reference.wav");
        write_wav(&reference, output, &expected).unwrap();
        studio_graph_compiler::render(&snapshot, &f.0, &out, output).unwrap();
        assert_eq!(
            std::fs::read(out).unwrap(),
            std::fs::read(reference).unwrap()
        );
        assert_eq!(
            content_hash(&source_path).unwrap(),
            snapshot.document.assets()[0].hash()
        );
    }
}
#[test]
fn cropped_audio_keeps_every_local_sample_when_moved_or_transferred_to_launcher() {
    use studio_realtime_contracts::{LaunchQuantization, PlaybackAction, PlaybackRequest};
    for source_rate in [8000, 44100, 48000] {
        let (fixture, mut document) = fixture(source_rate);
        let clip = document.clips()[0].id();
        document
            .trim_clip(
                clip,
                BeatTime::from_frames(3, source_rate, 137125),
                BeatTime::from_frames(37, source_rate, 137125),
            )
            .unwrap();
        document.move_clip(clip, BeatTime::ZERO).unwrap();
        document.set_clip_properties(clip, 0.65, true).unwrap();
        document
            .set_fades(
                clip,
                BeatTime::from_frames(7, source_rate, 137125),
                BeatTime::from_frames(11, source_rate, 137125),
            )
            .unwrap();
        for rate in [44100, 48000, 192000] {
            let compile = |d: &ProjectDocument| {
                studio_graph_compiler::compile(
                    &ProjectSnapshot {
                        revision: ProjectRevision(3),
                        document: d.clone(),
                    },
                    &fixture.0,
                    rate,
                    EngineEpoch(1),
                )
                .unwrap()
            };
            let map = |n: u64| {
                ((n * u64::from(rate) + u64::from(source_rate / 2)) / u64::from(source_rate))
                    as usize
            };
            let length = map(u64::from(source_rate) - 37) - map(3);
            let expected = signal(compile(&document))[..length].to_vec();
            assert!(expected.iter().flatten().any(|v| v.abs() > 0.01));
            for start in [
                TICKS_PER_BEAT,
                TICKS_PER_BEAT / 4 + 21,
                TICKS_PER_BEAT * 3 / 2 + 17,
            ] {
                let mut moved = document.clone();
                moved.move_clip(clip, BeatTime::from_ticks(start)).unwrap();
                let actual = signal(compile(&moved));
                let nominal = BeatTime::from_ticks(start).to_frames(rate, 137125) as usize;
                // Destination raster may round by one frame; the complete local
                // waveform, including reverse and both fades, stays bit exact.
                assert!(
                    (nominal.saturating_sub(1)..=nominal + 1).any(|first| {
                        actual.get(first..first + length) == Some(expected.as_slice())
                            && actual[..first].iter().flatten().all(|v| *v == 0.0)
                            && actual[first + length..].iter().flatten().all(|v| *v == 0.0)
                    }),
                    "source{source_rate}, engine{rate}, start{start}"
                );
            }
            let mut local = document.clone();
            let track = local.placement(clip).unwrap().track();
            let scene = local
                .create_scene("Local".into(), LaunchQuantization::Immediate)
                .unwrap();
            let slot = local.move_clip_to_launcher(clip, scene).unwrap();
            let mut engine = AudioEngine::new(compile(&local));
            engine.play(true);
            let request = PlaybackRequest::new(
                1,
                engine.playback_scope(),
                PlaybackAction::Launch {
                    track: track.get(),
                    slot: slot.get(),
                    clip: clip.get(),
                },
                LaunchQuantization::Immediate,
            )
            .unwrap();
            engine.request_playback(request).unwrap();
            let mut actual = Vec::with_capacity(length);
            let mut left = [0.0; 137];
            let mut right = [0.0; 137];
            while actual.len() < length {
                let n = (length - actual.len()).min(137);
                engine.process(&mut left[..n], &mut right[..n]);
                actual.extend((0..n).map(|i| [left[i], right[i]]));
            }
            assert_eq!(
                actual, expected,
                "launcher source{source_rate}, engine{rate}"
            );
            assert!(engine.try_playback_ack().unwrap().result.is_ok());
        }
    }
}
#[test]
fn render_does_not_replace_existing_audio() {
    let (f, d) = fixture(48000);
    let snap = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: d,
    };
    let output = f.0.join("out.wav");
    std::fs::write(&output, b"user audio").unwrap();
    assert!(studio_graph_compiler::render(&snap, &f.0, &output, 48000).is_err());
    assert_eq!(std::fs::read(output).unwrap(), b"user audio");
}
#[test]
fn offline_engine_is_independent_from_live_transport() {
    let (f, d) = fixture(48000);
    let snap = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: d,
    };
    let mut live = AudioEngine::new(
        studio_graph_compiler::compile(&snap, &f.0, 48000, EngineEpoch(1)).unwrap(),
    );
    live.play(true);
    live.seek(studio_realtime_contracts::TransportPosition(137));
    let mut l = [0.; 64];
    let mut r = [0.; 64];
    live.process(&mut l, &mut r);
    let position = live.position();
    studio_graph_compiler::render(&snap, &f.0, &f.0.join("out.wav"), 44100).unwrap();
    assert_eq!(live.position(), position);
    assert_eq!(live.sample_rate(), 48000);
}
#[test]
fn full_fade_uses_the_same_rounded_boundaries_as_the_clip() {
    let (f, _) = fixture(44100);
    let path = f.0.join("tiny.wav");
    write_wav(&path, 44100, &vec![[0.4, 0.4]; 100]).unwrap();
    let hash = content_hash(&path).unwrap();
    let relative = format!("media/{hash}.wav");
    std::fs::copy(path, f.0.join(&relative)).unwrap();
    let asset =
        MediaAsset::new(AssetId::new(0), hash, relative, 44100, 2, SourceFrame(100)).unwrap();
    let mut d = ProjectDocument::new("Fade");
    let id = d
        .import_audio(asset, "Tiny".into(), BeatTime::from_ticks(21))
        .unwrap();
    let length = d.clip(id).unwrap().length();
    d.set_fades(id, length, BeatTime::ZERO).unwrap();
    d.validate().unwrap();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: d,
    };
    let samples =
        signal(studio_graph_compiler::compile(&snapshot, &f.0, 48000, EngineEpoch(1)).unwrap());
    // All109 resampled source frames survive placement at frame1. The old
    // timeline-dependent crop incorrectly shortened this media to108 frames.
    assert_eq!(samples.len(), 110);
    assert_eq!(samples[1], [0.0, 0.0]);
    assert!(samples.last().unwrap()[0] > 0.3);
}
#[test]
fn simultaneous_exports_own_their_files_and_frequencies() {
    let (f, d) = fixture(44100);
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: d,
    };
    std::thread::scope(|scope| {
        for rate in [44100, 48000] {
            let snap = &snapshot;
            let dir = &f.0;
            scope.spawn(move || {
                let out = dir.join(format!("mix-{rate}.wav"));
                studio_graph_compiler::render(snap, dir, &out, rate).unwrap();
                let audio = studio_media::decode_wav(&out).unwrap();
                assert_eq!(audio.sample_rate, rate);
                assert_eq!(audio.frames.len(), rate as usize);
            });
        }
    });
    assert!(
        !std::fs::read_dir(&f.0).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("partial"))
    );
}

#[test]
fn repeated_trims_preserve_source_samples_across_rates() {
    for source_rate in [8000, 44100, 48000] {
        let (f, mut d) = fixture(source_rate);
        let id = d.clips()[0].id();
        d.move_clip(id, BeatTime::from_ticks(17)).unwrap();
        let cut = |n| BeatTime::from_frames(n, source_rate, 137125);
        d.trim_clip(id, cut(31), cut(17)).unwrap();
        for engine_rate in [44100, 48000, 192000] {
            let before = ProjectSnapshot {
                revision: ProjectRevision(1),
                document: d.clone(),
            };
            let baseline = signal(
                studio_graph_compiler::compile(&before, &f.0, engine_rate, EngineEpoch(1)).unwrap(),
            );
            let mut after = d.clone();
            after.trim_clip(id, cut(47), cut(73)).unwrap();
            after.validate().unwrap();
            assert_eq!(after.clip(id).unwrap().source_offset().unwrap().0, 78);
            assert_eq!(
                after.clip(id).unwrap().source_length().unwrap().0,
                u64::from(source_rate) - 168
            );
            // Independent oracle: left31+47frames and right17+73frames
            // crop the original source raster, retaining its original onset.
            let origin = BeatTime::from_ticks(17).to_frames(engine_rate, 137125) as usize;
            let map = |n: u64| {
                ((n * u64::from(engine_rate) + u64::from(source_rate / 2)) / u64::from(source_rate))
                    as usize
            };
            let start = origin + map(78);
            let expected_end = origin + map(u64::from(source_rate) - 90);
            let timeline_end = after.end().to_frames(engine_rate, 137125) as usize;
            let after = ProjectSnapshot {
                revision: ProjectRevision(2),
                document: after,
            };
            let actual = signal(
                studio_graph_compiler::compile(&after, &f.0, engine_rate, EngineEpoch(1)).unwrap(),
            );
            // Preserve the authored arrangement range as well as every source
            // sample. A separately rounded last musical frame is silent padding.
            assert_eq!(actual.len(), expected_end.max(timeline_end));
            assert!(actual[..start].iter().all(|f| *f == [0., 0.]));
            assert!(actual[expected_end..].iter().all(|f| *f == [0., 0.]));
            assert_eq!(
                actual[start..expected_end],
                baseline[start..expected_end],
                "source {source_rate}, engine {engine_rate}"
            );
        }
    }
}
#[test]
fn streaming_export_matches_pcm_reference_for_all_frames() {
    let (f, d) = fixture(44100);
    let snap = ProjectSnapshot {
        revision: ProjectRevision(7),
        document: d,
    };
    let frames =
        signal(studio_graph_compiler::compile(&snap, &f.0, 48000, EngineEpoch(1)).unwrap());
    let reference = f.0.join("reference.wav");
    write_wav(&reference, 48000, &frames).unwrap();
    let output = f.0.join("stream.wav");
    let mut progress = Vec::new();
    let receipt = studio_graph_compiler::render_with_control(
        &snap,
        &f.0,
        &output,
        48000,
        &std::sync::atomic::AtomicBool::new(false),
        |done, total| progress.push((done, total)),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(output).unwrap(),
        std::fs::read(reference).unwrap()
    );
    assert_eq!(receipt.frames, frames.len());
    assert_eq!(receipt.revision, 7);
    assert_eq!(progress[0], (0, 0));
    assert_eq!(
        progress.last(),
        Some(&(frames.len() as u64, frames.len() as u64))
    );
    assert!(progress.windows(2).all(|w| w[0].0 <= w[1].0));
}
#[test]
fn cancellation_removes_only_owned_temporary_and_preserves_source() {
    for boundary in [0, 256, 48000] {
        let (f, d) = fixture(48000);
        let source = f.0.join(d.assets()[0].relative_path());
        let hash = content_hash(&source).unwrap();
        let snap = ProjectSnapshot {
            revision: ProjectRevision(8),
            document: d,
        };
        let output = f.0.join("cancelled.wav");
        let token = std::sync::atomic::AtomicBool::new(false);
        let result = studio_graph_compiler::render_with_control(
            &snap,
            &f.0,
            &output,
            48000,
            &token,
            |done, total| {
                if (boundary == 0 && total == 0) || (total > 0 && done >= boundary) {
                    token.store(true, Ordering::Release);
                }
            },
        );
        assert!(result.unwrap_err().contains("annulée"));
        assert!(!output.exists());
        assert_eq!(content_hash(&source).unwrap(), hash);
        assert!(
            !std::fs::read_dir(&f.0).unwrap().any(|p| p
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("partial"))
        );
    }
}
#[test]
fn competing_output_at_publication_is_never_overwritten() {
    let (f, d) = fixture(48000);
    let snap = ProjectSnapshot {
        revision: ProjectRevision(9),
        document: d,
    };
    let output = f.0.join("race.wav");
    let result = studio_graph_compiler::render_with_control(
        &snap,
        &f.0,
        &output,
        48000,
        &std::sync::atomic::AtomicBool::new(false),
        |done, total| {
            if total > 0 && done == total {
                std::fs::write(&output, b"user result").unwrap();
            }
        },
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read(output).unwrap(), b"user result");
}

#[test]
fn meter_save_reopen_and_undo_change_clock_metadata_but_not_exported_audio() {
    use studio_application::{EditCommand, ProjectController, ProjectRepository};
    use studio_project_store::DirectoryRepository;
    let (f, d) = fixture(44100);
    let mut controller = ProjectController::new(d).unwrap();
    let original = signal(
        studio_graph_compiler::compile(controller.snapshot(), &f.0, 48000, EngineEpoch(1)).unwrap(),
    );
    let clip_ids: Vec<_> = controller
        .snapshot()
        .document
        .clips()
        .iter()
        .map(|c| c.id())
        .collect();
    controller
        .execute(EditCommand::SetTimeSignature {
            numerator: 7,
            denominator: 8,
        })
        .unwrap();
    DirectoryRepository::new()
        .save(&f.0, controller.snapshot())
        .unwrap();
    let reopened = DirectoryRepository::new().load(&f.0).unwrap();
    let plan = studio_graph_compiler::compile(&reopened, &f.0, 48000, EngineEpoch(1)).unwrap();
    assert_eq!(plan.metronome_program().time_signature(), (7, 8));
    assert_eq!(signal(plan), original);
    assert_eq!(
        reopened
            .document
            .clips()
            .iter()
            .map(|c| c.id())
            .collect::<Vec<_>>(),
        clip_ids
    );
    assert!(controller.undo());
    assert_eq!(controller.snapshot().document.time_signature(), (4, 4));
    assert_eq!(
        signal(
            studio_graph_compiler::compile(controller.snapshot(), &f.0, 48000, EngineEpoch(1))
                .unwrap()
        ),
        original
    );
}

#[test]
fn many_cuts_share_one_source_without_losing_phase_or_reusing_it_across_plans() {
    let (f, mut document) = fixture(44_100);
    let mut right = document.clips()[0].id();
    for interval in [
        53, 271, 311, 277, 401, 859, 613, 659, 997, 4609, 8291, 13001,
    ] {
        right = document
            .split_clip(right, BeatTime::from_frames(interval, 44_100, 137_125))
            .unwrap();
    }
    let file = f.0.join(document.assets()[0].relative_path());
    let audio = studio_media::decode_wav(&file).unwrap();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(1),
        document,
    };
    for rate in [8_000, 48_000] {
        let expected = studio_media::resample_linear(&audio, rate);
        let plan = studio_graph_compiler::compile(&snapshot, &f.0, rate, EngineEpoch(1)).unwrap();
        let rendered = signal(plan);
        assert_eq!(rendered.len(), expected.len());
        assert_eq!(
            rendered.iter().zip(&expected).position(|(a, b)| a != b),
            None,
            "first different sample at {rate} Hz"
        );
    }
    write_wav(&file, 44_100, &vec![[0.0; 2]; 44_100]).unwrap();
    let err = studio_graph_compiler::compile(&snapshot, &f.0, 48_000, EngineEpoch(2)).unwrap_err();
    assert!(err.contains("Empreinte"), "{err}");
}

#[test]
fn dense_rearrangement_with_fx_matches_playback_and_converted_excerpts() {
    use studio_graph_compiler::{RenderOptions, RenderWindow, render_at_rate, render_excerpt};
    use studio_realtime_contracts::EffectProgram;
    let (f, mut document) = fixture(48_000);
    let at = |frame| BeatTime::from_frames(frame, 48_000, 137_125);
    let track = document.tracks()[0].id();
    let mut right = document.clips()[0].id();
    for i in 0..128 {
        let left = right;
        right = document.split_clip(left, at(269 + (i * 13) % 51)).unwrap();
        document.set_fades(left, at(9), at(27)).unwrap();
        document.set_clip_properties(left, 0.6, i % 3 == 2).unwrap();
        // Non-grid gaps, overlaps and changes of order.
        document
            .move_clip(left, at(331 * ((i * 17) % 128) + 11))
            .unwrap();
    }
    for program in [
        EffectProgram::Delay {
            time_ms: 41.5,
            feedback: 0.57,
            mix: 0.4,
        },
        EffectProgram::Reverb {
            room_size: 0.75,
            damping: 0.35,
            mix: 0.55,
        },
    ] {
        document.add_effect(track, program).unwrap();
    }
    let live = rendered(&f, &document, 48_000);
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(23),
        document,
    };
    let cancel = false.into();
    for rate in [48_000, 44_100] {
        let options = RenderOptions {
            sample_rate: rate,
            encoding: studio_media::WavEncoding::Float32,
            ..Default::default()
        };
        let path = f.0.join(format!("full-{rate}.wav"));
        let receipt =
            render_at_rate(&snapshot, &f.0, &path, 48_000, &options, &cancel, |_, _| {}).unwrap();
        let full = studio_media::decode_wav(&path).unwrap().frames;
        assert_eq!(
            receipt.frames,
            (live.len() * rate as usize + 24_000) / 48_000
        );
        if rate == 48_000 {
            assert_eq!(full, live);
        }
        let window = RenderWindow {
            start_frame: 28127,
            end_frame: 64109,
        };
        let config = RenderOptions {
            window: Some(window),
            ..options
        };
        let path = f.0.join(format!("excerpt-{rate}.wav"));
        let mut progress = Vec::new();
        render_at_rate(
            &snapshot,
            &f.0,
            &path,
            48_000,
            &config,
            &cancel,
            |n, end| progress.push((n, end)),
        )
        .unwrap();
        assert_eq!(progress.last(), Some(&(window.end_frame, window.end_frame)));
        assert!(progress.windows(2).all(|p| p[0].0 <= p[1].0));
        let part = studio_media::decode_wav(&path).unwrap().frames;
        assert_eq!(part, full[28127..64109]);
        assert_eq!(
            part,
            render_excerpt(&snapshot, &f.0, 48_000, &config, 42000, &cancel).unwrap()
        );
        assert!(full[50000..64109].iter().flatten().any(|x| x.abs() > 1e-5));
    }
}
