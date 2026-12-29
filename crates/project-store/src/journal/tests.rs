use super::*;
use crate::tests::{TestDir, import_project};
use std::os::unix::fs::symlink;
use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    DeviceId, DeviceKind, MediaAsset, ProjectDocument, SynthParameters, SynthWaveform,
};
use studio_realtime_contracts::{BeatTime, ProjectRevision, SourceFrame};

fn empty(revision: u64, tempo: u32) -> ProjectSnapshot {
    let mut document = ProjectDocument::new("Journal test");
    document.set_tempo(tempo).unwrap();
    ProjectSnapshot {
        revision: ProjectRevision(revision),
        document,
    }
}

/// Diagnostic only, on a private copy of the supplied corpus. No source writes
/// or timing assertion: this is not an H0 or filesystem latency benchmark.
#[test]
#[ignore = "set STUDIO_STORE_DIAGNOSTIC_SOURCE to an existing corpus"]
fn dense_save_phase_diagnostic_on_a_private_copy() {
    use std::time::Instant;
    let source = PathBuf::from(std::env::var_os("STUDIO_STORE_DIAGNOSTIC_SOURCE").unwrap());
    let dir = TestDir::new();
    let root = dir.path("diagnostic-copy");
    fs::create_dir(&root).unwrap();
    let mut original_hashes = Vec::new();
    for name in ["project.json", "previous.json", "journal.bin"] {
        let path = source.join(name);
        if path.try_exists().unwrap() {
            assert!(fs::symlink_metadata(&path).unwrap().file_type().is_file());
            original_hashes.push((name, content_hash(&path).unwrap()));
            fs::copy(path, root.join(name)).unwrap();
        }
    }
    if source.join("media").try_exists().unwrap() {
        fs::create_dir(root.join("media")).unwrap();
        for entry in fs::read_dir(source.join("media")).unwrap() {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            fs::copy(entry.path(), root.join("media").join(entry.file_name())).unwrap();
        }
    }
    let started = Instant::now();
    let directory = Directory::open(&root, false).unwrap();
    let manifest = DirectoryRepository::read_manifest(&directory, "project.json").unwrap();
    eprintln!(
        "STORE_DIAGNOSTIC manifest_read_validate={:?}",
        started.elapsed()
    );
    let started = Instant::now();
    let scan = JournalScan::read(&directory, Some(&manifest.0), Some(&manifest.0)).unwrap();
    let recovered_before = scan
        .latest
        .as_ref()
        .filter(|latest| latest.revision.0 > manifest.0.revision.0)
        .unwrap_or(&manifest.0)
        .clone();
    eprintln!(
        "STORE_DIAGNOSTIC scan={:?} journal_bytes={} sequence={} revision={} notes={} clips={} tracks={}",
        started.elapsed(),
        scan.file_size,
        scan.sequence,
        manifest.0.revision.0,
        manifest
            .0
            .document
            .patterns()
            .iter()
            .map(|p| p.notes().len())
            .sum::<usize>(),
        manifest.0.document.clips().len(),
        manifest.0.document.tracks().len()
    );
    let started = Instant::now();
    migration::backup_before_write(&directory, scan.has_legacy, scan.has_current).unwrap();
    eprintln!("STORE_DIAGNOSTIC migration_check={:?}", started.elapsed());
    let started = Instant::now();
    let bytes =
        DirectoryRepository::serialize_bounded(&manifest.0, true, MAX_MANIFEST_BYTES).unwrap();
    eprintln!(
        "STORE_DIAGNOSTIC serialize={:?} bytes={}",
        started.elapsed(),
        bytes.len()
    );
    let started = Instant::now();
    let receipt = DirectoryRepository::new().save(&root, &manifest.0).unwrap();
    eprintln!(
        "STORE_DIAGNOSTIC save={:?} durable={}",
        started.elapsed(),
        receipt.durable
    );
    assert_eq!(
        DirectoryRepository::new().load(&root).unwrap(),
        recovered_before
    );
    let mut edited = recovered_before;
    edited.revision.0 = edited.revision.0.checked_add(1).unwrap();
    edited
        .document
        .set_tempo(edited.document.tempo_milli_bpm() + 1000)
        .unwrap();
    let previous_bytes = fs::read(root.join("project.json")).unwrap();
    let started = Instant::now();
    let receipt = DirectoryRepository::new().save(&root, &edited).unwrap();
    eprintln!(
        "STORE_DIAGNOSTIC save_new_revision={:?} durable={}",
        started.elapsed(),
        receipt.durable
    );
    assert_eq!(
        fs::read(root.join("previous.json")).unwrap(),
        previous_bytes
    );
    assert_eq!(DirectoryRepository::new().load(&root).unwrap(), edited);
    for (name, hash) in original_hashes {
        assert_eq!(content_hash(&source.join(name)).unwrap(), hash);
    }
}
fn journal_bytes(root: &Path) -> Vec<u8> {
    fs::read(root.join("journal.bin")).unwrap()
}
fn archives(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            path.file_name()
                .and_then(|s| s.to_str())
                .filter(|s| s.starts_with("journal-recovery-"))
                .map(|_| path.clone())
        })
        .collect()
}
fn scanner(root: &Path, manifest: &ProjectSnapshot) -> JournalScan {
    JournalScan::read(&Directory::open(root, false).unwrap(), Some(manifest), None).unwrap()
}

