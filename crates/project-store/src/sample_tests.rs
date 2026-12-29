use super::*;
use crate::tests::TestDir;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    DeviceKind, DrumPadImport, ProjectDocument, SampleParameters, SynthParameters, TrackKind,
};
use studio_realtime_contracts::{BeatTime, ProjectRevision, TICKS_PER_BEAT};

fn beats(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn bits(params: SampleParameters) -> [u32; 6] {
    [
        u32::from(params.root_key),
        params.attack_ms.to_bits(),
        params.release_ms.to_bits(),
        params.gain.to_bits(),
        params.pan.to_bits(),
        u32::from(params.looping),
    ]
}
fn programs(snapshot: &ProjectSnapshot) -> Vec<(u64, u64, [u32; 6])> {
    let mut result = Vec::new();
    for device in snapshot.document.devices() {
        match device.kind() {
            DeviceKind::SubtractiveSynth(_) => {}
            DeviceKind::Effect { .. } => {}
            DeviceKind::Sampler(program) => {
                result.push((device.id().get(), 0, bits(program.params())))
            }
            DeviceKind::DrumRack(pads) => result.extend(
                pads.iter()
                    .map(|p| (device.id().get(), p.id().get(), bits(p.program().params()))),
            ),
        }
    }
    result
}
fn imports(asset: &MediaAsset) -> Vec<DrumPadImport> {
    [36, 38]
        .into_iter()
        .map(|note| DrumPadImport {
            note,
            name: format!("Pad {note}"),
            asset: asset.clone(),
            params: SampleParameters {
                root_key: note,
                ..SampleParameters::default()
            },
        })
        .collect()
}

#[test]
fn device_only_media_and_sample_programs_survive_save_journal_missing_file_and_undo_compaction() {
    let dir = TestDir::new();
    let root = dir.path("samples");
    let source = dir.fixture();
    let original_wav = fs::read(&source).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&root, &source).unwrap();
    let mut controller = ProjectController::new(ProjectDocument::new("Samples on disk")).unwrap();
    controller
        .execute(EditCommand::CreateSamplerClip {
            asset: asset.clone(),
            name: "Sampler".into(),
            start: BeatTime::ZERO,
            length: beats(4),
            params: SampleParameters::default(),
        })
        .unwrap();
    controller
        .execute(EditCommand::CreateDrumRackClip {
            pads: imports(&asset),
            name: "Rack".into(),
            start: BeatTime::ZERO,
            length: beats(4),
        })
        .unwrap();
    let before = controller.snapshot().clone();
    assert!(
        before
            .document
            .tracks()
            .iter()
            .all(|t| t.kind() == TrackKind::Instrument)
    );
    assert!(before.document.clips().iter().all(|c| c.asset().is_none()));
    assert_eq!(before.document.assets().len(), 1);
    assert!(repo.save(&root, &before).unwrap().durable);
    let sampler = before.document.devices()[0].id();
    let rack = before.document.devices()[1].id();
    let DeviceKind::DrumRack(pads) = before.document.devices()[1].kind() else {
        panic!("rack");
    };
    let pad = pads[0].id();
    let params = SampleParameters {
        root_key: 127,
        attack_ms: 0.5,
        release_ms: 10000.0,
        gain: f32::from_bits(1),
        pan: -0.0,
        looping: true,
    };
    controller
        .execute(EditCommand::SetSamplerParameters {
            device: sampler,
            params,
        })
        .unwrap();
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    controller
        .execute(EditCommand::SetDrumPadParameters {
            device: rack,
            pad,
            params,
        })
        .unwrap();
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    let edited = controller.snapshot().clone();
    let recovered = DirectoryRepository::new().recover(&root).unwrap();
    assert!(recovered.recovered);
    assert_eq!(recovered.snapshot, edited);
    assert_eq!(programs(&recovered.snapshot), programs(&edited));
    let media = root.join(before.document.assets()[0].relative_path());
    fs::remove_file(&media).unwrap();
    assert_eq!(
        repo.missing_media(&root, &edited).unwrap(),
        [before.document.assets()[0].relative_path()]
    );
    assert_eq!(repo.load(&root).unwrap(), edited);
    assert!(repo.save(&root, &edited).unwrap().durable);
    assert!(controller.undo());
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    assert!(repo.save(&root, controller.snapshot()).unwrap().durable);
    assert!(controller.undo());
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    assert!(repo.save(&root, controller.snapshot()).unwrap().durable);
    assert_eq!(controller.snapshot().document, before.document);
    for _ in 0..2 {
        assert!(controller.redo());
        assert!(
            repo.append_snapshot(&root, controller.snapshot())
                .unwrap()
                .durable
        );
        let restored = DirectoryRepository::new().load(&root).unwrap();
        assert_eq!(&restored, controller.snapshot());
        assert_eq!(programs(&restored), programs(controller.snapshot()));
    }
    assert_eq!(controller.snapshot().document, edited.document);
    // Reusing an already-known missing asset keeps its identity and placeholder.
    controller
        .execute(EditCommand::CreateSamplerClip {
            asset: asset.clone(),
            name: "Known missing".into(),
            start: beats(4),
            length: beats(4),
            params: SampleParameters::default(),
        })
        .unwrap();
    assert_eq!(controller.snapshot().document.assets().len(), 1);
    assert!(
        repo.append_snapshot(&root, controller.snapshot())
            .unwrap()
            .durable
    );
    // A fresh project has no durable provenance for the same absent file.
    let missing_root = dir.path("new-missing");
    let mut fresh = ProjectController::new(ProjectDocument::new("No source")).unwrap();
    fresh
        .execute(EditCommand::CreateSamplerClip {
            asset,
            name: "Missing".into(),
            start: BeatTime::ZERO,
            length: beats(4),
            params: SampleParameters::default(),
        })
        .unwrap();
    assert!(
        repo.append_snapshot(&missing_root, fresh.snapshot())
            .is_err()
    );
    assert!(repo.save(&missing_root, fresh.snapshot()).is_err());
    assert!(!missing_root.join("project.json").exists());
    assert!(!missing_root.join("journal.bin").exists());
    fs::write(&media, &original_wav).unwrap();
    assert_eq!(fs::read(&source).unwrap(), original_wav);
    assert_eq!(fs::read(&media).unwrap(), original_wav);
    assert_eq!(
        DirectoryRepository::new().load(&root).unwrap(),
        *controller.snapshot()
    );
}

