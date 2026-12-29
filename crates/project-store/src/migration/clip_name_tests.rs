//! Schema9 labels and clip deletion are durable edits, never media operations.
use super::tests::{backup_name, names, raw_journal, raw_record};
use super::*;
use crate::tests::{TestDir, import_project};
use studio_application::{EditCommand, ProjectController};
use studio_domain::{ProjectDocument, SynthParameters};
use studio_realtime_contracts::{EffectProgram, LaunchQuantization, TICKS_PER_BEAT};

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name)
            .join("project.json"),
    )
    .unwrap()
}
fn copy_media(root: &Path, name: &str, snapshot: &ProjectSnapshot) {
    fs::create_dir_all(root.join("media")).unwrap();
    for asset in snapshot.document.assets() {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(name)
                .join(asset.relative_path()),
            root.join(asset.relative_path()),
        )
        .unwrap();
    }
}
fn backup_names(root: &Path) -> Vec<String> {
    names(root)
        .into_iter()
        .filter(|n| n.starts_with("migration-"))
        .collect()
}
fn assert_refused_without_write(bytes: &[u8], revision: u64) {
    assert!(decode_snapshot(bytes).is_err());
    let dir = TestDir::new();
    let root = dir.path("unsupported");
    fs::create_dir(&root).unwrap();
    let candidate = ProjectSnapshot {
        revision: ProjectRevision(revision + 1),
        document: ProjectDocument::new("Preserve originals"),
    };
    let repo = DirectoryRepository::new();
    fs::write(root.join("project.json"), bytes).unwrap();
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
    assert_eq!(names(&root), before);
}

#[test]
fn schema8_to9_only_adds_null_labels_preserves_audio_launcher_and_exact_backups() {
    for name in ["launcher", "scenes"] {
        let original = fixture(name);
        let old: VersionEightSnapshot = serde_json::from_slice(&original).unwrap();
        assert_eq!(old.document.version, 8);
        let decoded = decode_snapshot(&original).unwrap();
        assert!(decoded.legacy);
        assert_eq!(decoded.snapshot.document.version(), 12);
        assert!(
            decoded
                .snapshot
                .document
                .clips()
                .iter()
                .all(|c| c.name().is_none())
        );
        let mut expected: serde_json::Value = serde_json::from_slice(&original).unwrap();
        super::timing_tests::expect_schema12(&mut expected);
        expected["document"]["automation"] = serde_json::json!([]);
        for clip in expected["document"]["clips"].as_array_mut().unwrap() {
            clip["name"] = serde_json::Value::Null;
        }
        let expected: ProjectSnapshot = serde_json::from_value(expected).unwrap();
        assert_eq!(decoded.snapshot, expected);
        let dir = TestDir::new();
        let root = dir.path("legacy8");
        copy_media(&root, name, &expected);
        fs::write(root.join("project.json"), &original).unwrap();
        fs::write(root.join("previous.json"), &original).unwrap();
        let journal = raw_journal(&original, 41, expected.revision.0);
        fs::write(root.join("journal.bin"), &journal).unwrap();
        let repo = DirectoryRepository::new();
        let before = names(&root);
        assert_eq!(repo.load(&root).unwrap(), expected);
        assert_eq!(repo.recover(&root).unwrap().snapshot, expected);
        assert_eq!(names(&root), before, "reads must not publish a migration");
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
        let mut controller = ProjectController::from_snapshot(expected).unwrap();
        let clip = controller.snapshot().document.clips()[0].id();
        controller
            .execute(EditCommand::SetClipName {
                clip,
                name: Some("Écho · version ♫".into()),
            })
            .unwrap();
        let ack = repo.append_snapshot(&root, controller.snapshot()).unwrap();
        assert!(ack.durable);
        assert_eq!(ack.sequence, 42);
        for manifest in ["project.json", "previous.json"] {
            assert_eq!(
                fs::read(root.join(backup_name(manifest, &original))).unwrap(),
                original
            );
        }
        assert_eq!(
            fs::read(root.join(backup_name("journal.bin", &journal))).unwrap(),
            journal
        );
        assert_eq!(
            repo.recover(&root).unwrap().snapshot,
            *controller.snapshot()
        );
        let backups = backup_names(&root);
        controller
            .execute(EditCommand::SetClipName { clip, name: None })
            .unwrap();
        repo.append_snapshot(&root, controller.snapshot()).unwrap();
        assert_eq!(backup_names(&root), backups);
        repo.save(&root, controller.snapshot()).unwrap();
        assert_eq!(repo.load(&root).unwrap(), *controller.snapshot());
        assert_eq!(fs::read(root.join("previous.json")).unwrap(), original);
        for asset in controller.snapshot().document.assets() {
            assert_eq!(
                content_hash(&root.join(asset.relative_path())).unwrap(),
                asset.hash()
            );
        }
    }
}

