use super::*;
use crate::journal::JournalStage;
use crate::tests::TestDir;
use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    ClipContent, DeviceKind, DrumPad, PadId, ProjectDocument, SampleParameters, SamplerProgram,
    SynthParameters,
};
use studio_realtime_contracts::TICKS_PER_BEAT;

const LEGACY_LOOP: &[u8] = include_bytes!("../../../../examples/loop/project.json");
const VERSION_TWO_MIDI: &[u8] = include_bytes!("../../../../examples/midi/project.json");
const VERSION_THREE_FX: &[u8] = include_bytes!("../../../../examples/effects/project.json");

#[test]
fn real_v3_inserts_migrate_to_v9_and_mixed_journal_preserves_exact_originals() {
    let dir = TestDir::new();
    let root = dir.path("v3-fx");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("media")).unwrap();
    fs::write(root.join("project.json"), VERSION_THREE_FX).unwrap();
    let repo = DirectoryRepository::new();
    let snapshot = repo.load(&root).unwrap();
    for asset in snapshot.document.assets() {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/effects")
                .join(asset.relative_path()),
            root.join(asset.relative_path()),
        )
        .unwrap();
    }
    assert_eq!(snapshot.document.version(), 12);
    assert_eq!(
        snapshot.document.routing().connections().len(),
        snapshot.document.tracks().len()
    );
    assert_eq!(snapshot.document.tracks()[0].effects().len(), 3);
    assert_eq!(
        fs::read(root.join("project.json")).unwrap(),
        VERSION_THREE_FX
    );
    assert!(!names(&root).iter().any(|n| n.starts_with("migration-")));
    let original = raw_journal(VERSION_THREE_FX, 1, snapshot.revision.0);
    fs::write(root.join("journal.bin"), &original).unwrap();
    let mut c = ProjectController::from_snapshot(snapshot).unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::SetTrackMix {
        track,
        gain: 0.5,
        pan: 0.0,
        muted: false,
    })
    .unwrap();
    let receipt = repo.append_snapshot(&root, c.snapshot()).unwrap();
    assert!(receipt.durable);
    assert_eq!(
        fs::read(root.join(backup_name("project.json", VERSION_THREE_FX))).unwrap(),
        VERSION_THREE_FX
    );
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &original))).unwrap(),
        original
    );
    assert_eq!(repo.recover(&root).unwrap().snapshot, *c.snapshot());
    repo.save(&root, c.snapshot()).unwrap();
    assert_eq!(repo.load(&root).unwrap(), *c.snapshot());
    assert_eq!(
        fs::read(root.join("previous.json")).unwrap(),
        VERSION_THREE_FX
    );
}

