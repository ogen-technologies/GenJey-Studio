use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    ConnectionId, GroupRouting, PortId, ProjectDocument, ProjectSnapshot, SendTap, TrackId,
    TrackKind,
};
use studio_realtime_contracts::ProjectRevision;

fn fixture() -> (ProjectController, [TrackId; 3]) {
    let mut doc = ProjectDocument::new("Group commands");
    let a = doc.create_audio_track("A".into()).unwrap();
    let b = doc.create_audio_track("B".into()).unwrap();
    let bus = doc.create_bus_track("Return".into()).unwrap();
    doc.add_send(a, bus, 0.4, SendTap::PreFader).unwrap();
    (ProjectController::new(doc).unwrap(), [a, b, bus])
}
fn parent(controller: &ProjectController, track: TrackId) -> TrackId {
    controller
        .snapshot()
        .document
        .track_group_parent(track)
        .unwrap()
}

#[test]
fn group_command_is_one_undoable_routing_and_hierarchy_transaction_with_strict_roundtrip() {
    let (mut controller, [a, b, bus]) = fixture();
    let before = controller.snapshot().clone();
    let cmd = EditCommand::CreateTrackGroup {
        name: "Batterie".into(),
        members: vec![b, a],
        routing: GroupRouting::RouteMemberMains {
            group_output: Some(bus),
        },
    };
    let serialized = serde_json::to_vec(&cmd).unwrap();
    let parsed: EditCommand = serde_json::from_slice(&serialized).unwrap();
    controller.execute(parsed).unwrap();
    let after = controller.snapshot().clone();
    let group = parent(&controller, a);
    assert_eq!(parent(&controller, b), group);
    assert_eq!(after.revision, ProjectRevision(1));
    assert_eq!(after.document.track_group_descendants(group), [a, b]);
    for track in before.document.tracks() {
        assert_eq!(after.document.track(track.id()), Some(track));
    }
    assert_eq!(after.document.devices(), before.document.devices());
    let main = after
        .document
        .routing()
        .connections()
        .iter()
        .find(|c| c.id() == ConnectionId::Main(group))
        .unwrap();
    assert_eq!(main.destination(), PortId::BusInput(bus));
    let serialized = serde_json::to_vec(&after).unwrap();
    let decoded: ProjectSnapshot = serde_json::from_slice(&serialized).unwrap();
    decoded.document.validate().unwrap();
    assert_eq!(decoded, after);
    assert!(controller.undo());
    assert!(!controller.can_undo());
    let mut expected = before.document.clone();
    expected.retain_identifier_high_water(&after.document);
    assert_eq!(controller.snapshot().document, expected);
    assert_eq!(controller.snapshot().revision, ProjectRevision(2));
    assert!(controller.redo());
    assert_eq!(controller.snapshot().document, after.document);
    assert_eq!(controller.snapshot().revision, ProjectRevision(3));
    let mut bad = serde_json::to_value(&after.document).unwrap();
    bad["track_groups"][0]["unknown"] = true.into();
    assert!(serde_json::from_value::<ProjectDocument>(bad).is_err());
}

#[test]
fn failed_group_command_preserves_revision_redo_history_and_identifier_high_water() {
    let (mut controller, [a, b, _]) = fixture();
    let command = || EditCommand::CreateTrackGroup {
        name: "Group".into(),
        members: vec![a, b],
        routing: GroupRouting::Preserve,
    };
    controller.execute(command()).unwrap();
    let first = parent(&controller, a);
    assert!(controller.undo());
    let before = controller.snapshot().clone();
    assert!(
        controller
            .execute(EditCommand::CreateTrackGroup {
                name: "Invalid".into(),
                members: vec![a, a],
                routing: GroupRouting::Preserve
            })
            .is_err()
    );
    assert_eq!(controller.snapshot(), &before);
    assert!(controller.can_redo());
    controller.execute(command()).unwrap();
    assert!(parent(&controller, a).get() > first.get());
    assert!(!controller.can_redo());
}

#[test]
fn parenting_moving_and_dissolving_group_use_canonical_commands_and_restore_exact_state() {
    let (mut controller, [a, b, _]) = fixture();
    controller
        .execute(EditCommand::CreateTrackGroup {
            name: "A family".into(),
            members: vec![a],
            routing: GroupRouting::Preserve,
        })
        .unwrap();
    let first = parent(&controller, a);
    controller
        .execute(EditCommand::CreateTrackGroup {
            name: "B family".into(),
            members: vec![b],
            routing: GroupRouting::Preserve,
        })
        .unwrap();
    let second = parent(&controller, b);
    for command in [
        EditCommand::SetTrackGroupParent {
            track: first,
            parent: Some(second),
        },
        EditCommand::MoveTrack {
            track: first,
            before: Some(b),
        },
        EditCommand::DissolveTrackGroup { group: first },
    ] {
        let before = controller.snapshot().document.clone();
        let encoded = serde_json::to_vec(&command).unwrap();
        controller
            .execute(serde_json::from_slice(&encoded).unwrap())
            .unwrap();
        let after = controller.snapshot().document.clone();
        assert!(controller.undo());
        assert_eq!(controller.snapshot().document, before);
        assert!(controller.redo());
        assert_eq!(controller.snapshot().document, after);
        after.validate().unwrap();
    }
    assert_eq!(
        controller.snapshot().document.track(first).unwrap().kind(),
        TrackKind::Bus
    );
    assert_eq!(parent(&controller, a), second);
}

#[test]
fn group_mute_command_and_undo_preserve_descendants_own_mix_and_solo() {
    let (mut controller, [a, b, _]) = fixture();
    controller
        .execute(EditCommand::SetTrackMix {
            track: a,
            gain: 0.7,
            pan: -0.3,
            muted: true,
        })
        .unwrap();
    controller
        .execute(EditCommand::SetTrackSolo {
            track: b,
            solo: true,
        })
        .unwrap();
    controller
        .execute(EditCommand::CreateTrackGroup {
            name: "Family".into(),
            members: vec![a, b],
            routing: GroupRouting::Preserve,
        })
        .unwrap();
    let group = parent(&controller, a);
    let before = controller.snapshot().document.clone();
    controller
        .execute(EditCommand::SetTrackMix {
            track: group,
            gain: 0.8,
            pan: 0.0,
            muted: true,
        })
        .unwrap();
    assert!(controller.snapshot().document.effective_track_mute(b));
    assert_eq!(controller.snapshot().document.track(a), before.track(a));
    assert_eq!(controller.snapshot().document.track(b), before.track(b));
    assert!(
        controller
            .execute(EditCommand::DissolveTrackGroup { group })
            .is_err()
    );
    assert!(controller.undo());
    assert_eq!(controller.snapshot().document, before);
    assert!(!controller.snapshot().document.effective_track_mute(b));
    assert!(controller.snapshot().document.effective_track_mute(a));
}
