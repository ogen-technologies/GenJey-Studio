//! Real disk validation of the canonical batch edit, independent of an SMF parser.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::{
    DeviceKind, NoteInput, NotePatternInput, ProjectDocument, ProjectSnapshot, SynthParameters,
};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, ProjectRevision, TICKS_PER_BEAT};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "studio-midi-import-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn patterns() -> Vec<NotePatternInput> {
    ["Accord français\nCanal 1", "Mélodie hors grille"]
        .into_iter()
        .map(|name| NotePatternInput {
            channel: 9,
            controllers: vec![
                studio_domain::ControllerInput {
                    position: BeatTime::from_ticks(117),
                    channel: 9,
                    controller: 64,
                    value: 127,
                },
                studio_domain::ControllerInput {
                    position: beat(8),
                    channel: 9,
                    controller: 64,
                    value: 0,
                },
            ],
            name: name.into(),
            length: beat(8),
            notes: [60, 60, 64, 67]
                .into_iter()
                .map(|key| NoteInput {
                    key,
                    velocity: 127,
                    start: BeatTime::from_ticks(137),
                    length: BeatTime::from_ticks(48_001),
                })
                .collect(),
        })
        .collect()
}
fn params() -> SynthParameters {
    SynthParameters {
        attack_ms: 0.5,
        decay_ms: 5000.0,
        sustain: -0.0,
        release_ms: 10000.0,
        cutoff_hz: 20.0,
        gain: f32::from_bits(1),
        ..SynthParameters::default()
    }
}
fn program_bits(snapshot: &ProjectSnapshot) -> Vec<[u32; 6]> {
    snapshot
        .document
        .devices()
        .iter()
        .map(|device| {
            let DeviceKind::SubtractiveSynth(p) = device.kind() else {
                panic!("expected synth");
            };
            [
                p.attack_ms,
                p.decay_ms,
                p.sustain,
                p.release_ms,
                p.cutoff_hz,
                p.gain,
            ]
            .map(f32::to_bits)
        })
        .collect()
}

#[test]
fn command_and_strict_import_dtos_roundtrip_without_another_midi_model() {
    let command = EditCommand::ImportNotePatterns {
        patterns: patterns(),
        start: beat(3),
        params: params(),
    };
    let bytes = serde_json::to_vec(&command).unwrap();
    let decoded: EditCommand = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), bytes);
    let mut original = ProjectController::new(ProjectDocument::new("Command")).unwrap();
    let mut restored = ProjectController::new(ProjectDocument::new("Command")).unwrap();
    original.execute(command).unwrap();
    restored.execute(decoded).unwrap();
    assert_eq!(original.snapshot(), restored.snapshot());
    assert_eq!(
        program_bits(original.snapshot()),
        program_bits(restored.snapshot())
    );
    assert_eq!(
        program_bits(restored.snapshot())[0][2],
        (-0.0_f32).to_bits()
    );
    assert_eq!(program_bits(restored.snapshot())[0][5], 1);
    for unknown_note in [false, true] {
        let mut value = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap();
        if unknown_note {
            value["ImportNotePatterns"]["patterns"][0]["notes"][0]["channel"] =
                serde_json::json!(1);
        } else {
            value["ImportNotePatterns"]["patterns"][0]["source_midi"] =
                serde_json::json!("fake.mid");
        }
        assert!(
            serde_json::from_slice::<EditCommand>(&serde_json::to_vec(&value).unwrap()).is_err()
        );
    }
}

