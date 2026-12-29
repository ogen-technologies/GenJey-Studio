use super::*;
use crate::{ConnectionId, PortId, RoutingConnection, SendTap};

fn setup() -> (ProjectDocument, TrackId, TrackId, TrackId) {
    let mut document = ProjectDocument::new("Routing");
    let a = document.create_audio_track("A".into()).unwrap();
    let b = document.create_audio_track("B".into()).unwrap();
    let bus = document.create_bus_track("Retour".into()).unwrap();
    (document, a, b, bus)
}

fn outgoing(document: &ProjectDocument, track: TrackId) -> Vec<RoutingConnection> {
    document
        .routing()
        .connections()
        .iter()
        .filter(|connection| connection.source() == PortId::TrackOutput(track))
        .cloned()
        .collect()
}

#[test]
fn bus_is_an_empty_stereo_mixer_with_inserts_and_one_unity_master_output() {
    let (mut document, audio, _, bus) = setup();
    assert_eq!(document.track(bus).unwrap().kind(), TrackKind::Bus);
    assert!(document.track(bus).unwrap().device().is_none());
    assert!(document.clips().is_empty());
    let output = outgoing(&document, bus);
    assert_eq!(output.len(), 1);
    assert_eq!(output[0].id(), ConnectionId::Main(bus));
    assert_eq!(output[0].destination(), PortId::MasterInput);
    assert_eq!(output[0].gain(), 1.0);
    assert_eq!(output[0].tap(), SendTap::PostFader);
    document
        .add_effect(
            bus,
            studio_realtime_contracts::EffectProgram::LowPass { cutoff_hz: 2200.0 },
        )
        .unwrap();
    document.set_track_mix(bus, 0.7, -0.2, false).unwrap();
    document.set_track_output(audio, Some(bus)).unwrap();
    document.validate().unwrap();
    let original = document.clone();
    assert!(
        document
            .add_note_clip(bus, BeatTime::ZERO, BeatTime::from_ticks(TICKS_PER_BEAT))
            .is_err()
    );
    assert_eq!(document, original);
}

#[test]
fn send_edits_keep_stable_identity_and_default_output_and_reserve_project_ids() {
    let (mut document, a, _, bus) = setup();
    let send = document.add_send(a, bus, 0.3, SendTap::PostFader).unwrap();
    let original_main = outgoing(&document, a)[0].clone();
    document.set_send(send, 2.0, SendTap::PreFader).unwrap();
    let routes = outgoing(&document, a);
    assert_eq!(routes[0], original_main);
    assert_eq!(routes[1].id(), send);
    assert_eq!(routes[1].gain(), 2.0);
    assert_eq!(routes[1].tap(), SendTap::PreFader);
    let allocated = match send {
        ConnectionId::Send(id) => id,
        _ => panic!("Send expected"),
    };
    let subsequent_track = document.create_audio_track("Later".into()).unwrap();
    assert!(subsequent_track.get() > allocated);
    document.remove_send(send).unwrap();
    assert_eq!(outgoing(&document, a), [original_main]);
    document.validate().unwrap();
}

#[test]
fn malformed_send_and_destination_edits_are_atomic_including_identifier_allocation() {
    let (mut document, a, b, bus) = setup();
    let send = document.add_send(a, bus, 0.5, SendTap::PreFader).unwrap();
    let original = document.clone();
    for gain in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 2.01] {
        assert!(document.add_send(a, bus, gain, SendTap::PostFader).is_err());
        assert!(document.set_send(send, gain, SendTap::PostFader).is_err());
        assert_eq!(document, original);
    }
    for (source, destination) in [(a, b), (TrackId::new(0), bus), (a, TrackId::new(0))] {
        assert!(
            document
                .add_send(source, destination, 0.3, SendTap::PreFader)
                .is_err()
        );
        assert_eq!(document, original);
    }
    for (source, destination) in [
        (a, Some(b)),
        (TrackId::new(0), None),
        (a, Some(TrackId::new(0))),
    ] {
        assert!(document.set_track_output(source, destination).is_err());
        assert_eq!(document, original);
    }
    for id in [
        ConnectionId::Main(a),
        ConnectionId::Send(0),
        ConnectionId::Send(u64::MAX),
    ] {
        assert!(document.set_send(id, 0.5, SendTap::PostFader).is_err());
        assert!(document.remove_send(id).is_err());
        assert_eq!(document, original);
    }
}

