//! Actual files exercise schema7/9 preservation, not a second launcher model.
use super::tests::{backup_name, names, raw_journal};
use super::*;
use crate::tests::TestDir;
use studio_application::{EditCommand, ProjectController};
use studio_domain::{GroupRouting, ProjectDocument, SendTap, SynthParameters};
use studio_realtime_contracts::{EffectProgram, TICKS_PER_BEAT};

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}
fn migrated_value(original: &[u8]) -> ProjectSnapshot {
    let mut value: serde_json::Value = serde_json::from_slice(original).unwrap();
    super::timing_tests::expect_schema12(&mut value);
    value["document"]["automation"] = serde_json::json!([]);
    for clip in value["document"]["clips"].as_array_mut().unwrap() {
        clip["name"] = serde_json::Value::Null;
    }
    value["document"]["scenes"] = serde_json::json!([]);
    value["document"]["launcher_slots"] = serde_json::json!([]);
    serde_json::from_value(value).unwrap()
}
fn as_schema7(snapshot: &ProjectSnapshot) -> Vec<u8> {
    assert!(snapshot.document.scenes().is_empty());
    assert!(snapshot.document.launcher_slots().is_empty());
    let mut value = serde_json::to_value(snapshot).unwrap();
    super::timing_tests::strip_timing(&mut value);
    let document = value["document"].as_object_mut().unwrap();
    document.insert("version".into(), serde_json::json!(7));
    document.remove("automation");
    document.remove("scenes");
    document.remove("launcher_slots");
    for clip in document.get_mut("clips").unwrap().as_array_mut().unwrap() {
        clip.as_object_mut().unwrap().remove("name");
    }
    // The historical typed DTO must accept these bytes before any migration.
    let bytes = serde_json::to_vec_pretty(&value).unwrap();
    serde_json::from_slice::<VersionSevenSnapshot>(&bytes).unwrap();
    bytes
}
fn rich_project() -> ProjectSnapshot {
    let original = fs::read(examples().join("takes/project.json")).unwrap();
    let mut document = decode_snapshot(&original).unwrap().snapshot.document;
    let audio = document.tracks()[0].id();
    let clip = document
        .create_instrument_clip(
            "MIDI hors grille".into(),
            beat(3),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(clip, 64, 103, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    let instrument = document.clip_context(clip).unwrap().track();
    let compressor = document
        .add_effect(
            instrument,
            EffectProgram::Compressor {
                threshold_db: -18.0,
                ratio: 4.0,
                attack_ms: 2.0,
                release_ms: 80.0,
                makeup_db: 1.0,
                lookahead_ms: 137.0 / 48.0,
                mix: 0.75,
            },
        )
        .unwrap();
    document
        .set_sidechain(compressor, Some(audio), 0.625, SendTap::PreFader)
        .unwrap();
    let bus = document.create_bus_track("Retour".into()).unwrap();
    document
        .add_effect(
            bus,
            EffectProgram::Reverb {
                room_size: 0.375,
                damping: 0.625,
                mix: 1.0,
            },
        )
        .unwrap();
    document
        .add_send(audio, bus, 0.25, SendTap::PostFader)
        .unwrap();
    document
        .create_track_group(
            "Prises + MIDI".into(),
            vec![audio, instrument],
            GroupRouting::RouteMemberMains { group_output: None },
        )
        .unwrap();
    document.validate().unwrap();
    assert!(!document.track_groups().is_empty());
    assert!(!document.take_sets().is_empty());
    assert!(
        document
            .clips()
            .iter()
            .any(|c| !c.comp_crossfades().is_empty())
    );
    assert!(!document.patterns()[0].notes().is_empty());
    assert!(!document.routing().sidechains().is_empty());
    ProjectSnapshot {
        revision: ProjectRevision(100),
        document,
    }
}
fn copy_media(root: &Path, fixture: &str, snapshot: &ProjectSnapshot) {
    fs::create_dir_all(root.join("media")).unwrap();
    for asset in snapshot.document.assets() {
        fs::copy(
            examples().join(fixture).join(asset.relative_path()),
            root.join(asset.relative_path()),
        )
        .unwrap();
    }
}
fn backups(root: &Path) -> Vec<String> {
    names(root)
        .into_iter()
        .filter(|n| n.starts_with("migration-"))
        .collect()
}

#[test]
fn schema7_to9_preserves_groups_comp_takes_midi_effects_routing_and_exact_mixed_journal_backups() {
    for (fixture, original) in [
        (
            "groups",
            fs::read(examples().join("groups/project.json")).unwrap(),
        ),
        ("takes", as_schema7(&rich_project())),
    ] {
        let dir = TestDir::new();
        let root = dir.path("legacy7");
        let expected = migrated_value(&original);
        copy_media(&root, fixture, &expected);
        fs::write(root.join("project.json"), &original).unwrap();
        fs::write(root.join("previous.json"), &original).unwrap();
        let legacy_journal = raw_journal(&original, 41, expected.revision.0);
        fs::write(root.join("journal.bin"), &legacy_journal).unwrap();
        let before_names = names(&root);
        let repo = DirectoryRepository::new();
        let migrated = repo.load(&root).unwrap();
        assert_eq!(migrated, expected);
        assert_eq!(migrated.document.version(), 12);
        assert!(migrated.document.scenes().is_empty());
        assert!(migrated.document.launcher_slots().is_empty());
        assert_eq!(
            names(&root),
            before_names,
            "read must not publish migration"
        );
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), legacy_journal);
        let mut controller = ProjectController::from_snapshot(migrated).unwrap();
        controller
            .execute(EditCommand::SetTempo { milli_bpm: 123_456 })
            .unwrap();
        let ack = repo.append_snapshot(&root, controller.snapshot()).unwrap();
        assert!(ack.durable);
        assert_eq!(ack.sequence, 42);
        for name in ["project.json", "previous.json"] {
            assert_eq!(
                fs::read(root.join(backup_name(name, &original))).unwrap(),
                original
            );
        }
        assert_eq!(
            fs::read(root.join(backup_name("journal.bin", &legacy_journal))).unwrap(),
            legacy_journal
        );
        let mixed = fs::read(root.join("journal.bin")).unwrap();
        assert_eq!(&mixed[..legacy_journal.len()], legacy_journal);
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(recovered.snapshot, *controller.snapshot());
        assert_eq!(recovered.sequence, 42);
        let first_backups = backups(&root);
        controller
            .execute(EditCommand::SetTimeSignature {
                numerator: 7,
                denominator: 8,
            })
            .unwrap();
        assert_eq!(
            repo.append_snapshot(&root, controller.snapshot())
                .unwrap()
                .sequence,
            43
        );
        assert_eq!(
            backups(&root),
            first_backups,
            "do not copy every mixed append"
        );
        repo.save(&root, controller.snapshot()).unwrap();
        assert_eq!(repo.load(&root).unwrap(), *controller.snapshot());
        assert_eq!(fs::read(root.join("previous.json")).unwrap(), original);
        for asset in controller.snapshot().document.assets() {
            assert_eq!(
                fs::read(root.join(asset.relative_path())).unwrap(),
                fs::read(examples().join(fixture).join(asset.relative_path())).unwrap()
            );
        }
    }
}

