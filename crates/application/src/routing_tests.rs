use super::*;
use studio_domain::PortId;

fn content(actual: &ProjectDocument, expected: &ProjectDocument) {
    let mut expected = expected.clone();
    expected.retain_identifier_high_water(actual);
    assert_eq!(actual, &expected);
    actual.validate().unwrap();
}

#[test]
fn shared_strip_joins_main_outputs_in_one_edit_and_preserves_sends() {
    let mut doc = ProjectDocument::new("Mix");
    let a = doc.create_audio_track("Lead".into()).unwrap();
    let b = doc.create_audio_track("Double".into()).unwrap();
    let aux = doc.create_bus_track("Delay".into()).unwrap();
    let send = doc.add_send(a, aux, 0.25, SendTap::PreFader).unwrap();
    let mut c = ProjectController::new(doc.clone()).unwrap();
    let batch = |members, destination, new_bus| EditCommand::RouteTrackMains {
        members,
        destination,
        new_bus,
        replace_inputs: false,
    };
    c.execute(batch(vec![a, b], None, Some("Voix".into())))
        .unwrap();
    let joined = c.snapshot().document.clone();
    let bus = joined.tracks()[3].id();
    for track in [a, b] {
        assert!(
            joined
                .routing()
                .connections()
                .iter()
                .any(|link| link.id() == ConnectionId::Main(track)
                    && link.destination() == PortId::BusInput(bus))
        );
    }
    assert!(
        joined
            .routing()
            .connections()
            .iter()
            .any(|link| link.id() == send
                && link.destination() == PortId::BusInput(aux)
                && link.gain() == 0.25)
    );
    assert!(c.execute(batch(vec![a, bus], Some(bus), None)).is_err());
    assert!(
        c.execute(batch(vec![a, a], None, Some("Refus".into())))
            .is_err()
    );
    assert_eq!(&c.snapshot().document, &joined);
    assert!(c.undo());
    content(&c.snapshot().document, &doc);
    assert!(c.redo());
    content(&c.snapshot().document, &joined);
    c.execute(EditCommand::RouteTrackMains {
        members: vec![a],
        destination: Some(bus),
        new_bus: None,
        replace_inputs: true,
    })
    .unwrap();
    assert!(
        c.snapshot()
            .document
            .routing()
            .connections()
            .iter()
            .any(|link| link.id() == ConnectionId::Main(b)
                && link.destination() == PortId::MasterInput)
    );
    assert!(c.undo());
    content(&c.snapshot().document, &joined);
    c.execute(batch(vec![a, b], Some(aux), None)).unwrap();
    assert!(c.execute(batch(vec![a, aux], Some(aux), None)).is_err());
    assert!(c.undo());
    content(&c.snapshot().document, &joined);
}

#[test]
fn routing_commands_are_single_undo_edits_with_monotone_revisions_and_exact_redo() {
    let mut document = ProjectDocument::new("Bus history");
    let source = document.create_audio_track("Audio".into()).unwrap();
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
        EditCommand::CreateBusTrack {
            name: "Return".into(),
        },
    );
    let bus = controller.snapshot().document.tracks()[1].id();
    apply(
        &mut controller,
        EditCommand::CreateBusTrack {
            name: "Group".into(),
        },
    );
    let group = controller.snapshot().document.tracks()[2].id();
    apply(
        &mut controller,
        EditCommand::SetTrackOutput {
            track: bus,
            bus: Some(group),
        },
    );
    apply(
        &mut controller,
        EditCommand::AddSend {
            track: source,
            bus,
            gain: 0.4,
            tap: SendTap::PostFader,
        },
    );
    let send = controller
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap()
        .id();
    apply(
        &mut controller,
        EditCommand::SetSend {
            id: send,
            gain: 0.75,
            tap: SendTap::PreFader,
        },
    );
    apply(
        &mut controller,
        EditCommand::SetTrackOutput {
            track: source,
            bus: Some(group),
        },
    );
    apply(
        &mut controller,
        EditCommand::SetTrackSolo {
            track: bus,
            solo: true,
        },
    );
    apply(
        &mut controller,
        EditCommand::DuplicateTrack { track: source },
    );
    apply(&mut controller, EditCommand::DuplicateTrack { track: bus });
    apply(&mut controller, EditCommand::RemoveSend { id: send });
    apply(&mut controller, EditCommand::RemoveTrack { track: group });
    let final_revision = controller.snapshot().revision.0;
    for expected in history.iter().rev().skip(1) {
        let revision = controller.snapshot().revision;
        assert!(controller.undo());
        assert_eq!(controller.snapshot().revision.0, revision.0 + 1);
        content(&controller.snapshot().document, expected);
    }
    assert!(!controller.can_undo());
    for expected in history.iter().skip(1) {
        let revision = controller.snapshot().revision;
        assert!(controller.redo());
        assert_eq!(controller.snapshot().revision.0, revision.0 + 1);
        content(&controller.snapshot().document, expected);
    }
    assert_eq!(controller.snapshot().revision.0, final_revision * 3);
    assert!(!controller.can_redo());
}

