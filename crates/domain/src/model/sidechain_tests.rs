use super::*;
use crate::{ConnectionId, PortId, SendTap};
use studio_realtime_contracts::EffectProgram;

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
    let mut document = ProjectDocument::new("Duck");
    let source = document.create_audio_track("Batterie".into()).unwrap();
    let target = document.create_audio_track("Basse".into()).unwrap();
    let bus = document.create_bus_track("Bus".into()).unwrap();
    let device = document.add_effect(target, compressor()).unwrap();
    (document, source, target, bus, device)
}

fn external(document: &ProjectDocument, device: DeviceId) -> &crate::SidechainConnection {
    document
        .routing()
        .sidechains()
        .iter()
        .find(|connection| connection.destination() == PortId::SidechainInput(device))
        .unwrap()
}

fn asset() -> MediaAsset {
    let hash = "8".repeat(64);
    MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap()
}

#[test]
fn sidechain_edits_reserve_identity_keep_it_on_updates_and_restore_internal_detection() {
    let (mut document, source, _, bus, device) = setup();
    let original_audio = document.routing().connections().to_vec();
    let next_id = document.next_id;
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PreFader)
        .unwrap();
    let connection = external(&document, device);
    let id = connection.id();
    assert_eq!(id.get(), next_id);
    assert_eq!(connection.source(), PortId::TrackOutput(source));
    assert_eq!(connection.gain(), 0.5);
    assert_eq!(connection.tap(), SendTap::PreFader);
    assert_eq!(document.next_id, next_id + 1);
    document
        .set_sidechain(device, Some(bus), 2.0, SendTap::PostFader)
        .unwrap();
    let connection = external(&document, device);
    assert_eq!(connection.id(), id);
    assert_eq!(connection.source(), PortId::TrackOutput(bus));
    assert_eq!(connection.gain(), 2.0);
    assert_eq!(connection.tap(), SendTap::PostFader);
    assert_eq!(document.next_id, next_id + 1);
    assert_eq!(document.routing().connections(), original_audio);
    document
        .set_sidechain(device, None, 1.0, SendTap::PreFader)
        .unwrap();
    assert!(document.routing().sidechains().is_empty());
    assert_eq!(document.routing().connections(), original_audio);
    document
        .set_sidechain(device, Some(source), 0.0, SendTap::PostFader)
        .unwrap();
    assert!(external(&document, device).id().get() > id.get());
    document.validate().unwrap();
}

#[test]
fn invalid_sidechain_sources_devices_and_gain_are_atomic_including_id_allocator() {
    let (mut document, source, target, _, device) = setup();
    let eq = document
        .add_effect(
            target,
            EffectProgram::ParametricEq {
                frequency_hz: 800.0,
                q: 1.0,
                gain_db: 3.0,
            },
        )
        .unwrap();
    let synth = document
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let instrument = document.track(synth).unwrap().device().unwrap();
    let before = document.clone();
    for (target_device, source_track, gain) in [
        (DeviceId::new(0), Some(source), 1.0),
        (eq, Some(source), 1.0),
        (eq, None, 1.0),
        (instrument, Some(source), 1.0),
        (device, Some(TrackId::new(0)), 1.0),
        (device, Some(target), 1.0),
        (device, Some(source), -0.01),
        (device, Some(source), 2.01),
        (device, Some(source), f32::NAN),
        (device, Some(source), f32::INFINITY),
        (device, None, f32::NEG_INFINITY),
    ] {
        assert!(
            document
                .set_sidechain(target_device, source_track, gain, SendTap::PreFader)
                .is_err()
        );
        assert_eq!(document, before);
    }
}