#[test]
fn journal_without_manifest_loads_autonomous_latest_and_append_is_idempotent() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let first = empty(0, 120_000);
    let next = empty(1, 123_000);
    let receipt = repo.append_snapshot(&root, &first).unwrap();
    assert_eq!(receipt.sequence, 1);
    assert!(receipt.durable);
    assert!(!root.join("project.json").exists());
    assert_eq!(repo.load(&root).unwrap(), first);
    let initial = journal_bytes(&root);
    assert_eq!(repo.append_snapshot(&root, &first).unwrap().sequence, 1);
    assert_eq!(journal_bytes(&root), initial);
    assert_eq!(repo.append_snapshot(&root, &next).unwrap().sequence, 2);
    let recovered = repo.recover(&root).unwrap();
    assert!(recovered.recovered);
    assert!(!recovered.incomplete_tail);
    assert_eq!(recovered.sequence, 2);
    assert_eq!(recovered.snapshot, next);
}

#[test]
fn old_manifest_recovers_newer_journal_and_newer_manifest_is_not_replayed() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let first = empty(0, 120_000);
    let next = empty(1, 123_000);
    let newer = empty(2, 124_000);
    repo.save(&root, &first).unwrap();
    assert!(!repo.recover(&root).unwrap().recovered);
    repo.append_snapshot(&root, &next).unwrap();
    assert_eq!(repo.load(&root).unwrap(), next);
    repo.save(&root, &newer).unwrap();
    let recovered = repo.recover(&root).unwrap();
    assert_eq!(recovered.snapshot, newer);
    assert!(!recovered.recovered);
    assert_eq!(recovered.sequence, 1);
    assert_eq!(repo.append_snapshot(&root, &newer).unwrap().sequence, 2);
    assert!(!repo.recover(&root).unwrap().recovered);
}

#[test]
fn synth_program_command_json_roundtrip_preserves_target_and_float_bits() {
    let device = DeviceId::new(u64::MAX - 1);
    let params = SynthParameters {
        waveform: SynthWaveform::Square,
        sustain: -0.0,
        gain: f32::from_bits(1),
        ..SynthParameters::default()
    };
    let command = EditCommand::SetSynthParameters { device, params };
    let bytes = serde_json::to_vec(&command).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        value["SetSynthParameters"]["device"],
        serde_json::json!(device.get())
    );
    let EditCommand::SetSynthParameters {
        device: actual_device,
        params: actual,
    } = serde_json::from_slice(&bytes).unwrap()
    else {
        panic!("Expected the serialized synth program command");
    };
    assert_eq!(actual_device, device);
    assert_eq!(actual.waveform, params.waveform);
    for (value, expected) in [
        (actual.attack_ms, params.attack_ms),
        (actual.decay_ms, params.decay_ms),
        (actual.sustain, params.sustain),
        (actual.release_ms, params.release_ms),
        (actual.cutoff_hz, params.cutoff_hz),
        (actual.gain, params.gain),
    ] {
        assert_eq!(value.to_bits(), expected.to_bits());
    }
}