#[test]
fn saving_schema8_without_a_prior_current_append_backs_up_manifest_and_journal() {
    let original = fixture("launcher");
    let initial = decode_snapshot(&original).unwrap().snapshot;
    let dir = TestDir::new();
    let root = dir.path("save-only8");
    copy_media(&root, "launcher", &initial);
    fs::write(root.join("project.json"), &original).unwrap();
    fs::write(root.join("previous.json"), &original).unwrap();
    let journal = raw_journal(&original, 41, initial.revision.0);
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let repo = DirectoryRepository::new();
    let receipt = repo.save(&root, &initial).unwrap();
    assert!(receipt.durable);
    assert_eq!(repo.load(&root).unwrap(), initial);
    for manifest in ["project.json", "previous.json"] {
        assert_eq!(
            fs::read(root.join(backup_name(manifest, &original))).unwrap(),
            original
        );
    }
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &journal))).unwrap(),
        journal
    );
    let before = backup_names(&root);
    repo.save(&root, &initial).unwrap();
    assert_eq!(backup_names(&root), before);
    assert_eq!(fs::read(root.join("previous.json")).unwrap(), original);
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("project.json")).unwrap()).unwrap();
    assert_eq!(written["document"]["version"], 12);
    assert!(
        written["document"]["clips"]
            .as_array()
            .unwrap()
            .iter()
            .all(|clip| clip["name"].is_null())
    );
}

#[test]
fn schemas1_through8_reject_injected_or_duplicate_clip_labels_without_loss() {
    for (name, version) in [
        ("loop", 1),
        ("midi", 2),
        ("effects", 3),
        ("routing", 4),
        ("mixing", 5),
        ("takes", 6),
        ("groups", 7),
        ("launcher", 8),
    ] {
        let original = fixture(name);
        let value: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(value["document"]["version"], version);
        let revision = value["revision"].as_u64().unwrap();
        for label in [
            serde_json::Value::Null,
            serde_json::json!("Valuable future label"),
        ] {
            let mut invalid = value.clone();
            invalid["document"]["clips"][0]["name"] = label;
            assert_refused_without_write(&serde_json::to_vec(&invalid).unwrap(), revision);
        }
        // Validate original bytes rather than a Value whose parser drops duplicates.
        let text = serde_json::to_string(&value).unwrap();
        let clip_id = value["document"]["clips"][0]["id"].as_u64().unwrap();
        let needle = format!("\"id\":{clip_id}");
        let invalid = text.replacen(&needle, &format!("{needle},{needle}"), 1);
        assert_ne!(text, invalid);
        assert_refused_without_write(invalid.as_bytes(), revision);
    }
}