#[test]
fn schema7_backup_interruptions_and_corrupt_backup_never_replace_originals() {
    let original = as_schema7(&rich_project());
    let mut controller = ProjectController::from_snapshot(migrated_value(&original)).unwrap();
    controller
        .execute(EditCommand::SetTempo { milli_bpm: 123_456 })
        .unwrap();
    for stage in [
        BackupStage::FileSynced,
        BackupStage::Published,
        BackupStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = dir.path("interrupted7");
        copy_media(&root, "takes", controller.snapshot());
        fs::write(root.join("project.json"), &original).unwrap();
        let journal = raw_journal(&original, 1, 100);
        fs::write(root.join("journal.bin"), &journal).unwrap();
        let directory = Directory::open(&root, false).unwrap();
        assert!(backup_impl(&directory, true, false, Some(stage)).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
        let backup = root.join(backup_name("project.json", &original));
        // A pre-existing corrupt content-addressed backup must block both write paths.
        fs::write(&backup, b"corrupt backup").unwrap();
        let repo = DirectoryRepository::new();
        assert!(repo.append_snapshot(&root, controller.snapshot()).is_err());
        assert!(repo.save(&root, controller.snapshot()).is_err());
        assert_eq!(fs::read(&backup).unwrap(), b"corrupt backup");
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
    }
}

fn assert_refused_without_write(bytes: &[u8], revision: u64) {
    assert!(decode_snapshot(bytes).is_err());
    let dir = TestDir::new();
    let root = dir.path("unsupported");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("project.json"), bytes).unwrap();
    let repo = DirectoryRepository::new();
    let candidate = ProjectSnapshot {
        revision: ProjectRevision(revision + 1),
        document: ProjectDocument::new("Must not overwrite"),
    };
    let before = names(&root);
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &candidate).is_err());
    assert!(repo.append_snapshot(&root, &candidate).is_err());
    assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
    assert_eq!(names(&root), before);
    fs::remove_file(root.join("project.json")).unwrap();
    let journal = raw_journal(bytes, 1, revision);
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let before = names(&root);
    assert!(repo.recover(&root).is_err());
    assert!(repo.save(&root, &candidate).is_err());
    assert!(repo.append_snapshot(&root, &candidate).is_err());
    assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
    assert_eq!(
        names(&root),
        before,
        "complete unsupported records are not repaired"
    );
}

