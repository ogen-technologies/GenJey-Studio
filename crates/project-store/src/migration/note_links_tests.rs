use super::*;
use crate::tests::TestDir;
use studio_application::ProjectController;
use studio_domain::{ProjectDocument, SynthParameters};
use studio_realtime_contracts::TICKS_PER_BEAT;

fn fixture(linked: bool) -> ProjectSnapshot {
    let mut d = ProjectDocument::new("Notes et migration stricte");
    let clip = d
        .create_instrument_clip(
            "Mélodie".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(4 * TICKS_PER_BEAT),
            SynthParameters::default(),
        )
        .unwrap();
    d.add_note(
        clip,
        60,
        91,
        BeatTime::from_ticks(137),
        BeatTime::from_ticks(TICKS_PER_BEAT + 211),
    )
    .unwrap();
    if linked {
        d.duplicate_clip_linked(clip, BeatTime::from_ticks(4 * TICKS_PER_BEAT))
            .unwrap();
    } else {
        d.duplicate_clip(clip, BeatTime::from_ticks(4 * TICKS_PER_BEAT))
            .unwrap();
    }
    ProjectController::new(d).unwrap().snapshot().clone()
}
fn historical(snapshot: &ProjectSnapshot, version: u32) -> Vec<u8> {
    let mut value = serde_json::to_value(snapshot).unwrap();
    super::timing_tests::strip_timing(&mut value);
    let d = value["document"].as_object_mut().unwrap();
    d.insert("version".into(), serde_json::json!(version));
    d.remove("automation");
    if version <= 8 {
        for clip in d.get_mut("clips").unwrap().as_array_mut().unwrap() {
            clip.as_object_mut().unwrap().remove("name");
        }
    }
    if version <= 7 {
        d.remove("scenes");
        d.remove("launcher_slots");
    }
    if version <= 6 {
        d.remove("track_groups");
    }
    if version <= 5 {
        d.remove("take_sets");
        for clip in d.get_mut("clips").unwrap().as_array_mut().unwrap() {
            clip.as_object_mut().unwrap().remove("comp_crossfades");
        }
    }
    if version <= 3 {
        d.remove("routing");
    } else if version == 4 {
        d.get_mut("routing")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("sidechains");
    }
    if version == 2 {
        for track in d.get_mut("tracks").unwrap().as_array_mut().unwrap() {
            track.as_object_mut().unwrap().remove("solo");
            track.as_object_mut().unwrap().remove("effects");
        }
    }
    serde_json::to_vec(&value).unwrap()
}
#[test]
fn every_historical_notes_schema_still_rejects_shared_patterns_but_independent_originals_load() {
    let independent = fixture(false);
    let linked = fixture(true);
    for version in 2..=9 {
        let valid = historical(&independent, version);
        let decoded = decode_snapshot(&valid).unwrap();
        assert!(decoded.legacy);
        decoded.snapshot.document.validate().unwrap();
        let invalid = historical(&linked, version);
        let error = match decode_snapshot(&invalid) {
            Ok(_) => panic!("legacy {version} accepted sharing"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("Partage éditable"),
            "version{version}: {error}"
        );
    }
    // Schema1 has no musical content at all; it cannot smuggle shared notes.
    assert!(decode_snapshot(&historical(&linked, 1)).is_err());
}
#[test]
fn malformed_historical_manifest_cannot_be_saved_over_or_silently_migrated() {
    for version in 2..=9 {
        let temp = TestDir::new();
        let root = temp.path("legacy");
        fs::create_dir(&root).unwrap();
        let original = historical(&fixture(true), version);
        fs::write(root.join("project.json"), &original).unwrap();
        let repo = DirectoryRepository::new();
        assert!(repo.load(&root).is_err());
        assert!(repo.save(&root, &fixture(false)).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
}
#[test]
fn schema10_links_survive_real_save_reopen_journal_and_undo_without_new_fields() {
    let temp = TestDir::new();
    let root = temp.path("current");
    let repo = DirectoryRepository::new();
    let linked = fixture(true);
    repo.save(&root, &linked).unwrap();
    assert_eq!(repo.load(&root).unwrap(), linked);
    let mut controller = ProjectController::from_snapshot(linked).unwrap();
    let copy = controller.snapshot().document.clips()[1].id();
    controller
        .execute(studio_application::EditCommand::MakeClipIndependent { clip: copy })
        .unwrap();
    repo.append_snapshot(&root, controller.snapshot()).unwrap();
    assert_eq!(
        repo.recover(&root).unwrap().snapshot,
        *controller.snapshot()
    );
    assert!(controller.undo());
    repo.append_snapshot(&root, controller.snapshot()).unwrap();
    let recovery = repo.recover(&root).unwrap();
    assert_eq!(recovery.snapshot, *controller.snapshot());
    let d = recovery.snapshot.document;
    assert_eq!(
        d.pattern_for_clip(d.clips()[0].id()).unwrap().id(),
        d.pattern_for_clip(d.clips()[1].id()).unwrap().id()
    );
}
