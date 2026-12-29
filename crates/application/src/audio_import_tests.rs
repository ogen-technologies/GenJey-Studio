use super::*;
use studio_domain::AssetId;
use studio_realtime_contracts::{SourceFrame, TICKS_PER_BEAT};
fn item(frames: u64) -> AudioImportItem {
    AudioImportItem {
        name: "Imported".into(),
        asset: MediaAsset::new(
            AssetId::new(0),
            "a".repeat(64),
            format!("media/{}.wav", "a".repeat(64)),
            48000,
            2,
            SourceFrame(frames),
        )
        .unwrap(),
    }
}
#[test]
fn batch_stack_and_sequence_are_one_undo_and_monotone_revision() {
    let mut c = ProjectController::new(ProjectDocument::new("Batch")).unwrap();
    c.execute(EditCommand::ImportAudioBatch {
        items: vec![item(48000), item(48000)],
        track: None,
        start: BeatTime::from_ticks(TICKS_PER_BEAT),
    })
    .unwrap();
    assert_eq!(c.snapshot().revision.0, 1);
    assert_eq!(c.snapshot().document.tracks().len(), 2);
    assert!(
        c.snapshot()
            .document
            .placements()
            .iter()
            .all(|p| p.start() == BeatTime::from_ticks(TICKS_PER_BEAT))
    );
    assert!(c.undo());
    assert!(c.snapshot().document.tracks().is_empty());
    assert!(c.redo());
    assert_eq!(c.snapshot().revision.0, 3);
    let track = c.snapshot().document.tracks()[0].id();
    let mut before = c.snapshot().clone();
    c.execute(EditCommand::ImportAudioBatch {
        items: vec![item(48000), item(48000)],
        track: Some(track),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let placements = c.snapshot().document.placements();
    assert_eq!(placements[2].start(), BeatTime::ZERO);
    assert_eq!(
        placements[3].start(),
        BeatTime::from_ticks(2 * TICKS_PER_BEAT)
    );
    assert!(c.undo());
    before
        .document
        .retain_identifier_high_water(&c.snapshot().document);
    assert_eq!(c.snapshot().document, before.document);
}
#[test]
fn invalid_target_and_excess_duration_leave_entire_batch_unedited() {
    let mut c = ProjectController::new(ProjectDocument::new("Atomic")).unwrap();
    let before = c.snapshot().clone();
    assert!(
        c.execute(EditCommand::ImportAudioBatch {
            items: vec![item(48000)],
            track: Some(TrackId::new(999)),
            start: BeatTime::ZERO
        })
        .is_err()
    );
    assert!(
        c.execute(EditCommand::ImportAudioBatch {
            items: vec![item(40_000_000), item(40_000_000)],
            track: None,
            start: BeatTime::from_ticks(3599 * 2 * TICKS_PER_BEAT)
        })
        .is_err()
    );
    assert_eq!(c.snapshot(), &before);
    assert!(!c.can_undo());
}

#[test]
fn a_late_file_failure_does_not_keep_earlier_items() {
    let mut c = ProjectController::new(ProjectDocument::new("Late failure")).unwrap();
    c.execute(EditCommand::CreateAudioTrack {
        name: "Target".into(),
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    let before = c.snapshot().clone();
    // Same hash with contradictory length: the second file must reject the lot.
    assert!(
        c.execute(EditCommand::ImportAudioBatch {
            items: vec![item(48000), item(24000)],
            track: Some(track),
            start: BeatTime::ZERO
        })
        .is_err()
    );
    assert_eq!(c.snapshot(), &before);
    assert!(c.undo());
    assert!(c.snapshot().document.tracks().is_empty());
}
