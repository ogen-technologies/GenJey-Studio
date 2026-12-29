//! Strict migration of both project manifests and journal snapshots.
use super::tests::{backup_name, names, raw_journal};
use super::*;
use crate::tests::{TestDir, import_project};
use serde_json::{Value, json};
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, ParameterAddress, SynthParameters,
    TrackControlParameter,
};

const TIMING_KEYS: [&str; 6] = [
    "stretch_ppm",
    "pitch_cents",
    "source_bpm_milli",
    "cue",
    "power_in",
    "power_out",
];

fn strip_performance(value: &mut Value) {
    let doc = value["document"].as_object_mut().unwrap();
    doc.remove("performance_regions");
    doc.remove("frozen_tracks");
    for p in doc["patterns"].as_array_mut().unwrap() {
        let fields = p.as_object_mut().unwrap();
        fields.remove("channel");
        fields.remove("controllers");
    }
}
pub(super) fn strip_timing(value: &mut Value) {
    strip_performance(value);
    let doc = value["document"].as_object_mut().unwrap();
    assert!(doc.remove("markers").is_some());
    for clip in doc.get_mut("clips").unwrap().as_array_mut().unwrap() {
        for field in TIMING_KEYS {
            assert!(clip.as_object_mut().unwrap().remove(field).is_some());
        }
    }
}

pub(super) fn expect_schema12(value: &mut Value) {
    value["document"]["version"] = json!(12);
    value["document"]["performance_regions"] = json!([]);
    value["document"]["frozen_tracks"] = json!([]);
    for p in value["document"]["patterns"].as_array_mut().unwrap() {
        p["channel"] = json!(0);
        p["controllers"] = json!([]);
    }
    value["document"]["markers"] = json!([]);
    for clip in value["document"]["clips"].as_array_mut().unwrap() {
        clip["stretch_ppm"] = json!(1_000_000);
        clip["pitch_cents"] = json!(0);
        clip["source_bpm_milli"] = Value::Null;
        clip["cue"] = Value::Null;
        clip["power_in"] = json!(false);
        clip["power_out"] = json!(false);
    }
}

fn schema10(snapshot: &ProjectSnapshot) -> Value {
    let mut value = serde_json::to_value(snapshot).unwrap();
    strip_timing(&mut value);
    value["document"]["version"] = json!(10);
    value
}

#[test]
fn schema10_keeps_automation_linked_notes_and_originals_before_first_schema12_append() {
    let dir = TestDir::new();
    let root = dir.path("timing");
    let repo = DirectoryRepository::new();
    let mut base = import_project(&repo, &root, &dir.fixture());
    let d = &mut base.document;
    let audio = d.clips()[0].id();
    let track = d.tracks()[0].id();
    d.set_automation(
        ParameterAddress::TrackControl {
            track,
            parameter: TrackControlParameter::Gain,
        },
        true,
        AutomationInterpolation::Linear,
        vec![AutomationPointInput {
            id: None,
            position: BeatTime::ZERO,
            value: 0.25,
        }],
    )
    .unwrap();
    let length = BeatTime::from_ticks(960_000);
    let notes = d
        .create_instrument_clip(
            "Instrument".into(),
            BeatTime::ZERO,
            length,
            SynthParameters::default(),
        )
        .unwrap();
    d.duplicate_clip_linked(notes, length).unwrap();
    d.validate().unwrap();
    let original = serde_json::to_vec_pretty(&schema10(&base)).unwrap();
    let journal = raw_journal(&original, 7, base.revision.0);
    for key in ["project.json", "previous.json"] {
        fs::write(root.join(key), &original).unwrap();
    }
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let before = names(&root);
    assert_eq!(repo.load(&root).unwrap(), base);
    assert_eq!(repo.recover(&root).unwrap().snapshot, base);
    assert_eq!(names(&root), before);
    assert_eq!(fs::read(root.join("project.json")).unwrap(), original);

    let mut edited = base;
    edited.revision.0 += 1;
    let d = &mut edited.document;
    d.set_audio_timing(audio, 1_103_010, Some(127_501), Some(SourceFrame(3)))
        .unwrap();
    d.set_audio_pitch(audio, -345).unwrap();
    d.set_fades(audio, BeatTime::from_ticks(191), BeatTime::from_ticks(203))
        .unwrap();
    d.set_fade_power(audio, true, false).unwrap();
    let id = d
        .add_marker("Départ".into(), BeatTime::from_ticks(117))
        .unwrap();
    let receipt = repo.append_snapshot(&root, &edited).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 8);
    for (name, bytes) in [
        ("project.json", &original),
        ("previous.json", &original),
        ("journal.bin", &journal),
    ] {
        assert_eq!(
            &fs::read(root.join(backup_name(name, bytes))).unwrap(),
            bytes
        );
    }
    assert_eq!(repo.recover(&root).unwrap().snapshot, edited);
    let mixed = fs::read(root.join("journal.bin")).unwrap();
    assert!(mixed.starts_with(&journal));
    edited.document.move_marker(id, length).unwrap();
    edited.revision.0 += 1;
    repo.append_snapshot(&root, &edited).unwrap();
    assert!(!root.join(backup_name("journal.bin", &mixed)).exists());
    repo.save(&root, &edited).unwrap();
    assert_eq!(repo.load(&root).unwrap(), edited);
    let bytes = fs::read(root.join("project.json")).unwrap();
    assert!(!decode_snapshot(&bytes).unwrap().legacy);
    assert_eq!(edited.document.version(), 12);
}