#[test]
fn schema9_requires_explicit_valid_clip_labels_and_rejects_unknown_or_duplicate_fields() {
    let current = decode_snapshot(&fixture("launcher")).unwrap().snapshot;
    let value = serde_json::to_value(&current).unwrap();
    for case in 0..8 {
        let mut invalid = value.clone();
        match case {
            0 => {
                invalid["document"]["clips"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("name");
            }
            1 => invalid["document"]["clips"][0]["name"] = serde_json::json!(137),
            2 => invalid["document"]["clips"][0]["future_name"] = serde_json::json!("Preserve"),
            3 => invalid["document"]["version"] = serde_json::json!(13),
            4 => invalid["document"]["clips"][0]["name"] = serde_json::json!(" "),
            5 => invalid["document"]["clips"][0]["name"] = serde_json::json!("é".repeat(257)),
            6 => invalid["document"]["clips"][0]["name"] = serde_json::json!("line\nbreak"),
            _ => invalid["document"]["clips"][0]["name"] = serde_json::json!("hidden\0value"),
        }
        let bytes = serde_json::to_vec(&invalid).unwrap();
        // Domain-invalid names parse as typed data, then fail repository validation.
        if case >= 4 {
            let dir = TestDir::new();
            let root = dir.path("invalid-name");
            fs::create_dir(&root).unwrap();
            fs::write(root.join("project.json"), &bytes).unwrap();
            let repo = DirectoryRepository::new();
            assert!(repo.load(&root).is_err());
            assert!(repo.save(&root, &current).is_err());
            assert!(repo.append_snapshot(&root, &current).is_err());
            assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
            fs::remove_file(root.join("project.json")).unwrap();
            let journal = raw_journal(&bytes, 1, current.revision.0);
            fs::write(root.join("journal.bin"), &journal).unwrap();
            assert!(repo.recover(&root).is_err());
            assert!(repo.save(&root, &current).is_err());
            assert!(repo.append_snapshot(&root, &current).is_err());
            assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
        } else {
            assert_refused_without_write(&bytes, current.revision.0);
        }
    }
    let text = serde_json::to_string(&current).unwrap();
    let invalid = text.replacen("\"name\":null", "\"name\":null,\"name\":\"Valuable\"", 1);
    assert_ne!(text, invalid);
    assert_refused_without_write(invalid.as_bytes(), current.revision.0);
}

#[test]
fn schema8_backup_interruption_or_corruption_blocks_save_and_append_preserving_originals() {
    let original = fixture("launcher");
    let snapshot = decode_snapshot(&original).unwrap().snapshot;
    for stage in [
        BackupStage::FileSynced,
        BackupStage::Published,
        BackupStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = dir.path("interrupted8");
        copy_media(&root, "launcher", &snapshot);
        fs::write(root.join("project.json"), &original).unwrap();
        let journal = raw_journal(&original, 1, snapshot.revision.0);
        fs::write(root.join("journal.bin"), &journal).unwrap();
        let directory = Directory::open(&root, false).unwrap();
        assert!(backup_impl(&directory, true, false, Some(stage)).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
        let backup = root.join(backup_name("project.json", &original));
        fs::write(&backup, b"corrupt preserved backup").unwrap();
        let repo = DirectoryRepository::new();
        assert!(repo.save(&root, &snapshot).is_err());
        assert!(repo.append_snapshot(&root, &snapshot).is_err());
        assert_eq!(fs::read(&backup).unwrap(), b"corrupt preserved backup");
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
    }
}

#[test]
fn schema8_mixed_revisions_are_backed_up_once_before_first_schema9_append_and_tail_recovery() {
    let original = fixture("launcher");
    let initial = decode_snapshot(&original).unwrap().snapshot;
    let mut legacy_value: serde_json::Value = serde_json::from_slice(&original).unwrap();
    legacy_value["revision"] = serde_json::json!(initial.revision.0 + 1);
    legacy_value["document"]["name"] = serde_json::json!("Journal legacy8 · seconde révision");
    let second = serde_json::to_vec(&legacy_value).unwrap();
    let mut legacy_journal = raw_journal(&original, 41, initial.revision.0);
    legacy_journal.extend(raw_record(&second, 42, initial.revision.0 + 1));
    let dir = TestDir::new();
    let root = dir.path("mixed8");
    copy_media(&root, "launcher", &initial);
    fs::write(root.join("project.json"), &original).unwrap();
    fs::write(root.join("journal.bin"), &legacy_journal).unwrap();
    let repo = DirectoryRepository::new();
    let recovered = repo.recover(&root).unwrap();
    assert_eq!(recovered.sequence, 42);
    assert_eq!(
        recovered.snapshot.document.name(),
        "Journal legacy8 · seconde révision"
    );
    let mut controller = ProjectController::from_snapshot(recovered.snapshot).unwrap();
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::SetClipName {
            clip,
            name: Some("Dernière version ♫".into()),
        })
        .unwrap();
    assert_eq!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .sequence,
        43
    );
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &legacy_journal))).unwrap(),
        legacy_journal
    );
    let mixed = fs::read(root.join("journal.bin")).unwrap();
    assert_eq!(&mixed[..legacy_journal.len()], legacy_journal);
    let backups = backup_names(&root);
    let mut torn = mixed.clone();
    torn.extend_from_slice(&[0x34, 0x12]);
    fs::write(root.join("journal.bin"), &torn).unwrap();
    let recovered = repo.recover(&root).unwrap();
    assert!(recovered.incomplete_tail);
    assert_eq!(recovered.snapshot, *controller.snapshot());
    assert_eq!(
        fs::read(root.join("journal.bin")).unwrap(),
        torn,
        "recovery only inspects"
    );
    controller
        .execute(EditCommand::SetClipName { clip, name: None })
        .unwrap();
    assert_eq!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .sequence,
        44
    );
    assert_eq!(backup_names(&root), backups);
    assert_eq!(
        repo.recover(&root).unwrap().snapshot,
        *controller.snapshot()
    );
    repo.save(&root, controller.snapshot()).unwrap();
    assert_eq!(repo.load(&root).unwrap(), *controller.snapshot());
}