#[test]
fn synth_program_save_journal_undo_and_recovery_preserve_float_bits_and_original_wav() {
    let dir = TestDir::new();
    let root = dir.path("synth-program");
    let repo = DirectoryRepository::new();
    let source = dir.fixture();
    let imported = import_project(&repo, &root, &source);
    let media = root.join(imported.document.assets()[0].relative_path());
    let original_wav = fs::read(&source).unwrap();
    let original_params = SynthParameters {
        waveform: SynthWaveform::Sine,
        attack_ms: 31.125,
        decay_ms: 278.375,
        sustain: -0.0,
        release_ms: 733.75,
        cutoff_hz: 4872.5,
        gain: f32::from_bits(1),
    };
    let edited_params = SynthParameters {
        waveform: SynthWaveform::Square,
        attack_ms: 0.5,
        decay_ms: 5000.0,
        sustain: 1.0,
        release_ms: 10000.0,
        cutoff_hz: 20000.0,
        gain: -0.0,
    };
    let mut controller = ProjectController::from_snapshot(imported).unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Lead".into(),
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(4 * studio_realtime_contracts::TICKS_PER_BEAT),
            params: original_params,
        })
        .unwrap();
    let clip = controller.snapshot().document.clips()[1].id();
    let track = controller
        .snapshot()
        .document
        .placement(clip)
        .unwrap()
        .track();
    let device = controller
        .snapshot()
        .document
        .track(track)
        .unwrap()
        .device()
        .unwrap();
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 61,
            velocity: 103,
            start: BeatTime::from_ticks(137),
            length: BeatTime::from_ticks(11337),
        })
        .unwrap();
    controller
        .execute(EditCommand::DuplicateClip {
            clip,
            start: BeatTime::from_ticks(4 * studio_realtime_contracts::TICKS_PER_BEAT),
        })
        .unwrap();
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Other synth".into(),
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(4 * studio_realtime_contracts::TICKS_PER_BEAT),
            params: SynthParameters::default(),
        })
        .unwrap();
    let check_program = |snapshot: &ProjectSnapshot, expected: SynthParameters| {
        let DeviceKind::SubtractiveSynth(actual) = snapshot.document.device(device).unwrap().kind()
        else {
            panic!("Expected synth device");
        };
        assert_eq!(*actual, expected);
        for (value, reference) in [
            (actual.attack_ms, expected.attack_ms),
            (actual.decay_ms, expected.decay_ms),
            (actual.sustain, expected.sustain),
            (actual.release_ms, expected.release_ms),
            (actual.cutoff_hz, expected.cutoff_hz),
            (actual.gain, expected.gain),
        ] {
            assert_eq!(value.to_bits(), reference.to_bits());
        }
    };
    let before = controller.snapshot().clone();
    assert!(repo.save(&root, &before).unwrap().durable);
    check_program(
        &DirectoryRepository::new().load(&root).unwrap(),
        original_params,
    );
    let old_manifest = fs::read(root.join("project.json")).unwrap();
    controller
        .execute(EditCommand::SetSynthParameters {
            device,
            params: edited_params,
        })
        .unwrap();
    let edited = controller.snapshot().clone();
    assert_eq!(edited.revision.0, before.revision.0 + 1);
    assert_eq!(edited.document.patterns(), before.document.patterns());
    assert_eq!(edited.document.clips(), before.document.clips());
    assert_eq!(edited.document.assets(), before.document.assets());
    assert_eq!(edited.document.devices()[1], before.document.devices()[1]);
    let receipt = repo.append_snapshot(&root, &edited).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 1);
    assert_eq!(receipt.revision, edited.revision);
    let recovered = DirectoryRepository::new().recover(&root).unwrap();
    assert_eq!(recovered.snapshot, edited);
    assert!(recovered.recovered);
    check_program(&recovered.snapshot, edited_params);
    assert!(repo.save(&root, &edited).unwrap().durable);
    assert_eq!(fs::read(root.join("previous.json")).unwrap(), old_manifest);
    let reopened = DirectoryRepository::new().load(&root).unwrap();
    assert_eq!(reopened, edited);
    check_program(&reopened, edited_params);

    assert!(controller.undo());
    let undone = controller.snapshot().clone();
    assert_eq!(undone.document, before.document);
    assert_eq!(undone.revision.0, edited.revision.0 + 1);
    let receipt = repo.append_snapshot(&root, &undone).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 2);
    assert_eq!(repo.recover(&root).unwrap().snapshot, undone);
    check_program(
        &DirectoryRepository::new().load(&root).unwrap(),
        original_params,
    );
    assert!(repo.save(&root, &undone).unwrap().durable);
    assert!(controller.redo());
    let redone = controller.snapshot().clone();
    assert_eq!(redone.document, edited.document);
    assert_eq!(redone.revision.0, undone.revision.0 + 1);
    let receipt = repo.append_snapshot(&root, &redone).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 3);

    OpenOptions::new()
        .append(true)
        .open(root.join("journal.bin"))
        .unwrap()
        .write_all(b"\x2a\0")
        .unwrap();
    let damaged = fs::read(root.join("journal.bin")).unwrap();
    let recovered = DirectoryRepository::new().recover(&root).unwrap();
    assert!(recovered.incomplete_tail);
    assert_eq!(recovered.snapshot, redone);
    check_program(&recovered.snapshot, edited_params);
    assert_eq!(repo.append_snapshot(&root, &redone).unwrap().sequence, 3);
    let recovered_archives = archives(&root);
    assert_eq!(recovered_archives.len(), 1);
    assert_eq!(fs::read(&recovered_archives[0]).unwrap(), damaged);
    assert!(repo.save(&root, &redone).unwrap().durable);
    assert_eq!(DirectoryRepository::new().load(&root).unwrap(), redone);
    assert_eq!(fs::read(&media).unwrap(), original_wav);
    assert_eq!(fs::read(&source).unwrap(), original_wav);
    assert_eq!(
        content_hash(&media).unwrap(),
        before.document.assets()[0].hash()
    );
}

#[test]
fn every_header_prefix_preserves_valid_manifest_and_archives_before_repair() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    let next = empty(1, 121_000);
    repo.save(&root, &base).unwrap();
    for cut in 0..HEADER.len() {
        let prefix = &HEADER[..cut];
        fs::write(root.join("journal.bin"), prefix).unwrap();
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(recovered.snapshot, base, "header cut {cut}");
        assert!(recovered.incomplete_tail);
        assert!(!recovered.recovered);
        let before = archives(&root);
        assert_eq!(repo.append_snapshot(&root, &next).unwrap().sequence, 1);
        let after = archives(&root);
        let added: Vec<_> = after.iter().filter(|p| !before.contains(p)).collect();
        assert_eq!(added.len(), 1);
        assert_eq!(fs::read(added[0]).unwrap(), prefix);
        assert_eq!(repo.load(&root).unwrap(), next);
    }
}