#[test]
fn combined_dag_rejects_audio_detector_and_detector_detector_cycles_with_actual_ids() {
    let (mut document, source, target, bus, device) = setup();
    document.set_track_output(target, Some(bus)).unwrap();
    let before = document.clone();
    let error = document
        .set_sidechain(device, Some(bus), 0.0, SendTap::PreFader)
        .unwrap_err()
        .to_string();
    assert!(error.contains(&format!("main:{}", target.get())));
    assert!(error.contains("sidechain:"));
    assert_eq!(document, before);
    let second_device = document.add_effect(source, compressor()).unwrap();
    document
        .set_sidechain(device, Some(source), 0.0, SendTap::PostFader)
        .unwrap();
    let first_id = external(&document, device).id();
    document.set_track_mix(source, 0.0, 0.0, true).unwrap();
    document.set_effect(device, compressor(), true).unwrap();
    document.set_track_solo(bus, true).unwrap();
    let before = document.clone();
    let error = document
        .set_sidechain(second_device, Some(target), 0.0, SendTap::PreFader)
        .unwrap_err()
        .to_string();
    assert!(error.contains(&format!("sidechain:{}", first_id.get())));
    assert!(!error.contains(&format!("main:{}", target.get())));
    assert_eq!(document, before);
    document.move_track(target, Some(source)).unwrap();
    let before = document.clone();
    assert_eq!(
        document
            .set_sidechain(second_device, Some(target), 0.0, SendTap::PreFader)
            .unwrap_err()
            .to_string(),
        error
    );
    assert_eq!(document, before);
}

#[test]
fn new_audio_route_is_rejected_when_it_closes_an_existing_sidechain_dependency() {
    let (mut document, source, target, bus, device) = setup();
    document
        .set_sidechain(device, Some(bus), 1.0, SendTap::PostFader)
        .unwrap();
    let before = document.clone();
    assert!(document.set_track_output(target, Some(bus)).is_err());
    assert_eq!(document, before);
    assert!(
        document
            .add_send(target, bus, 0.0, SendTap::PreFader)
            .is_err()
    );
    assert_eq!(document, before);
    document.set_track_output(source, Some(bus)).unwrap();
    document.validate().unwrap();
}

#[test]
fn solo_gates_only_audio_and_preserves_external_detectors_without_opening_their_dry_paths() {
    let (mut document, source, target, bus, device) = setup();
    document
        .set_sidechain(device, Some(source), 1.0, SendTap::PreFader)
        .unwrap();
    let connection = external(&document, device).clone();
    document.set_track_solo(target, true).unwrap();
    assert_eq!(document.audible_connections(), [ConnectionId::Main(target)]);
    assert_eq!(external(&document, device), &connection);
    document.set_track_solo(target, false).unwrap();
    document.set_track_solo(bus, true).unwrap();
    assert_eq!(document.audible_connections(), [ConnectionId::Main(bus)]);
    assert_eq!(external(&document, device), &connection);
    document.set_track_mix(source, 0.0, 0.2, true).unwrap();
    assert_eq!(external(&document, device), &connection);
    document.validate().unwrap();
}

#[test]
fn persisted_sidechains_reject_bad_ports_duplicate_owners_and_non_global_or_unreserved_ids() {
    let (mut document, source, target, bus, device) = setup();
    document
        .set_sidechain(device, Some(source), 1.0, SendTap::PreFader)
        .unwrap();
    let eq = document
        .add_effect(
            bus,
            EffectProgram::ParametricEq {
                frequency_hz: 800.0,
                q: 1.0,
                gain_db: 0.0,
            },
        )
        .unwrap();
    let send = document
        .add_send(source, bus, 0.1, SendTap::PreFader)
        .unwrap();
    let ConnectionId::Send(send_id) = send else {
        panic!("Send expected")
    };
    for bad in [
        SidechainId::new(0),
        SidechainId::new(document.id.get()),
        SidechainId::new(source.get()),
        SidechainId::new(device.get()),
        SidechainId::new(send_id),
        SidechainId::new(document.next_id),
    ] {
        let mut invalid = document.clone();
        invalid.routing.sidechains[0].id = bad;
        assert!(invalid.validate().is_err());
    }
    for port in [
        PortId::MasterInput,
        PortId::BusInput(bus),
        PortId::SidechainInput(device),
        PortId::TrackOutput(TrackId::new(0)),
        PortId::TrackOutput(target),
    ] {
        let mut invalid = document.clone();
        invalid.routing.sidechains[0].source = port;
        assert!(invalid.validate().is_err());
    }
    for port in [
        PortId::MasterInput,
        PortId::BusInput(bus),
        PortId::TrackOutput(source),
        PortId::SidechainInput(eq),
        PortId::SidechainInput(DeviceId::new(0)),
    ] {
        let mut invalid = document.clone();
        invalid.routing.sidechains[0].destination = port;
        assert!(invalid.validate().is_err());
    }
    for gain in [f32::NAN, f32::INFINITY, -0.01, 2.01] {
        let mut invalid = document.clone();
        invalid.routing.sidechains[0].gain = gain;
        assert!(invalid.validate().is_err());
    }
    let mut duplicate = document.clone();
    duplicate.reserve_ids(1).unwrap();
    let mut connection = duplicate.routing.sidechains[0].clone();
    connection.id = SidechainId::new(duplicate.next());
    duplicate.routing.sidechains.push(connection);
    assert!(
        duplicate
            .validate()
            .unwrap_err()
            .to_string()
            .contains("Un seul sidechain")
    );
    let mut detached = document.clone();
    detached
        .tracks
        .iter_mut()
        .find(|track| track.id == target)
        .unwrap()
        .effects
        .clear();
    assert!(detached.validate().is_err());
}

