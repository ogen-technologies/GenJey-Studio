//! Schema selection follows the programs in the document, including bypassed inserts.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::{DeviceKind, ProjectDocument, ProjectSnapshot};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::EffectProgram;

const REVERB: EffectProgram = EffectProgram::Reverb {
    room_size: 0.6,
    damping: 0.2,
    mix: 0.4,
};
const PROGRAMS: [EffectProgram; 4] = [
    EffectProgram::Chorus {
        rate_hz: 0.05,
        depth: 0.7,
        width: 0.65,
        mix: 0.43,
    },
    EffectProgram::Phaser {
        rate_hz: 8.0,
        depth: 0.6,
        feedback: -0.85,
        mix: 0.75,
    },
    EffectProgram::PingPong {
        time_ms: 1000.0,
        feedback: 0.85,
        damping: 0.9,
        spread: 0.62,
        mix: 0.53,
    },
    EffectProgram::Space {
        room_size: 0.78,
        damping: 0.35,
        predelay_ms: 200.0,
        width: 0.49,
        low_cut_hz: 1500.0,
        mix: 0.0,
    },
];

struct Fixture(PathBuf);
impl Fixture {
    fn new(label: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("studio-fx-store-{label}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project() -> ProjectController {
    let mut c = ProjectController::new(ProjectDocument::new("Inserts")).unwrap();
    c.execute(EditCommand::CreateAudioTrack {
        name: "Stereo".into(),
    })
    .unwrap();
    c
}

fn legacy_project() -> ProjectController {
    let mut c = project();
    c.execute(EditCommand::AddEffect {
        track: c.snapshot().document.tracks()[0].id(),
        program: REVERB,
    })
    .unwrap();
    c
}

#[test]
fn mixed_journal_replays_each_program_and_undo_across_schema_changes() {
    let dir = Fixture::new("journal");
    let repo = DirectoryRepository::new();
    let mut c = legacy_project();
    let legacy = c.snapshot().document.clone();
    let device = legacy.tracks()[0].effects()[0];
    assert_eq!(legacy.version(), 12);
    repo.save(&dir.0, c.snapshot()).unwrap();

    let check_journal = |snapshot: &ProjectSnapshot, version| {
        assert_eq!(snapshot.document.version(), version);
        let receipt = repo.append_snapshot(&dir.0, snapshot).unwrap();
        let recovered = repo.recover(&dir.0).unwrap();
        assert!(receipt.durable && recovered.recovered && !recovered.incomplete_tail);
        assert_eq!(recovered.sequence, receipt.sequence);
        assert_eq!(&recovered.snapshot, snapshot);
    };
    for program in [EffectProgram::Reverb2(Default::default())]
        .into_iter()
        .chain(PROGRAMS)
    {
        c.execute(EditCommand::SetEffect {
            device,
            program,
            bypassed: true,
        })
        .unwrap();
        assert_eq!(
            c.snapshot().document.device(device).unwrap().kind(),
            &DeviceKind::Effect {
                program,
                bypassed: true
            }
        );
        check_journal(
            c.snapshot(),
            if matches!(program, EffectProgram::Reverb2(_)) {
                14
            } else {
                13
            },
        );
        assert!(c.undo());
        assert_eq!(c.snapshot().document, legacy);
        check_journal(c.snapshot(), 12);
    }
    assert!(c.redo());
    check_journal(c.snapshot(), 13);
    repo.save(&dir.0, c.snapshot()).unwrap();
    let saved = repo.recover(&dir.0).unwrap();
    assert!(!saved.recovered);
    assert_eq!(&saved.snapshot, c.snapshot());

    c.execute(EditCommand::SetEffect {
        device,
        program: REVERB,
        bypassed: false,
    })
    .unwrap();
    assert_eq!(c.snapshot().document, legacy);
    repo.save(&dir.0, c.snapshot()).unwrap();
    assert_eq!(&repo.load(&dir.0).unwrap(), c.snapshot());
    let previous: ProjectSnapshot =
        serde_json::from_slice(&fs::read(dir.0.join("previous.json")).unwrap()).unwrap();
    assert_eq!(previous, saved.snapshot);
}

#[test]
fn independent_chain_copy_holds_schema_13_until_its_last_modern_insert_is_removed() {
    let dir = Fixture::new("copy");
    let repo = DirectoryRepository::new();
    let mut c = project();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AppendEffectChain {
        track,
        effects: PROGRAMS
            .into_iter()
            .map(|program| (program, false))
            .collect(),
    })
    .unwrap();
    assert!(c.undo());
    assert!(c.snapshot().document.devices().is_empty());
    assert_eq!(c.snapshot().document.version(), 12);
    assert!(c.redo());
    c.execute(EditCommand::DuplicateTrack { track }).unwrap();
    repo.save(&dir.0, c.snapshot()).unwrap();
    let saved = repo.load(&dir.0).unwrap();
    assert_eq!(&saved, c.snapshot());
    let copy = &saved.document.tracks()[1];
    let originals = saved.document.tracks()[0].effects();
    assert_eq!(copy.effects().len(), PROGRAMS.len());
    for (&id, program) in copy.effects().iter().zip(PROGRAMS) {
        assert!(!originals.contains(&id));
        assert_eq!(
            saved.document.device(id).unwrap().kind(),
            &DeviceKind::Effect {
                program,
                bypassed: false
            }
        );
    }

    c.execute(EditCommand::RemoveTrack { track }).unwrap();
    for &device in copy.effects() {
        assert_eq!(c.snapshot().document.version(), 13);
        c.execute(EditCommand::RemoveEffect {
            track: copy.id(),
            device,
        })
        .unwrap();
    }
    assert_eq!(c.snapshot().document.version(), 12);
    assert!(c.undo());
    assert_eq!(c.snapshot().document.version(), 13);
    c.execute(EditCommand::RemoveTrack { track: copy.id() })
        .unwrap();
    assert_eq!(c.snapshot().document.version(), 12);
    repo.save(&dir.0, c.snapshot()).unwrap();
    assert_eq!(&repo.load(&dir.0).unwrap(), c.snapshot());
}

fn manifest(snapshot: &ProjectSnapshot, version: u32) -> Vec<u8> {
    let mut value = serde_json::to_value(snapshot).unwrap();
    value["document"]["version"] = json!(version);
    if version == 11 {
        // This fixture has no patterns. Only these two collections postdate v11.
        let doc = value["document"].as_object_mut().unwrap();
        doc.remove("performance_regions");
        doc.remove("frozen_tracks");
    }
    serde_json::to_vec(&value).unwrap()
}

#[test]
fn historical_reverb_migrates_but_wrong_effect_vocabularies_cannot_load_or_overwrite() {
    let dir = Fixture::new("manifest");
    let path = dir.0.join("project.json");
    let repo = DirectoryRepository::new();
    let mut c = legacy_project();
    let legacy = c.snapshot().clone();
    let old = manifest(&legacy, 11);
    fs::write(&path, &old).unwrap();
    assert_eq!(repo.load(&dir.0).unwrap(), legacy);
    assert_eq!(fs::read(&path).unwrap(), old);

    let track = legacy.document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: PROGRAMS[0],
    })
    .unwrap();
    let modern = c.snapshot();
    for (snapshot, wrong) in [(&legacy, 13), (modern, 12), (modern, 11), (modern, 14)] {
        let bytes = manifest(snapshot, wrong);
        if wrong != 11 {
            let invalid: ProjectSnapshot = serde_json::from_slice(&bytes).unwrap();
            assert!(ProjectController::from_snapshot(invalid).is_err());
        }
        fs::write(&path, &bytes).unwrap();
        assert!(repo.load(&dir.0).is_err());
        assert!(repo.save(&dir.0, modern).is_err());
        assert!(repo.append_snapshot(&dir.0, modern).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!dir.0.join("journal.bin").exists());
    }
}