#[test]
fn v3_cannot_smuggle_routing_or_buses_and_v4_requires_explicit_routing() {
    for malformed in 0..3 {
        let mut value: serde_json::Value = serde_json::from_slice(VERSION_THREE_FX).unwrap();
        match malformed {
            0 => value["document"]["routing"] = serde_json::json!({"connections":[]}),
            1 => value["document"]["tracks"][0]["kind"] = serde_json::json!("Bus"),
            _ => value["document"]["version"] = serde_json::json!(4),
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        let dir = TestDir::new();
        let root = dir.path("refused");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("project.json"), &bytes).unwrap();
        assert!(decode_snapshot(&bytes).is_err());
        let repo = DirectoryRepository::new();
        assert!(repo.load(&root).is_err());
        let good = decode_snapshot(VERSION_THREE_FX).unwrap().snapshot;
        assert!(repo.save(&root, &good).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
    }
}

#[test]
fn legacy_versions_cannot_introduce_new_bus_capability() {
    for bytes in [LEGACY_LOOP, VERSION_TWO_MIDI] {
        let mut value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        value["document"]["tracks"][0]["kind"] = serde_json::json!("Bus");
        assert!(decode_snapshot(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}

#[test]
fn real_v2_instruments_migrate_to_v9_with_exact_backup_and_no_implicit_fx() {
    let dir = TestDir::new();
    let root = dir.path("v2-midi");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("project.json"), VERSION_TWO_MIDI).unwrap();
    let repo = DirectoryRepository::new();
    let before = names(&root);
    let snapshot = repo.load(&root).unwrap();
    assert_eq!(snapshot.document.version(), 12);
    assert!(
        snapshot
            .document
            .tracks()
            .iter()
            .all(|t| !t.solo() && t.effects().is_empty())
    );
    assert!(!snapshot.document.patterns().is_empty());
    assert!(!snapshot.document.devices().is_empty());
    assert_eq!(names(&root), before);
    assert_eq!(
        fs::read(root.join("project.json")).unwrap(),
        VERSION_TWO_MIDI
    );
    repo.save(&root, &snapshot).unwrap();
    assert_eq!(
        fs::read(root.join(backup_name("project.json", VERSION_TWO_MIDI))).unwrap(),
        VERSION_TWO_MIDI
    );
    assert_eq!(
        fs::read(root.join("previous.json")).unwrap(),
        VERSION_TWO_MIDI
    );
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    for key in ["solo", "effects"] {
        let mut future: serde_json::Value = serde_json::from_slice(VERSION_TWO_MIDI).unwrap();
        future["document"]["tracks"][0][key] = serde_json::json!(null);
        assert!(decode_snapshot(&serde_json::to_vec(&future).unwrap()).is_err());
    }
}
pub(super) fn names(root: &Path) -> Vec<String> {
    let mut result: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_str().unwrap().to_owned())
        .collect();
    result.sort();
    result
}
pub(super) fn backup_name(name: &str, bytes: &[u8]) -> String {
    let (stem, ext) = name.rsplit_once('.').unwrap();
    format!("migration-v1-{stem}-{:x}.{ext}", Sha256::digest(bytes))
}
fn legacy_value(snapshot: &ProjectSnapshot) -> serde_json::Value {
    let mut value = serde_json::to_value(snapshot).unwrap();
    super::timing_tests::strip_timing(&mut value);
    let document = value["document"].as_object_mut().unwrap();
    assert!(document["patterns"].as_array().unwrap().is_empty());
    assert!(document["devices"].as_array().unwrap().is_empty());
    document.remove("take_sets");
    document.remove("track_groups");
    document.remove("automation");
    document.remove("scenes");
    document.remove("launcher_slots");
    document.remove("routing");
    document.remove("patterns");
    document.remove("devices");
    document.insert("version".into(), serde_json::json!(1));
    for track in document["tracks"].as_array().unwrap().clone() {
        assert!(track["device"].is_null());
    }
    for track in document.get_mut("tracks").unwrap().as_array_mut().unwrap() {
        track.as_object_mut().unwrap().remove("device");
        track.as_object_mut().unwrap().remove("solo");
        track.as_object_mut().unwrap().remove("effects");
    }
    for clip in document.get_mut("clips").unwrap().as_array_mut().unwrap() {
        let clip = clip.as_object_mut().unwrap();
        clip.remove("name");
        clip.remove("comp_crossfades");
        let content = clip.remove("content").unwrap();
        assert_eq!(content["kind"], "Audio");
        for key in ["asset", "source_offset", "source_length"] {
            clip.insert(key.into(), content[key].clone());
        }
    }
    value
}
pub(super) fn raw_record(payload: &[u8], sequence: u64, revision: u64) -> Vec<u8> {
    let mut record = Vec::new();
    record.extend_from_slice(&((payload.len() + 52) as u32).to_le_bytes());
    record.extend_from_slice(&sequence.to_le_bytes());
    record.extend_from_slice(&revision.to_le_bytes());
    record.extend_from_slice(payload);
    let checksum = Sha256::digest(&record);
    record.extend_from_slice(&checksum);
    record
}
pub(super) fn raw_journal(payload: &[u8], sequence: u64, revision: u64) -> Vec<u8> {
    let mut bytes = b"STUJNL01\x01\0\0\0\x10\0\0\0".to_vec();
    bytes.extend_from_slice(&raw_record(payload, sequence, revision));
    bytes
}
fn fixture_project(dir: &TestDir) -> PathBuf {
    let root = dir.path("legacy-loop");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("media")).unwrap();
    fs::write(root.join("project.json"), LEGACY_LOOP).unwrap();
    let snapshot = decode_snapshot(LEGACY_LOOP).unwrap().snapshot;
    for asset in snapshot.document.assets() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/loop")
            .join(asset.relative_path());
        fs::copy(source, root.join(asset.relative_path())).unwrap();
    }
    root
}
#[test]
fn real_v1_fixture_is_migrated_only_in_memory_without_changing_audio_or_original_bytes() {
    let dir = TestDir::new();
    let root = fixture_project(&dir);
    let repo = DirectoryRepository::new();
    let before = names(&root);
    let mut signals = Vec::new();
    for asset in decode_snapshot(LEGACY_LOOP)
        .unwrap()
        .snapshot
        .document
        .assets()
    {
        signals.push((
            asset.relative_path().to_owned(),
            decode_wav(&root.join(asset.relative_path())).unwrap(),
        ));
    }
    let snapshot = repo.load(&root).unwrap();
    assert_eq!(snapshot.document.version(), 12);
    assert_eq!(snapshot.revision.0, 3);
    assert_eq!(snapshot.document.id().get(), 1);
    assert!(snapshot.document.patterns().is_empty());
    assert!(snapshot.document.devices().is_empty());
    assert!(
        snapshot
            .document
            .tracks()
            .iter()
            .all(|t| t.device().is_none())
    );
    assert_eq!(
        snapshot
            .document
            .clips()
            .iter()
            .map(|c| c.id().get())
            .collect::<Vec<_>>(),
        [4, 7, 10]
    );
    assert!(snapshot.document.clips().iter().all(|c| matches!(
        c.content(),
        ClipContent::Audio {
            source_length: SourceFrame(192000),
            ..
        }
    )));
    assert_eq!(fs::read(root.join("project.json")).unwrap(), LEGACY_LOOP);
    assert_eq!(names(&root), before);
    repo.save(&root, &snapshot).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("project.json")).unwrap()).unwrap();
    assert_eq!(manifest["document"]["version"], 12);
    assert_eq!(manifest["document"]["next_id"], 11);
    assert_eq!(
        fs::read(root.join(backup_name("project.json", LEGACY_LOOP))).unwrap(),
        LEGACY_LOOP
    );
    assert_eq!(fs::read(root.join("previous.json")).unwrap(), LEGACY_LOOP);
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    for (path, audio) in signals {
        assert_eq!(decode_wav(&root.join(path)).unwrap(), audio);
    }
}
#[test]
fn mixed_legacy_and_v2_journal_hashes_original_payload_and_retains_exact_backups() {
    let dir = TestDir::new();
    let root = fixture_project(&dir);
    let repo = DirectoryRepository::new();
    let original = raw_journal(LEGACY_LOOP, 1, 3);
    fs::write(root.join("journal.bin"), &original).unwrap();
    let mut controller = ProjectController::from_snapshot(repo.load(&root).unwrap()).unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Synth".into(),
            start: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
            length: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
            params: SynthParameters::default(),
        })
        .unwrap();
    let clip = controller.snapshot().document.clips().last().unwrap().id();
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 60,
            velocity: 90,
            start: BeatTime::from_ticks(137),
            length: BeatTime::from_ticks(TICKS_PER_BEAT),
        })
        .unwrap();
    let snapshot = controller.snapshot().clone();
    let receipt = repo.append_snapshot(&root, &snapshot).unwrap();
    assert_eq!(receipt.sequence, 2);
    assert!(receipt.durable);
    assert_eq!(
        &fs::read(root.join("journal.bin")).unwrap()[..original.len()],
        original
    );
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &original))).unwrap(),
        original
    );
    assert_eq!(
        fs::read(root.join(backup_name("project.json", LEGACY_LOOP))).unwrap(),
        LEGACY_LOOP
    );
    assert_eq!(repo.recover(&root).unwrap().snapshot, snapshot);
    assert!(repo.recover(&root).unwrap().recovered);
    repo.save(&root, &snapshot).unwrap();
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &original))).unwrap(),
        original
    );
}
#[test]
fn legacy_journal_without_manifest_is_readable_and_backed_up_before_a_v2_save() {
    let dir = TestDir::new();
    let root = fixture_project(&dir);
    let repo = DirectoryRepository::new();
    fs::remove_file(root.join("project.json")).unwrap();
    let original = raw_journal(LEGACY_LOOP, 7, 3);
    fs::write(root.join("journal.bin"), &original).unwrap();
    let recovered = repo.recover(&root).unwrap();
    assert!(recovered.recovered);
    assert_eq!(recovered.sequence, 7);
    repo.save(&root, &recovered.snapshot).unwrap();
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &original))).unwrap(),
        original
    );
    assert_eq!(repo.load(&root).unwrap(), recovered.snapshot);
}
#[test]
fn unknown_legacy_fields_values_or_future_versions_are_refused_without_any_write() {
    let dir = TestDir::new();
    let root = fixture_project(&dir);
    let repo = DirectoryRepository::new();
    for scenario in 0..6 {
        let mut value: serde_json::Value = serde_json::from_slice(LEGACY_LOOP).unwrap();
        match scenario {
            0 => value["document"]["future"] = serde_json::json!({"important":true}),
            1 => value["document"]["clips"][0]["stretch"] = serde_json::json!(1.0),
            2 => value["document"]["tracks"][0]["device"] = serde_json::json!(42),
            3 => value["document"]["version"] = serde_json::json!(6),
            4 => value["document"]["clips"][0]["source_length"] = serde_json::json!(0),
            _ => value["document"]["tracks"][0]["kind"] = serde_json::json!("Unknown"),
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(root.join("project.json"), &bytes).unwrap();
        let before = names(&root);
        assert!(repo.load(&root).is_err());
        let decoded = decode_snapshot(LEGACY_LOOP).unwrap().snapshot;
        assert!(repo.save(&root, &decoded).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
        assert_eq!(names(&root), before);
    }
}
#[test]
fn backup_interruptions_never_change_sources_and_corrupt_existing_backup_is_not_replaced() {
    for stage in [
        BackupStage::FileSynced,
        BackupStage::Published,
        BackupStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = fixture_project(&dir);
        let original = raw_journal(LEGACY_LOOP, 1, 3);
        fs::write(root.join("journal.bin"), &original).unwrap();
        let directory = Directory::open(&root, false).unwrap();
        assert!(backup_impl(&directory, true, false, Some(stage)).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), LEGACY_LOOP);
        assert_eq!(fs::read(root.join("journal.bin")).unwrap(), original);
        backup_impl(&directory, true, false, None).unwrap();
        assert_eq!(
            fs::read(root.join(backup_name("project.json", LEGACY_LOOP))).unwrap(),
            LEGACY_LOOP
        );
        assert_eq!(
            fs::read(root.join(backup_name("journal.bin", &original))).unwrap(),
            original
        );
    }
    let dir = TestDir::new();
    let root = fixture_project(&dir);
    let repo = DirectoryRepository::new();
    let snapshot = repo.load(&root).unwrap();
    let destination = root.join(backup_name("project.json", LEGACY_LOOP));
    fs::write(&destination, b"tampered").unwrap();
    assert!(repo.save(&root, &snapshot).is_err());
    assert_eq!(fs::read(destination).unwrap(), b"tampered");
    assert_eq!(fs::read(root.join("project.json")).unwrap(), LEGACY_LOOP);
}
#[test]
fn v2_publication_faults_always_have_a_durable_original_copy() {
    for stage in [
        SaveStage::NewManifestSynced,
        SaveStage::PreviousSynced,
        SaveStage::PreviousPublished,
        SaveStage::ManifestPublished,
        SaveStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = fixture_project(&dir);
        let repo = DirectoryRepository::new();
        let snapshot = repo.load(&root).unwrap();
        assert!(repo.save_impl(&root, &snapshot, Some(stage)).is_err());
        assert_eq!(
            fs::read(root.join(backup_name("project.json", LEGACY_LOOP))).unwrap(),
            LEGACY_LOOP
        );
        assert_eq!(repo.load(&root).unwrap(), snapshot);
    }
    for stage in [
        JournalStage::DependenciesSynced,
        JournalStage::RecordWritten,
        JournalStage::JournalSynced,
        JournalStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = fixture_project(&dir);
        let repo = DirectoryRepository::new();
        let original = raw_journal(LEGACY_LOOP, 1, 3);
        fs::write(root.join("journal.bin"), &original).unwrap();
        let mut controller = ProjectController::from_snapshot(repo.load(&root).unwrap()).unwrap();
        controller
            .execute(EditCommand::SetTrackMix {
                track: controller.snapshot().document.tracks()[0].id(),
                gain: 0.5,
                pan: 0.0,
                muted: false,
            })
            .unwrap();
        assert!(
            repo.append_impl(&root, controller.snapshot(), Some(stage))
                .is_err()
        );
        assert_eq!(
            fs::read(root.join(backup_name("journal.bin", &original))).unwrap(),
            original
        );
        assert_eq!(
            fs::read(root.join(backup_name("project.json", LEGACY_LOOP))).unwrap(),
            LEGACY_LOOP
        );
        assert!(repo.load(&root).is_ok());
    }
}
#[test]
fn cut_v2_record_after_v1_prefix_recovers_legacy_and_preserves_checksums_and_provenance() {
    let dir = TestDir::new();
    let root = dir.path("legacy-empty");
    fs::create_dir(&root).unwrap();
    let repo = DirectoryRepository::new();
    let base = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: ProjectDocument::new("Legacy empty"),
    };
    let legacy = serde_json::to_vec(&legacy_value(&base)).unwrap();
    fs::write(root.join("project.json"), &legacy).unwrap();
    let prefix = raw_journal(&legacy, 1, 0);
    let mut controller = ProjectController::from_snapshot(base.clone()).unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Notes".into(),
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
            params: SynthParameters::default(),
        })
        .unwrap();
    let payload = serde_json::to_vec(controller.snapshot()).unwrap();
    let record = raw_record(&payload, 2, 1);
    for cut in [
        0,
        1,
        3,
        4,
        11,
        19,
        20,
        record.len() - 33,
        record.len() - 32,
        record.len() - 1,
        record.len(),
    ] {
        let mut bytes = prefix.clone();
        bytes.extend_from_slice(&record[..cut]);
        fs::write(root.join("journal.bin"), &bytes).unwrap();
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(
            recovered.snapshot,
            if cut == record.len() {
                controller.snapshot().clone()
            } else {
                base.clone()
            }
        );
        assert_eq!(recovered.incomplete_tail, cut > 0 && cut < record.len());
    }
}
#[test]
fn previous_manifest_is_backed_up_and_mixed_journal_not_copied_on_every_edit() {
    let dir = TestDir::new();
    let root = fixture_project(&dir);
    let repo = DirectoryRepository::new();
    fs::write(root.join("previous.json"), LEGACY_LOOP).unwrap();
    let original = raw_journal(LEGACY_LOOP, 1, 3);
    fs::write(root.join("journal.bin"), &original).unwrap();
    let mut controller = ProjectController::from_snapshot(repo.load(&root).unwrap()).unwrap();
    for gain in [0.8, 0.7, 0.6] {
        let track = controller.snapshot().document.tracks()[0].id();
        controller
            .execute(EditCommand::SetTrackMix {
                track,
                gain,
                pan: 0.0,
                muted: false,
            })
            .unwrap();
        repo.append_snapshot(&root, controller.snapshot()).unwrap();
    }
    assert_eq!(
        names(&root)
            .iter()
            .filter(|name| name.starts_with("migration-v1-journal-"))
            .count(),
        1
    );
    assert_eq!(
        fs::read(root.join(backup_name("previous.json", LEGACY_LOOP))).unwrap(),
        LEGACY_LOOP
    );
}
#[test]
fn v2_schema_is_strict_and_note_command_serialization_roundtrips() {
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: ProjectDocument::new("Strict"),
    };
    let mut value = serde_json::to_value(&snapshot).unwrap();
    value["document"]["patterns"] =
        serde_json::json!([{"id":2,"name":"Bad","length":1000,"notes":[],"future":true}]);
    assert!(decode_snapshot(&serde_json::to_vec(&value).unwrap()).is_err());
    let command = EditCommand::CreateInstrumentClip {
        name: "Synth".into(),
        start: BeatTime::ZERO,
        length: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
        params: SynthParameters::default(),
    };
    let bytes = serde_json::to_vec(&command).unwrap();
    let restored: EditCommand = serde_json::from_slice(&bytes).unwrap();
    let mut original = ProjectController::new(snapshot.document.clone()).unwrap();
    let mut other = ProjectController::new(snapshot.document).unwrap();
    original.execute(command).unwrap();
    other.execute(restored).unwrap();
    assert_eq!(original.snapshot(), other.snapshot());
}