#[test]
fn every_record_cut_recovers_exact_valid_prefix_and_later_append_preserves_damaged_bytes() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    let first = empty(1, 121_000);
    let second = empty(2, 122_000);
    let third = empty(3, 123_000);
    repo.save(&root, &base).unwrap();
    repo.append_snapshot(&root, &first).unwrap();
    let valid_prefix = journal_bytes(&root);
    let second_record = DirectoryRepository::encode_record(&second, 2).unwrap();
    for cut in 0..=second_record.len() {
        let mut bytes = valid_prefix.clone();
        bytes.extend_from_slice(&second_record[..cut]);
        fs::write(root.join("journal.bin"), &bytes).unwrap();
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(
            recovered.snapshot,
            if cut == second_record.len() {
                second.clone()
            } else {
                first.clone()
            },
            "cut {cut}"
        );
        assert_eq!(
            recovered.incomplete_tail,
            cut > 0 && cut < second_record.len()
        );
        assert_eq!(
            recovered.sequence,
            if cut == second_record.len() { 2 } else { 1 }
        );
        let before = archives(&root);
        let receipt = repo.append_snapshot(&root, &third).unwrap();
        assert_eq!(
            receipt.sequence,
            if cut == second_record.len() { 3 } else { 2 }
        );
        if cut > 0 && cut < second_record.len() {
            let after = archives(&root);
            let added: Vec<_> = after.iter().filter(|p| !before.contains(p)).collect();
            assert_eq!(added.len(), 1);
            assert_eq!(fs::read(added[0]).unwrap(), bytes);
        }
        assert_eq!(repo.load(&root).unwrap(), third);
    }
}

#[test]
fn checksum_length_sequence_revision_and_domain_corruption_stop_at_last_valid_record() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    let first = empty(1, 121_000);
    let second = empty(2, 122_000);
    repo.save(&root, &base).unwrap();
    repo.append_snapshot(&root, &first).unwrap();
    let prefix = journal_bytes(&root);
    let good = DirectoryRepository::encode_record(&second, 2).unwrap();
    for checksum_byte in 0..32 {
        let mut bad = good.clone();
        let index = bad.len() - 32 + checksum_byte;
        bad[index] ^= 1;
        let mut bytes = prefix.clone();
        bytes.extend_from_slice(&bad);
        fs::write(root.join("journal.bin"), bytes).unwrap();
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(recovered.snapshot, first);
        assert!(recovered.incomplete_tail);
    }
    let mut cases = Vec::new();
    for size in [0_u32, 51, u32::MAX] {
        let mut bad = good.clone();
        bad[..4].copy_from_slice(&size.to_le_bytes());
        cases.push(bad);
    }
    cases.push(DirectoryRepository::encode_record(&second, 1).unwrap());
    cases.push(DirectoryRepository::encode_record(&first, 2).unwrap());
    let mut mismatch = good.clone();
    mismatch[12..20].copy_from_slice(&99_u64.to_le_bytes());
    let end = mismatch.len() - 32;
    let hash = Sha256::digest(&mismatch[..end]);
    mismatch[end..].copy_from_slice(&hash);
    cases.push(mismatch);
    let mut invalid = serde_json::to_value(&second).unwrap();
    invalid["document"]["tempo_milli_bpm"] = serde_json::json!(1);
    let invalid: ProjectSnapshot = serde_json::from_value(invalid).unwrap();
    cases.push(DirectoryRepository::encode_record(&invalid, 2).unwrap());
    for bad in cases {
        let mut bytes = prefix.clone();
        bytes.extend_from_slice(&bad);
        fs::write(root.join("journal.bin"), bytes).unwrap();
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(recovered.snapshot, first);
        assert_eq!(recovered.sequence, 1);
        assert!(recovered.incomplete_tail);
    }
}

#[test]
fn header_unknown_corrupt_or_incomplete_without_manifest_is_never_rewritten() {
    let dir = TestDir::new();
    let root = dir.path("project");
    fs::create_dir(&root).unwrap();
    let repo = DirectoryRepository::new();
    let snapshot = empty(0, 120_000);
    let mut unknown = HEADER;
    unknown[8..12].copy_from_slice(&99_u32.to_le_bytes());
    let mut corrupt = HEADER;
    corrupt[0] ^= 1;
    for bytes in [unknown.as_slice(), corrupt.as_slice(), &HEADER[..5]] {
        fs::write(root.join("journal.bin"), bytes).unwrap();
        assert!(repo.recover(&root).is_err());
        assert!(repo.append_snapshot(&root, &snapshot).is_err());
        assert_eq!(journal_bytes(&root), bytes);
        assert!(archives(&root).is_empty());
    }
    fs::write(
        root.join("project.json"),
        serde_json::to_vec(&snapshot).unwrap(),
    )
    .unwrap();
    fs::write(root.join("journal.bin"), unknown).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &snapshot).is_err());
    assert_eq!(journal_bytes(&root), unknown);
}