#[test]
fn self_and_multibus_cycles_name_the_actual_connections_and_zero_gain_does_not_hide_them() {
    let (mut document, _, _, first) = setup();
    let second = document.create_bus_track("Second".into()).unwrap();
    let third = document.create_bus_track("Third".into()).unwrap();
    let send = document
        .add_send(first, second, 0.0, SendTap::PreFader)
        .unwrap();
    document.set_track_output(second, Some(third)).unwrap();
    let original = document.clone();
    let error = document
        .set_track_output(third, Some(first))
        .unwrap_err()
        .to_string();
    let ConnectionId::Send(send_id) = send else {
        panic!("Send expected")
    };
    assert!(error.contains(&format!("send:{send_id}")));
    assert!(error.contains(&format!("main:{}", second.get())));
    assert!(error.contains(&format!("main:{}", third.get())));
    assert!(!error.contains(&format!("main:{}", first.get())));
    assert_eq!(document, original);
    for bus in [first, second, third] {
        assert!(
            document
                .set_track_output(bus, Some(bus))
                .unwrap_err()
                .to_string()
                .contains("Cycle audio")
        );
        assert!(
            document
                .add_send(bus, bus, 0.0, SendTap::PostFader)
                .is_err()
        );
        assert_eq!(document, original);
    }
    document.move_track(third, Some(first)).unwrap();
    assert_eq!(
        document
            .set_track_output(third, Some(first))
            .unwrap_err()
            .to_string(),
        error
    );
}

#[test]
fn persisted_routing_rejects_missing_duplicate_malformed_ports_and_mismatched_main_owners() {
    let (document, a, b, bus) = setup();
    let malformed = [
        (
            ConnectionId::Main(a),
            PortId::BusInput(bus),
            PortId::MasterInput,
            1.0,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::MasterInput,
            PortId::MasterInput,
            1.0,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::TrackOutput(TrackId::new(0)),
            PortId::MasterInput,
            1.0,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(b),
            PortId::TrackOutput(a),
            PortId::MasterInput,
            1.0,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::TrackOutput(a),
            PortId::TrackOutput(bus),
            1.0,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::TrackOutput(a),
            PortId::BusInput(b),
            1.0,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::TrackOutput(a),
            PortId::MasterInput,
            0.5,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::TrackOutput(a),
            PortId::MasterInput,
            f32::NAN,
            SendTap::PostFader,
        ),
        (
            ConnectionId::Main(a),
            PortId::TrackOutput(a),
            PortId::MasterInput,
            1.0,
            SendTap::PreFader,
        ),
    ];
    for (id, source, destination, gain, tap) in malformed {
        let mut invalid = document.clone();
        invalid.routing.connections[0] = RoutingConnection {
            id,
            source,
            destination,
            gain,
            tap,
        };
        assert!(invalid.validate().is_err());
    }
    let mut missing = document.clone();
    missing.routing.connections.remove(0);
    assert!(missing.validate().is_err());
    let mut duplicate = document.clone();
    duplicate
        .routing
        .connections
        .push(duplicate.routing.connections[0].clone());
    assert!(duplicate.validate().is_err());
    let mut compatible_group = document;
    compatible_group
        .tracks
        .iter_mut()
        .find(|track| track.id == bus)
        .unwrap()
        .kind = TrackKind::Group;
    // Group now exposes the same real stereo input as Bus; Master remains
    // implicit and cannot become a persisted Track destination.
    compatible_group.set_track_output(a, Some(bus)).unwrap();
    compatible_group.validate().unwrap();
    let mut incompatible = compatible_group;
    incompatible
        .tracks
        .iter_mut()
        .find(|track| track.id == bus)
        .unwrap()
        .kind = TrackKind::Master;
    assert!(incompatible.validate().is_err());
}