#[test]
fn duplicate_json_keys_are_rejected_in_both_schemas_without_losing_original_bytes() {
    let base = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: ProjectDocument::new("Duplicates"),
    };
    for legacy in [true, false] {
        let value = if legacy {
            legacy_value(&base)
        } else {
            serde_json::to_value(&base).unwrap()
        };
        let document = serde_json::to_string(&value["document"]).unwrap();
        for bytes in [
            format!("{{\"revision\":0,\"revision\":1,\"document\":{document}}}"),
            format!("{{\"revision\":0,\"document\":{document},\"document\":{document}}}"),
        ] {
            assert!(decode_snapshot(bytes.as_bytes()).is_err());
            let dir = TestDir::new();
            let root = dir.path("duplicates");
            fs::create_dir(&root).unwrap();
            fs::write(root.join("project.json"), &bytes).unwrap();
            let repo = DirectoryRepository::new();
            assert!(repo.load(&root).is_err());
            assert!(repo.save(&root, &base).is_err());
            assert_eq!(
                fs::read(root.join("project.json")).unwrap(),
                bytes.as_bytes()
            );
            fs::remove_file(root.join("project.json")).unwrap();
            let journal = raw_journal(bytes.as_bytes(), 1, 0);
            fs::write(root.join("journal.bin"), &journal).unwrap();
            assert!(repo.load(&root).is_err());
            assert!(repo.append_snapshot(&root, &base).is_err());
            assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
        }
    }
}

