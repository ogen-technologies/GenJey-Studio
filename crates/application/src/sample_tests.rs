use super::*;
use studio_domain::{AssetId, DeviceKind};
use studio_realtime_contracts::{SourceFrame, TICKS_PER_BEAT};

fn beats(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn source() -> MediaAsset {
    let hash = "7".repeat(64);
    MediaAsset::new(
        AssetId::new(u64::MAX),
        hash.clone(),
        format!("media/{hash}.wav"),
        8000,
        1,
        SourceFrame(8),
    )
    .unwrap()
}
fn imports() -> Vec<DrumPadImport> {
    [36, 38]
        .into_iter()
        .map(|note| DrumPadImport {
            note,
            name: format!("Pad {note}"),
            asset: source(),
            params: SampleParameters {
                root_key: note,
                ..SampleParameters::default()
            },
        })
        .collect()
}

#[test]
fn sample_and_pad_creation_undo_redo_preserve_content_and_never_reuse_ids() {
    let mut controller = ProjectController::new(ProjectDocument::new("Sample history")).unwrap();
    controller
        .execute(EditCommand::CreateSamplerClip {
            asset: source(),
            name: "Sampler".into(),
            start: BeatTime::ZERO,
            length: beats(4),
            params: SampleParameters::default(),
        })
        .unwrap();
    let sampler = controller.snapshot().clone();
    assert!(controller.undo());
    assert!(controller.snapshot().document.tracks().is_empty());
    assert!(controller.snapshot().document.assets().is_empty());
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, sampler.document);
    controller
        .execute(EditCommand::CreateDrumRackClip {
            pads: imports(),
            name: "Rack".into(),
            start: BeatTime::ZERO,
            length: beats(4),
        })
        .unwrap();
    let rack = controller.snapshot().clone();
    let DeviceKind::DrumRack(pads) = rack.document.devices()[1].kind() else {
        panic!("rack");
    };
    let old_max = pads.iter().map(|p| p.id().get()).max().unwrap();
    assert_eq!(rack.document.assets().len(), 1);
    assert!(controller.undo());
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, rack.document);
    assert_eq!(controller.snapshot().revision.0, 6);
    assert!(controller.undo());
    controller
        .execute(EditCommand::CreateDrumRackClip {
            pads: imports(),
            name: "New rack".into(),
            start: BeatTime::ZERO,
            length: beats(4),
        })
        .unwrap();
    let DeviceKind::DrumRack(pads) = controller.snapshot().document.devices()[1].kind() else {
        panic!("rack");
    };
    assert!(pads.iter().all(|p| p.id().get() > old_max));
    assert!(!controller.can_redo());
}

#[test]
fn sample_parameter_errors_after_undo_preserve_pending_redo_and_exact_source() {
    let mut controller =
        ProjectController::new(ProjectDocument::new("Sampler parameters")).unwrap();
    controller
        .execute(EditCommand::CreateSamplerClip {
            asset: source(),
            name: "Sampler".into(),
            start: BeatTime::ZERO,
            length: beats(4),
            params: SampleParameters::default(),
        })
        .unwrap();
    let device = controller.snapshot().document.devices()[0].id();
    let params = SampleParameters {
        root_key: 127,
        attack_ms: 0.5,
        release_ms: 10000.0,
        gain: f32::from_bits(1),
        pan: -0.0,
        looping: true,
    };
    controller
        .execute(EditCommand::SetSamplerParameters { device, params })
        .unwrap();
    let changed = controller.snapshot().clone();
    assert!(controller.undo());
    let undone = controller.snapshot().clone();
    for command in [
        EditCommand::SetSamplerParameters {
            device: DeviceId::new(0),
            params,
        },
        EditCommand::SetSamplerParameters {
            device,
            params: SampleParameters {
                pan: f32::INFINITY,
                ..params
            },
        },
        EditCommand::SetDrumPadParameters {
            device,
            pad: PadId::new(1),
            params,
        },
        EditCommand::SetSynthParameters {
            device,
            params: SynthParameters::default(),
        },
    ] {
        assert!(controller.execute(command).is_err());
        assert_eq!(controller.snapshot(), &undone);
        assert!(controller.can_redo());
    }
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, changed.document);
    let DeviceKind::Sampler(program) = controller.snapshot().document.devices()[0].kind() else {
        panic!("sampler");
    };
    assert_eq!(program.params().gain.to_bits(), params.gain.to_bits());
    assert_eq!(program.params().pan.to_bits(), params.pan.to_bits());
}

#[test]
fn pad_parameter_transaction_leaves_mapping_media_other_pads_and_shared_notes_unchanged() {
    let mut controller = ProjectController::new(ProjectDocument::new("Pad parameters")).unwrap();
    controller
        .execute(EditCommand::CreateDrumRackClip {
            pads: imports(),
            name: "Rack".into(),
            start: BeatTime::ZERO,
            length: beats(4),
        })
        .unwrap();
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 36,
            velocity: 101,
            start: BeatTime::from_ticks(137),
            length: beats(1),
        })
        .unwrap();
    controller
        .execute(EditCommand::DuplicateClip {
            clip,
            start: beats(4),
        })
        .unwrap();
    let before = controller.snapshot().clone();
    let device = before.document.devices()[0].id();
    let DeviceKind::DrumRack(pads) = before.document.devices()[0].kind() else {
        panic!("rack");
    };
    let target = pads[0].id();
    let params = SampleParameters {
        root_key: 55,
        gain: 0.25,
        pan: -0.75,
        looping: true,
        ..SampleParameters::default()
    };
    controller
        .execute(EditCommand::SetDrumPadParameters {
            device,
            pad: target,
            params,
        })
        .unwrap();
    let changed = controller.snapshot().clone();
    assert_eq!(changed.document.patterns(), before.document.patterns());
    assert_eq!(changed.document.clips(), before.document.clips());
    assert_eq!(changed.document.assets(), before.document.assets());
    let DeviceKind::DrumRack(actual) = changed.document.devices()[0].kind() else {
        panic!("rack");
    };
    assert_eq!(actual[1], pads[1]);
    assert_eq!(
        (
            actual[0].id(),
            actual[0].note(),
            actual[0].name(),
            actual[0].program().asset()
        ),
        (
            pads[0].id(),
            pads[0].note(),
            pads[0].name(),
            pads[0].program().asset()
        )
    );
    assert!(controller.undo());
    assert_eq!(controller.snapshot().document, before.document);
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, changed.document);
}