#[test]
fn send_ids_share_the_global_allocator_and_invalid_unreserved_ids_are_rejected() {
    let (mut document, a, b, bus) = setup();
    let send = document.add_send(a, bus, 1.0, SendTap::PostFader).unwrap();
    let valid = document.clone();
    for id in [
        0,
        a.get(),
        b.get(),
        bus.get(),
        document.id.get(),
        document.next_id,
        u64::MAX,
    ] {
        let mut invalid = valid.clone();
        invalid
            .routing
            .connections
            .iter_mut()
            .find(|connection| connection.id == send)
            .unwrap()
            .id = ConnectionId::Send(id);
        assert!(invalid.validate().is_err(), "Invalid global send ID {id}");
    }
    let mut duplicate = valid.clone();
    duplicate
        .routing
        .connections
        .push(duplicate.routing.connections.last().unwrap().clone());
    assert!(duplicate.validate().is_err());
    document.validate().unwrap();
}

#[test]
fn solo_bus_opens_only_its_inputs_and_downstream_paths_without_source_dry_outputs() {
    let (mut document, a, b, bus) = setup();
    let group = document.create_bus_track("Group".into()).unwrap();
    let other = document.create_audio_track("Other".into()).unwrap();
    let send_a = document.add_send(a, bus, 0.5, SendTap::PreFader).unwrap();
    let send_b = document.add_send(b, bus, 0.5, SendTap::PostFader).unwrap();
    document.set_track_output(bus, Some(group)).unwrap();
    document.set_track_output(other, Some(group)).unwrap();
    document.set_track_solo(bus, true).unwrap();
    assert_eq!(
        document.audible_connections(),
        [
            ConnectionId::Main(bus),
            ConnectionId::Main(group),
            send_a,
            send_b
        ]
    );
    document.set_track_solo(a, true).unwrap();
    assert_eq!(
        document.audible_connections(),
        [
            ConnectionId::Main(a),
            ConnectionId::Main(bus),
            ConnectionId::Main(group),
            send_a,
            send_b
        ]
    );
    document.set_track_solo(bus, false).unwrap();
    assert_eq!(
        document.audible_connections(),
        [
            ConnectionId::Main(a),
            ConnectionId::Main(bus),
            ConnectionId::Main(group),
            send_a
        ]
    );
    let before = document.audible_connections();
    document.set_track_mix(a, 0.0, 1.0, true).unwrap();
    document.set_track_mix(bus, 1.0, 0.0, true).unwrap();
    assert_eq!(document.audible_connections(), before); // mute is the separate track gate.
    document.set_track_solo(a, false).unwrap();
    assert_eq!(
        document.audible_connections().len(),
        document.routing.connections.len()
    );
}

#[test]
fn solo_nested_bus_follows_all_ancestors_but_other_returns_remain_closed() {
    let (mut document, a, b, first) = setup();
    let second = document.create_bus_track("Second".into()).unwrap();
    let isolated = document.create_bus_track("Isolated return".into()).unwrap();
    document.set_track_output(a, Some(first)).unwrap();
    document.set_track_output(first, Some(second)).unwrap();
    document.set_track_output(b, Some(second)).unwrap();
    document
        .add_send(a, isolated, 0.5, SendTap::PreFader)
        .unwrap();
    document.set_track_solo(second, true).unwrap();
    assert_eq!(
        document.audible_connections(),
        [
            ConnectionId::Main(a),
            ConnectionId::Main(b),
            ConnectionId::Main(first),
            ConnectionId::Main(second)
        ]
    );
    let routes = document.routing.clone();
    document.move_track(second, Some(a)).unwrap();
    assert_eq!(document.routing, routes);
    assert_eq!(
        document.audible_connections(),
        [
            ConnectionId::Main(a),
            ConnectionId::Main(b),
            ConnectionId::Main(first),
            ConnectionId::Main(second)
        ]
    );
}