#[test]
fn hundred_thousand_notes_can_be_saved_journaled_and_roundtripped_within_fixed_json_limit() {
    let dir = TestDir::new();
    let root = dir.path("dense-notes");
    let repo = DirectoryRepository::new();
    let mut document = ProjectDocument::new("100k notes");
    let mut remaining = 100_000;
    while remaining > 0 {
        let clip = document
            .create_instrument_clip(
                "Synth".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(4 * TICKS_PER_BEAT),
                SynthParameters::default(),
            )
            .unwrap();
        let count = remaining.min(4096);
        for n in 0..count {
            document
                .add_note(
                    clip,
                    60,
                    90,
                    BeatTime::from_ticks(n as i64),
                    BeatTime::from_ticks(1),
                )
                .unwrap();
        }
        remaining -= count;
    }
    document.validate().unwrap();
    let clip = document.clips()[0].id();
    let before = document.clone();
    assert!(
        document
            .add_note(clip, 60, 90, BeatTime::ZERO, BeatTime::from_ticks(1))
            .is_err()
    );
    assert_eq!(document, before);
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document,
    };
    repo.save(&root, &snapshot).unwrap();
    assert!(fs::metadata(root.join("project.json")).unwrap().len() <= MAX_MANIFEST_BYTES);
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    repo.append_snapshot(&root, &snapshot).unwrap();
    assert_eq!(repo.recover(&root).unwrap().snapshot, snapshot);
}

