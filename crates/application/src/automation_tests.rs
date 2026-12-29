use super::*;
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, ParameterAddress, TrackControlParameter,
};
fn point(
    id: Option<studio_domain::AutomationPointId>,
    ticks: i64,
    value: f32,
) -> AutomationPointInput {
    AutomationPointInput {
        id,
        position: BeatTime::from_ticks(ticks),
        value,
    }
}
fn setup() -> (ProjectController, ParameterAddress) {
    let mut document = ProjectDocument::new("Automation");
    let track = document.create_audio_track("Sample".into()).unwrap();
    (
        ProjectController::new(document).unwrap(),
        ParameterAddress::TrackControl {
            track,
            parameter: TrackControlParameter::Gain,
        },
    )
}
#[test]
fn curve_edit_moves_stable_point_ids_in_one_undo_and_keeps_base_value() {
    let (mut c, address) = setup();
    c.execute(EditCommand::SetAutomation {
        address,
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![point(None, 0, 0.0), point(None, 960000, 1.0)],
    })
    .unwrap();
    let lane = c.snapshot().document.automation()[0].clone();
    c.execute(EditCommand::SetAutomation {
        address,
        enabled: false,
        interpolation: AutomationInterpolation::Step,
        points: vec![
            point(Some(lane.points()[0].id()), 137, 0.5),
            point(Some(lane.points()[1].id()), 1920000, 0.25),
        ],
    })
    .unwrap();
    assert_eq!(c.snapshot().document.automation()[0].id(), lane.id());
    assert_eq!(
        c.snapshot().document.automation()[0].points()[0].id(),
        lane.points()[0].id()
    );
    assert_eq!(
        c.snapshot().document.track(address.track()).unwrap().gain(),
        1.0
    );
    let newer = c.snapshot().revision;
    assert!(c.undo());
    assert_eq!(c.snapshot().document.automation(), &[lane]);
    assert!(c.snapshot().revision > newer);
    assert!(c.redo());
    assert!(!c.snapshot().document.automation()[0].enabled());
    let encoded = serde_json::to_string(&c.snapshot()).unwrap();
    let decoded: ProjectSnapshot = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, *c.snapshot());
    c.execute(EditCommand::RemoveTrack {
        track: address.track(),
    })
    .unwrap();
    assert!(c.snapshot().document.automation().is_empty());
    assert!(c.undo());
    assert_eq!(c.snapshot().document.automation().len(), 1);
}
#[test]
fn malformed_curve_is_atomic_and_never_reuses_an_undone_point_identity() {
    let (mut c, address) = setup();
    for points in [
        vec![],
        vec![point(None, 0, f32::NAN)],
        vec![point(None, 1, 0.0), point(None, 1, 0.5)],
        vec![point(
            Some(studio_domain::AutomationPointId::new(999)),
            0,
            0.5,
        )],
        vec![point(None, -1, 0.0)],
        vec![point(None, 0, 4.1)],
    ] {
        let before = c.snapshot().clone();
        assert!(
            c.execute(EditCommand::SetAutomation {
                address,
                enabled: true,
                interpolation: AutomationInterpolation::Linear,
                points
            })
            .is_err()
        );
        assert_eq!(c.snapshot(), &before);
    }
    let cmd = || EditCommand::SetAutomation {
        address,
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![point(None, 0, 0.5)],
    };
    c.execute(cmd()).unwrap();
    let old = c.snapshot().document.automation()[0].points()[0].id();
    assert!(c.undo());
    c.execute(cmd()).unwrap();
    assert!(c.snapshot().document.automation()[0].points()[0].id().get() > old.get());
}

#[test]
fn duplicate_track_clones_envelopes_and_point_ids_and_is_undoable() {
    let (mut c, address) = setup();
    c.execute(EditCommand::SetAutomation {
        address,
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![point(None, 0, 0.0), point(None, 960000, 0.5)],
    })
    .unwrap();
    let original = c.snapshot().document.automation()[0].clone();
    c.execute(EditCommand::DuplicateTrack {
        track: address.track(),
    })
    .unwrap();
    let lanes = c.snapshot().document.automation();
    assert_eq!(lanes.len(), 2);
    let copied = lanes.iter().find(|l| l.address() != address).unwrap();
    assert_ne!(copied.id(), original.id());
    assert_eq!(copied.points()[0].value(), 0.0);
    assert_ne!(copied.points()[0].id(), original.points()[0].id());
    assert_eq!(
        copied.points()[1].position(),
        original.points()[1].position()
    );
    assert!(c.undo());
    assert_eq!(c.snapshot().document.automation(), &[original]);
}
