use super::*;
use studio_domain::{AssetId, PortId, SidechainId};
use studio_realtime_contracts::{SourceFrame, TICKS_PER_BEAT};

fn compressor() -> EffectProgram {
    EffectProgram::Compressor {
        threshold_db: -18.0,
        ratio: 4.0,
        attack_ms: 5.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        lookahead_ms: 3.0,
        mix: 1.0,
    }
}

fn setup() -> (ProjectDocument, TrackId, TrackId, TrackId, DeviceId) {
    let mut document = ProjectDocument::new("Duck history");
    let source = document.create_audio_track("Batterie".into()).unwrap();
    let target = document.create_audio_track("Basse".into()).unwrap();
    let bus = document.create_bus_track("Bus".into()).unwrap();
    let device = document.add_effect(target, compressor()).unwrap();
    (document, source, target, bus, device)
}

fn external_id(controller: &ProjectController, device: DeviceId) -> SidechainId {
    controller
        .snapshot()
        .document
        .routing()
        .sidechains()
        .iter()
        .find(|connection| connection.destination() == PortId::SidechainInput(device))
        .unwrap()
        .id()
}

fn content(actual: &ProjectDocument, expected: &ProjectDocument) {
    let mut expected = expected.clone();
    expected.retain_identifier_high_water(actual);
    assert_eq!(actual, &expected);
    actual.validate().unwrap();
}

#[test]
fn sidechain_commands_are_single_undo_edits_and_history_replays_exact_ids_with_monotone_revisions()
{
    let (document, source, target, bus, device) = setup();
    let mut controller = ProjectController::new(document).unwrap();
    let mut history = vec![controller.snapshot().document.clone()];
    let mut apply = |controller: &mut ProjectController, command| {
        let before = controller.snapshot().revision;
        controller.execute(command).unwrap();
        assert_eq!(controller.snapshot().revision.0, before.0 + 1);
        history.push(controller.snapshot().document.clone());
    };
    apply(
        &mut controller,
        EditCommand::SetSidechain {
            device,
            source: Some(source),
            gain: 0.5,
            tap: SendTap::PreFader,
        },
    );
    let first_id = external_id(&controller, device);
    apply(
        &mut controller,
        EditCommand::SetSidechain {
            device,
            source: Some(bus),
            gain: 0.8,
            tap: SendTap::PostFader,
        },
    );
    assert_eq!(external_id(&controller, device), first_id);
    apply(
        &mut controller,
        EditCommand::SetSidechain {
            device,
            source: None,
            gain: 1.0,
            tap: SendTap::PreFader,
        },
    );
    apply(
        &mut controller,
        EditCommand::SetSidechain {
            device,
            source: Some(source),
            gain: 0.4,
            tap: SendTap::PostFader,
        },
    );
    assert_ne!(external_id(&controller, device), first_id);
    apply(
        &mut controller,
        EditCommand::SetEffect {
            device,
            program: compressor(),
            bypassed: true,
        },
    );
    apply(
        &mut controller,
        EditCommand::DuplicateTrack { track: target },
    );
    apply(
        &mut controller,
        EditCommand::SetEffect {
            device,
            program: EffectProgram::ParametricEq {
                frequency_hz: 1200.0,
                q: 1.0,
                gain_db: 3.0,
            },
            bypassed: false,
        },
    );
    apply(&mut controller, EditCommand::RemoveTrack { track: source });
    let final_revision = controller.snapshot().revision.0;
    for expected in history.iter().rev().skip(1) {
        let before = controller.snapshot().revision;
        assert!(controller.undo());
        assert_eq!(controller.snapshot().revision.0, before.0 + 1);
        content(&controller.snapshot().document, expected);
    }
    assert!(!controller.can_undo());
    for expected in history.iter().skip(1) {
        let before = controller.snapshot().revision;
        assert!(controller.redo());
        assert_eq!(controller.snapshot().revision.0, before.0 + 1);
        content(&controller.snapshot().document, expected);
    }
    assert!(!controller.can_redo());
    assert_eq!(controller.snapshot().revision.0, final_revision * 3);
}