#[test]
fn duplicating_sources_and_buses_copies_outgoing_routes_only_with_fresh_send_ids() {
    let (mut document, a, b, bus) = setup();
    let destination = document.create_bus_track("Destination".into()).unwrap();
    document.set_track_output(a, Some(bus)).unwrap();
    let original_send = document
        .add_send(a, destination, 0.4, SendTap::PreFader)
        .unwrap();
    let original_bus_send = document
        .add_send(bus, destination, 0.2, SendTap::PostFader)
        .unwrap();
    document.add_send(b, bus, 0.5, SendTap::PostFader).unwrap();
    let copied = document.duplicate_track(a).unwrap();
    let routes = outgoing(&document, copied);
    assert_eq!(routes.len(), 2);
    assert_eq!(routes[0].id(), ConnectionId::Main(copied));
    assert_eq!(routes[0].destination(), PortId::BusInput(bus));
    assert_ne!(routes[1].id(), original_send);
    assert_eq!(routes[1].destination(), PortId::BusInput(destination));
    assert_eq!(routes[1].gain(), 0.4);
    assert_eq!(routes[1].tap(), SendTap::PreFader);
    let copied_bus = document.duplicate_track(bus).unwrap();
    let routes = outgoing(&document, copied_bus);
    assert_eq!(routes.len(), 2);
    assert_ne!(routes[1].id(), original_bus_send);
    assert!(
        !document
            .routing
            .connections
            .iter()
            .any(|connection| connection.destination == PortId::BusInput(copied_bus))
    );
    document
        .set_send(routes[1].id(), 0.9, SendTap::PreFader)
        .unwrap();
    assert_eq!(outgoing(&document, bus)[1].gain(), 0.2);
    document.validate().unwrap();
}

#[test]
fn isolation_copies_all_outputs_without_changing_instance_source_media_or_original_sends() {
    let (mut document, a, _, bus) = setup();
    let hash = "4".repeat(64);
    let asset = MediaAsset::new(
        AssetId::new(u64::MAX),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        1,
        SourceFrame(48000),
    )
    .unwrap();
    let clip = document
        .import_audio_to_track(a, asset, BeatTime::ZERO)
        .unwrap();
    let before = document.clone();
    assert!(
        document
            .move_clip_to_track(clip, bus, BeatTime::ZERO)
            .is_err()
    );
    assert!(
        document
            .import_audio_to_track(bus, before.assets()[0].clone(), BeatTime::ZERO)
            .is_err()
    );
    assert_eq!(document, before);
    document.set_track_output(a, Some(bus)).unwrap();
    let send = document.add_send(a, bus, 0.35, SendTap::PreFader).unwrap();
    let original = document.clone();
    let isolated = document.isolate_audio_clip(clip).unwrap();
    let routes = outgoing(&document, isolated);
    assert_eq!(routes.len(), 2);
    assert_eq!(routes[0].destination(), PortId::BusInput(bus));
    assert_ne!(routes[1].id(), send);
    assert_eq!(routes[1].gain(), 0.35);
    assert_eq!(routes[1].tap(), SendTap::PreFader);
    assert_eq!(document.clip(clip), original.clip(clip));
    assert_eq!(document.assets(), original.assets());
    assert_eq!(outgoing(&document, a), outgoing(&original, a));
    document.validate().unwrap();
}

#[test]
fn removing_bus_redirects_main_inputs_to_master_removes_incoming_sends_and_preserves_other_routes()
{
    let (mut document, a, b, bus) = setup();
    let remaining = document.create_bus_track("Remaining".into()).unwrap();
    document.set_track_output(a, Some(bus)).unwrap();
    document.set_track_output(bus, Some(remaining)).unwrap();
    document.add_send(b, bus, 0.5, SendTap::PreFader).unwrap();
    let retained = document
        .add_send(a, remaining, 0.25, SendTap::PostFader)
        .unwrap();
    document
        .add_send(bus, remaining, 0.25, SendTap::PostFader)
        .unwrap();
    document.remove_track(bus).unwrap();
    assert_eq!(outgoing(&document, a)[0].destination(), PortId::MasterInput);
    assert_eq!(outgoing(&document, a)[1].id(), retained);
    assert_eq!(outgoing(&document, b).len(), 1);
    assert!(
        !document
            .routing
            .connections
            .iter()
            .any(|connection| connection.source == PortId::TrackOutput(bus)
                || connection.destination == PortId::BusInput(bus))
    );
    document.validate().unwrap();
    document.remove_track(a).unwrap();
    assert!(
        !document
            .routing
            .connections
            .iter()
            .any(|connection| connection.source == PortId::TrackOutput(a))
    );
    document.validate().unwrap();
}

