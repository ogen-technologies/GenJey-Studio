use super::*;
use std::{
    thread,
    time::{Duration, Instant},
};
use studio_realtime_contracts::AudioInput;
fn directory() -> PathBuf {
    std::env::temp_dir().join(format!(
        "studio-capture-session-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !condition() {
        assert!(Instant::now() < deadline, "capture session deadline");
        thread::sleep(Duration::from_millis(1));
    }
}
fn fixture() -> (Session, studio_audio_engine::CaptureRt, PathBuf, TrackId) {
    fixture_with_loop(None)
}
fn fixture_with_loop(
    loop_range: Option<CaptureLoop>,
) -> (Session, studio_audio_engine::CaptureRt, PathBuf, TrackId) {
    fixture_with_worker(loop_range, ProjectWorker::new())
}
fn fixture_with_worker(
    loop_range: Option<CaptureLoop>,
    worker: Result<ProjectWorker, String>,
) -> (Session, studio_audio_engine::CaptureRt, PathBuf, TrackId) {
    let directory = directory();
    let mut s = Session::new(directory.clone(), worker);
    s.controller
        .execute(EditCommand::CreateAudioTrack {
            name: "Prise".into(),
        })
        .unwrap();
    let track = s.controller.snapshot().document.tracks()[0].id();
    let spec = CaptureSpec {
        loop_range,
        id: CaptureId(1),
        epoch: s.epoch,
        sample_rate: 48000,
        track: track.get(),
        channels: CaptureChannels::Stereo,
    };
    let (rt, reader, control) = capture_pair(spec, 4).unwrap();
    let spool = directory.join("recordings/test-take");
    let writer = Recording::spawn(spool.clone(), reader).unwrap();
    s.capture.active = Some(Active {
        intent: None,
        writer,
        control,
        generation: s.generation,
        track,
        tempo: 120000,
        spool,
    });
    (s, rt, directory, track)
}
#[test]
fn finished_take_uses_frozen_track_and_time_and_undo_keeps_media() {
    let (mut s, mut rt, directory, track) = fixture();
    s.controller
        .execute(EditCommand::CreateAudioTrack {
            name: "Autre".into(),
        })
        .unwrap();
    s.selected_track = s.controller.snapshot().document.tracks()[1]
        .id()
        .get()
        .to_string();
    rt.process(
        AudioInput {
            left: &[0.2; 64],
            right: &[-0.3; 64],
        },
        EngineFrame(900),
        TransportPosition(12000),
        None,
    );
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(964),
        TransportPosition(12064),
        None,
        None,
    );
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(
        s.status.contains("Édition visible") || s.status.contains("durable"),
        "{}",
        s.status
    );
    let doc = &s.controller.snapshot().document;
    assert_eq!(doc.clips().len(), 1);
    assert_eq!(doc.placements()[0].track(), track);
    let media = directory.join(doc.assets()[0].relative_path());
    let decoded = studio_media::decode_wav(&media).unwrap();
    assert_eq!(decoded.frames, vec![[0.2, -0.3]; 64]);
    assert_eq!(
        doc.placements()[0].start(),
        BeatTime::from_frames(12000, 48000, 120000)
    );
    s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert!(media.is_file());
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn close_waits_for_actual_writer_and_publication_without_joining_gui() {
    let (mut s, mut rt, directory, _) = fixture();
    rt.process(
        AudioInput {
            left: &[0.25; 32],
            right: &[0.5; 32],
        },
        EngineFrame(0),
        TransportPosition(0),
        None,
    );
    let begin = Instant::now();
    s.dispatch("project.close", "", 0.0, 0.0).unwrap();
    assert!(begin.elapsed() < Duration::from_millis(100));
    s.poll();
    assert!(s.busy);
    rt.process(
        AudioInput {
            left: &[],
            right: &[],
        },
        EngineFrame(32),
        TransportPosition(32),
        None,
    );
    until(|| {
        s.poll();
        !s.busy
    });
    assert_eq!(s.controller.snapshot().document.clips().len(), 1);
    assert!(directory.join("journal.bin").is_file());
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn stale_configuration_and_no_device_never_start_or_create_a_take() {
    let directory = directory();
    let mut s = Session::new(directory.clone(), ProjectWorker::new());
    s.controller
        .execute(EditCommand::CreateAudioTrack { name: "A".into() })
        .unwrap();
    let payload=serde_json::json!({"generation":"99","track":s.controller.snapshot().document.tracks()[0].id().get().to_string(),
        "left":"system:capture_1","right":null,"channels":"MonoLeft"}).to_string();
    assert!(s.capture_configuration(&payload).is_err());
    assert!(s.start_recording(&payload).is_err());
    assert!(!directory.exists());
    assert!(!s.capture_busy());
}
#[test]
fn changed_project_keeps_finished_raw_take_without_inserting_into_new_document() {
    let (mut s, mut rt, directory, _) = fixture();
    rt.process(
        AudioInput {
            left: &[0.2; 16],
            right: &[0.3; 16],
        },
        EngineFrame(0),
        TransportPosition(0),
        None,
    );
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(16),
        TransportPosition(16),
        None,
        None,
    );
    s.generation += 1;
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert!(
        directory
            .join("recordings/test-take/recording.wav")
            .is_file()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn partial_take_retains_terminal_and_exact_missing_range_after_media_publication() {
    let (mut s, mut rt, directory, _) = fixture();
    rt.process(
        AudioInput {
            left: &[0.2; 64],
            right: &[0.3; 64],
        },
        EngineFrame(900),
        TransportPosition(0),
        None,
    );
    rt.finish(
        CaptureEndReason::PoolExhausted,
        EngineFrame(964),
        TransportPosition(64),
        Some(EngineFrame(964)),
        Some(128),
    );
    until(|| {
        s.poll();
        !s.busy
    });
    let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
    assert_eq!(state["lastTerminal"]["reason"], "PoolExhausted");
    assert_eq!(state["lastTerminal"]["firstMissingEngineFrame"], "964");
    assert_eq!(state["lastTerminal"]["lostFrames"], 128);
    assert_eq!(state["lastTerminal"]["durableFrames"], 64);
    assert_eq!(s.controller.snapshot().document.clips().len(), 1);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn late_monitor_reply_cannot_restore_closed_or_stale_route_and_removed_target_is_reconciled() {
    let directory = directory();
    let mut s = Session::new(directory, ProjectWorker::new());
    s.controller
        .execute(EditCommand::CreateAudioTrack { name: "T".into() })
        .unwrap();
    let track = s.controller.snapshot().document.tracks()[0].id();
    let config = Configuration {
        track,
        channels: CaptureChannels::MonoLeft,
        selection: InputSelection {
            left: "fixture:L".into(),
            right: None,
        },
    };
    let tag = s.audio_tag();
    s.capture
        .requests
        .insert(1, (tag, Request::Monitor(Some(config.clone()))));
    s.close_audio();
    assert!(!s.recording_reply(&AudioReply {
        id: 1,
        tag,
        outcome: AudioOutcome::MonitorQueued
    }));
    assert!(s.capture.monitor.is_none());
    s.audio.started = true;
    s.capture
        .requests
        .insert(2, (tag, Request::Monitor(Some(config.clone()))));
    s.controller
        .execute(EditCommand::SetTempo { milli_bpm: 130000 })
        .unwrap();
    assert!(s.recording_reply(&AudioReply {
        id: 2,
        tag,
        outcome: AudioOutcome::MonitorQueued
    }));
    assert!(s.capture.monitor.is_none());
    s.capture.monitor = Some(config);
    s.controller
        .execute(EditCommand::RemoveTrack { track })
        .unwrap();
    s.poll_recording();
    assert!(s.capture.monitor.is_none());
    assert!(s.capture.detail.contains("retirée"));
}

fn loop_fixture() -> (Session, studio_audio_engine::CaptureRt, PathBuf, TrackId) {
    fixture_with_loop(Some(CaptureLoop {
        start: TransportPosition(100),
        end: TransportPosition(1100),
    }))
}
fn finish_loop(rt: &mut studio_audio_engine::CaptureRt) {
    let mut left = [0.1; 2850];
    left[600..1600].fill(0.2);
    left[1600..2600].fill(0.4);
    left[2600..].fill(0.8);
    let right = left.map(|v| -v);
    let timeline = studio_realtime_contracts::CaptureTimeline::for_block(
        TransportPosition(500),
        rt.spec().loop_range,
        2850,
        0,
    )
    .unwrap();
    rt.process_timeline(
        AudioInput {
            left: &left,
            right: &right,
        },
        EngineFrame(900),
        Some(u32::MAX - 500),
        timeline,
    );
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(3750),
        timeline.next_transport(),
        None,
        None,
    );
}
#[test]
fn loop_receipt_publishes_four_raw_passes_and_latest_complete_comp_in_one_undo() {
    let (mut s, mut rt, directory, track) = loop_fixture();
    let before_revision = s.controller.snapshot().revision.0;
    finish_loop(&mut rt);
    until(|| {
        s.poll();
        !s.busy
    });
    let snapshot = s.controller.snapshot().clone();
    assert_eq!(snapshot.revision.0, before_revision + 1);
    let doc = &snapshot.document;
    assert_eq!(doc.placements()[0].track(), track);
    assert_eq!(
        doc.placements()[0].start(),
        BeatTime::from_frames(100, 48000, 120000)
    );
    let clip = &doc.clips()[0];
    assert_eq!(
        clip.source_length(),
        Some(studio_realtime_contracts::SourceFrame(1000))
    );
    let set = doc.take_set(clip.take_set().unwrap()).unwrap();
    assert_eq!(set.lanes().len(), 4);
    assert_eq!(set.lanes()[0].destination_start().0, 400);
    assert_eq!(set.lanes()[3].source_length().0, 250);
    assert_eq!(set.regions()[0].lane(), Some(set.lanes()[2].id()));
    let media = directory.join(doc.assets()[0].relative_path());
    let raw_hash = studio_media::content_hash(&media).unwrap();
    let raw = studio_media::decode_wav(&media).unwrap();
    assert_eq!(raw.frames.len(), 2850);
    assert_eq!(raw.frames[1600], [0.4, -0.4]);
    let repo = studio_project_store::DirectoryRepository::new();
    studio_application::ProjectRepository::save(&repo, &directory, &snapshot).unwrap();
    let reopened = studio_application::ProjectRepository::load(&repo, &directory).unwrap();
    assert_eq!(reopened, snapshot);
    let output = directory.join("loop-mix.wav");
    let rendered = studio_graph_compiler::render(&reopened, &directory, &output, 48000).unwrap();
    assert_eq!(rendered.frames, 1100);
    assert!(rendered.peak > 0.1 && !rendered.clipped);
    s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(s.controller.snapshot().document.take_sets().is_empty());
    assert!(s.controller.snapshot().document.assets().is_empty());
    assert_eq!(studio_media::content_hash(&media).unwrap(), raw_hash);
    s.dispatch("edit.redo", "", 0.0, 0.0).unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert_eq!(s.controller.snapshot().document, snapshot.document);
    let second = directory.join("loop-redone.wav");
    studio_graph_compiler::render(s.controller.snapshot(), &directory, &second, 48000).unwrap();
    assert_eq!(
        studio_media::content_hash(&output).unwrap(),
        studio_media::content_hash(&second).unwrap()
    );
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn loop_tempo_change_before_receipt_preserves_spool_without_misplacing_clip() {
    let (mut s, mut rt, directory, _) = loop_fixture();
    finish_loop(&mut rt);
    let before = s.controller.snapshot().clone();
    assert!(s.dispatch("transport.tempo", "", 130.0, 0.0).is_err());
    let clock_scope = format!("{{\"session\":\"{}\"}}", s.generation);
    assert!(
        s.dispatch("transport.meter", &clock_scope, 7.0, 8.0)
            .is_err()
    );
    assert_eq!(*s.controller.snapshot(), before);
    // Simulate an undo restoring another tempo independently of the transport field.
    s.controller
        .execute(EditCommand::SetTempo { milli_bpm: 130000 })
        .unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert!(s.capture.detail.contains("tempo"));
    let raw =
        studio_media::decode_wav(&directory.join("recordings/test-take/recording.wav")).unwrap();
    assert_eq!(raw.frames.len(), 2850);
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn loop_publisher_rechecks_tempo_and_keeps_the_published_media_after_stale_result() {
    let (mut s, mut rt, directory, _) = loop_fixture();
    finish_loop(&mut rt);
    until(|| {
        s.poll_recording();
        s.jobs
            .values()
            .any(|i| matches!(i, Intent::ImportRecording { .. }))
    });
    assert!(s.capture_busy());
    assert!(s.dispatch("transport.tempo", "", 130.0, 0.0).is_err());
    s.controller
        .execute(EditCommand::SetTempo { milli_bpm: 130000 })
        .unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert!(
        s.status.contains("Tempo de capture dépassé"),
        "{}",
        s.status
    );
    let entries: Vec<_> = std::fs::read_dir(directory.join("media"))
        .unwrap()
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        studio_media::decode_wav(&entries[0].as_ref().unwrap().path())
            .unwrap()
            .frames
            .len(),
        2850
    );
    assert!(
        directory
            .join("recordings/test-take/recording.wav")
            .is_file()
    );
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn loop_destination_removed_before_receipt_keeps_raw_passes_and_declares_rejection() {
    let (mut s, mut rt, directory, track) = loop_fixture();
    finish_loop(&mut rt);
    s.controller
        .execute(EditCommand::RemoveTrack { track })
        .unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert!(s.controller.snapshot().document.take_sets().is_empty());
    assert!(s.capture.detail.contains("Destination"));
    let recovered = studio_recording::recover(&directory.join("recordings/test-take")).unwrap();
    assert_eq!(recovered.passes.len(), 4);
    assert_eq!(recovered.durable_frames, 2850);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn large_virtual_loop_refuses_publication_before_mutating_the_document_or_undo() {
    let (mut s, mut rt, directory, _) = fixture_with_loop(Some(CaptureLoop {
        start: TransportPosition(0),
        end: TransportPosition(48000 * 600),
    }));
    let before = s.controller.snapshot().clone();
    let map = studio_realtime_contracts::CaptureTimeline::for_block(
        TransportPosition(0),
        rt.spec().loop_range,
        32,
        0,
    )
    .unwrap();
    rt.process_timeline(
        AudioInput {
            left: &[0.2; 32],
            right: &[0.3; 32],
        },
        EngineFrame(0),
        None,
        map,
    );
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(32),
        map.next_transport(),
        None,
        None,
    );
    until(|| {
        s.poll();
        !s.busy
    });
    assert_eq!(*s.controller.snapshot(), before);
    assert!(s.status.contains("512 Mio"), "{}", s.status);
    assert!(s.controller.can_undo()); // Only the original CreateAudioTrack command.
    assert!(s.controller.undo());
    assert!(s.controller.snapshot().document.tracks().is_empty());
    assert!(!s.controller.can_undo());
    assert!(
        directory
            .join("recordings/test-take/recording.wav")
            .is_file()
    );
    assert_eq!(
        std::fs::read_dir(directory.join("media")).unwrap().count(),
        1
    );
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn replaced_capture_wav_with_another_rate_is_rejected_after_real_deferred_copy() {
    use std::sync::mpsc;
    use studio_project_worker::{JobContext, LocalServices, WorkerServices};
    struct DelayedPublisher {
        local: LocalServices,
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    }
    impl WorkerServices for DelayedPublisher {
        fn execute(&mut self, task: Task, context: &JobContext) -> Result<JobOutput, String> {
            if matches!(task, Task::PublishRecording { .. }) {
                self.entered.send(()).unwrap();
                self.release.recv_timeout(Duration::from_secs(8)).unwrap();
            }
            self.local.execute(task, context)
        }
    }
    let (entered, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let worker = ProjectWorker::with_services(DelayedPublisher {
        local: LocalServices::default(),
        entered,
        release: wait,
    });
    let (mut s, mut rt, directory, _) = fixture_with_worker(
        Some(CaptureLoop {
            start: TransportPosition(100),
            end: TransportPosition(1100),
        }),
        worker,
    );
    finish_loop(&mut rt);
    let before = s.controller.snapshot().clone();
    until(|| {
        s.poll_recording();
        s.jobs
            .values()
            .any(|i| matches!(i, Intent::ImportRecording { .. }))
    });
    ready.recv_timeout(Duration::from_secs(8)).unwrap();
    let wav = directory.join("recordings/test-take/recording.wav");
    let raw = studio_media::decode_wav(&wav).unwrap();
    let original = wav.with_file_name("original-receipt.wav");
    std::fs::rename(&wav, &original).unwrap();
    // A valid alternate source with exactly the same frame count.
    let mut bytes = std::fs::read(&original).unwrap();
    let fmt = bytes.windows(4).position(|v| v == b"fmt ").unwrap() + 8;
    bytes[fmt + 4..fmt + 8].copy_from_slice(&44100_u32.to_le_bytes());
    bytes[fmt + 8..fmt + 12]
        .copy_from_slice(&(44100_u32 * u32::from(raw.channels) * 4).to_le_bytes());
    std::fs::write(&wav, &bytes).unwrap();
    release.send(()).unwrap();
    until(|| {
        s.poll();
        !s.busy
    });
    assert_eq!(*s.controller.snapshot(), before);
    assert!(
        s.status.contains("Dimensions de capture modifiées"),
        "{}",
        s.status
    );
    assert!(original.is_file() && wav.is_file());
    let entry = std::fs::read_dir(directory.join("media"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(studio_media::decode_wav(&entry).unwrap().sample_rate, 44100);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn capture_projection_keeps_frozen_rate_target_and_publication_separate_from_selection() {
    let (mut s, mut rt, directory, track) = fixture();
    s.controller
        .execute(EditCommand::CreateAudioTrack {
            name: "Autre destination".into(),
        })
        .unwrap();
    s.selected_track = s.controller.snapshot().document.tracks()[1]
        .id()
        .get()
        .to_string();
    s.audio_rate = Some(96000); // current device state never changes the take's own clock
    s.poll_recording();
    let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
    assert_eq!(state["sampleRate"], 48000);
    assert_eq!(state["targetTrack"]["id"], track.get().to_string());
    assert_eq!(state["targetTrack"]["name"], "Prise");
    assert_ne!(state["targetTrack"]["id"], s.selected_track);
    assert_eq!(state["publishing"], false);
    rt.process(
        AudioInput {
            left: &[0.2; 64],
            right: &[-0.3; 64],
        },
        EngineFrame(0),
        TransportPosition(0),
        None,
    );
    until(|| s.capture.active.as_ref().unwrap().writer.status().durable == 64);
    s.poll_recording();
    let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
    assert_eq!(state["committedBatches"], 1);
    assert_eq!(state["queuedFrames"], 0);
    assert_eq!(state["pendingDurableFrames"], 0);
    assert_eq!(state["captured"], 64);
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(64),
        TransportPosition(64),
        None,
        None,
    );
    // Poll only capture so the queued publication result cannot be consumed yet.
    until(|| {
        s.poll_recording();
        s.jobs
            .values()
            .any(|i| matches!(i, Intent::ImportRecording { .. }))
    });
    let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
    assert_eq!(state["active"], false);
    assert_eq!(state["publishing"], true);
    assert_eq!(state["targetTrack"]["id"], track.get().to_string());
    assert_eq!(state["sampleRate"], 48000);
    until(|| {
        s.poll();
        !s.busy
    });
    s.audio_rate = Some(44100);
    s.poll_recording();
    let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
    assert_eq!(state["sampleRate"], 48000);
    assert_eq!(state["durable"], 64);
    assert_eq!(state["publishing"], false);
    assert!(state["targetTrack"].is_null());
    assert_eq!(
        s.controller.snapshot().document.placements()[0].track(),
        track
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn capture_projection_before_first_take_has_no_invented_clock_or_destination() {
    let directory = directory();
    let mut s = Session::new(directory.clone(), ProjectWorker::new());
    s.audio_rate = Some(96000);
    s.poll_recording();
    let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
    assert_eq!(state["sampleRate"], 0);
    assert_eq!(state["committedBatches"], 0);
    assert_eq!(state["queuedFrames"], 0);
    assert_eq!(state["pendingDurableFrames"], 0);
    assert!(state["targetTrack"].is_null());
    assert_eq!(state["publishing"], false);
    assert!(!directory.exists());
}