#[test]
fn schemas1_through7_reject_launcher_fields_and_duplicate_keys_without_repair_or_loss() {
    for (fixture, version) in [
        ("loop", 1),
        ("midi", 2),
        ("effects", 3),
        ("routing", 4),
        ("mixing", 5),
        ("takes", 6),
        ("groups", 7),
    ] {
        let original = fs::read(examples().join(fixture).join("project.json")).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(value["document"]["version"], version);
        let revision = value["revision"].as_u64().unwrap();
        for field in ["scenes", "launcher_slots"] {
            let mut invalid = value.clone();
            invalid["document"][field] = serde_json::json!([]);
            assert_refused_without_write(&serde_json::to_vec(&invalid).unwrap(), revision);
        }
        let document = serde_json::to_string(&value["document"]).unwrap();
        let duplicate = document.replacen(
            &format!("\"version\":{version}"),
            &format!("\"version\":{version},\"version\":{version}"),
            1,
        );
        assert_ne!(duplicate, document);
        assert_refused_without_write(
            format!("{{\"revision\":{revision},\"document\":{duplicate}}}").as_bytes(),
            revision,
        );
    }
}

fn launcher_snapshot() -> ProjectSnapshot {
    let mut controller = ProjectController::from_snapshot(rich_project()).unwrap();
    let comp = controller.snapshot().document.clips()[0].id();
    let notes = controller.snapshot().document.clips()[1].id();
    for clip in [comp, notes] {
        controller
            .execute(EditCommand::DuplicateClip {
                clip,
                start: beat(8),
            })
            .unwrap();
    }
    let document = &controller.snapshot().document;
    let audio_track = document.clip_context(comp).unwrap().track();
    let note_track = document.clip_context(notes).unwrap().track();
    let mut value = serde_json::to_value(controller.snapshot()).unwrap();
    let d = value["document"].as_object_mut().unwrap();
    let next = d["next_id"].as_u64().unwrap();
    d.insert("next_id".into(), serde_json::json!(next + 5));
    d.insert(
        "scenes".into(),
        serde_json::json!([
            {"id":next,"name":"Prises + mélodie ♫","quantization":"Bar"},
            {"id":next+1,"name":"Arrêt explicite","quantization":"Quarter"}
        ]),
    );
    d.insert(
        "launcher_slots".into(),
        serde_json::json!([
            {"id":next+2,"track":audio_track,"scene":next,"content":{"kind":"Clip","clip":comp}},
            {"id":next+3,"track":note_track,"scene":next,"content":{"kind":"Clip","clip":notes}},
            {"id":next+4,"track":audio_track,"scene":next+1,"content":{"kind":"Stop"}}
        ]),
    );
    d.get_mut("placements")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .retain(|p| p["clip"] != serde_json::json!(comp) && p["clip"] != serde_json::json!(notes));
    let snapshot: ProjectSnapshot = serde_json::from_value(value).unwrap();
    snapshot.document.validate().unwrap();
    snapshot
}