#[test]
fn batch_undo_redo_save_journal_recovery_and_torn_tail_keep_notes_ids_and_original_media() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let source = dir.path("original.wav");
    studio_media::write_wav(&source, 48000, &[[0.25, -0.5]; 480]).unwrap();
    let original_wav = fs::read(&source).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&root, &source).unwrap();
    let mut document = ProjectDocument::new("Audio plus MIDI notes");
    document
        .import_audio(asset, "Original audio".into(), BeatTime::ZERO)
        .unwrap();
    document.set_tempo(137_125).unwrap();
    let mut controller = ProjectController::new(document).unwrap();
    let before = controller.snapshot().clone();
    assert!(repo.save(&root, &before).unwrap().durable);
    let original_manifest = fs::read(root.join("project.json")).unwrap();
    let media = root.join(before.document.assets()[0].relative_path());

    controller
        .execute(EditCommand::ImportNotePatterns {
            patterns: patterns(),
            start: beat(3),
            params: params(),
        })
        .unwrap();
    let imported = controller.snapshot().clone();
    assert_eq!(imported.revision, ProjectRevision(1));
    for (restored, expected) in imported.document.patterns().iter().zip(patterns()) {
        assert_eq!(NotePatternInput::from(restored), expected);
    }
    assert_eq!(
        imported.document.tempo_milli_bpm(),
        before.document.tempo_milli_bpm()
    );
    assert_eq!(
        imported.document.time_signature(),
        before.document.time_signature()
    );
    assert_eq!(imported.document.tracks()[0], before.document.tracks()[0]);
    assert_eq!(imported.document.clips()[0], before.document.clips()[0]);
    assert_eq!(imported.document.assets(), before.document.assets());
    let receipt = repo.append_snapshot(&root, &imported).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.revision, imported.revision);
    assert_eq!(receipt.sequence, 1);
    assert_eq!(
        fs::read(root.join("project.json")).unwrap(),
        original_manifest
    );
    let recovery = DirectoryRepository::new().recover(&root).unwrap();
    assert!(recovery.recovered);
    assert_eq!(recovery.sequence, 1);
    assert_eq!(recovery.snapshot, imported);
    assert_eq!(program_bits(&recovery.snapshot), program_bits(&imported));

    assert!(controller.undo());
    let mut expected = before.document.clone();
    expected.retain_identifier_high_water(&imported.document);
    assert_eq!(controller.snapshot().document, expected);
    assert_eq!(controller.snapshot().revision, ProjectRevision(2));
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    assert!(repo.save(&root, controller.snapshot()).unwrap().durable);
    assert_eq!(
        DirectoryRepository::new().load(&root).unwrap(),
        *controller.snapshot()
    );
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, imported.document);
    assert_eq!(controller.snapshot().revision, ProjectRevision(3));
    let receipt = repo.append_snapshot(&root, controller.snapshot()).unwrap();
    assert_eq!(receipt.sequence, 3);
    assert!(receipt.durable);
    let mut damaged = fs::read(root.join("journal.bin")).unwrap();
    damaged.extend_from_slice(&[0x12, 0x34]);
    fs::write(root.join("journal.bin"), &damaged).unwrap();
    let recovery = DirectoryRepository::new().recover(&root).unwrap();
    assert!(recovery.incomplete_tail);
    assert_eq!(&recovery.snapshot, controller.snapshot());
    assert_eq!(fs::read(root.join("journal.bin")).unwrap(), damaged);
    assert!(controller.undo());
    let receipt = repo.append_snapshot(&root, controller.snapshot()).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 4);
    let archives: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|x| x.unwrap().path())
        .filter(|x| {
            x.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("journal-recovery-")
        })
        .collect();
    assert_eq!(archives.len(), 1);
    assert_eq!(fs::read(&archives[0]).unwrap(), damaged);
    assert_eq!(
        DirectoryRepository::new().load(&root).unwrap(),
        *controller.snapshot()
    );
    assert!(controller.redo());
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    assert!(repo.save(&root, controller.snapshot()).unwrap().durable);
    let restored = DirectoryRepository::new().load(&root).unwrap();
    assert_eq!(&restored, controller.snapshot());
    assert_eq!(program_bits(&restored), program_bits(&imported));
    assert_eq!(fs::read(&source).unwrap(), original_wav);
    assert_eq!(fs::read(&media).unwrap(), original_wav);
    assert_eq!(
        studio_media::content_hash(&media).unwrap(),
        imported.document.assets()[0].hash()
    );
}

#[test]
fn maximum_note_batch_with_long_ids_times_and_escaped_names_is_durable_and_exact() {
    let dir = TestDir::new();
    let root = dir.path("maximum-midi-batch");
    let mut value = serde_json::to_value(ProjectDocument::new("Maximum MIDI batch")).unwrap();
    value["next_id"] = serde_json::json!(1_000_000_000_000_000_000_u64);
    value["tempo_milli_bpm"] = serde_json::json!(300_000);
    let document: ProjectDocument = serde_json::from_value(value).unwrap();
    let mut controller = ProjectController::new(document).unwrap();
    let repo = DirectoryRepository::new();
    assert!(repo.save(&root, controller.snapshot()).unwrap().durable);
    let mut remaining = 100_000;
    let mut patterns = vec![];
    while remaining > 0 {
        let count = remaining.min(4096);
        patterns.push(NotePatternInput {
            channel: 0,
            controllers: vec![],
            name: "\0".repeat(512),
            length: BeatTime::from_ticks(11_000_000_000),
            notes: (0..count)
                .map(|n| NoteInput {
                    key: 127,
                    velocity: 127,
                    start: BeatTime::from_ticks(10_000_000_000 + n as i64 * 48_000),
                    length: BeatTime::from_ticks(48_000),
                })
                .collect(),
        });
        remaining -= count;
    }
    controller
        .execute(EditCommand::ImportNotePatterns {
            patterns,
            start: BeatTime::ZERO,
            params: params(),
        })
        .unwrap();
    let imported = controller.snapshot().clone();
    assert_eq!(
        imported
            .document
            .patterns()
            .iter()
            .map(|p| p.notes().len())
            .sum::<usize>(),
        100_000
    );
    assert!(imported.document.patterns().iter().all(|p| {
        p.notes()
            .iter()
            .all(|n| n.id().get() >= 1_000_000_000_000_000_000)
    }));
    let receipt = repo.append_snapshot(&root, &imported).unwrap();
    assert!(receipt.durable);
    let recovery = DirectoryRepository::new().recover(&root).unwrap();
    assert_eq!(recovery.snapshot, imported);
    assert_eq!(program_bits(&recovery.snapshot), program_bits(&imported));
    assert!(repo.save(&root, &imported).unwrap().durable);
    assert_eq!(DirectoryRepository::new().load(&root).unwrap(), imported);
    assert!(controller.undo());
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, imported.document);
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    assert_eq!(
        DirectoryRepository::new().load(&root).unwrap(),
        *controller.snapshot()
    );
    eprintln!(
        "Canonical MIDI batch: {} compact JSON bytes",
        serde_json::to_vec(&imported).unwrap().len()
    );
}