#[test]
fn missing_new_media_is_not_acquitted_and_existing_missing_placeholder_survives_undo() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let imported = import_project(&repo, &root, &dir.fixture());
    repo.append_snapshot(&root, &imported).unwrap();
    fs::remove_file(root.join(imported.document.assets()[0].relative_path())).unwrap();
    let mut controller = ProjectController::from_snapshot(imported.clone()).unwrap();
    controller
        .execute(EditCommand::SetTrackMix {
            track: imported.document.tracks()[0].id(),
            gain: 0.5,
            pan: 0.0,
            muted: false,
        })
        .unwrap();
    assert_eq!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .sequence,
        2
    );
    let fake = MediaAsset::new(
        AssetId::new(0),
        "a".repeat(64),
        format!("media/{}.wav", "a".repeat(64)),
        48_000,
        2,
        SourceFrame(480),
    )
    .unwrap();
    controller
        .execute(EditCommand::ImportAudio {
            asset: fake,
            name: "Absent".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let before = journal_bytes(&root);
    assert!(repo.append_snapshot(&root, controller.snapshot()).is_err());
    assert!(repo.save(&root, controller.snapshot()).is_err());
    assert_eq!(journal_bytes(&root), before);
    assert!(controller.undo());
    repo.append_snapshot(&root, controller.snapshot()).unwrap();
    assert_eq!(repo.load(&root).unwrap(), *controller.snapshot());
    // Removing and later restoring an old absent reference remains possible.
    let mut creator = ProjectController::new(ProjectDocument::new("Journal test")).unwrap();
    let asset = imported.document.assets()[0]
        .clone()
        .with_id(AssetId::new(0));
    // Separate history fixture, preserve exact IDs by recreating the first import.
    let another = dir.path("undo-project");
    creator
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Signal".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let first = creator.snapshot().clone();
    let file = dir.fixture();
    repo.import_wav(&another, &file).unwrap();
    repo.append_snapshot(&another, &first).unwrap();
    assert!(creator.undo());
    repo.append_snapshot(&another, creator.snapshot()).unwrap();
    repo.save(&another, creator.snapshot()).unwrap();
    fs::remove_file(another.join(first.document.assets()[0].relative_path())).unwrap();
    assert!(creator.redo());
    assert_eq!(
        repo.append_snapshot(&another, creator.snapshot())
            .unwrap()
            .sequence,
        3
    );
    assert_eq!(repo.load(&another).unwrap(), *creator.snapshot());
}

#[test]
fn append_stale_same_revision_conflict_and_foreign_project_are_refused() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    let first = empty(1, 121_000);
    repo.append_snapshot(&root, &first).unwrap();
    let before = journal_bytes(&root);
    assert!(repo.append_snapshot(&root, &base).is_err());
    assert!(repo.append_snapshot(&root, &empty(1, 122_000)).is_err());
    let mut foreign = serde_json::to_value(empty(2, 123_000)).unwrap();
    foreign["document"]["id"] = serde_json::json!(42);
    foreign["document"]["next_id"] = serde_json::json!(43);
    let foreign: ProjectSnapshot = serde_json::from_value(foreign).unwrap();
    assert!(repo.append_snapshot(&root, &foreign).is_err());
    assert_eq!(journal_bytes(&root), before);
}

#[test]
fn interruptions_never_acknowledge_early_and_complete_unacknowledged_record_is_resynced() {
    for stage in [
        JournalStage::DependenciesSynced,
        JournalStage::HeaderWritten,
        JournalStage::RecordWritten,
        JournalStage::JournalSynced,
        JournalStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        let base = empty(0, 120_000);
        let next = empty(1, 121_000);
        repo.save(&root, &base).unwrap();
        assert!(repo.append_impl(&root, &next, Some(stage)).is_err());
        let loaded = repo.load(&root).unwrap();
        let complete = matches!(
            stage,
            JournalStage::RecordWritten
                | JournalStage::JournalSynced
                | JournalStage::DirectorySynced
        );
        assert_eq!(loaded, if complete { next.clone() } else { base });
        let receipt = repo.append_snapshot(&root, &next).unwrap();
        assert_eq!(receipt.sequence, 1);
        assert!(receipt.durable);
    }
    for stage in [JournalStage::BackupSynced, JournalStage::TailTruncated] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        let base = empty(0, 120_000);
        let next = empty(1, 121_000);
        repo.save(&root, &base).unwrap();
        let mut bytes = HEADER.to_vec();
        bytes.extend_from_slice(b"invalid tail");
        fs::write(root.join("journal.bin"), &bytes).unwrap();
        assert!(repo.append_impl(&root, &next, Some(stage)).is_err());
        assert_eq!(archives(&root).len(), 1);
        assert_eq!(fs::read(&archives(&root)[0]).unwrap(), bytes);
        assert_eq!(repo.load(&root).unwrap(), base);
        assert_eq!(repo.append_snapshot(&root, &next).unwrap().sequence, 1);
    }
}

#[test]
fn compaction_retains_sequence_anchor_and_newer_records_even_for_old_requested_save() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    repo.save(&root, &base).unwrap();
    let snapshots: Vec<_> = (1..=5)
        .map(|rev| empty(rev, 120_000 + rev as u32 * 1000))
        .collect();
    for snapshot in &snapshots {
        repo.append_snapshot(&root, snapshot).unwrap();
    }
    let size = journal_bytes(&root).len();
    repo.save(&root, &snapshots[2]).unwrap();
    assert!(journal_bytes(&root).len() < size);
    assert_eq!(repo.load(&root).unwrap(), snapshots[4]);
    let scan = scanner(&root, &snapshots[2]);
    assert_eq!(scan.sequence, 5);
    assert_eq!(scan.keep_start, Some(16));
    repo.save(&root, &snapshots[4]).unwrap();
    let scan = scanner(&root, &snapshots[4]);
    assert_eq!(scan.sequence, 5);
    assert_eq!(scan.keep_start, Some(16));
    assert_eq!(
        scan.valid_end,
        16 + DirectoryRepository::encode_record(&snapshots[4], 5)
            .unwrap()
            .len() as u64
    );
    assert_eq!(
        repo.append_snapshot(&root, &empty(6, 126_000))
            .unwrap()
            .sequence,
        6
    );
    assert_eq!(repo.load(&root).unwrap(), empty(6, 126_000));
}