#[test]
fn clip_names_copy_independence_deletion_undo_redo_and_relocation_preserve_media_and_devices() {
    let dir = TestDir::new();
    let root = dir.path("clip-edits");
    let source = dir.fixture();
    let source_bytes = fs::read(&source).unwrap();
    let repo = DirectoryRepository::new();
    let initial = import_project(&repo, &root, &source);
    let audio = initial.document.clips()[0].id();
    let track = initial.document.clip_context(audio).unwrap().track();
    let mut document = initial.document;
    document.create_take_set(audio).unwrap();
    document
        .add_effect(
            track,
            EffectProgram::Reverb {
                room_size: 0.375,
                damping: 0.625,
                mix: 0.25,
            },
        )
        .unwrap();
    let notes = document
        .create_instrument_clip(
            "Mélodie source".into(),
            beat(1),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(notes, 64, 101, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    let scene = document
        .create_scene("Scène".into(), LaunchQuantization::Bar)
        .unwrap();
    let slot = document.move_clip_to_launcher(notes, scene).unwrap();
    let mut controller = ProjectController::new(document).unwrap();
    controller
        .execute(EditCommand::SetClipName {
            clip: audio,
            name: Some("Voix · originale".into()),
        })
        .unwrap();
    controller
        .execute(EditCommand::DuplicateClip {
            clip: audio,
            start: beat(2),
        })
        .unwrap();
    let copy = controller.snapshot().document.clips().last().unwrap().id();
    assert_eq!(
        controller.snapshot().document.clip(copy).unwrap().name(),
        Some("Voix · originale")
    );
    controller
        .execute(EditCommand::SetClipName {
            clip: copy,
            name: Some("Voix · écho".into()),
        })
        .unwrap();
    assert_eq!(
        controller.snapshot().document.clip(audio).unwrap().name(),
        Some("Voix · originale")
    );
    controller
        .execute(EditCommand::SetClipName {
            clip: notes,
            name: Some("Mélodie · variation".into()),
        })
        .unwrap();
    let before = controller.snapshot().clone();
    repo.save(&root, &before).unwrap();
    for clip in [audio, notes] {
        controller
            .execute(EditCommand::RemoveClip { clip })
            .unwrap();
        let deleted = controller.snapshot().clone();
        assert!(deleted.document.clip(clip).is_none());
        assert!(deleted.document.clip_context(clip).is_none());
        if clip == notes {
            assert!(deleted.document.launcher_slot(slot).is_none());
            assert!(deleted.document.patterns().is_empty());
        }
        assert_eq!(deleted.document.tracks(), before.document.tracks());
        assert_eq!(deleted.document.devices(), before.document.devices());
        assert_eq!(deleted.document.routing(), before.document.routing());
        assert_eq!(deleted.document.assets(), before.document.assets());
        repo.append_snapshot(&root, &deleted).unwrap();
        assert_eq!(repo.recover(&root).unwrap().snapshot, deleted);
        assert!(controller.undo());
        assert!(controller.snapshot().revision.0 > deleted.revision.0);
        assert!(controller.snapshot().document.clip(clip).is_some());
        repo.append_snapshot(&root, controller.snapshot()).unwrap();
        assert!(controller.redo());
        assert!(controller.snapshot().document.clip(clip).is_none());
        repo.append_snapshot(&root, controller.snapshot()).unwrap();
        assert!(controller.undo());
        assert_eq!(controller.snapshot().document, before.document);
        repo.append_snapshot(&root, controller.snapshot()).unwrap();
        assert_eq!(
            repo.recover(&root).unwrap().snapshot,
            *controller.snapshot()
        );
    }
    controller
        .execute(EditCommand::SetClipName {
            clip: copy,
            name: None,
        })
        .unwrap();
    assert_eq!(
        controller.snapshot().document.clip(copy).unwrap().name(),
        None
    );
    repo.append_snapshot(&root, controller.snapshot()).unwrap();
    repo.save(&root, controller.snapshot()).unwrap();
    let relocated = dir.path("portable");
    fs::rename(&root, &relocated).unwrap();
    assert_eq!(
        DirectoryRepository::new().load(&relocated).unwrap(),
        *controller.snapshot()
    );
    assert_eq!(fs::read(&source).unwrap(), source_bytes);
    for asset in controller.snapshot().document.assets() {
        assert_eq!(
            fs::read(relocated.join(asset.relative_path())).unwrap(),
            source_bytes
        );
    }
    assert!(
        backup_names(&relocated).is_empty(),
        "current edits require no legacy migration"
    );
}
