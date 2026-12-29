//! The existing meter fields participate in the same canonical command history.
use super::*;
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * studio_realtime_contracts::TICKS_PER_BEAT)
}
fn controller() -> ProjectController {
    let mut d = ProjectDocument::new("Commande de mesure");
    d.set_tempo(123_456).unwrap();
    let clip = d
        .create_instrument_clip(
            "Mélodie".into(),
            beat(2),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    d.add_note(
        clip,
        64,
        101,
        BeatTime::from_ticks(137),
        BeatTime::from_ticks(48001),
    )
    .unwrap();
    ProjectController::new(d).unwrap()
}
fn command(numerator: u8, denominator: u8) -> EditCommand {
    EditCommand::SetTimeSignature {
        numerator,
        denominator,
    }
}
fn musical_json(document: &ProjectDocument) -> serde_json::Value {
    let mut value = serde_json::to_value(document).unwrap();
    value.as_object_mut().unwrap().remove("numerator");
    value.as_object_mut().unwrap().remove("denominator");
    value
}
#[test]
fn meter_command_serialization_preserves_exact_values_and_canonical_content() {
    for (n, d) in [(7, 8), (32, 32), (1, 1), (4, 4)] {
        let command = command(n, d);
        let json = serde_json::to_vec(&command).unwrap();
        let decoded: EditCommand = serde_json::from_slice(&json).unwrap();
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), json);
        let mut c = controller();
        let before = c.snapshot().document.clone();
        c.execute(decoded).unwrap();
        assert_eq!(c.snapshot().document.time_signature(), (n, d));
        assert_eq!(musical_json(&c.snapshot().document), musical_json(&before));
        let snapshot: ProjectSnapshot =
            serde_json::from_slice(&serde_json::to_vec(c.snapshot()).unwrap()).unwrap();
        assert_eq!(snapshot, *c.snapshot());
    }
    for value in [
        serde_json::json!({"SetTimeSignature":{"numerator":256,"denominator":4}}),
        serde_json::json!({"SetTimeSignature":{"numerator":-1,"denominator":4}}),
        serde_json::json!({"SetTimeSignature":{"numerator":7,"denominator":256}}),
    ] {
        assert!(serde_json::from_value::<EditCommand>(value).is_err());
    }
}
#[test]
fn meter_command_is_one_undo_transaction_with_monotone_revisions_and_stable_ids() {
    let mut c = controller();
    let before = c.snapshot().document.clone();
    c.execute(command(7, 8)).unwrap();
    let after = c.snapshot().document.clone();
    assert_eq!(c.snapshot().revision.0, 1);
    assert!(c.can_undo());
    assert!(!c.can_redo());
    assert!(c.undo());
    assert_eq!(c.snapshot().document, before);
    assert_eq!(c.snapshot().revision.0, 2);
    assert!(!c.can_undo());
    assert!(c.can_redo());
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after);
    assert_eq!(c.snapshot().revision.0, 3);
    assert!(c.can_undo());
    assert!(!c.can_redo());
}
#[test]
fn meter_invalid_commands_preserve_snapshot_revision_and_both_history_branches() {
    let mut c = controller();
    c.execute(command(7, 8)).unwrap();
    let after = c.snapshot().document.clone();
    assert!(c.undo());
    let before = c.snapshot().clone();
    for (n, d) in [(0, 4), (33, 4), (255, 4), (7, 0), (7, 3), (7, 6), (7, 255)] {
        assert!(c.execute(command(n, d)).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(!c.can_undo());
        assert!(c.can_redo());
    }
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after);
    assert_eq!(c.snapshot().revision.0, 3);
    let before = c.snapshot().clone();
    assert!(c.execute(command(7, 3)).is_err());
    assert_eq!(c.snapshot(), &before);
    assert!(c.can_undo());
    assert!(!c.can_redo());
}
#[test]
fn meter_committed_after_undo_replaces_redo_without_reassigning_content() {
    let mut c = controller();
    let content = musical_json(&c.snapshot().document);
    c.execute(command(7, 8)).unwrap();
    assert!(c.undo());
    c.execute(command(32, 32)).unwrap();
    assert_eq!(c.snapshot().revision.0, 3);
    assert!(!c.can_redo());
    assert_eq!(musical_json(&c.snapshot().document), content);
    assert!(c.undo());
    assert_eq!(c.snapshot().document.time_signature(), (4, 4));
    assert_eq!(c.snapshot().revision.0, 4);
}
#[test]
fn meter_revision_exhaustion_refuses_without_content_or_history_changes() {
    let mut snapshot = controller().snapshot().clone();
    snapshot.revision = ProjectRevision(u64::MAX);
    let mut c = ProjectController::from_snapshot(snapshot.clone()).unwrap();
    assert!(c.execute(command(7, 8)).is_err());
    assert_eq!(c.snapshot(), &snapshot);
    assert!(!c.can_undo());
    assert!(!c.can_redo());
}