#[test]
fn validated_save_scan_never_replaces_a_changed_or_newly_created_journal() {
    // Force changes between preparation and finish; public calls on one
    // repository remain serialized. Each changed file must stay byte-exact.
    for change in [
        "append",
        "replace",
        "same_size_rewrite",
        "removed",
        "created",
    ] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        repo.save(&root, &empty(0, 120_000)).unwrap();
        if change != "created" {
            for revision in 1..=3 {
                repo.append_snapshot(&root, &empty(revision, 120_000 + revision as u32 * 1000))
                    .unwrap();
            }
        }
        let directory = Directory::open(&root, false).unwrap();
        let preparation =
            DirectoryRepository::prepare_save_journal(&directory, &empty(3, 123_000)).unwrap();
        match change {
            "append" | "created" => {
                repo.append_snapshot(&root, &empty(4, 124_000)).unwrap();
            }
            "replace" => {
                let replacement = root.join("replacement.bin");
                fs::write(&replacement, journal_bytes(&root)).unwrap();
                fs::rename(replacement, root.join("journal.bin")).unwrap();
            }
            "same_size_rewrite" => {
                let mut bytes = HEADER.to_vec();
                for revision in 1..=3 {
                    bytes.extend(
                        DirectoryRepository::encode_record(
                            &empty(revision, 121_000 + revision as u32 * 1000),
                            revision,
                        )
                        .unwrap(),
                    );
                }
                assert_eq!(bytes.len(), journal_bytes(&root).len());
                fs::write(root.join("journal.bin"), bytes).unwrap();
            }
            "removed" => fs::remove_file(root.join("journal.bin")).unwrap(),
            _ => unreachable!(),
        }
        let bytes = fs::read(root.join("journal.bin")).ok();
        assert!(
            DirectoryRepository::finish_save_journal(&directory, preparation.journal).is_err(),
            "{change}"
        );
        assert_eq!(fs::read(root.join("journal.bin")).ok(), bytes, "{change}");
        assert!(fs::read_dir(&root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("journal-compact")
        }));
        if change == "append" || change == "created" {
            assert_eq!(repo.recover(&root).unwrap().snapshot, empty(4, 124_000));
            assert_eq!(
                repo.append_snapshot(&root, &empty(5, 125_000))
                    .unwrap()
                    .sequence,
                if change == "created" { 2 } else { 5 }
            );
        }
    }
}

#[test]
fn save_reuses_its_validated_scan_without_repairing_a_torn_tail() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    repo.save(&root, &empty(0, 120_000)).unwrap();
    repo.append_snapshot(&root, &empty(1, 121_000)).unwrap();
    repo.append_snapshot(&root, &empty(2, 122_000)).unwrap();
    let mut bytes = journal_bytes(&root);
    bytes.extend_from_slice(b"torn record");
    fs::write(root.join("journal.bin"), &bytes).unwrap();
    assert!(repo.save(&root, &empty(1, 121_000)).unwrap().durable);
    assert_eq!(journal_bytes(&root), bytes);
    assert!(archives(&root).is_empty());
    let recovery = repo.recover(&root).unwrap();
    assert_eq!(recovery.snapshot, empty(2, 122_000));
    assert!(recovery.incomplete_tail);
    assert_eq!(
        repo.append_snapshot(&root, &empty(3, 123_000))
            .unwrap()
            .sequence,
        3
    );
    assert_eq!(archives(&root).len(), 1);
    assert_eq!(fs::read(&archives(&root)[0]).unwrap(), bytes);
}

#[test]
fn journal_appended_after_compaction_copy_is_preserved_before_publication() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    repo.save(&root, &empty(0, 120_000)).unwrap();
    for revision in 1..=3 {
        repo.append_snapshot(&root, &empty(revision, 120_000 + revision as u32 * 1000))
            .unwrap();
    }
    let directory = Directory::open(&root, false).unwrap();
    let preparation =
        DirectoryRepository::prepare_save_journal(&directory, &empty(3, 123_000)).unwrap();
    let mut expected_bytes = Vec::new();
    let result = DirectoryRepository::compact_with_publication_check(
        &directory,
        preparation.journal,
        None,
        || {
            // The compacted file has already been copied and synced. An append
            // at this last seam must invalidate its publication, not get lost.
            repo.append_snapshot(&root, &empty(4, 124_000)).unwrap();
            expected_bytes = journal_bytes(&root);
        },
    );
    assert!(result.unwrap_err().0.contains("Journal modifié"));
    assert_eq!(journal_bytes(&root), expected_bytes);
    let recovered = repo.recover(&root).unwrap();
    assert_eq!(recovered.snapshot, empty(4, 124_000));
    assert_eq!(recovered.sequence, 4);
    assert!(!recovered.incomplete_tail);
    assert!(fs::read_dir(&root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("journal-compact")
    }));
}

#[test]
fn save_still_validates_previous_schema_before_publishing_or_compacting() {
    for future_version in [false, true] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        repo.save(&root, &empty(0, 120_000)).unwrap();
        repo.append_snapshot(&root, &empty(1, 121_000)).unwrap();
        repo.append_snapshot(&root, &empty(2, 122_000)).unwrap();
        repo.save(&root, &empty(1, 121_000)).unwrap();
        let mut previous = serde_json::to_value(empty(0, 120_000)).unwrap();
        if future_version {
            previous["document"]["version"] = serde_json::json!(13);
        } else {
            previous["unknown_state"] = serde_json::json!({"must_survive": true});
        }
        let previous = serde_json::to_vec(&previous).unwrap();
        fs::write(root.join("previous.json"), &previous).unwrap();
        let manifest = fs::read(root.join("project.json")).unwrap();
        let journal = journal_bytes(&root);
        assert!(repo.save(&root, &empty(2, 122_000)).is_err());
        assert_eq!(fs::read(root.join("previous.json")).unwrap(), previous);
        assert_eq!(fs::read(root.join("project.json")).unwrap(), manifest);
        assert_eq!(journal_bytes(&root), journal);
        assert_eq!(repo.recover(&root).unwrap().snapshot, empty(2, 122_000));
    }
}