#[test]
fn sidechain_and_audio_share_connection_budget_and_failed_copy_preserves_state_and_ids() {
    let (mut document, source, target, bus, device) = setup();
    while document.routing.connections.len() < 255 {
        document
            .add_send(source, bus, 0.0, SendTap::PostFader)
            .unwrap();
    }
    document
        .set_sidechain(device, Some(source), 1.0, SendTap::PreFader)
        .unwrap();
    assert_eq!(
        document.routing.connections.len() + document.routing.sidechains.len(),
        256
    );
    document
        .set_sidechain(device, Some(bus), 0.0, SendTap::PostFader)
        .unwrap();
    let before = document.clone();
    assert!(
        document
            .add_send(source, bus, 0.0, SendTap::PostFader)
            .is_err()
    );
    assert!(document.duplicate_track(target).is_err());
    assert!(document.create_audio_track("Over limit".into()).is_err());
    assert_eq!(document, before);
    document
        .set_sidechain(device, None, 1.0, SendTap::PreFader)
        .unwrap();
    document
        .add_send(source, bus, 0.0, SendTap::PostFader)
        .unwrap();
    let before = document.clone();
    assert!(
        document
            .set_sidechain(device, Some(source), 1.0, SendTap::PreFader)
            .is_err()
    );
    assert_eq!(document, before);
}

#[test]
fn duplicate_track_copies_only_owned_detectors_with_new_ids_and_original_external_sources() {
    let (mut document, source, target, bus, device) = setup();
    let other_device = document.add_effect(bus, compressor()).unwrap();
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PreFader)
        .unwrap();
    document
        .set_sidechain(other_device, Some(target), 0.7, SendTap::PostFader)
        .unwrap();
    let original = document.clone();
    let copy = document.duplicate_track(target).unwrap();
    let copied_device = document.track(copy).unwrap().effects()[0];
    let original_connection = external(&document, device).clone();
    let copied_connection = external(&document, copied_device);
    assert_ne!(copied_connection.id(), original_connection.id());
    assert_eq!(copied_connection.source(), original_connection.source());
    assert_eq!(copied_connection.gain(), original_connection.gain());
    assert_eq!(copied_connection.tap(), original_connection.tap());
    assert_eq!(document.routing.sidechains.len(), 3);
    assert_eq!(
        external(&document, other_device),
        external(&original, other_device)
    );
    document
        .set_sidechain(copied_device, Some(source), 0.2, SendTap::PostFader)
        .unwrap();
    assert_eq!(external(&document, device), external(&original, device));
    document.remove_track(copy).unwrap();
    assert_eq!(document.routing.sidechains, original.routing.sidechains);
    document.validate().unwrap();
}

#[test]
fn isolate_audio_clip_copies_external_compressor_detector_and_keeps_media_clip_and_position() {
    let (mut document, source, target, _, device) = setup();
    let clip = document
        .import_audio_to_track(target, asset(), BeatTime::ZERO)
        .unwrap();
    document
        .duplicate_clip(clip, BeatTime::from_ticks(3 * TICKS_PER_BEAT))
        .unwrap();
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PostFader)
        .unwrap();
    let before = document.clone();
    let isolated = document.isolate_audio_clip(clip).unwrap();
    let copied_device = document.track(isolated).unwrap().effects()[0];
    let copied = external(&document, copied_device);
    assert_ne!(copied.id(), external(&before, device).id());
    assert_eq!(copied.source(), PortId::TrackOutput(source));
    assert_eq!(copied.gain(), 0.5);
    assert_eq!(copied.tap(), SendTap::PostFader);
    assert_eq!(document.assets, before.assets);
    assert_eq!(document.clip(clip), before.clip(clip));
    assert_eq!(
        document.placement(clip).unwrap().start,
        before.placement(clip).unwrap().start
    );
    assert_eq!(document.placement(clip).unwrap().track, isolated);
    document.validate().unwrap();
}