#[test]
fn complete_journal_record_with_mismatched_schema_is_never_repaired_as_a_partial_tail() {
    let dir = Fixture::new("invalid-record");
    let repo = DirectoryRepository::new();
    let mut c = legacy_project();
    repo.save(&dir.0, c.snapshot()).unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: PROGRAMS[1],
    })
    .unwrap();
    repo.append_snapshot(&dir.0, c.snapshot()).unwrap();
    assert_eq!(&repo.load(&dir.0).unwrap(), c.snapshot());

    // Journal v1 has a 16-byte header. Keep the sole record complete and
    // checksummed so only the mismatch between its version and effects is tested.
    let path = dir.0.join("journal.bin");
    let mut bytes = fs::read(&path).unwrap();
    let end = bytes.len() - 32;
    let record = &mut bytes[16..end];
    let tag = br#""version":13"#;
    let start = record.windows(tag.len()).position(|s| s == tag).unwrap();
    record[start + tag.len() - 1] = b'2';
    let checksum = Sha256::digest(record);
    bytes[end..].copy_from_slice(&checksum);
    fs::write(&path, &bytes).unwrap();

    assert!(repo.recover(&dir.0).is_err());
    assert!(repo.append_snapshot(&dir.0, c.snapshot()).is_err());
    assert!(repo.save(&dir.0, c.snapshot()).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}
