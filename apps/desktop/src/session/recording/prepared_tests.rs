use super::*;
use std::{
    thread,
    time::{Duration, Instant},
};
use studio_application::ProjectRepository;
use studio_realtime_contracts::{
    AudioInput, CaptureTimeline, MetronomeProgram, PreparedRecording, PunchMask, RecordingLeadIn,
    SourceFrame,
};
fn wait(session: &mut Session) {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        session.poll();
        if !session.busy {
            break;
        }
        assert!(Instant::now() < end, "{}", session.status);
        thread::sleep(Duration::from_millis(1));
    }
}
fn fixture(
    loop_range: Option<CaptureLoop>,
) -> (Session, studio_audio_engine::CaptureRt, PathBuf, TrackId) {
    let dir = std::env::temp_dir().join(format!(
        "studio-planned-session-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut s = Session::new(dir.clone(), ProjectWorker::new());
    s.controller
        .execute(EditCommand::CreateAudioTrack {
            name: "Prise préparée".into(),
        })
        .unwrap();
    let track = s.controller.snapshot().document.tracks()[0].id();
    let spec = CaptureSpec {
        id: CaptureId(15),
        epoch: s.epoch,
        sample_rate: 48000,
        track: track.get(),
        channels: CaptureChannels::Stereo,
        loop_range,
    };
    let target = loop_range.map_or(TransportPosition(0), |r| r.start);
    let program = PreparedRecording::new(
        spec,
        s.controller.snapshot().revision,
        MetronomeProgram::default(),
        target,
        None,
        RecordingLeadIn::None,
    )
    .unwrap();
    let punch = loop_range.map(|r| {
        PunchMask::new(
            SourceFrame(9),
            SourceFrame(21),
            SourceFrame((r.end.0 - r.start.0) as u64),
        )
        .unwrap()
    });
    let intent = RecordingIntent::new(program, punch).unwrap();
    let (rt, reader, control) = capture_pair(spec, 4).unwrap();
    let spool = dir.join("recordings/prepared");
    let writer = Recording::spawn_planned(spool.clone(), reader, intent).unwrap();
    s.capture.active = Some(Active {
        writer,
        control,
        generation: s.generation,
        track,
        tempo: 120000,
        spool,
        intent: Some(intent),
    });
    (s, rt, dir, track)
}
#[test]
fn empty_prepared_take_keeps_intent_terminal_and_spool_without_creating_clip_or_wav() {
    let (mut s, mut rt, dir, _) = fixture(None);
    rt.finish(
        CaptureEndReason::Cancelled,
        EngineFrame(900),
        TransportPosition(0),
        None,
        None,
    );
    wait(&mut s);
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert_eq!(
        s.capture.last_terminal.unwrap().reason,
        CaptureEndReason::Cancelled
    );
    assert_eq!(s.capture.last_status.durable, 0);
    assert!(s.capture.detail.contains("sans audio"));
    assert!(dir.join("recordings/prepared/capture.intent").is_file());
    assert!(dir.join("recordings/prepared/capture.journal").is_file());
    assert!(!dir.join("recordings/prepared/recording.wav").exists());
    assert!(!s.capture_busy());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn prepared_punch_receipt_keeps_raw_passes_and_places_trim_in_one_durable_undo() {
    let range = CaptureLoop {
        start: TransportPosition(100),
        end: TransportPosition(148),
    };
    let (mut s, mut rt, dir, track) = fixture(Some(range));
    let mut left = [0.2; 144];
    left[48..96].fill(-0.3);
    left[96..].fill(0.4);
    rt.process_timeline(
        AudioInput {
            left: &left,
            right: &left,
        },
        EngineFrame(900),
        Some(u32::MAX - 50),
        CaptureTimeline::for_block(range.start, Some(range), 144, 0).unwrap(),
    );
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(1044),
        range.start,
        None,
        None,
    );
    wait(&mut s);
    let doc = &s.controller.snapshot().document;
    assert_eq!(doc.clips().len(), 1);
    assert_eq!(doc.take_sets().len(), 1);
    assert_eq!(doc.take_sets()[0].length(), SourceFrame(48));
    assert_eq!(doc.take_sets()[0].lanes().len(), 3);
    assert_eq!(doc.clips()[0].source_offset(), Some(SourceFrame(9)));
    assert_eq!(doc.clips()[0].source_length(), Some(SourceFrame(12)));
    assert_eq!(doc.placements()[0].track(), track);
    assert_eq!(
        doc.placements()[0].start(),
        BeatTime::from_frames(109, 48000, 120000)
    );
    let media = dir.join(doc.assets()[0].relative_path());
    let decoded = studio_media::decode_wav(&media).unwrap();
    assert_eq!(decoded.frames.len(), 144);
    assert_eq!(
        doc.take_sets()[0].lanes()[2].source_offset(),
        SourceFrame(96)
    );
    let set = &doc.take_sets()[0];
    assert_eq!(set.regions()[1].lane(), Some(set.lanes()[2].id()));
    let original = doc.clone();
    s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
    wait(&mut s);
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert!(media.is_file());
    s.dispatch("edit.redo", "", 0.0, 0.0).unwrap();
    wait(&mut s);
    assert_eq!(s.controller.snapshot().document, original);
    s.dispatch("project.save", "", 0.0, 0.0).unwrap();
    wait(&mut s);
    let reopened = studio_project_store::DirectoryRepository::new()
        .load(&dir)
        .unwrap();
    assert_eq!(reopened.document, original);
    assert!(
        studio_recording::load_intent(&dir.join("recordings/prepared"))
            .unwrap()
            .is_some()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