#[test]
fn isolation_rejects_internal_compressor_history_or_changed_outgoing_detector_atomically() {
    let (mut document, source, target, _, device) = setup();
    let clip = document
        .import_audio_to_track(target, asset(), BeatTime::ZERO)
        .unwrap();
    document
        .duplicate_clip(clip, BeatTime::from_ticks(10 * TICKS_PER_BEAT))
        .unwrap();
    let before = document.clone();
    assert!(
        document
            .isolate_audio_clip(clip)
            .unwrap_err()
            .to_string()
            .contains("détecteur interne")
    );
    assert_eq!(document, before);
    document
        .set_sidechain(device, Some(source), 1.0, SendTap::PreFader)
        .unwrap();
    let source_clip = document
        .import_audio_to_track(source, asset(), BeatTime::ZERO)
        .unwrap();
    let before = document.clone();
    assert!(
        document
            .isolate_audio_clip(source_clip)
            .unwrap_err()
            .to_string()
            .contains("détecteur à un autre")
    );
    assert_eq!(document, before);
    document
        .set_sidechain(device, None, 1.0, SendTap::PreFader)
        .unwrap();
    document.set_effect(device, compressor(), true).unwrap();
    assert!(document.isolate_audio_clip(clip).is_ok());
}

#[test]
fn isolation_checks_eq_and_reverb_tails_before_drive_without_silently_changing_sound() {
    for program in [
        EffectProgram::ParametricEq {
            frequency_hz: 800.0,
            q: 1.0,
            gain_db: 3.0,
        },
        EffectProgram::Reverb {
            room_size: 0.6,
            damping: 0.3,
            mix: 0.4,
        },
    ] {
        let (mut document, _, target, _, device) = setup();
        document.remove_effect(target, device).unwrap();
        let clip = document
            .import_audio_to_track(target, asset(), BeatTime::ZERO)
            .unwrap();
        document
            .duplicate_clip(clip, BeatTime::from_ticks(10 * TICKS_PER_BEAT))
            .unwrap();
        let stateful = document.add_effect(target, program).unwrap();
        document
            .add_effect(
                target,
                EffectProgram::Drive {
                    amount: 4.0,
                    mix: 0.5,
                },
            )
            .unwrap();
        let before = document.clone();
        assert!(
            document
                .isolate_audio_clip(clip)
                .unwrap_err()
                .to_string()
                .contains("queues")
        );
        assert_eq!(document, before);
        document.set_effect(stateful, program, true).unwrap();
        assert!(document.isolate_audio_clip(clip).is_ok());
    }
}

#[test]
fn device_program_switch_remove_effect_and_remove_source_or_target_clean_only_related_detectors() {
    let (mut document, source, target, bus, device) = setup();
    let bus_device = document.add_effect(bus, compressor()).unwrap();
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PreFader)
        .unwrap();
    document
        .set_sidechain(bus_device, Some(target), 1.0, SendTap::PostFader)
        .unwrap();
    let original = document.clone();
    document.set_effect(device, compressor(), true).unwrap();
    assert_eq!(document.routing.sidechains, original.routing.sidechains);
    document
        .set_effect(device, EffectProgram::LowPass { cutoff_hz: 1200.0 }, false)
        .unwrap();
    assert_eq!(
        document.routing.sidechains,
        [external(&original, bus_device).clone()]
    );
    document.set_effect(device, compressor(), false).unwrap();
    assert_eq!(document.routing.sidechains.len(), 1);
    document = original.clone();
    document.remove_effect(target, device).unwrap();
    assert_eq!(
        document.routing.sidechains,
        [external(&original, bus_device).clone()]
    );
    document = original.clone();
    document.remove_track(source).unwrap();
    assert_eq!(
        document.routing.sidechains,
        [external(&original, bus_device).clone()]
    );
    document = original.clone();
    document.remove_track(target).unwrap();
    assert!(document.routing.sidechains.is_empty());
    document.validate().unwrap();
}

