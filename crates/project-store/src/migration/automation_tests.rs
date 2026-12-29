//! True historical schema9, preserving non-null clip names and exact originals.
use super::tests::{backup_name, raw_journal};
use super::*;
use crate::tests::TestDir;
use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, ParameterAddress, ProjectDocument,
    SynthParameters, TrackControlParameter,
};
#[test]
fn real_schema9_labels_journal_and_previous_survive_migration_and_first_durable_curve() {
    let dir = TestDir::new();
    let root = dir.path("schema9");
    fs::create_dir(&root).unwrap();
    let mut document = ProjectDocument::new("Source9");
    let clip = document
        .create_instrument_clip(
            "Mélodie".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(960000),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .set_clip_name(clip, Some("Label9 irremplaçable".into()))
        .unwrap();
    let expected = ProjectSnapshot {
        revision: ProjectRevision(4),
        document,
    };
    let mut old = serde_json::to_value(&expected).unwrap();
    super::timing_tests::strip_timing(&mut old);
    old["document"]["version"] = serde_json::json!(9);
    old["document"]
        .as_object_mut()
        .unwrap()
        .remove("automation");
    let original = serde_json::to_vec_pretty(&old).unwrap();
    let journal = raw_journal(&original, 41, 4);
    for name in ["project.json", "previous.json"] {
        fs::write(root.join(name), &original).unwrap();
    }
    fs::write(root.join("journal.bin"), &journal).unwrap();
    let repo = DirectoryRepository::new();
    assert_eq!(repo.load(&root).unwrap(), expected);
    assert_eq!(repo.recover(&root).unwrap().snapshot, expected);
    assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
    let track = expected.document.tracks()[0].id();
    let mut c = ProjectController::from_snapshot(expected).unwrap();
    c.execute(EditCommand::SetAutomation {
        address: ParameterAddress::TrackControl {
            track,
            parameter: TrackControlParameter::Gain,
        },
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![AutomationPointInput {
            id: None,
            position: BeatTime::ZERO,
            value: 0.25,
        }],
    })
    .unwrap();
    let receipt = repo.append_snapshot(&root, c.snapshot()).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.sequence, 42);
    for name in ["project.json", "previous.json"] {
        assert_eq!(
            fs::read(root.join(backup_name(name, &original))).unwrap(),
            original
        );
    }
    assert_eq!(
        fs::read(root.join(backup_name("journal.bin", &journal))).unwrap(),
        journal
    );
    assert_eq!(repo.recover(&root).unwrap().snapshot, *c.snapshot());
    repo.save(&root, c.snapshot()).unwrap();
    assert_eq!(repo.load(&root).unwrap(), *c.snapshot());
    assert_eq!(
        c.snapshot().document.clip(clip).unwrap().name(),
        Some("Label9 irremplaçable")
    );
    old["document"]["automation"] = serde_json::json!([]);
    assert!(
        decode_snapshot(&serde_json::to_vec(&old).unwrap()).is_err(),
        "schema9 cannot smuggle schema10 field"
    );
    let mut malformed = serde_json::to_value(c.snapshot()).unwrap();
    malformed["document"]
        .as_object_mut()
        .unwrap()
        .remove("automation");
    assert!(
        decode_snapshot(&serde_json::to_vec(&malformed).unwrap()).is_err(),
        "current schema requires explicit envelopes field"
    );
}
