use super::*;
use studio_domain::NoteInput;
use studio_realtime_contracts::TICKS_PER_BEAT;

fn parts() -> Vec<NotePatternInput> {
    ["Accord", "Mélodie"]
        .into_iter()
        .map(|name| NotePatternInput {
            channel: 0,
            controllers: vec![],
            name: name.into(),
            length: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
            notes: [60, 60, 64, 67]
                .into_iter()
                .map(|key| NoteInput {
                    key,
                    velocity: 91,
                    start: BeatTime::from_ticks(137),
                    length: BeatTime::from_ticks(48_001),
                })
                .collect(),
        })
        .collect()
}
fn command() -> EditCommand {
    EditCommand::ImportNotePatterns {
        patterns: parts(),
        start: BeatTime::from_ticks(3 * TICKS_PER_BEAT),
        params: SynthParameters::default(),
    }
}
fn max_id(document: &ProjectDocument) -> u64 {
    document
        .tracks()
        .iter()
        .map(|x| x.id().get())
        .chain(document.devices().iter().map(|x| x.id().get()))
        .chain(document.patterns().iter().map(|x| x.id().get()))
        .chain(
            document
                .patterns()
                .iter()
                .flat_map(|x| x.notes().iter().map(|n| n.id().get())),
        )
        .chain(document.clips().iter().map(|x| x.id().get()))
        .max()
        .unwrap()
}

#[test]
fn one_import_is_one_undo_transaction_with_monotone_revisions_and_reserved_ids() {
    let mut initial = ProjectDocument::new("Batch undo");
    initial
        .create_instrument_clip(
            "Original".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(4 * TICKS_PER_BEAT),
            SynthParameters::default(),
        )
        .unwrap();
    let mut controller = ProjectController::new(initial.clone()).unwrap();
    controller.execute(command()).unwrap();
    let imported = controller.snapshot().clone();
    assert_eq!(imported.document.tracks().len(), 3);
    assert_eq!(imported.revision, ProjectRevision(1));
    assert!(controller.undo());
    initial.retain_identifier_high_water(&imported.document);
    assert_eq!(controller.snapshot().document, initial);
    assert_eq!(controller.snapshot().revision, ProjectRevision(2));
    assert!(!controller.can_undo());
    assert!(controller.can_redo());
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, imported.document);
    assert_eq!(controller.snapshot().revision, ProjectRevision(3));
    assert!(controller.undo());
    let old_max = max_id(&imported.document);
    controller.execute(command()).unwrap();
    assert!(!controller.can_redo());
    assert_eq!(controller.snapshot().revision, ProjectRevision(5));
    let document = &controller.snapshot().document;
    assert!(
        document.tracks()[1..]
            .iter()
            .all(|x| x.id().get() > old_max)
    );
    assert!(
        document.devices()[1..]
            .iter()
            .all(|x| x.id().get() > old_max)
    );
    assert!(
        document.patterns()[1..]
            .iter()
            .all(|x| x.id().get() > old_max && x.notes().iter().all(|n| n.id().get() > old_max))
    );
    assert!(document.clips()[1..].iter().all(|x| x.id().get() > old_max));
}

#[test]
fn refused_batch_preserves_snapshot_and_both_history_branches_including_after_undo() {
    let mut controller =
        ProjectController::new(ProjectDocument::new("Failed transaction")).unwrap();
    controller.execute(command()).unwrap();
    controller.execute(command()).unwrap();
    let original = controller.snapshot().clone();
    assert!(controller.undo());
    let before = controller.snapshot().clone();
    let mut invalid_last = parts();
    invalid_last[1].notes[3].velocity = 0;
    for command in [
        EditCommand::ImportNotePatterns {
            patterns: invalid_last,
            start: BeatTime::ZERO,
            params: SynthParameters::default(),
        },
        EditCommand::ImportNotePatterns {
            patterns: vec![],
            start: BeatTime::ZERO,
            params: SynthParameters::default(),
        },
        EditCommand::ImportNotePatterns {
            patterns: parts(),
            start: BeatTime::from_ticks(-1),
            params: SynthParameters::default(),
        },
        EditCommand::ImportNotePatterns {
            patterns: parts(),
            start: BeatTime::ZERO,
            params: SynthParameters {
                gain: f32::NAN,
                ..SynthParameters::default()
            },
        },
    ] {
        assert!(controller.execute(command).is_err());
        assert_eq!(controller.snapshot(), &before);
        assert!(controller.can_undo());
        assert!(controller.can_redo());
    }
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, original.document);
    assert_eq!(controller.snapshot().revision, ProjectRevision(4));

    let mut exhausted = original;
    exhausted.revision = ProjectRevision(u64::MAX);
    let mut controller = ProjectController::from_snapshot(exhausted.clone()).unwrap();
    assert!(controller.execute(command()).is_err());
    assert_eq!(controller.snapshot(), &exhausted);
    assert!(!controller.can_undo());
    assert!(!controller.can_redo());
}

#[test]
fn controller_command_edits_one_event_with_strict_undo_and_redo() {
    use studio_domain::ControllerInput;
    let mut c = ProjectController::new(ProjectDocument::new("CC")).unwrap();
    c.execute(command()).unwrap();
    let clip = c.snapshot().document.clips()[0].id();
    let cc = ControllerInput {
        position: BeatTime::from_ticks(137),
        channel: 12,
        controller: 64,
        value: 127,
    };
    c.execute(EditCommand::SetController {
        clip,
        id: None,
        event: cc,
    })
    .unwrap();
    let first = c.snapshot().document.clone();
    let event = first.pattern_for_clip(clip).unwrap().controllers()[0];
    assert_eq!(event.input(), cc);
    c.execute(EditCommand::SetController {
        clip,
        id: Some(event.id()),
        event: ControllerInput { value: 0, ..cc },
    })
    .unwrap();
    let changed = c.snapshot().document.clone();
    assert_eq!(
        changed.pattern_for_clip(clip).unwrap().controllers()[0].id(),
        event.id()
    );
    assert!(c.undo());
    assert_eq!(c.snapshot().document, first);
    assert!(
        c.execute(EditCommand::SetController {
            clip,
            id: Some(event.id()),
            event: ControllerInput { value: 128, ..cc }
        })
        .is_err()
    );
    assert!(c.redo());
    assert_eq!(c.snapshot().document, changed);
    c.execute(EditCommand::RemoveController {
        clip,
        id: event.id(),
    })
    .unwrap();
    assert!(
        c.snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .controllers()
            .is_empty()
    );
    assert!(c.undo());
    assert_eq!(c.snapshot().document, changed);
}