#[test]
fn schemas9_and_10_reject_future_fields_and_11_requires_explicit_nullable_fields() {
    let dir = TestDir::new();
    let repo = DirectoryRepository::new();
    let base = import_project(&repo, &dir.path("strict"), &dir.fixture());
    let current = serde_json::to_value(&base).unwrap();
    let invalid = |v: &Value| assert!(decode_snapshot(&serde_json::to_vec(v).unwrap()).is_err());
    for version in [9, 10] {
        let mut old = schema10(&base);
        old["document"]["version"] = json!(version);
        if version == 9 {
            old["document"]
                .as_object_mut()
                .unwrap()
                .remove("automation");
        }
        let decoded = decode_snapshot(&serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(decoded.legacy);
        assert_eq!(decoded.snapshot, base);
        for key in TIMING_KEYS {
            let mut future = old.clone();
            future["document"]["clips"][0][key] = current["document"]["clips"][0][key].clone();
            invalid(&future);
        }
        let mut missing = old.clone();
        missing["document"]["clips"][0]
            .as_object_mut()
            .unwrap()
            .remove("name");
        invalid(&missing);
        if version == 10 {
            let mut missing = old.clone();
            missing["document"]
                .as_object_mut()
                .unwrap()
                .remove("automation");
            invalid(&missing);
        }
        old["document"]["markers"] = json!([]);
        invalid(&old);
    }
    for key in TIMING_KEYS.into_iter().filter(|key| *key != "pitch_cents") {
        let mut missing = current.clone();
        missing["document"]["clips"][0]
            .as_object_mut()
            .unwrap()
            .remove(key);
        invalid(&missing);
    }
    let mut missing = current.clone();
    missing["document"]
        .as_object_mut()
        .unwrap()
        .remove("markers");
    invalid(&missing);
    let text = serde_json::to_string(&current).unwrap();
    for needle in [r#""cue":null"#, r#""markers":[]"#, r#""pitch_cents":0"#] {
        let duplicate = text.replacen(needle, &format!("{needle},{needle}"), 1);
        assert_ne!(duplicate, text);
        assert!(decode_snapshot(duplicate.as_bytes()).is_err());
    }
}

#[test]
fn early_schema11_manifest_and_journal_default_to_zero_only_when_pitch_is_absent() {
    let dir = TestDir::new();
    let root = dir.path("original11");
    let repo = DirectoryRepository::new();
    let base = import_project(&repo, &root, &dir.fixture());
    let mut value = serde_json::to_value(&base).unwrap();
    strip_performance(&mut value);
    value["document"]["version"] = json!(11);
    let clip = &mut value["document"]["clips"][0];
    assert_eq!(
        clip.as_object_mut().unwrap().remove("pitch_cents"),
        Some(json!(0))
    );
    let bytes = serde_json::to_vec(&value).unwrap();
    fs::write(root.join("project.json"), &bytes).unwrap();
    let journal = raw_journal(&bytes, 7, base.revision.0);
    fs::write(root.join("journal.bin"), &journal).unwrap();
    assert_eq!(repo.load(&root).unwrap(), base);
    assert_eq!(repo.recover(&root).unwrap().snapshot, base);
    assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
    assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
    for pitch in [
        Value::Null,
        json!(1.5),
        json!("100"),
        json!(32768),
        json!(-1201),
        json!(1201),
    ] {
        value["document"]["clips"][0]["pitch_cents"] = pitch;
        fs::write(
            root.join("project.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        assert!(repo.load(&root).is_err());
    }
}

#[test]
fn schema11_timing_and_linked_patterns_survive_first_controller_edit() {
    let dir = TestDir::new();
    let root = dir.path("timing11");
    let repo = DirectoryRepository::new();
    let mut base = import_project(&repo, &root, &dir.fixture());
    let doc = &mut base.document;
    let audio = doc.clips()[0].id();
    doc.set_audio_timing(audio, 1_103_010, Some(127_501), Some(SourceFrame(3)))
        .unwrap();
    doc.set_audio_pitch(audio, -345).unwrap();
    doc.add_marker("Départ".into(), BeatTime::from_ticks(117))
        .unwrap();
    let length = BeatTime::from_ticks(960_000);
    let notes = doc
        .create_instrument_clip(
            "Clavier".into(),
            BeatTime::ZERO,
            length,
            SynthParameters::default(),
        )
        .unwrap();
    doc.duplicate_clip_linked(notes, length).unwrap();
    doc.validate().unwrap();
    let mut value = serde_json::to_value(&base).unwrap();
    strip_performance(&mut value);
    value["document"]["version"] = json!(11);
    let original = serde_json::to_vec_pretty(&value).unwrap();
    let journal = raw_journal(&original, 7, base.revision.0);
    fs::write(root.join("project.json"), &original).unwrap();
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let before = names(&root);
    assert_eq!(repo.load(&root).unwrap(), base);
    assert_eq!(repo.recover(&root).unwrap().snapshot, base);
    assert_eq!(names(&root), before);

    let mut edited = base;
    edited.revision.0 += 1;
    edited
        .document
        .set_controller(
            notes,
            None,
            studio_domain::ControllerInput {
                position: length,
                channel: 0,
                controller: 64,
                value: 0,
            },
        )
        .unwrap();
    let receipt = repo.append_snapshot(&root, &edited).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 8);
    assert_eq!(repo.recover(&root).unwrap().snapshot, edited);
    assert!(
        fs::read(root.join("journal.bin"))
            .unwrap()
            .starts_with(&journal)
    );
    repo.save(&root, &edited).unwrap();
    assert_eq!(repo.load(&root).unwrap(), edited);
    for (name, bytes) in [("project.json", &original), ("journal.bin", &journal)] {
        assert_eq!(
            &fs::read(root.join(backup_name(name, bytes))).unwrap(),
            bytes
        );
    }
    for (key, future) in [("controllers", json!([])), ("channel", json!(0))] {
        let mut mixed = value.clone();
        mixed["document"]["patterns"][0][key] = future;
        assert!(decode_snapshot(&serde_json::to_vec(&mixed).unwrap()).is_err());
    }
}

#[test]
fn schema11_invalid_timing_and_marker_identities_cannot_overwrite_a_manifest() {
    let dir = TestDir::new();
    let root = dir.path("invalid");
    let repo = DirectoryRepository::new();
    let mut base = import_project(&repo, &root, &dir.fixture());
    base.document
        .add_marker("Début".into(), BeatTime::ZERO)
        .unwrap();
    let current = serde_json::to_value(&base).unwrap();
    for case in 0..11 {
        let mut invalid = current.clone();
        let d = &mut invalid["document"];
        match case {
            0 => d["clips"][0]["stretch_ppm"] = json!(799_999),
            1 => d["clips"][0]["stretch_ppm"] = json!(1_100_000), // inconsistent duration
            2 => d["clips"][0]["source_bpm_milli"] = json!(300_001),
            3 => d["clips"][0]["cue"] = json!(480),
            4 => d["markers"][0]["position"] = json!(-1),
            5 => d["markers"][0]["id"] = d["clips"][0]["id"].clone(),
            6 => d["markers"][0]["id"] = d["next_id"].clone(),
            7 => d["markers"][0]["name"] = json!("\n"),
            8 => d["markers"][0]["future"] = json!(true),
            9 => d["markers"][0]["id"] = json!(0),
            _ => d["markers"] = json!([d["markers"][0], d["markers"][0]]),
        }
        let bytes = serde_json::to_vec(&invalid).unwrap();
        fs::write(root.join("project.json"), &bytes).unwrap();
        let before = names(&root);
        assert!(repo.load(&root).is_err(), "case {case}");
        assert!(repo.save(&root, &base).is_err(), "case {case}");
        assert!(repo.append_snapshot(&root, &base).is_err(), "case {case}");
        assert_eq!(fs::read(root.join("project.json")).unwrap(), bytes);
        assert_eq!(names(&root), before);
    }
}

#[test]
fn estimation_includes_legacy_manifest_previous_and_journal_without_creating_backups() {
    let dir = TestDir::new();
    let root = dir.path("backup-budget");
    let repo = DirectoryRepository::new();
    let base = import_project(&repo, &root, &dir.fixture());
    let original = serde_json::to_vec(&schema10(&base)).unwrap();
    let journal = raw_journal(&original, 7, base.revision.0);
    for name in ["project.json", "previous.json"] {
        fs::write(root.join(name), &original).unwrap();
    }
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let before = names(&root);
    let source = dir.path("second.wav");
    studio_media::write_wav(&source, 48_000, &[[0.125, -0.5]; 32]).unwrap();
    let estimate = repo
        .estimate_audio_import(&root, &[source], &|| false)
        .unwrap();
    let backups = (2 * original.len() + journal.len()) as u64;
    assert_eq!(estimate.peak_bytes, estimate.permanent_bytes + backups);
    let mut simulated = estimate;
    simulated.available_bytes = Some(estimate.peak_bytes - 1);
    assert!(simulated.check_disk().is_err());
    simulated.available_bytes = Some(estimate.peak_bytes);
    simulated.check_disk().unwrap();
    assert_eq!(names(&root), before);
    assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
    assert_eq!(fs::read(root.join("journal.bin")).unwrap(), journal);
}