#[test]
fn compaction_interruption_before_or_after_publication_preserves_latest_record() {
    for stage in [
        JournalStage::CompactionSynced,
        JournalStage::CompactionPublished,
    ] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        for rev in 0..4 {
            repo.append_snapshot(&root, &empty(rev, 120_000 + rev as u32 * 1000))
                .unwrap();
        }
        let latest = empty(3, 123_000);
        // Simulate the already synced manifest prerequisite without automatic compaction.
        let directory = Directory::open(&root, false).unwrap();
        let mut manifest = Temporary::new(&directory, "test-manifest").unwrap();
        manifest
            .write_synced(&serde_json::to_vec(&latest).unwrap())
            .unwrap();
        manifest.publish(&directory.path("project.json")).unwrap();
        directory.sync().unwrap();
        assert!(DirectoryRepository::compact_journal(&directory, &latest, Some(stage)).is_err());
        let recovered = repo.recover(&root).unwrap();
        assert_eq!(recovered.snapshot, latest);
        assert_eq!(recovered.sequence, 4);
        assert!(!recovered.incomplete_tail);
        assert_eq!(
            repo.append_snapshot(&root, &empty(4, 124_000))
                .unwrap()
                .sequence,
            5
        );
    }
}

#[test]
fn bounded_journal_and_record_inputs_and_symlinks_are_refused() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    repo.save(&root, &base).unwrap();
    File::create(root.join("journal.bin"))
        .unwrap()
        .set_len(MAX_JOURNAL_BYTES + 1)
        .unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.append_snapshot(&root, &empty(1, 121_000)).is_err());
    fs::remove_file(root.join("journal.bin")).unwrap();
    let outside = dir.path("outside.bin");
    fs::write(&outside, b"preserve").unwrap();
    symlink(&outside, root.join("journal.bin")).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.append_snapshot(&root, &base).is_err());
    assert!(repo.save(&root, &base).is_err());
    assert_eq!(fs::read(outside).unwrap(), b"preserve");
    // A bounded serializer rejects hostile fields before allocating their full JSON.
    let imported_root = dir.path("large-project");
    let imported = import_project(&repo, &imported_root, &dir.fixture());
    let mut value = serde_json::to_value(&imported).unwrap();
    value["document"]["tracks"][0]["color"] =
        serde_json::json!("x".repeat(MAX_RECORD_BYTES as usize));
    let hostile: ProjectSnapshot = serde_json::from_value(value).unwrap();
    assert!(DirectoryRepository::encode_record(&hostile, 1).is_err());
    assert!(repo.save(&imported_root, &hostile).is_err());
    assert!(!imported_root.join("project.json").exists());
}

#[test]
fn bounded_writer_accounts_for_the_record_envelope_at_the_exact_byte_limit() {
    let base = ProjectSnapshot {
        revision: ProjectRevision(u64::MAX),
        document: ProjectDocument::new(""),
    };
    let fixed_bytes = serde_json::to_vec(&base).unwrap().len();
    // These unvalidated names deliberately exceed domain limits: this checks
    // the byte-bounded serializer separately from domain string validation.
    let manifest_limit = ProjectSnapshot {
        revision: base.revision,
        document: ProjectDocument::new("x".repeat(MAX_MANIFEST_BYTES as usize - fixed_bytes)),
    };
    let encoded =
        DirectoryRepository::serialize_bounded(&manifest_limit, false, MAX_MANIFEST_BYTES).unwrap();
    assert_eq!(encoded.len() as u64, MAX_MANIFEST_BYTES);
    assert!(
        DirectoryRepository::serialize_bounded(&manifest_limit, false, MAX_MANIFEST_BYTES - 1)
            .is_err()
    );
    assert!(
        DirectoryRepository::encode_record(&manifest_limit, 1)
            .unwrap_err()
            .0
            .contains("52 octets")
    );
    drop(encoded);
    drop(manifest_limit);

    let payload_padding = (MAX_RECORD_BYTES - RECORD_OVERHEAD) as usize - fixed_bytes;
    let record_limit = ProjectSnapshot {
        revision: base.revision,
        document: ProjectDocument::new("x".repeat(payload_padding)),
    };
    let record = DirectoryRepository::encode_record(&record_limit, u64::MAX).unwrap();
    assert_eq!(record.len() as u64, MAX_RECORD_BYTES);
    assert_eq!(
        u32::from_le_bytes(record[..4].try_into().unwrap()) as u64,
        MAX_RECORD_BYTES
    );
    assert_eq!(
        &record[record.len() - 32..],
        Sha256::digest(&record[..record.len() - 32]).as_slice()
    );
    drop(record);
    drop(record_limit);
    let oversized = ProjectSnapshot {
        revision: base.revision,
        document: ProjectDocument::new("x".repeat(payload_padding + 1)),
    };
    assert!(DirectoryRepository::encode_record(&oversized, 1).is_err());
}