#[test]
fn maximum_notes_and_pattern_metadata_with_long_ids_and_times_are_durable_without_loss() {
    let dir = TestDir::new();
    let root = dir.path("long-dense-notes");
    let repo = DirectoryRepository::new();
    // Long persistent IDs are valid after many previous edits/imports. Control
    // characters make each permitted name byte expand to six JSON bytes.
    let name = "\0".repeat(512);
    let mut value = serde_json::to_value(ProjectDocument::new(&name)).unwrap();
    value["next_id"] = serde_json::json!(1_000_000_000_000_000_000_u64);
    let mut document: ProjectDocument = serde_json::from_value(value).unwrap();
    document.set_tempo(300_000).unwrap();
    for _ in 0..25 {
        let clip = document
            .create_instrument_clip(
                name.clone(),
                BeatTime::ZERO,
                BeatTime::from_ticks(11_000_000_000),
                SynthParameters::default(),
            )
            .unwrap();
        for n in 0..4000 {
            document
                .add_note(
                    clip,
                    127,
                    127,
                    BeatTime::from_ticks(10_000_000_000 + n * 48_000),
                    BeatTime::from_ticks(48_000),
                )
                .unwrap();
        }
    }
    let mut value = serde_json::to_value(document).unwrap();
    let mut next_id = value["next_id"].as_u64().unwrap();
    let mut empty_pattern = value["patterns"][0].clone();
    empty_pattern["notes"] = serde_json::json!([]);
    let mut extra_clip = value["clips"][0].clone();
    let mut placement = value["placements"][0].clone();
    while value["patterns"].as_array().unwrap().len() < studio_realtime_contracts::MAX_CLIPS {
        empty_pattern["id"] = serde_json::json!(next_id);
        extra_clip["content"]["pattern"] = serde_json::json!(next_id);
        extra_clip["id"] = serde_json::json!(next_id + 1);
        placement["clip"] = serde_json::json!(next_id + 1);
        value["patterns"]
            .as_array_mut()
            .unwrap()
            .push(empty_pattern.clone());
        value["clips"]
            .as_array_mut()
            .unwrap()
            .push(extra_clip.clone());
        value["placements"]
            .as_array_mut()
            .unwrap()
            .push(placement.clone());
        next_id += 2;
    }
    let mut track = value["tracks"][0].clone();
    let mut device = value["devices"][0].clone();
    while value["tracks"].as_array().unwrap().len() < studio_realtime_contracts::MAX_TRACKS {
        track["id"] = serde_json::json!(next_id);
        track["device"] = serde_json::json!(next_id + 1);
        device["id"] = serde_json::json!(next_id + 1);
        value["tracks"].as_array_mut().unwrap().push(track.clone());
        value["routing"]["connections"].as_array_mut().unwrap().push(serde_json::json!({"id":{"Main":next_id},"source":{"TrackOutput":next_id},"destination":"MasterInput","gain":1.0,"tap":"PostFader"}));
        value["devices"]
            .as_array_mut()
            .unwrap()
            .push(device.clone());
        next_id += 2;
    }
    for track in value["tracks"].as_array_mut().unwrap() {
        track["color"] = serde_json::json!("\0".repeat(64));
    }
    // Exercise the new maximum device footprint with a real, device-only WAV.
    let sample = repo
        .import_wav(&root, &dir.fixture())
        .unwrap()
        .with_id(AssetId::new(next_id));
    next_id += 1;
    value["assets"] = serde_json::to_value(vec![sample.clone()]).unwrap();
    for device in value["devices"].as_array_mut().unwrap() {
        let pads: Vec<_> = (112..128)
            .map(|note| {
                let id = PadId::new(next_id);
                next_id += 1;
                DrumPad::new(
                    id,
                    note,
                    "\0".repeat(64),
                    SamplerProgram::new(
                        sample.id(),
                        SampleParameters {
                            root_key: note,
                            ..SampleParameters::default()
                        },
                    )
                    .unwrap(),
                )
                .unwrap()
            })
            .collect();
        device["kind"] = serde_json::to_value(DeviceKind::DrumRack(pads)).unwrap();
    }
    value["next_id"] = serde_json::json!(next_id);
    let document: ProjectDocument = serde_json::from_value(value).unwrap();
    document.validate().unwrap();
    assert_eq!(
        document
            .patterns()
            .iter()
            .map(|p| p.notes().len())
            .sum::<usize>(),
        100_000
    );
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(u64::MAX - 2),
        document,
    };
    let compact = serde_json::to_vec(&snapshot).unwrap();
    assert!(
        compact.len() > 8 * 1024 * 1024,
        "fixture must expose the former cap"
    );
    eprintln!(
        "Maximum musical fixture: {} compact JSON bytes",
        compact.len()
    );
    let receipt = repo.save(&root, &snapshot).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.revision, snapshot.revision);
    assert!(fs::metadata(root.join("project.json")).unwrap().len() <= MAX_MANIFEST_BYTES);
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    let mut newer = snapshot.clone();
    newer.revision = ProjectRevision(u64::MAX - 1);
    let receipt = repo.append_snapshot(&root, &newer).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.revision, newer.revision);
    let journal = fs::read(root.join("journal.bin")).unwrap();
    let record_size = u32::from_le_bytes(journal[16..20].try_into().unwrap()) as usize;
    assert_eq!(record_size, compact.len() + 52);
    assert_eq!(journal.len(), 16 + record_size);
    let recovered = repo.recover(&root).unwrap();
    assert!(!recovered.incomplete_tail);
    assert!(recovered.recovered);
    assert_eq!(recovered.snapshot, newer);
    assert_eq!(repo.load(&root).unwrap(), newer);
    repo.save(&root, &newer).unwrap();
    assert_eq!(repo.load(&root).unwrap(), newer);
}