#[test]
fn rejected_routes_cycles_and_send_parameters_keep_snapshot_and_both_history_branches() {
    let mut document = ProjectDocument::new("Rejected routing");
    let source = document.create_audio_track("Source".into()).unwrap();
    let bus = document.create_bus_track("Return".into()).unwrap();
    let group = document.create_bus_track("Group".into()).unwrap();
    document.set_track_output(bus, Some(group)).unwrap();
    let mut controller = ProjectController::new(document).unwrap();
    controller
        .execute(EditCommand::AddSend {
            track: source,
            bus,
            gain: 0.5,
            tap: SendTap::PostFader,
        })
        .unwrap();
    let send = controller
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap()
        .id();
    controller
        .execute(EditCommand::SetSend {
            id: send,
            gain: 0.3,
            tap: SendTap::PreFader,
        })
        .unwrap();
    assert!(controller.undo());
    let before = controller.snapshot().clone();
    for command in [
        EditCommand::CreateBusTrack { name: "".into() },
        EditCommand::SetTrackOutput {
            track: group,
            bus: Some(bus),
        },
        EditCommand::SetTrackOutput {
            track: source,
            bus: Some(source),
        },
        EditCommand::AddSend {
            track: group,
            bus,
            gain: 0.0,
            tap: SendTap::PostFader,
        },
        EditCommand::AddSend {
            track: source,
            bus,
            gain: f32::NAN,
            tap: SendTap::PostFader,
        },
        EditCommand::AddSend {
            track: source,
            bus: source,
            gain: 1.0,
            tap: SendTap::PostFader,
        },
        EditCommand::SetSend {
            id: send,
            gain: f32::INFINITY,
            tap: SendTap::PostFader,
        },
        EditCommand::SetSend {
            id: ConnectionId::Main(source),
            gain: 1.0,
            tap: SendTap::PreFader,
        },
        EditCommand::RemoveSend {
            id: ConnectionId::Main(source),
        },
        EditCommand::RemoveSend {
            id: ConnectionId::Send(0),
        },
    ] {
        assert!(controller.execute(command).is_err());
        assert_eq!(controller.snapshot(), &before);
        assert!(controller.can_undo());
        assert!(controller.can_redo());
    }
    assert!(controller.redo());
    let actual = controller
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap();
    assert_eq!(actual.id(), send);
    assert_eq!(actual.gain(), 0.3);
    assert_eq!(actual.tap(), SendTap::PreFader);
}

#[test]
fn undo_bus_removal_restores_incoming_sends_and_main_destinations_exactly() {
    let mut document = ProjectDocument::new("Restore bus");
    let first = document.create_audio_track("First".into()).unwrap();
    let second = document.create_audio_track("Second".into()).unwrap();
    let bus = document.create_bus_track("Bus".into()).unwrap();
    document.set_track_output(first, Some(bus)).unwrap();
    let send = document
        .add_send(second, bus, 0.25, SendTap::PostFader)
        .unwrap();
    document.set_track_solo(bus, true).unwrap();
    let original = document.clone();
    let mut controller = ProjectController::new(document).unwrap();
    controller
        .execute(EditCommand::RemoveTrack { track: bus })
        .unwrap();
    let changed = controller.snapshot().document.clone();
    assert!(changed.track(bus).is_none());
    assert!(
        !changed
            .routing()
            .connections()
            .iter()
            .any(|connection| connection.id() == send)
    );
    assert_eq!(
        changed
            .routing()
            .connections()
            .iter()
            .find(|connection| connection.id() == ConnectionId::Main(first))
            .unwrap()
            .destination(),
        PortId::MasterInput
    );
    assert!(controller.undo());
    content(&controller.snapshot().document, &original);
    assert_eq!(
        controller.snapshot().document.audible_connections(),
        original.audible_connections()
    );
    assert!(controller.redo());
    content(&controller.snapshot().document, &changed);
}

#[test]
fn undo_never_reuses_send_ids_when_a_different_edit_replaces_redo() {
    let mut document = ProjectDocument::new("Send identity");
    let source = document.create_audio_track("Source".into()).unwrap();
    let bus = document.create_bus_track("Bus".into()).unwrap();
    let mut controller = ProjectController::new(document).unwrap();
    let command = EditCommand::AddSend {
        track: source,
        bus,
        gain: 0.5,
        tap: SendTap::PreFader,
    };
    controller.execute(command.clone()).unwrap();
    let ConnectionId::Send(old) = controller
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap()
        .id()
    else {
        panic!("Send expected")
    };
    assert!(controller.undo());
    controller.execute(command).unwrap();
    let ConnectionId::Send(new) = controller
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap()
        .id()
    else {
        panic!("Send expected")
    };
    assert!(new > old);
    assert!(!controller.can_redo());
}

#[test]
fn routing_registry_exposes_all_native_actions_without_duplicate_ids() {
    let mut ids = std::collections::HashSet::new();
    for command in COMMAND_REGISTRY {
        assert!(ids.insert(command.id));
    }
    for id in [
        "track.create_bus",
        "routing.output",
        "routing.add_send",
        "routing.set_send",
        "routing.remove_send",
    ] {
        assert!(ids.contains(id), "Missing routing command {id}");
    }
}