#[test]
fn exact_record_byte_limit_recovers_but_oversized_length_is_an_unmodified_incomplete_tail() {
    let dir = TestDir::new();
    let root = dir.path("record-boundary");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    let next = empty(1, 121_000);
    repo.save(&root, &base).unwrap();
    let mut record = DirectoryRepository::encode_record(&next, 1).unwrap();
    record.truncate(record.len() - 32);
    // Include legal whitespace inside the checksummed JSON payload. The entire
    // record, including its fixed fields and checksum, is exactly 32 MiB.
    record.resize((MAX_RECORD_BYTES - 32) as usize, b' ');
    record[..4].copy_from_slice(&(MAX_RECORD_BYTES as u32).to_le_bytes());
    let hash = Sha256::digest(&record);
    record.extend_from_slice(&hash);
    let journal_path = root.join("journal.bin");
    let mut file = File::create(&journal_path).unwrap();
    file.write_all(&HEADER).unwrap();
    file.write_all(&record).unwrap();
    drop(record);
    let recovered = repo.recover(&root).unwrap();
    assert_eq!(recovered.snapshot, next);
    assert_eq!(recovered.sequence, 1);
    assert!(!recovered.incomplete_tail);

    file.set_len(HEADER.len() as u64 + MAX_RECORD_BYTES + 1)
        .unwrap();
    file.seek(SeekFrom::Start(HEADER.len() as u64)).unwrap();
    let oversized_length = ((MAX_RECORD_BYTES + 1) as u32).to_le_bytes();
    file.write_all(&oversized_length).unwrap();
    let recovered = repo.recover(&root).unwrap();
    assert_eq!(recovered.snapshot, base);
    assert_eq!(recovered.sequence, 0);
    assert!(recovered.incomplete_tail);
    assert_eq!(
        fs::metadata(&journal_path).unwrap().len(),
        HEADER.len() as u64 + MAX_RECORD_BYTES + 1
    );
    let mut input = File::open(journal_path).unwrap();
    input.seek(SeekFrom::Start(HEADER.len() as u64)).unwrap();
    let mut length = [0_u8; 4];
    input.read_exact(&mut length).unwrap();
    assert_eq!(length, oversized_length);
}

#[test]
fn hardlinked_journal_cannot_mutate_an_external_inode_and_fifo_is_refused() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    repo.save(&root, &base).unwrap();
    repo.append_snapshot(&root, &base).unwrap();
    let outside = dir.path("external.bin");
    fs::hard_link(root.join("journal.bin"), &outside).unwrap();
    let before = fs::read(&outside).unwrap();
    assert!(repo.append_snapshot(&root, &empty(1, 121_000)).is_err());
    assert_eq!(fs::read(&outside).unwrap(), before);
    fs::remove_file(root.join("journal.bin")).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(root.join("journal.bin"))
            .status()
            .unwrap()
            .success()
    );
    assert!(repo.load(&root).is_err());
    assert!(repo.append_snapshot(&root, &base).is_err());
}

#[test]
fn saving_old_conflicting_revision_is_refused_before_manifest_publication() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    repo.save(&root, &base).unwrap();
    repo.append_snapshot(&root, &empty(1, 121_000)).unwrap();
    repo.append_snapshot(&root, &empty(2, 122_000)).unwrap();
    let before = fs::read(root.join("project.json")).unwrap();
    assert!(repo.save(&root, &empty(1, 125_000)).is_err());
    assert_eq!(fs::read(root.join("project.json")).unwrap(), before);
    assert_eq!(repo.load(&root).unwrap(), empty(2, 122_000));
}

#[test]
fn future_snapshot_schema_is_refused_without_archiving_or_rewriting_valid_bytes() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let base = empty(0, 120_000);
    repo.save(&root, &base).unwrap();
    for unknown_field in [false, true] {
        let mut value = serde_json::to_value(empty(1, 121_000)).unwrap();
        if unknown_field {
            value["document"]["future_feature"] = serde_json::json!({"valuable": true});
        } else {
            value["document"]["version"] = serde_json::json!(13);
        }
        let payload = serde_json::to_vec(&value).unwrap();
        let mut record = Vec::new();
        record.extend_from_slice(&((payload.len() as u64 + RECORD_OVERHEAD) as u32).to_le_bytes());
        record.extend_from_slice(&1_u64.to_le_bytes());
        record.extend_from_slice(&1_u64.to_le_bytes());
        record.extend_from_slice(&payload);
        let checksum = Sha256::digest(&record);
        record.extend_from_slice(&checksum);
        let mut bytes = HEADER.to_vec();
        bytes.extend_from_slice(&record);
        fs::write(root.join("journal.bin"), &bytes).unwrap();
        let manifest_before = fs::read(root.join("project.json")).unwrap();
        assert!(repo.load(&root).is_err());
        assert!(repo.recover(&root).is_err());
        assert!(repo.append_snapshot(&root, &empty(2, 122_000)).is_err());
        assert!(repo.save(&root, &empty(2, 122_000)).is_err());
        assert_eq!(journal_bytes(&root), bytes);
        assert_eq!(
            fs::read(root.join("project.json")).unwrap(),
            manifest_before
        );
        assert!(archives(&root).is_empty());
    }
}