#[test]
fn rejected_sidechain_commands_preserve_snapshot_revision_and_both_history_branches() {
    let (mut document, source, target, bus, device) = setup();
    document.set_track_output(target, Some(bus)).unwrap();
    let eq = document
        .add_effect(bus, EffectProgram::LowPass { cutoff_hz: 1200.0 })
        .unwrap();
    let mut controller = ProjectController::new(document).unwrap();
    controller
        .execute(EditCommand::SetSidechain {
            device,
            source: Some(source),
            gain: 0.5,
            tap: SendTap::PreFader,
        })
        .unwrap();
    let id = external_id(&controller, device);
    controller
        .execute(EditCommand::SetSidechain {
            device,
            source: Some(source),
            gain: 0.7,
            tap: SendTap::PostFader,
        })
        .unwrap();
    assert!(controller.undo());
    let before = controller.snapshot().clone();
    for command in [
        EditCommand::SetSidechain {
            device,
            source: Some(bus),
            gain: 0.0,
            tap: SendTap::PreFader,
        },
        EditCommand::SetSidechain {
            device,
            source: Some(target),
            gain: 1.0,
            tap: SendTap::PostFader,
        },
        EditCommand::SetSidechain {
            device,
            source: Some(TrackId::new(0)),
            gain: 1.0,
            tap: SendTap::PostFader,
        },
        EditCommand::SetSidechain {
            device: eq,
            source: Some(source),
            gain: 1.0,
            tap: SendTap::PostFader,
        },
        EditCommand::SetSidechain {
            device: DeviceId::new(0),
            source: None,
            gain: 1.0,
            tap: SendTap::PreFader,
        },
        EditCommand::SetSidechain {
            device,
            source: Some(source),
            gain: f32::NAN,
            tap: SendTap::PreFader,
        },
    ] {
        assert!(controller.execute(command).is_err());
        assert_eq!(controller.snapshot(), &before);
        assert!(controller.can_undo());
        assert!(controller.can_redo());
    }
    assert!(controller.redo());
    assert_eq!(external_id(&controller, device), id);
    let connection = &controller.snapshot().document.routing().sidechains()[0];
    assert_eq!(connection.gain(), 0.7);
    assert_eq!(connection.tap(), SendTap::PostFader);
}

#[test]
fn undo_redo_source_target_device_removal_and_program_switch_restore_exact_sidechain_records() {
    let (mut document, source, target, bus, device) = setup();
    let bus_device = document.add_effect(bus, compressor()).unwrap();
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PreFader)
        .unwrap();
    document
        .set_sidechain(bus_device, Some(target), 1.0, SendTap::PostFader)
        .unwrap();
    for (command, retained_count) in [
        (EditCommand::RemoveTrack { track: source }, 1),
        (EditCommand::RemoveTrack { track: target }, 0),
        (
            EditCommand::RemoveEffect {
                track: target,
                device,
            },
            1,
        ),
        (
            EditCommand::SetEffect {
                device,
                program: EffectProgram::Reverb {
                    room_size: 0.6,
                    damping: 0.5,
                    mix: 0.3,
                },
                bypassed: false,
            },
            1,
        ),
    ] {
        let mut controller = ProjectController::new(document.clone()).unwrap();
        controller.execute(command).unwrap();
        let changed = controller.snapshot().document.clone();
        assert_eq!(changed.routing().sidechains().len(), retained_count);
        assert!(controller.undo());
        content(&controller.snapshot().document, &document);
        assert_eq!(
            controller.snapshot().document.routing().sidechains(),
            document.routing().sidechains()
        );
        assert!(controller.redo());
        content(&controller.snapshot().document, &changed);
    }
}

#[test]
fn undo_then_new_detector_never_reuses_an_old_sidechain_id_or_keeps_a_stale_redo_branch() {
    let (document, source, _, _, device) = setup();
    let mut controller = ProjectController::new(document).unwrap();
    let command = EditCommand::SetSidechain {
        device,
        source: Some(source),
        gain: 0.5,
        tap: SendTap::PreFader,
    };
    controller.execute(command.clone()).unwrap();
    let old_id = external_id(&controller, device);
    assert!(controller.undo());
    controller.execute(command).unwrap();
    assert!(external_id(&controller, device).get() > old_id.get());
    assert!(!controller.can_redo());
}

#[test]
fn isolated_compressor_detectors_and_original_immutable_media_are_restored_by_one_undo() {
    let (mut document, source, target, _, device) = setup();
    let hash = "8".repeat(64);
    let media = MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap();
    let clip = document
        .import_audio_to_track(target, media, BeatTime::ZERO)
        .unwrap();
    document
        .duplicate_clip(clip, BeatTime::from_ticks(3 * TICKS_PER_BEAT))
        .unwrap();
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PostFader)
        .unwrap();
    let mut controller = ProjectController::new(document.clone()).unwrap();
    controller
        .execute(EditCommand::IsolateAudioClip { clip })
        .unwrap();
    let changed = controller.snapshot().document.clone();
    assert_eq!(changed.routing().sidechains().len(), 2);
    assert_eq!(changed.assets(), document.assets());
    assert_eq!(changed.clip(clip), document.clip(clip));
    assert_ne!(changed.placement(clip).unwrap().track(), target);
    assert!(controller.undo());
    content(&controller.snapshot().document, &document);
    assert!(controller.redo());
    content(&controller.snapshot().document, &changed);
}

#[test]
fn registry_exposes_explicit_sidechain_command_with_unique_identity_and_scope_explanation() {
    let mut ids = std::collections::HashSet::new();
    for command in COMMAND_REGISTRY {
        assert!(ids.insert(command.id));
    }
    let command = COMMAND_REGISTRY
        .iter()
        .find(|command| command.id == "effect.sidechain")
        .unwrap();
    assert_eq!(command.category, "Routage");
    assert!(command.explanation.contains("détecteur interne"));
    assert!(
        command
            .explanation
            .contains("compresseur existant d’une piste")
    );
}