#[test]
fn all_sample_commands_json_roundtrip_preserve_parameters_and_asset_metadata() {
    let dir = TestDir::new();
    let root = dir.path("command-json");
    let asset = DirectoryRepository::new()
        .import_wav(&root, &dir.fixture())
        .unwrap();
    let params = SampleParameters {
        pan: -0.0,
        gain: f32::from_bits(1),
        ..SampleParameters::default()
    };
    let commands = [
        EditCommand::CreateSamplerClip {
            asset: asset.clone(),
            name: "Sampler".into(),
            start: BeatTime::ZERO,
            length: beats(4),
            params,
        },
        EditCommand::CreateDrumRackClip {
            pads: imports(&asset),
            name: "Rack".into(),
            start: BeatTime::ZERO,
            length: beats(4),
        },
        EditCommand::SetSamplerParameters {
            device: studio_domain::DeviceId::new(u64::MAX - 1),
            params,
        },
        EditCommand::SetDrumPadParameters {
            device: studio_domain::DeviceId::new(u64::MAX - 1),
            pad: studio_domain::PadId::new(u64::MAX - 2),
            params,
        },
    ];
    for command in commands {
        let bytes = serde_json::to_vec(&command).unwrap();
        let parsed: EditCommand = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json::to_vec(&parsed).unwrap(), bytes);
        match parsed {
            EditCommand::CreateSamplerClip { params: actual, .. }
            | EditCommand::SetSamplerParameters { params: actual, .. }
            | EditCommand::SetDrumPadParameters { params: actual, .. } => {
                assert_eq!(bits(actual), bits(params))
            }
            EditCommand::CreateDrumRackClip { pads, .. } => assert_eq!(pads, imports(&asset)),
            _ => panic!("sample command"),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", content = "state", deny_unknown_fields)]
enum OldDeviceKind {
    SubtractiveSynth(SynthParameters),
}

#[test]
fn malformed_json_sample_references_and_pad_states_are_refused_without_manifest_overwrite() {
    let dir = TestDir::new();
    let root = dir.path("invalid-samples");
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&root, &dir.fixture()).unwrap();
    let mut document = ProjectDocument::new("Invalid samples");
    let clip = document
        .create_drum_rack_clip(imports(&asset), "Rack".into(), BeatTime::ZERO, beats(4))
        .unwrap();
    document
        .add_note(clip, 36, 127, BeatTime::ZERO, beats(1))
        .unwrap();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document,
    };
    let original = serde_json::to_value(&snapshot).unwrap();
    for case in 0..12 {
        let mut value = original.clone();
        match case {
            0 => value["document"]["devices"][0]["kind"]["state"] = serde_json::json!([]),
            1 => value["document"]["devices"][0]["kind"]["state"][0]["id"] = serde_json::json!(0),
            2 => {
                value["document"]["devices"][0]["kind"]["state"][0]["id"] =
                    value["document"]["patterns"][0]["notes"][0]["id"].clone()
            }
            3 => {
                value["document"]["devices"][0]["kind"]["state"][1]["id"] =
                    value["document"]["devices"][0]["kind"]["state"][0]["id"].clone()
            }
            4 => {
                value["document"]["devices"][0]["kind"]["state"][0]["id"] =
                    value["document"]["next_id"].clone()
            }
            5 => {
                value["document"]["devices"][0]["kind"]["state"][1]["note"] = serde_json::json!(36)
            }
            6 => {
                value["document"]["devices"][0]["kind"]["state"][0]["note"] = serde_json::json!(128)
            }
            7 => {
                value["document"]["devices"][0]["kind"]["state"][0]["program"]["asset"] =
                    serde_json::json!(999)
            }
            8 => {
                value["document"]["devices"][0]["kind"]["state"][0]["name"] =
                    serde_json::json!("x".repeat(65))
            }
            9 => value["document"]["assets"][0]["frames"] = serde_json::json!(1),
            10 => {
                value["document"]["devices"][0]["kind"]["state"][0]["program"]["future_field"] =
                    serde_json::json!("preserve")
            }
            _ => {
                value["document"]["devices"][0]["kind"]["state"][0]["program"]["params"]["gain"] =
                    serde_json::Value::Null
            }
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(root.join("project.json"), &bytes).unwrap();
        assert!(repo.load(&root).is_err(), "case {case}");
        assert!(repo.save(&root, &snapshot).is_err(), "case {case}");
        assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
    }
}

#[test]
fn additive_json2_keeps_old_synth_bytes_and_refuses_unknown_variants_without_repair() {
    let old = DeviceKind::SubtractiveSynth(SynthParameters::default());
    let bytes = serde_json::to_vec(&old).unwrap();
    let OldDeviceKind::SubtractiveSynth(params) = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(params, SynthParameters::default());
    assert_eq!(
        serde_json::to_vec(&serde_json::from_slice::<DeviceKind>(&bytes).unwrap()).unwrap(),
        bytes
    );
    let dir = TestDir::new();
    let root = dir.path("unknown-device");
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&root, &dir.fixture()).unwrap();
    let mut document = ProjectDocument::new("Forward compatibility");
    document
        .create_sampler_clip(
            asset.clone(),
            "Sampler".into(),
            BeatTime::ZERO,
            beats(4),
            SampleParameters::default(),
        )
        .unwrap();
    document
        .create_drum_rack_clip(imports(&asset), "Rack".into(), BeatTime::ZERO, beats(4))
        .unwrap();
    for device in document.devices() {
        let error =
            serde_json::from_slice::<OldDeviceKind>(&serde_json::to_vec(device.kind()).unwrap())
                .err()
                .unwrap();
        assert!(error.is_data());
    }
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document,
    };
    repo.save(&root, &snapshot).unwrap();
    let manifest = fs::read(root.join("project.json")).unwrap();
    let mut future = serde_json::to_value(&snapshot).unwrap();
    future["revision"] = serde_json::json!(1);
    future["document"]["devices"][0]["kind"]["kind"] = serde_json::json!("FutureSampler");
    let payload = serde_json::to_vec(&future).unwrap();
    let mut record = Vec::new();
    record.extend_from_slice(&((payload.len() + 52) as u32).to_le_bytes());
    record.extend_from_slice(&1_u64.to_le_bytes());
    record.extend_from_slice(&1_u64.to_le_bytes());
    record.extend_from_slice(&payload);
    let checksum = Sha256::digest(&record);
    record.extend_from_slice(&checksum);
    let mut journal = b"STUJNL01\x01\0\0\0\x10\0\0\0".to_vec();
    journal.extend_from_slice(&record);
    fs::write(root.join("journal.bin"), &journal).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &snapshot).is_err());
    assert!(repo.append_snapshot(&root, &snapshot).is_err());
    assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
    assert_eq!(fs::read(root.join("project.json")).unwrap(), manifest);
    fs::remove_file(root.join("journal.bin")).unwrap();
    fs::write(root.join("project.json"), &payload).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &snapshot).is_err());
    assert_eq!(fs::read(root.join("project.json")).unwrap(), payload);
}