const VERSION_FOUR_ROUTING: &[u8] = include_bytes!("../../../../examples/routing/project.json");
#[test]
fn real_v4_routing_migrates_to_v9_with_exact_backup_and_identical_audio_connections() {
    let dir = TestDir::new();
    let root = dir.path("routing-v4");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("media")).unwrap();
    fs::write(root.join("project.json"), VERSION_FOUR_ROUTING).unwrap();
    let original: serde_json::Value = serde_json::from_slice(VERSION_FOUR_ROUTING).unwrap();
    let repo = DirectoryRepository::new();
    let snapshot = repo.load(&root).unwrap();
    assert_eq!(snapshot.document.version(), 12);
    assert!(snapshot.document.routing().sidechains().is_empty());
    let original_connections: Vec<studio_domain::RoutingConnection> =
        serde_json::from_value(original["document"]["routing"]["connections"].clone()).unwrap();
    assert_eq!(
        snapshot.document.routing().connections(),
        original_connections
    );
    for a in snapshot.document.assets() {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/routing")
                .join(a.relative_path()),
            root.join(a.relative_path()),
        )
        .unwrap();
    }
    assert_eq!(
        fs::read(root.join("project.json")).unwrap(),
        VERSION_FOUR_ROUTING
    );
    repo.save(&root, &snapshot).unwrap();
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    assert_eq!(
        fs::read(root.join(backup_name("project.json", VERSION_FOUR_ROUTING))).unwrap(),
        VERSION_FOUR_ROUTING
    );
    for a in snapshot.document.assets() {
        assert_eq!(
            content_hash(&root.join(a.relative_path())).unwrap(),
            a.hash()
        );
    }
}
#[test]
fn v4_cannot_smuggle_sidechains_or_new_effects_and_v5_requires_explicit_detector_collection() {
    for malformed in 0..5 {
        let mut value: serde_json::Value = serde_json::from_slice(VERSION_FOUR_ROUTING).unwrap();
        match malformed {
            0 => value["document"]["routing"]["sidechains"] = serde_json::json!([]),
            1 => {
                value["document"]["routing"]["connections"][0]["destination"] =
                    serde_json::json!({"SidechainInput":7})
            }
            2 => value["document"]["version"] = serde_json::json!(5),
            3 => value["document"]["version"] = serde_json::json!(6),
            _ => {
                for device in value["document"]["devices"].as_array_mut().unwrap() {
                    if device["kind"]["kind"] == "Effect" {
                        device["kind"]["state"]["program"] = serde_json::json!({"kind":"Reverb","room_size":0.5,"damping":0.3,"mix":0.2});
                        break;
                    }
                }
            }
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(decode_snapshot(&bytes).is_err(), "case {malformed}");
        let dir = TestDir::new();
        let root = dir.path("refused-v4");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("project.json"), &bytes).unwrap();
        let repo = DirectoryRepository::new();
        assert!(repo.load(&root).is_err());
        let good = decode_snapshot(VERSION_FOUR_ROUTING).unwrap().snapshot;
        assert!(repo.save(&root, &good).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
    }
}

const VERSION_FIVE_MIX: &[u8] = include_bytes!("../../../../examples/mixing/project.json");
#[test]
fn schema5_to9_retains_exact_manifest_journal_and_sidechain_dependencies() {
    let dir = TestDir::new();
    let root = dir.path("mix-v5-to6");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("media")).unwrap();
    fs::write(root.join("project.json"), VERSION_FIVE_MIX).unwrap();
    let repo = DirectoryRepository::new();
    let snapshot = repo.load(&root).unwrap();
    assert_eq!(snapshot.document.version(), 12);
    assert!(snapshot.document.take_sets().is_empty());
    assert!(
        snapshot
            .document
            .clips()
            .iter()
            .all(|c| c.comp_crossfades().is_empty())
    );
    assert!(!snapshot.document.routing().sidechains().is_empty());
    for a in snapshot.document.assets() {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/mixing")
                .join(a.relative_path()),
            root.join(a.relative_path()),
        )
        .unwrap();
    }
    let journal = raw_journal(VERSION_FIVE_MIX, 1, snapshot.revision.0);
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let mut c = ProjectController::from_snapshot(snapshot).unwrap();
    c.execute(EditCommand::SetTempo { milli_bpm: 123000 })
        .unwrap();
    repo.append_snapshot(&root, c.snapshot()).unwrap();
    assert_eq!(
        fs::read(root.join(backup_name("project.json", VERSION_FIVE_MIX))).unwrap(),
        VERSION_FIVE_MIX
    );
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &journal))).unwrap(),
        journal
    );
    assert_eq!(repo.recover(&root).unwrap().snapshot, *c.snapshot());
    repo.save(&root, c.snapshot()).unwrap();
    assert_eq!(repo.load(&root).unwrap(), *c.snapshot());
    assert_eq!(
        fs::read(root.join("previous.json")).unwrap(),
        VERSION_FIVE_MIX
    );
}
#[test]
fn schema6_requires_take_fields_and_legacy5_cannot_smuggle_new_content() {
    let current = decode_snapshot(VERSION_FIVE_MIX).unwrap().snapshot;
    for case in 0..6 {
        let mut value = if case < 2 {
            serde_json::to_value(&current).unwrap()
        } else {
            serde_json::from_slice(VERSION_FIVE_MIX).unwrap()
        };
        if case < 2 {
            super::timing_tests::strip_timing(&mut value);
            value["document"]["version"] = serde_json::json!(6);
            value["document"]
                .as_object_mut()
                .unwrap()
                .remove("automation");
            for clip in value["document"]["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("name");
            }
            value["document"]
                .as_object_mut()
                .unwrap()
                .remove("track_groups");
            value["document"].as_object_mut().unwrap().remove("scenes");
            value["document"]
                .as_object_mut()
                .unwrap()
                .remove("launcher_slots");
        }
        match case {
            0 => {
                value["document"]
                    .as_object_mut()
                    .unwrap()
                    .remove("take_sets");
            }
            1 => {
                value["document"]["clips"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("comp_crossfades");
            }
            2 => value["document"]["take_sets"] = serde_json::json!([]),
            3 => value["document"]["clips"][0]["comp_crossfades"] = serde_json::json!([]),
            4 => {
                value["document"]["clips"][0]["content"] = serde_json::json!({"kind":"CompAudio","take_set":99,"source_offset":0,"source_length":10})
            }
            _ => value["document"]["version"] = serde_json::json!(12),
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(decode_snapshot(&bytes).is_err(), "case {case}");
        let dir = TestDir::new();
        let root = dir.path("invalid-v6");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("project.json"), &bytes).unwrap();
        let repo = DirectoryRepository::new();
        assert!(repo.load(&root).is_err());
        assert!(repo.save(&root, &current).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
    }
}

#[test]
fn schema6_to9_preserves_real_comp_fades_sidechains_and_midi_and_backs_up_mixed_journal_once() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for name in ["takes", "punch", "midi-recording", "mixing"] {
        let dir = TestDir::new();
        let root = dir.path(name);
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("media")).unwrap();
        let mut original = fs::read(examples.join(name).join("project.json")).unwrap();
        // Mix fixture is schema5; synthesize the formerly current, strict schema6
        // from its validated migration without changing any sonic content.
        if name == "mixing" {
            let migrated = decode_snapshot(&original).unwrap().snapshot;
            let mut value = serde_json::to_value(migrated).unwrap();
            super::timing_tests::strip_timing(&mut value);
            value["document"]["version"] = serde_json::json!(6);
            value["document"]
                .as_object_mut()
                .unwrap()
                .remove("automation");
            for clip in value["document"]["clips"].as_array_mut().unwrap() {
                clip.as_object_mut().unwrap().remove("name");
            }
            value["document"]
                .as_object_mut()
                .unwrap()
                .remove("track_groups");
            value["document"].as_object_mut().unwrap().remove("scenes");
            value["document"]
                .as_object_mut()
                .unwrap()
                .remove("launcher_slots");
            original = serde_json::to_vec(&value).unwrap();
        }
        let old: serde_json::Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(old["document"]["version"], 6);
        fs::write(root.join("project.json"), &original).unwrap();
        let repo = DirectoryRepository::new();
        let migrated = repo.load(&root).unwrap();
        assert_eq!(migrated.document.version(), 12);
        assert!(migrated.document.track_groups().is_empty());
        let mut expected = old.clone();
        super::timing_tests::expect_schema12(&mut expected);
        expected["document"]["automation"] = serde_json::json!([]);
        for clip in expected["document"]["clips"].as_array_mut().unwrap() {
            clip["name"] = serde_json::Value::Null;
        }
        expected["document"]["track_groups"] = serde_json::json!([]);
        expected["document"]["scenes"] = serde_json::json!([]);
        expected["document"]["launcher_slots"] = serde_json::json!([]);
        // Compare canonical f32 DSP values exactly; generic JSON would widen0.2
        // differently from serde_json::to_value of the same f32. Original bytes
        // are independently asserted intact and backed up below.
        let expected: ProjectSnapshot = serde_json::from_value(expected).unwrap();
        assert_eq!(migrated, expected);
        if name == "takes" {
            assert!(!migrated.document.take_sets().is_empty());
            assert!(
                migrated
                    .document
                    .clips()
                    .iter()
                    .any(|c| !c.comp_crossfades().is_empty())
            );
        }
        if name == "mixing" {
            assert!(!migrated.document.routing().sidechains().is_empty());
        }
        if name == "midi-recording" {
            assert!(
                migrated
                    .document
                    .patterns()
                    .iter()
                    .any(|p| p.notes().len() == 4)
            );
        }
        for asset in migrated.document.assets() {
            fs::copy(
                examples.join(name).join(asset.relative_path()),
                root.join(asset.relative_path()),
            )
            .unwrap();
        }
        assert_eq!(
            fs::read(root.join("project.json")).unwrap(),
            original,
            "reading is not migration publication"
        );
        let journal = raw_journal(&original, 1, migrated.revision.0);
        fs::write(root.join("journal.bin"), &journal).unwrap();
        let mut c = ProjectController::from_snapshot(migrated).unwrap();
        c.execute(EditCommand::SetTempo { milli_bpm: 123_456 })
            .unwrap();
        repo.append_snapshot(&root, c.snapshot()).unwrap();
        assert_eq!(
            fs::read(root.join(backup_name("project.json", &original))).unwrap(),
            original
        );
        assert_eq!(
            fs::read(root.join(backup_name("journal.bin", &journal))).unwrap(),
            journal
        );
        assert_eq!(repo.recover(&root).unwrap().snapshot, *c.snapshot());
        let backups_before: Vec<_> = names(&root)
            .into_iter()
            .filter(|n| n.starts_with("migration-"))
            .collect();
        c.execute(EditCommand::SetTempo { milli_bpm: 124_456 })
            .unwrap();
        repo.append_snapshot(&root, c.snapshot()).unwrap();
        assert_eq!(
            names(&root)
                .into_iter()
                .filter(|n| n.starts_with("migration-"))
                .collect::<Vec<_>>(),
            backups_before
        );
        repo.save(&root, c.snapshot()).unwrap();
        assert_eq!(repo.load(&root).unwrap(), *c.snapshot());
        for asset in c.snapshot().document.assets() {
            assert_eq!(
                content_hash(&root.join(asset.relative_path())).unwrap(),
                asset.hash()
            );
        }
    }
}

#[test]
fn historical_schemas_never_gain_groups_master_or_new_fields_during_migration() {
    let v6 = include_bytes!("../../../../examples/punch/project.json");
    for original in [VERSION_FOUR_ROUTING, VERSION_FIVE_MIX, v6.as_slice()] {
        for kind in ["Group", "Master"] {
            let mut value: serde_json::Value = serde_json::from_slice(original).unwrap();
            value["document"]["tracks"][0]["kind"] = serde_json::json!(kind);
            assert!(decode_snapshot(&serde_json::to_vec(&value).unwrap()).is_err());
        }
        for field in ["track_groups", "future_valuable_state"] {
            let mut value: serde_json::Value = serde_json::from_slice(original).unwrap();
            value["document"][field] = serde_json::json!([]);
            assert!(decode_snapshot(&serde_json::to_vec(&value).unwrap()).is_err());
        }
    }
    // Duplicate keys must be rejected before generic-tree migration can lose them.
    let duplicated = String::from_utf8(v6.to_vec()).unwrap().replacen(
        "\"version\": 6",
        "\"version\": 6, \"version\": 6",
        1,
    );
    assert!(decode_snapshot(duplicated.as_bytes()).is_err());
}
