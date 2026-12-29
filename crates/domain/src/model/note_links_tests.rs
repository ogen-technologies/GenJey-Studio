use super::*;
use studio_realtime_contracts::LaunchQuantization;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn musical() -> (ProjectDocument, ClipId) {
    let mut document = ProjectDocument::new("Liens explicites");
    let clip = document
        .create_instrument_clip(
            "Mélodie".into(),
            beat(1),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(
            clip,
            60,
            91,
            BeatTime::from_ticks(137),
            BeatTime::from_ticks(TICKS_PER_BEAT + 421),
        )
        .unwrap();
    document
        .add_note(clip, 60, 37, BeatTime::from_ticks(137), beat(2))
        .unwrap();
    (document, clip)
}
fn same_music(left: &NotePattern, right: &NotePattern) {
    assert_eq!(left.length(), right.length());
    assert_eq!(left.name(), right.name());
    assert_eq!(left.notes().len(), right.notes().len());
    for (a, b) in left.notes().iter().zip(right.notes()) {
        assert_ne!(a.id(), b.id());
        assert_eq!(
            (a.key(), a.velocity(), a.start(), a.length()),
            (b.key(), b.velocity(), b.start(), b.length())
        );
    }
}
#[test]
fn explicit_link_shares_only_pattern_and_default_duplicate_remains_independent() {
    let (mut d, original) = musical();
    let linked = d.duplicate_clip_linked(original, beat(7)).unwrap();
    let ordinary = d.duplicate_clip(original, beat(13)).unwrap();
    let source = d.pattern_for_clip(original).unwrap().id();
    assert_eq!(d.pattern_for_clip(linked).unwrap().id(), source);
    assert_ne!(d.pattern_for_clip(ordinary).unwrap().id(), source);
    same_music(
        d.pattern_for_clip(original).unwrap(),
        d.pattern_for_clip(ordinary).unwrap(),
    );
    d.set_clip_name(linked, Some("Variation locale".into()))
        .unwrap();
    d.set_clip_properties(linked, 0.37, false).unwrap();
    d.move_clip(linked, beat(9)).unwrap();
    assert_eq!(d.clip(original).unwrap().gain(), 1.0);
    assert_eq!(d.clip(original).unwrap().name(), None);
    assert_eq!(d.placement(original).unwrap().start(), beat(1));
    let note = d.pattern_for_clip(original).unwrap().notes()[0].id();
    d.set_note(linked, note, 67, 123, BeatTime::from_ticks(211), beat(1))
        .unwrap();
    assert_eq!(d.pattern_for_clip(original).unwrap().notes()[0].key(), 67);
    assert_eq!(d.pattern_for_clip(ordinary).unwrap().notes()[0].key(), 60);
    d.quantize_notes(linked, beat(1), 0.25).unwrap();
    assert_eq!(
        d.pattern_for_clip(original).unwrap().notes()[0].start(),
        BeatTime::ZERO
    );
    assert_eq!(
        d.pattern_for_clip(ordinary).unwrap().notes()[0].start(),
        BeatTime::from_ticks(137)
    );
    d.validate().unwrap();
}

#[test]
fn linked_copy_from_launcher_has_its_own_arrangement_instance_and_detaches_in_place() {
    let (mut d, original) = musical();
    let scene = d
        .create_scene("Lanceur".into(), LaunchQuantization::Quarter)
        .unwrap();
    let slot = d.move_clip_to_launcher(original, scene).unwrap();
    let copied = d.duplicate_clip_linked(original, beat(9)).unwrap();
    assert!(
        matches!(d.clip_context(original),Some(ClipContext::Launcher { slot:id,.. }) if id==slot)
    );
    assert!(
        matches!(d.clip_context(copied),Some(ClipContext::Arrangement { start,.. }) if start==beat(9))
    );
    assert_eq!(
        d.pattern_for_clip(original).unwrap().id(),
        d.pattern_for_clip(copied).unwrap().id()
    );
    d.make_clip_independent(original).unwrap();
    assert_ne!(
        d.pattern_for_clip(original).unwrap().id(),
        d.pattern_for_clip(copied).unwrap().id()
    );
    assert_eq!(d.launcher_slot(slot).unwrap().clip(), Some(original));
    same_music(
        d.pattern_for_clip(original).unwrap(),
        d.pattern_for_clip(copied).unwrap(),
    );
}
#[test]
fn detach_renews_all_content_ids_and_keeps_every_instance_property_and_music() {
    let (mut d, original) = musical();
    let linked = d.duplicate_clip_linked(original, beat(7)).unwrap();
    d.set_clip_properties(linked, 0.37, false).unwrap();
    d.set_clip_name(linked, Some("Nom local".into())).unwrap();
    let before = d.clip(linked).unwrap().clone();
    let source = d.pattern_for_clip(original).unwrap().clone();
    let position = d.placement(linked).unwrap().clone();
    d.make_clip_independent(linked).unwrap();
    let after = d.clip(linked).unwrap();
    assert_eq!(after.id(), before.id());
    assert_eq!(after.length(), before.length());
    assert_eq!(after.gain(), before.gain());
    assert_eq!(after.name(), before.name());
    assert_eq!(d.placement(linked).unwrap(), &position);
    assert_ne!(d.pattern_for_clip(linked).unwrap().id(), source.id());
    same_music(&source, d.pattern_for_clip(linked).unwrap());
    let old = d.clone();
    d.make_clip_independent(linked).unwrap();
    assert_eq!(
        d, old,
        "detaching an already independent instance allocates no identities"
    );
    let note = d.pattern_for_clip(linked).unwrap().notes()[0].id();
    d.remove_note(linked, note).unwrap();
    assert_eq!(d.pattern_for_clip(original).unwrap(), &source);
}
#[test]
fn arrangement_launcher_track_and_scene_removal_keep_other_references_until_last_owner() {
    let (mut d, original) = musical();
    let linked = d.duplicate_clip_linked(original, beat(7)).unwrap();
    let scene = d
        .create_scene("Scène".into(), LaunchQuantization::Quarter)
        .unwrap();
    let slot = d.move_clip_to_launcher(linked, scene).unwrap();
    let source_track = d.placement(original).unwrap().track();
    let destination = d
        .create_instrument_track("Autre instrument".into(), SynthParameters::default())
        .unwrap();
    d.move_clip_to_track(original, destination, beat(1))
        .unwrap();
    d.remove_track(source_track).unwrap();
    assert!(d.launcher_slot(slot).is_none());
    assert_eq!(d.patterns().len(), 1);
    assert_eq!(d.pattern_for_clip(original).unwrap().notes().len(), 2);
    let another = d.duplicate_clip_linked(original, beat(7)).unwrap();
    d.move_clip_to_launcher(another, scene).unwrap();
    d.remove_scene(scene).unwrap();
    assert_eq!(d.patterns().len(), 1);
    d.remove_clip(original).unwrap();
    assert!(d.patterns().is_empty());
    d.validate().unwrap();
}
#[test]
fn clearing_last_launcher_slot_collects_content_only_after_arrangement_owner_removed() {
    let (mut d, original) = musical();
    let linked = d.duplicate_clip_linked(original, beat(7)).unwrap();
    let scene = d
        .create_scene("Scène".into(), LaunchQuantization::Quarter)
        .unwrap();
    let slot = d.move_clip_to_launcher(linked, scene).unwrap();
    d.remove_clip(original).unwrap();
    assert_eq!(d.patterns().len(), 1);
    assert_eq!(d.pattern_for_clip(linked).unwrap().notes().len(), 2);
    d.clear_launcher_slot(slot).unwrap();
    assert!(d.patterns().is_empty());
}
fn dense() -> (ProjectDocument, ClipId) {
    let (mut d, clip) = musical();
    let pattern = d.notes_pattern_id(clip).unwrap();
    let notes = (0..4000)
        .map(|_| Note {
            id: NoteId::new(d.next()),
            key: 60,
            velocity: 90,
            start: BeatTime::ZERO,
            length: beat(1),
        })
        .collect();
    d.patterns
        .iter_mut()
        .find(|p| p.id == pattern)
        .unwrap()
        .notes = notes;
    d.validate().unwrap();
    (d, clip)
}
#[test]
fn scheduled_budget_counts_each_instance_and_shared_note_edits_before_any_mutation() {
    let (mut d, original) = dense();
    let mut last = original;
    for index in 1..25 {
        last = d
            .duplicate_clip_linked(original, beat(index * 4 + 1))
            .unwrap();
    }
    let scene = d
        .create_scene("Préparée".into(), LaunchQuantization::Quarter)
        .unwrap();
    d.move_clip_to_launcher(last, scene).unwrap();
    assert_eq!(d.note_count(), 4000);
    assert_eq!(d.scheduled_note_count(), MAX_PROJECT_NOTES);
    let before = d.clone();
    assert!(d.duplicate_clip_linked(original, beat(120)).is_err());
    assert_eq!(d, before);
    assert!(d.duplicate_clip(original, beat(120)).is_err());
    assert_eq!(d, before);
    assert!(d.add_note(original, 64, 100, beat(1), beat(1)).is_err());
    assert_eq!(d, before);
    let input = NotePatternInput {
        channel: 0,
        controllers: vec![],
        name: "Une note supplémentaire".into(),
        length: beat(4),
        notes: vec![crate::NoteInput {
            key: 64,
            velocity: 100,
            start: BeatTime::ZERO,
            length: beat(1),
        }],
    };
    assert!(
        d.import_note_patterns(
            vec![input.clone()],
            BeatTime::ZERO,
            SynthParameters::default()
        )
        .is_err()
    );
    assert_eq!(d, before);
    let track = d.placement(original).unwrap().track();
    let device = d.track(track).unwrap().device().unwrap();
    assert!(
        d.import_recorded_notes_to_track(track, device, BeatTime::ZERO, input)
            .is_err()
    );
    assert_eq!(d, before);
    let note = d.pattern_for_clip(original).unwrap().notes()[0].id();
    d.remove_note(last, note).unwrap();
    d.add_note(original, 64, 100, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    assert_eq!(d.scheduled_note_count(), MAX_PROJECT_NOTES);
    assert_eq!(
        d.pattern_for_clip(last)
            .unwrap()
            .notes()
            .last()
            .unwrap()
            .key(),
        64
    );
}

#[test]
fn detaching_still_respects_unique_note_budget_including_unassigned_contents() {
    let (mut d, original) = dense();
    let linked = d.duplicate_clip_linked(original, beat(7)).unwrap();
    for _ in 1..25 {
        let pattern = PatternId::new(d.next());
        let notes = (0..4000)
            .map(|_| Note {
                id: NoteId::new(d.next()),
                key: 60,
                velocity: 90,
                start: BeatTime::ZERO,
                length: beat(1),
            })
            .collect();
        d.patterns.push(NotePattern {
            channel: 0,
            controllers: vec![],
            id: pattern,
            name: "Contenu non assigné".into(),
            length: beat(4),
            notes,
        });
    }
    assert_eq!(d.note_count(), MAX_PROJECT_NOTES);
    d.validate().unwrap();
    let before = d.clone();
    assert!(d.make_clip_independent(linked).is_err());
    assert_eq!(d, before);
}
#[test]
fn serialized_shared_pattern_cannot_bypass_scheduled_budget_or_duplicate_content_ids() {
    let (mut d, original) = dense();
    for index in 1..25 {
        d.duplicate_clip_linked(original, beat(index * 4 + 1))
            .unwrap();
    }
    let mut invalid = d.clone();
    let mut copy = invalid.clips[0].clone();
    copy.id = ClipId::new(invalid.next());
    invalid.placements.push(ArrangementPlacement {
        clip: copy.id,
        track: invalid.tracks[0].id,
        start: beat(120),
    });
    invalid.clips.push(copy);
    assert!(invalid.validate().unwrap_err().0.contains("calendrées"));
    let mut invalid = d.clone();
    invalid.patterns.push(invalid.patterns[0].clone());
    assert!(
        invalid.validate().is_err(),
        "multiple references never permit duplicate definitions"
    );
}
#[test]
fn unknown_targets_and_unsupported_note_split_preserve_all_existing_links() {
    let (mut d, original) = musical();
    d.duplicate_clip_linked(original, beat(7)).unwrap();
    let before = d.clone();
    assert!(
        d.duplicate_clip_linked(ClipId::new(u64::MAX), beat(1))
            .is_err()
    );
    assert!(d.make_clip_independent(ClipId::new(u64::MAX)).is_err());
    assert!(d.split_clip(original, beat(1)).is_err());
    assert_eq!(d, before);
}
