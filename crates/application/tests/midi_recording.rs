use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    DeviceId, NoteInput, NotePatternInput, ProjectDocument, SynthParameters, TrackId,
};
use studio_realtime_contracts::{BeatTime, MAX_PATTERN_NOTES, ProjectRevision, TICKS_PER_BEAT};
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn input() -> NotePatternInput {
    NotePatternInput {
        channel: 0,
        controllers: vec![],
        name: "Prise MIDI".into(),
        length: beat(4),
        notes: vec![
            NoteInput {
                key: 60,
                velocity: 91,
                start: BeatTime::from_ticks(137),
                length: BeatTime::from_ticks(48001),
            },
            NoteInput {
                key: 60,
                velocity: 110,
                start: BeatTime::from_ticks(137),
                length: BeatTime::from_ticks(48001),
            },
            NoteInput {
                key: 67,
                velocity: 72,
                start: beat(2),
                length: beat(1),
            },
        ],
    }
}
fn fixture() -> (ProjectController, TrackId, DeviceId) {
    let mut doc = ProjectDocument::new("Existing instrument");
    let track = doc
        .create_instrument_track("Piano".into(), SynthParameters::default())
        .unwrap();
    doc.add_note_clip(track, BeatTime::ZERO, beat(8)).unwrap();
    doc.add_effect(
        track,
        studio_realtime_contracts::EffectProgram::LowPass { cutoff_hz: 1200.0 },
    )
    .unwrap();
    let device = doc.track(track).unwrap().device().unwrap();
    (ProjectController::new(doc).unwrap(), track, device)
}
fn cmd(track: TrackId, device: DeviceId, pattern: NotePatternInput) -> EditCommand {
    EditCommand::ImportRecordedNotesToTrack {
        track,
        device,
        start: beat(3),
        pattern,
    }
}
#[test]
fn recorded_notes_reuse_exact_instrument_preserve_content_and_one_undo() {
    let (mut c, track, device) = fixture();
    let before = c.snapshot().clone();
    c.execute(cmd(track, device, input())).unwrap();
    let after = c.snapshot().clone();
    assert_eq!(after.document.tracks(), before.document.tracks());
    assert_eq!(after.document.devices(), before.document.devices());
    assert_eq!(after.document.routing(), before.document.routing());
    assert_eq!(after.document.patterns()[0], before.document.patterns()[0]);
    assert_eq!(after.document.clips()[0], before.document.clips()[0]);
    assert_eq!(after.document.patterns().len(), 2);
    let clip = after.document.clips().last().unwrap();
    assert_eq!(after.document.placement(clip.id()).unwrap().track(), track);
    assert_eq!(
        after.document.placement(clip.id()).unwrap().start(),
        beat(3)
    );
    let pattern = after.document.pattern_for_clip(clip.id()).unwrap();
    let actual: Vec<_> = pattern
        .notes()
        .iter()
        .map(|n| NoteInput {
            key: n.key(),
            velocity: n.velocity(),
            start: n.start(),
            length: n.length(),
        })
        .collect();
    assert_eq!(actual, input().notes);
    assert_eq!(after.revision, ProjectRevision(1));
    assert!(c.undo());
    assert!(!c.can_undo());
    assert_eq!(c.snapshot().document.patterns(), before.document.patterns());
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after.document);
    assert!(c.undo());
    c.execute(cmd(track, device, input())).unwrap();
    let again = c.snapshot().document.patterns().last().unwrap();
    assert!(again.id().get() > pattern.notes().last().unwrap().id().get());
    assert!(!c.can_redo());
}
#[test]
fn invalid_recorded_batch_preserves_document_revision_and_redo() {
    let (mut c, track, device) = fixture();
    c.execute(cmd(track, device, input())).unwrap();
    assert!(c.undo());
    let before = c.snapshot().clone();
    let mut invalid = vec![
        NotePatternInput {
            notes: vec![],
            ..input()
        },
        NotePatternInput {
            notes: vec![input().notes[0].clone(); MAX_PATTERN_NOTES + 1],
            ..input()
        },
        NotePatternInput {
            name: " ".into(),
            ..input()
        },
        NotePatternInput {
            name: "é".repeat(257),
            ..input()
        },
        NotePatternInput {
            length: BeatTime::ZERO,
            ..input()
        },
        NotePatternInput {
            length: BeatTime::from_ticks(i64::MAX),
            ..input()
        },
    ];
    for bad_note in [
        NoteInput {
            velocity: 0,
            ..input().notes[0].clone()
        },
        NoteInput {
            key: 128,
            ..input().notes[0].clone()
        },
        NoteInput {
            length: BeatTime::ZERO,
            ..input().notes[0].clone()
        },
        NoteInput {
            start: beat(4),
            ..input().notes[0].clone()
        },
    ] {
        let mut p = input();
        p.notes.push(bad_note);
        invalid.push(p);
    }
    for p in invalid {
        assert!(c.execute(cmd(track, device, p)).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(c.can_redo());
    }
    for (track, device) in [
        (TrackId::new(0), device),
        (track, DeviceId::new(0)),
        (track, DeviceId::new(999)),
    ] {
        assert!(c.execute(cmd(track, device, input())).is_err());
        assert_eq!(c.snapshot(), &before);
    }
    assert!(
        c.execute(EditCommand::ImportRecordedNotesToTrack {
            track,
            device,
            start: BeatTime::from_ticks(-1),
            pattern: input()
        })
        .is_err()
    );
    assert_eq!(c.snapshot(), &before);
    assert!(c.redo());
}
#[test]
fn recorded_import_accepts_full_track_capacity_but_rejects_exhausted_ids_atomically() {
    let mut doc = ProjectDocument::new("Full tracks");
    let mut first = None;
    for n in 0..studio_realtime_contracts::MAX_TRACKS {
        let track = doc
            .create_instrument_track(format!("Track {n}"), SynthParameters::default())
            .unwrap();
        first.get_or_insert(track);
    }
    let track = first.unwrap();
    let device = doc.track(track).unwrap().device().unwrap();
    let clip = doc
        .import_recorded_notes_to_track(track, device, BeatTime::ZERO, input())
        .unwrap();
    assert_eq!(doc.tracks().len(), studio_realtime_contracts::MAX_TRACKS);
    assert_eq!(doc.placement(clip).unwrap().track(), track);
    let mut value = serde_json::to_value(&doc).unwrap();
    value["next_id"] = serde_json::json!(u64::MAX - 11);
    let mut doc: ProjectDocument = serde_json::from_value(value).unwrap();
    doc.validate().unwrap();
    let before = doc.clone();
    assert!(
        doc.import_recorded_notes_to_track(track, device, BeatTime::ZERO, input())
            .is_err()
    );
    assert_eq!(doc, before);
}