#[test]
fn schema9_launcher_comp_notes_stop_slots_roundtrip_journal_undo_redo_and_relocation() {
    let dir = TestDir::new();
    let root = dir.path("launcher");
    let initial = launcher_snapshot();
    copy_media(&root, "takes", &initial);
    let repo = DirectoryRepository::new();
    assert!(repo.save(&root, &initial).unwrap().durable);
    let manifest = fs::read(root.join("project.json")).unwrap();
    assert_eq!(repo.load(&root).unwrap(), initial);
    let mut controller = ProjectController::from_snapshot(initial.clone()).unwrap();
    let clip = initial.document.launcher_slots()[0].clip().unwrap();
    controller
        .execute(EditCommand::SetClipProperties {
            clip,
            gain: 0.625,
            reverse: false,
        })
        .unwrap();
    let edited = controller.snapshot().document.clone();
    assert_eq!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .sequence,
        1
    );
    assert!(controller.undo());
    assert_eq!(controller.snapshot().document, initial.document);
    assert_eq!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .sequence,
        2
    );
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, edited);
    assert_eq!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .sequence,
        3
    );
    let recovered = repo.recover(&root).unwrap();
    assert_eq!(recovered.snapshot, *controller.snapshot());
    assert_eq!(recovered.sequence, 3);
    assert_eq!(fs::read(root.join("project.json")).unwrap(), manifest);
    repo.save(&root, controller.snapshot()).unwrap();
    let relocated = dir.path("another-directory");
    fs::rename(&root, &relocated).unwrap();
    assert_eq!(
        DirectoryRepository::new().load(&relocated).unwrap(),
        *controller.snapshot()
    );
    assert!(backups(&relocated).is_empty(), "schema9 is already current");
    for asset in initial.document.assets() {
        assert_eq!(
            fs::read(relocated.join(asset.relative_path())).unwrap(),
            fs::read(examples().join("takes").join(asset.relative_path())).unwrap()
        );
    }
}

#[test]
fn schema9_new_objects_are_strict_and_dual_context_cannot_overwrite_a_project() {
    let base = launcher_snapshot();
    let value = serde_json::to_value(&base).unwrap();
    for case in 0..4 {
        let mut invalid = value.clone();
        match case {
            0 => invalid["document"]["scenes"][0]["future"] = serde_json::json!({"valuable":true}),
            1 => invalid["document"]["launcher_slots"][0]["future"] = serde_json::json!(true),
            2 => {
                invalid["document"]["launcher_slots"][0]["content"]["future"] =
                    serde_json::json!(true)
            }
            _ => invalid["document"]["version"] = serde_json::json!(13),
        }
        assert_refused_without_write(&serde_json::to_vec(&invalid).unwrap(), base.revision.0);
    }
    // A duplicate nested key must be rejected before conversion through Value.
    for needle in ["\"quantization\":\"Bar\"", "\"kind\":\"Stop\""] {
        let text = serde_json::to_string(&base).unwrap();
        let invalid = text.replacen(needle, &format!("{needle},{needle}"), 1);
        assert_ne!(invalid, text);
        assert_refused_without_write(invalid.as_bytes(), base.revision.0);
    }
    let dir = TestDir::new();
    let root = dir.path("dual-context");
    copy_media(&root, "takes", &base);
    let repo = DirectoryRepository::new();
    repo.save(&root, &base).unwrap();
    repo.append_snapshot(&root, &base).unwrap();
    let manifest = fs::read(root.join("project.json")).unwrap();
    let journal = fs::read(root.join("journal.bin")).unwrap();
    let mut invalid = value;
    let slot = invalid["document"]["launcher_slots"][0].clone();
    invalid["document"]["placements"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "clip":slot["content"]["clip"],"track":slot["track"],"start":0
        }));
    invalid["revision"] = serde_json::json!(base.revision.0 + 1);
    let invalid: ProjectSnapshot = serde_json::from_value(invalid).unwrap();
    assert!(repo.save(&root, &invalid).is_err());
    assert!(repo.append_snapshot(&root, &invalid).is_err());
    assert_eq!(fs::read(root.join("project.json")).unwrap(), manifest);
    assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
    assert_eq!(repo.load(&root).unwrap(), base);
}
