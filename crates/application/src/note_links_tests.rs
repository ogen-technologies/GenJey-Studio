use super::*;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * studio_realtime_contracts::TICKS_PER_BEAT)
}
fn controller() -> (ProjectController, ClipId) {
    let mut d = ProjectDocument::new("Historique des liens");
    let clip = d
        .create_instrument_clip(
            "Mélodie".into(),
            BeatTime::ZERO,
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    d.add_note(clip, 60, 91, BeatTime::from_ticks(137), beat(2))
        .unwrap();
    (ProjectController::new(d).unwrap(), clip)
}
#[test]
fn link_edit_detach_and_local_metadata_are_atomic_serializable_undo_transactions() {
    let (mut c, original) = controller();
    let before = c.snapshot().document.clone();
    let command = EditCommand::DuplicateClipLinked {
        clip: original,
        start: beat(4),
    };
    let bytes = serde_json::to_vec(&command).unwrap();
    c.execute(serde_json::from_slice(&bytes).unwrap()).unwrap();
    let linked = c.snapshot().document.clips().last().unwrap().id();
    let note = c
        .snapshot()
        .document
        .pattern_for_clip(linked)
        .unwrap()
        .notes()[0]
        .id();
    c.execute(EditCommand::SetNote {
        clip: linked,
        note,
        key: 67,
        velocity: 117,
        start: BeatTime::from_ticks(211),
        length: beat(1),
    })
    .unwrap();
    let shared = c.snapshot().document.clone();
    assert_eq!(
        shared.pattern_for_clip(original).unwrap().notes()[0].key(),
        67
    );
    c.execute(EditCommand::MakeClipIndependent { clip: linked })
        .unwrap();
    let detached = c.snapshot().document.clone();
    assert_ne!(
        detached.pattern_for_clip(original).unwrap().id(),
        detached.pattern_for_clip(linked).unwrap().id()
    );
    let r = c.snapshot().revision;
    assert!(c.undo());
    let mut expected = shared;
    expected.retain_identifier_high_water(&detached);
    assert_eq!(c.snapshot().document, expected);
    assert_eq!(c.snapshot().revision.0, r.0 + 1);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, detached);
    assert_eq!(c.snapshot().revision.0, r.0 + 2);
    assert!(c.undo());
    assert!(c.undo());
    assert!(c.undo());
    let mut expected = before;
    expected.retain_identifier_high_water(&detached);
    assert_eq!(c.snapshot().document, expected);
}
#[test]
fn rejected_link_or_detach_keeps_document_revision_and_both_history_branches() {
    let (mut c, original) = controller();
    c.execute(EditCommand::DuplicateClipLinked {
        clip: original,
        start: beat(4),
    })
    .unwrap();
    assert!(c.undo());
    let before = c.snapshot().clone();
    for command in [
        EditCommand::DuplicateClipLinked {
            clip: ClipId::new(u64::MAX),
            start: beat(1),
        },
        EditCommand::MakeClipIndependent {
            clip: ClipId::new(u64::MAX),
        },
        EditCommand::DuplicateClipLinked {
            clip: original,
            start: beat(32000),
        },
    ] {
        assert!(c.execute(command).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(c.can_redo());
        assert!(!c.can_undo());
    }
    assert!(c.redo());
    assert_eq!(c.snapshot().document.clips().len(), 2);
}