#[test]
fn sidechain_identifier_exhaustion_is_explicit_and_does_not_mutate_the_document() {
    let (mut document, source, _, _, device) = setup();
    document.next_id = u64::MAX - 11;
    document.validate().unwrap();
    let before = document.clone();
    assert!(
        document
            .set_sidechain(device, Some(source), 1.0, SendTap::PreFader)
            .unwrap_err()
            .to_string()
            .contains("Identifiants épuisés")
    );
    assert_eq!(document, before);
}

#[test]
fn instrument_can_feed_a_bus_compressor_and_reordering_inserts_keeps_detector_ownership() {
    let (mut document, _, target, bus, device) = setup();
    let instrument = document
        .create_instrument_track("Kick synth".into(), SynthParameters::default())
        .unwrap();
    let bus_device = document.add_effect(bus, compressor()).unwrap();
    document
        .set_sidechain(bus_device, Some(instrument), 0.4, SendTap::PreFader)
        .unwrap();
    document
        .set_sidechain(device, Some(instrument), 0.5, SendTap::PostFader)
        .unwrap();
    let eq = document
        .add_effect(
            target,
            EffectProgram::ParametricEq {
                frequency_hz: 1000.0,
                q: 1.0,
                gain_db: 0.0,
            },
        )
        .unwrap();
    let original = document.routing.sidechains.clone();
    document.move_effect(target, device, None).unwrap();
    assert_eq!(document.track(target).unwrap().effects(), [eq, device]);
    assert_eq!(document.routing.sidechains, original);
    document.move_effect(target, device, Some(eq)).unwrap();
    assert_eq!(document.track(target).unwrap().effects(), [device, eq]);
    assert_eq!(document.routing.sidechains, original);
    document.validate().unwrap();
}

#[test]
fn invalid_new_effect_parameters_preserve_the_existing_detector_and_program_atomically() {
    let (mut document, source, target, _, device) = setup();
    document
        .set_sidechain(device, Some(source), 0.5, SendTap::PreFader)
        .unwrap();
    let before = document.clone();
    let mut invalid = vec![
        EffectProgram::ParametricEq {
            frequency_hz: 19.0,
            q: 1.0,
            gain_db: 0.0,
        },
        EffectProgram::ParametricEq {
            frequency_hz: f32::NAN,
            q: 1.0,
            gain_db: 0.0,
        },
        EffectProgram::ParametricEq {
            frequency_hz: 800.0,
            q: 0.0,
            gain_db: 0.0,
        },
        EffectProgram::ParametricEq {
            frequency_hz: 800.0,
            q: 1.0,
            gain_db: 25.0,
        },
        EffectProgram::Reverb {
            room_size: -0.1,
            damping: 0.3,
            mix: 0.5,
        },
        EffectProgram::Reverb {
            room_size: 0.6,
            damping: f32::INFINITY,
            mix: 0.5,
        },
        EffectProgram::Reverb {
            room_size: 0.6,
            damping: 0.3,
            mix: 1.01,
        },
    ];
    for index in 0..7 {
        let EffectProgram::Compressor {
            mut threshold_db,
            mut ratio,
            mut attack_ms,
            mut release_ms,
            mut makeup_db,
            mut lookahead_ms,
            mut mix,
        } = compressor()
        else {
            unreachable!()
        };
        match index {
            0 => threshold_db = -61.0,
            1 => ratio = 0.9,
            2 => attack_ms = 0.0,
            3 => release_ms = 2001.0,
            4 => makeup_db = -1.0,
            5 => lookahead_ms = f32::INFINITY,
            _ => mix = f32::NAN,
        }
        invalid.push(EffectProgram::Compressor {
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            makeup_db,
            lookahead_ms,
            mix,
        });
    }
    for program in invalid {
        assert!(document.set_effect(device, program, false).is_err());
        assert!(document.add_effect(target, program).is_err());
        assert_eq!(document, before);
    }
}