#[test]
fn routing_capacity_rejects_all_track_creation_paths_and_copies_without_partial_mutation() {
    let (mut document, a, _, bus) = setup();
    while document.routing.connections.len() < routing_editing::MAX_CONNECTIONS {
        document.add_send(a, bus, 0.0, SendTap::PreFader).unwrap();
    }
    let original = document.clone();
    assert!(document.add_send(a, bus, 0.0, SendTap::PreFader).is_err());
    assert!(document.create_audio_track("Audio".into()).is_err());
    assert!(document.create_bus_track("Bus".into()).is_err());
    assert!(
        document
            .create_instrument_track("Instrument".into(), SynthParameters::default())
            .is_err()
    );
    assert!(
        document
            .create_instrument_clip(
                "Instrument".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(TICKS_PER_BEAT),
                SynthParameters::default()
            )
            .is_err()
    );
    assert!(document.duplicate_track(a).is_err());
    let hash = "4".repeat(64);
    let asset = MediaAsset::new(
        AssetId::new(u64::MAX),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        1,
        SourceFrame(48000),
    )
    .unwrap();
    assert!(
        document
            .import_audio(asset.clone(), "Import".into(), BeatTime::ZERO)
            .is_err()
    );
    assert!(
        document
            .create_sampler_clip(
                asset.clone(),
                "Sampler".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(TICKS_PER_BEAT),
                SampleParameters::default()
            )
            .is_err()
    );
    assert!(
        document
            .create_drum_rack_clip(
                vec![DrumPadImport {
                    note: 36,
                    name: "Kick".into(),
                    asset: asset.clone(),
                    params: SampleParameters::default()
                }],
                "Rack".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(TICKS_PER_BEAT)
            )
            .is_err()
    );
    let pattern = NotePatternInput {
        channel: 0,
        controllers: vec![],
        name: "Imported notes".into(),
        length: BeatTime::from_ticks(TICKS_PER_BEAT),
        notes: vec![crate::NoteInput {
            key: 60,
            velocity: 100,
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(TICKS_PER_BEAT),
        }],
    };
    assert!(
        document
            .import_note_patterns(
                vec![pattern.clone()],
                BeatTime::ZERO,
                SynthParameters::default()
            )
            .is_err()
    );
    assert_eq!(document, original);
    // With one slot available a two-part import still fails atomically.
    let mut batch = original.clone();
    let last = batch.routing.connections.last().unwrap().id;
    batch.remove_send(last).unwrap();
    let before_batch = batch.clone();
    assert!(
        batch
            .import_note_patterns(
                vec![pattern.clone(), pattern],
                BeatTime::ZERO,
                SynthParameters::default()
            )
            .is_err()
    );
    assert_eq!(batch, before_batch);
    // Edits not requiring a new route remain usable at graph capacity.
    document
        .import_audio_to_track(a, asset, BeatTime::ZERO)
        .unwrap();
    document.set_track_mix(bus, 0.5, 0.0, false).unwrap();
    assert_eq!(
        document.routing.connections.len(),
        routing_editing::MAX_CONNECTIONS
    );
    document.validate().unwrap();
    let mut excessive = original;
    excessive
        .routing
        .connections
        .push(excessive.routing.connections.last().unwrap().clone());
    assert!(excessive.validate().is_err());
}

#[test]
fn unreserved_send_allocation_and_invalid_bus_names_do_not_consume_ids() {
    let (mut document, a, _, bus) = setup();
    for name in ["".into(), " ".into(), "é".repeat(257)] {
        let original = document.clone();
        assert!(document.create_bus_track(name).is_err());
        assert_eq!(document, original);
    }
    document.next_id = u64::MAX - 11;
    let original = document.clone();
    assert!(document.add_send(a, bus, 0.5, SendTap::PostFader).is_err());
    assert_eq!(document, original);
}
