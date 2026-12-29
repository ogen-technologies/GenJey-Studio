use super::*;
use studio_domain::{AssetId, TrackKind};
fn controller() -> (ProjectController, TrackId) {
    let mut d = ProjectDocument::new("Punch undo");
    let track = d.create_audio_track("Voix".into()).unwrap();
    (ProjectController::new(d).unwrap(), track)
}
fn source(frames: u64) -> MediaAsset {
    MediaAsset::new(
        AssetId::new(0),
        "a".repeat(64),
        format!("media/{}.wav", "a".repeat(64)),
        44100,
        2,
        SourceFrame(frames),
    )
    .unwrap()
}
fn take(offset: u64, length: u64, destination: u64) -> RecordedTakeInput {
    RecordedTakeInput {
        name: format!("Passage {offset}"),
        source_offset: SourceFrame(offset),
        source_length: SourceFrame(length),
        destination_start: SourceFrame(destination),
    }
}
fn command(track: TrackId) -> EditCommand {
    EditCommand::ImportPunchedLoop {
        track,
        asset: source(1850),
        start: BeatTime::from_ticks(1234567),
        length: SourceFrame(1000),
        punch_start: SourceFrame(137),
        punch_end: SourceFrame(800),
        takes: vec![take(0, 600, 400), take(600, 1000, 0), take(1600, 250, 0)],
    }
}
#[test]
fn punched_import_is_one_serializable_undo_transaction_with_monotone_ids() {
    let (mut c, track) = controller();
    let before = c.snapshot().document.clone();
    let cmd = command(track);
    let json = serde_json::to_vec(&cmd).unwrap();
    let decoded: EditCommand = serde_json::from_slice(&json).unwrap();
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), json);
    c.execute(decoded).unwrap();
    let after = c.snapshot().document.clone();
    let clip = after.clips()[0].id();
    let old = clip.get();
    assert_eq!(after.track(track).unwrap().kind(), TrackKind::Audio);
    assert_eq!(after.version(), 12);
    assert_eq!(c.snapshot().revision.0, 1);
    assert!(c.undo());
    let mut expected = before;
    expected.retain_identifier_high_water(&after);
    assert_eq!(c.snapshot().document, expected);
    assert_eq!(c.snapshot().revision.0, 2);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after);
    assert_eq!(c.snapshot().revision.0, 3);
    assert!(c.undo());
    c.execute(cmd).unwrap();
    assert!(c.snapshot().document.clips()[0].id().get() > old);
}
#[test]
fn punched_invalid_commands_leave_snapshot_and_redo_branch_intact() {
    let (mut c, track) = controller();
    c.execute(command(track)).unwrap();
    let after = c.snapshot().document.clone();
    assert!(c.undo());
    let before = c.snapshot().clone();
    for (start, end) in [(0, 0), (800, 137), (137, 1001)] {
        let mut cmd = command(track);
        if let EditCommand::ImportPunchedLoop {
            punch_start,
            punch_end,
            ..
        } = &mut cmd
        {
            *punch_start = SourceFrame(start);
            *punch_end = SourceFrame(end);
        }
        assert!(c.execute(cmd).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(c.can_redo());
    }
    let cmd = EditCommand::ImportPunchedLoop {
        track,
        asset: source(100),
        start: BeatTime::ZERO,
        length: SourceFrame(1000),
        punch_start: SourceFrame(400),
        punch_end: SourceFrame(600),
        takes: vec![take(0, 100, 0)],
    };
    assert!(c.execute(cmd).is_err());
    assert_eq!(c.snapshot(), &before);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after);
}
#[test]
fn punched_duplicate_is_independent_while_original_media_and_clip_origin_remain() {
    let (mut c, track) = controller();
    c.execute(command(track)).unwrap();
    let before = c.snapshot().document.clone();
    let clip = before.clips()[0].id();
    c.execute(EditCommand::DuplicateClip {
        clip,
        start: BeatTime::from_ticks(4 * 960000),
    })
    .unwrap();
    let d = &c.snapshot().document;
    assert_eq!(d.clips()[0], before.clips()[0]);
    assert_eq!(d.assets(), before.assets());
    assert_eq!(d.clips()[1].source_offset(), Some(SourceFrame(137)));
    assert_eq!(d.clips()[1].source_length(), Some(SourceFrame(663)));
    assert_ne!(d.clips()[0].take_set(), d.clips()[1].take_set());
    assert_eq!(
        d.take_sets()[0].lanes()[0].source_offset(),
        d.take_sets()[1].lanes()[0].source_offset()
    );
}
#[test]
fn punched_partial_tempo_change_keeps_exact_physical_source_trim_and_raw_lanes() {
    let (mut c, track) = controller();
    c.execute(command(track)).unwrap();
    let before = c.snapshot().document.clone();
    c.execute(EditCommand::SetTempo { milli_bpm: 137125 })
        .unwrap();
    let d = &c.snapshot().document;
    assert_eq!(d.assets(), before.assets());
    assert_eq!(d.take_sets(), before.take_sets());
    assert_eq!(
        d.clips()[0].source_offset(),
        before.clips()[0].source_offset()
    );
    assert_eq!(
        d.clips()[0].source_length(),
        before.clips()[0].source_length()
    );
    assert_eq!(
        d.clips()[0].length().ticks(),
        BeatTime::from_frames(800, 44100, 137125).ticks()
            - BeatTime::from_frames(137, 44100, 137125).ticks()
    );
}
