use super::*;
use crate::{ConnectionId, PortId, SendTap};
use studio_realtime_contracts::EffectProgram;

fn fixture() -> (ProjectDocument, [TrackId; 4]) {
    let mut doc = ProjectDocument::new("Groupes");
    let tracks = ["A", "B", "C", "D"].map(|name| doc.create_audio_track(name.into()).unwrap());
    (doc, tracks)
}
fn order(doc: &ProjectDocument) -> Vec<TrackId> {
    doc.tracks().iter().map(Track::id).collect()
}
fn main(doc: &ProjectDocument, track: TrackId) -> crate::RoutingConnection {
    doc.routing()
        .connections()
        .iter()
        .find(|c| c.id() == ConnectionId::Main(track))
        .unwrap()
        .clone()
}
fn group(doc: &mut ProjectDocument, members: &[TrackId]) -> TrackId {
    doc.create_track_group("Groupe".into(), members.to_vec(), GroupRouting::Preserve)
        .unwrap()
}
fn compressor() -> EffectProgram {
    EffectProgram::Compressor {
        threshold_db: -18.0,
        ratio: 3.0,
        attack_ms: 5.0,
        release_ms: 90.0,
        makeup_db: 0.0,
        lookahead_ms: 0.0,
        mix: 1.0,
    }
}

#[test]
fn group_creation_consolidates_nonadjacent_sibling_subtrees_without_routing_or_identity_changes() {
    let (mut doc, [a, b, c, d]) = fixture();
    let inner = group(&mut doc, &[c]);
    let before = doc.clone();
    let outer = group(&mut doc, &[inner, a]); // Selection order does not reorder musical content.
    assert_eq!(order(&doc), [outer, a, inner, c, b, d]);
    assert_eq!(doc.track_group_descendants(outer), [a, inner, c]);
    assert_eq!(doc.track_group_parent(outer), None);
    assert_eq!(doc.track_group_parent(inner), Some(outer));
    assert_eq!(doc.track_group_parent(c), Some(inner));
    assert_eq!(doc.track_group_depth(c), 2);
    for track in before.tracks() {
        assert_eq!(doc.track(track.id()), Some(track));
    }
    assert_eq!(
        &doc.routing().connections()[..before.routing().connections().len()],
        before.routing().connections()
    );
    assert_eq!(main(&doc, outer).destination(), PortId::MasterInput);
    assert!(doc.track(outer).unwrap().device().is_none());
    assert!(doc.clips().is_empty());
    doc.validate().unwrap();
}

#[test]
fn grouping_nested_siblings_preserves_unselected_order_and_parent() {
    let (mut doc, [a, b, c, d]) = fixture();
    let outer = group(&mut doc, &[a, b, c, d]);
    let inner = group(&mut doc, &[d, b]);
    assert_eq!(order(&doc), [outer, a, inner, b, d, c]);
    assert_eq!(doc.track_group_parent(inner), Some(outer));
    assert_eq!(doc.track_group_descendants(inner), [b, d]);
    doc.validate().unwrap();
}

#[test]
fn invalid_group_selection_name_and_destination_preserve_allocation_and_document() {
    let (mut doc, [a, b, c, _]) = fixture();
    let g = group(&mut doc, &[a]);
    let before = doc.clone();
    for members in [
        vec![],
        vec![b, b],
        vec![TrackId::new(0)],
        vec![a, b],
        vec![g, a],
    ] {
        assert!(
            doc.create_track_group("Invalid".into(), members, GroupRouting::Preserve)
                .is_err()
        );
        assert_eq!(doc, before);
    }
    for name in ["".into(), " ".into(), "é".repeat(257)] {
        assert!(
            doc.create_track_group(name, vec![b], GroupRouting::Preserve)
                .is_err()
        );
        assert_eq!(doc, before);
    }
    for destination in [c, TrackId::new(0)] {
        assert!(
            doc.create_track_group(
                "Invalid".into(),
                vec![b],
                GroupRouting::RouteMemberMains {
                    group_output: Some(destination)
                }
            )
            .is_err()
        );
        assert_eq!(doc, before);
    }
}

#[test]
fn eight_ancestors_are_supported_and_ninth_group_is_rejected_atomically() {
    let mut doc = ProjectDocument::new("Profondeur");
    let leaf = doc.create_audio_track("Note".into()).unwrap();
    let mut outer = leaf;
    for depth in 1..=MAX_GROUP_DEPTH {
        outer = group(&mut doc, &[outer]);
        assert_eq!(doc.track_group_depth(leaf), depth);
    }
    let before = doc.clone();
    assert!(
        doc.create_track_group("Too deep".into(), vec![outer], GroupRouting::Preserve)
            .unwrap_err()
            .to_string()
            .contains("huit")
    );
    assert_eq!(doc, before);
}

#[test]
fn parent_changes_append_the_intact_subtree_and_leave_audio_routes_unchanged() {
    let (mut doc, [a, b, c, d]) = fixture();
    let first = group(&mut doc, &[a, b]);
    let second = group(&mut doc, &[c]);
    let routes = doc.routing().clone();
    doc.set_track_group_parent(first, Some(second)).unwrap();
    assert_eq!(order(&doc), [second, c, first, a, b, d]);
    assert_eq!(doc.track_group_parent(first), Some(second));
    assert_eq!(doc.track_group_parent(a), Some(first));
    assert_eq!(doc.routing(), &routes);
    let before = doc.clone();
    doc.set_track_group_parent(first, Some(second)).unwrap();
    assert_eq!(doc, before);
    doc.set_track_group_parent(first, None).unwrap();
    assert_eq!(order(&doc), [second, c, d, first, a, b]);
    assert_eq!(doc.routing(), &routes);
    doc.validate().unwrap();
}

#[test]
fn invalid_parent_and_cycle_moves_are_atomic_and_do_not_cross_hierarchy_implicitly() {
    let (mut doc, [a, b, c, _]) = fixture();
    let inner = group(&mut doc, &[a]);
    let outer = group(&mut doc, &[inner, b]);
    let before = doc.clone();
    for (track, parent) in [
        (inner, Some(a)),
        (inner, Some(TrackId::new(0))),
        (outer, Some(inner)),
        (outer, Some(outer)),
        (TrackId::new(0), None),
    ] {
        assert!(doc.set_track_group_parent(track, parent).is_err());
        assert_eq!(doc, before);
    }
    for (track, before_id) in [(inner, Some(a)), (a, Some(c)), (outer, Some(a))] {
        assert!(doc.move_track(track, before_id).is_err());
        assert_eq!(doc, before);
    }
}

#[test]
fn attaching_subtree_checks_its_deepest_descendant_not_just_root_depth() {
    let (mut doc, [a, b, _, _]) = fixture();
    let mut outer = a;
    for _ in 0..MAX_GROUP_DEPTH {
        outer = group(&mut doc, &[outer]);
    }
    let second = group(&mut doc, &[b]);
    let before = doc.clone();
    assert!(doc.set_track_group_parent(outer, Some(second)).is_err());
    assert_eq!(doc, before);
    doc.set_track_group_parent(second, Some(outer)).unwrap();
    doc.validate().unwrap();
}

#[test]
fn moving_group_moves_all_descendants_and_none_appends_only_among_siblings() {
    let (mut doc, [a, b, c, d]) = fixture();
    let inner = group(&mut doc, &[a, b]);
    let outer = group(&mut doc, &[inner, c]);
    let before = doc.clone();
    doc.move_track(inner, None).unwrap();
    assert_eq!(order(&doc), [outer, c, inner, a, b, d]);
    assert_eq!(doc.track_groups(), before.track_groups());
    assert_eq!(doc.routing(), before.routing());
    doc.move_track(inner, Some(c)).unwrap();
    assert_eq!(doc, before);
    doc.move_track(outer, None).unwrap();
    assert_eq!(order(&doc), [d, outer, inner, a, b, c]);
    doc.move_track(inner, Some(inner)).unwrap();
    doc.validate().unwrap();
}

#[test]
fn duplicate_member_keeps_parent_and_copies_editable_devices_and_notes() {
    let mut doc = ProjectDocument::new("Copie");
    let track = doc
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let clip = doc
        .add_note_clip(
            track,
            BeatTime::ZERO,
            BeatTime::from_ticks(2 * TICKS_PER_BEAT),
        )
        .unwrap();
    doc.add_note(
        clip,
        60,
        100,
        BeatTime::ZERO,
        BeatTime::from_ticks(TICKS_PER_BEAT),
    )
    .unwrap();
    doc.add_effect(track, EffectProgram::LowPass { cutoff_hz: 1500.0 })
        .unwrap();
    let parent = group(&mut doc, &[track]);
    let before = doc.clone();
    let copy = doc.duplicate_track(track).unwrap();
    assert_eq!(order(&doc), [parent, track, copy]);
    assert_eq!(doc.track_group_parent(copy), Some(parent));
    assert_eq!(doc.track(track), before.track(track));
    assert_ne!(
        doc.track(copy).unwrap().device(),
        doc.track(track).unwrap().device()
    );
    assert_ne!(
        doc.track(copy).unwrap().effects(),
        doc.track(track).unwrap().effects()
    );
    assert_eq!(doc.clips().len(), 2);
    assert_ne!(
        doc.patterns()[0].notes()[0].id(),
        doc.patterns()[1].notes()[0].id()
    );
    assert_eq!(
        main(&doc, copy).destination(),
        main(&doc, track).destination()
    );
    doc.validate().unwrap();
}

#[test]
fn isolate_and_remove_member_preserve_parent_media_and_original_instance() {
    let mut doc = ProjectDocument::new("Sample");
    let track = doc.create_audio_track("Audio".into()).unwrap();
    let hash = "7".repeat(64);
    let asset = MediaAsset::new(
        AssetId::new(u64::MAX),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap();
    let clip = doc
        .import_audio_to_track(track, asset, BeatTime::ZERO)
        .unwrap();
    let parent = group(&mut doc, &[track]);
    doc.set_track_output(track, Some(parent)).unwrap();
    let original_clip = doc.clip(clip).unwrap().clone();
    let media = doc.assets().to_vec();
    let isolated = doc.isolate_audio_clip(clip).unwrap();
    assert_eq!(order(&doc), [parent, track, isolated]);
    assert_eq!(doc.track_group_parent(isolated), Some(parent));
    assert_eq!(doc.clip(clip), Some(&original_clip));
    assert_eq!(main(&doc, isolated).destination(), PortId::BusInput(parent));
    doc.remove_track(isolated).unwrap();
    assert_eq!(doc.track_group_parent(isolated), None);
    assert_eq!(doc.assets(), media);
    doc.remove_track(track).unwrap();
    assert!(doc.track_groups().is_empty());
    let before = doc.clone();
    assert!(doc.remove_track(parent).is_err()); // Empty Group must also be dissolved explicitly.
    assert!(doc.duplicate_track(parent).is_err());
    assert_eq!(doc, before);
}

#[test]
fn group_copy_and_removal_are_explicit_refusals_before_any_mutation() {
    let (mut doc, [a, _, _, _]) = fixture();
    let parent = group(&mut doc, &[a]);
    doc.add_effect(parent, EffectProgram::LowPass { cutoff_hz: 2000.0 })
        .unwrap();
    let before = doc.clone();
    assert!(doc.duplicate_track(parent).is_err());
    assert_eq!(doc, before);
    assert!(doc.remove_track(parent).is_err());
    assert_eq!(doc, before);
}

#[test]
fn dissolution_retains_bus_identity_effects_controls_routes_and_promotes_children() {
    let (mut doc, [a, b, c, d]) = fixture();
    let inner = doc
        .create_track_group(
            "Inner".into(),
            vec![a, b],
            GroupRouting::RouteMemberMains { group_output: None },
        )
        .unwrap();
    let outer = group(&mut doc, &[inner, c]);
    doc.add_effect(inner, EffectProgram::LowPass { cutoff_hz: 1900.0 })
        .unwrap();
    doc.set_track_mix(inner, 0.63, -0.4, false).unwrap();
    doc.set_track_mix(a, 0.7, 0.0, true).unwrap();
    doc.set_track_solo(b, true).unwrap();
    let before = doc.clone();
    doc.dissolve_track_group(inner).unwrap();
    let mut expected_bus = before.track(inner).unwrap().clone();
    expected_bus.kind = TrackKind::Bus;
    assert_eq!(doc.track(inner), Some(&expected_bus));
    assert_eq!(order(&doc), [outer, inner, a, b, c, d]);
    assert_eq!(doc.track_group_parent(inner), Some(outer));
    assert_eq!(doc.track_group_parent(a), Some(outer));
    assert_eq!(doc.track_group_parent(b), Some(outer));
    assert_eq!(doc.routing(), before.routing());
    assert_eq!(doc.devices(), before.devices());
    assert_eq!(doc.track(a), before.track(a));
    assert_eq!(doc.track(b), before.track(b));
    doc.dissolve_track_group(outer).unwrap();
    assert!(doc.track_groups().is_empty());
    doc.validate().unwrap();
}

#[test]
fn dissolve_refuses_own_family_controls_but_not_inherited_mute() {
    let (mut doc, [a, b, _, _]) = fixture();
    let inner = group(&mut doc, &[a]);
    let outer = group(&mut doc, &[inner, b]);
    for (mute, solo) in [(true, false), (false, true)] {
        doc.set_track_mix(inner, 1.0, 0.0, mute).unwrap();
        doc.set_track_solo(inner, solo).unwrap();
        let before = doc.clone();
        assert!(doc.dissolve_track_group(inner).is_err());
        assert_eq!(doc, before);
    }
    doc.set_track_solo(inner, false).unwrap();
    doc.set_track_mix(outer, 1.0, 0.0, true).unwrap();
    doc.dissolve_track_group(inner).unwrap();
    assert!(doc.effective_track_mute(a));
    let before = doc.clone();
    assert!(doc.dissolve_track_group(a).is_err());
    assert!(doc.dissolve_track_group(TrackId::new(0)).is_err());
    assert_eq!(doc, before);
}

#[test]
fn familial_mute_preserves_every_descendants_own_flag_and_is_independent_of_routes() {
    let (mut doc, [a, b, c, d]) = fixture();
    let inner = group(&mut doc, &[a]);
    let outer = group(&mut doc, &[inner, b]);
    doc.set_track_mix(a, 0.7, 0.2, true).unwrap();
    doc.set_track_mix(outer, 0.8, -0.1, true).unwrap();
    assert!(doc.effective_track_mute(a));
    assert!(doc.effective_track_mute(b));
    assert!(doc.effective_track_mute(inner));
    assert!(!doc.track(b).unwrap().muted());
    assert!(!doc.effective_track_mute(c));
    assert!(!doc.effective_track_mute(d));
    doc.set_track_mix(outer, 0.8, -0.1, false).unwrap();
    assert!(doc.effective_track_mute(a));
    assert!(!doc.effective_track_mute(b));
}

#[test]
fn group_solo_seeds_descendants_routed_elsewhere_external_inputs_and_shared_returns() {
    let (mut doc, [a, b, outside, silent]) = fixture();
    let inner = group(&mut doc, &[a]);
    let outer = group(&mut doc, &[inner, b]);
    let reverb = doc.create_bus_track("Reverb".into()).unwrap();
    let send = doc.add_send(b, reverb, 0.4, SendTap::PreFader).unwrap();
    doc.set_track_output(outside, Some(outer)).unwrap();
    doc.set_track_solo(outer, true).unwrap();
    let audible = doc.audible_connections();
    for id in [
        ConnectionId::Main(outer),
        ConnectionId::Main(inner),
        ConnectionId::Main(a),
        ConnectionId::Main(b),
        ConnectionId::Main(outside),
        ConnectionId::Main(reverb),
        send,
    ] {
        assert!(audible.contains(&id), "Missing {id:?}");
    }
    assert!(!audible.contains(&ConnectionId::Main(silent)));
    assert!(!doc.track(a).unwrap().solo());
    assert!(!doc.track(b).unwrap().solo());
}

#[test]
fn route_member_mains_changes_direct_members_only_and_retains_sends_and_sidechains() {
    let (mut doc, [a, b, outside, _]) = fixture();
    let inner = group(&mut doc, &[a]);
    let bus = doc.create_bus_track("Return".into()).unwrap();
    let send = doc.add_send(b, bus, 0.3, SendTap::PostFader).unwrap();
    let effect = doc.add_effect(b, compressor()).unwrap();
    doc.set_sidechain(effect, Some(outside), 0.7, SendTap::PreFader)
        .unwrap();
    let before = doc.clone();
    let outer = doc
        .create_track_group(
            "Sum".into(),
            vec![b, inner],
            GroupRouting::RouteMemberMains {
                group_output: Some(bus),
            },
        )
        .unwrap();
    assert_eq!(main(&doc, inner).destination(), PortId::BusInput(outer));
    assert_eq!(main(&doc, b).destination(), PortId::BusInput(outer));
    assert_eq!(main(&doc, outer).destination(), PortId::BusInput(bus));
    assert_eq!(main(&doc, a), main(&before, a));
    assert_eq!(doc.routing().sidechains(), before.routing().sidechains());
    assert_eq!(
        doc.routing().connections().iter().find(|c| c.id() == send),
        before
            .routing()
            .connections()
            .iter()
            .find(|c| c.id() == send)
    );
    doc.add_send(outside, outer, 0.2, SendTap::PreFader)
        .unwrap();
    doc.validate().unwrap();
}

#[test]
fn grouping_rejects_audio_and_sidechain_cycles_after_candidate_routes_without_leaking_ids() {
    let (mut doc, [a, b, _, _]) = fixture();
    let inner = group(&mut doc, &[a]);
    let before = doc.clone();
    assert!(
        doc.create_track_group(
            "Cycle".into(),
            vec![inner],
            GroupRouting::RouteMemberMains {
                group_output: Some(inner)
            }
        )
        .unwrap_err()
        .to_string()
        .contains("Cycle audio")
    );
    assert_eq!(doc, before);
    let bus = doc.create_bus_track("Detector source".into()).unwrap();
    let effect = doc.add_effect(b, compressor()).unwrap();
    doc.set_sidechain(effect, Some(bus), 1.0, SendTap::PostFader)
        .unwrap();
    let before = doc.clone();
    let error = doc
        .create_track_group(
            "Cycle".into(),
            vec![b],
            GroupRouting::RouteMemberMains {
                group_output: Some(bus),
            },
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("sidechain:"));
    assert!(error.contains("main:"));
    assert_eq!(doc, before);
}

#[test]
fn group_limits_reject_without_partial_links_tracks_connections_or_identifier_allocation() {
    let (mut doc, [a, b, _, _]) = fixture();
    let bus = doc.create_bus_track("Return".into()).unwrap();
    while doc.routing.connections.len() < routing_editing::MAX_CONNECTIONS {
        doc.add_send(b, bus, 0.0, SendTap::PreFader).unwrap();
    }
    let before = doc.clone();
    assert!(
        doc.create_track_group("Full".into(), vec![a], GroupRouting::Preserve)
            .is_err()
    );
    assert_eq!(doc, before);
    let mut doc = ProjectDocument::new("Full tracks");
    while doc.tracks.len() < MAX_TRACKS {
        doc.create_audio_track("Track".into()).unwrap();
    }
    let before = doc.clone();
    assert!(
        doc.create_track_group(
            "Full".into(),
            vec![doc.tracks[0].id],
            GroupRouting::Preserve
        )
        .is_err()
    );
    assert_eq!(doc, before);
    let mut doc = ProjectDocument::new("IDs");
    let a = doc.create_audio_track("A".into()).unwrap();
    doc.next_id = u64::MAX - 11;
    doc.validate().unwrap();
    let before = doc.clone();
    assert!(
        doc.create_track_group("Full".into(), vec![a], GroupRouting::Preserve)
            .is_err()
    );
    assert_eq!(doc, before);
}

#[test]
fn routing_into_an_existing_group_does_not_make_it_the_hierarchical_parent() {
    let (mut doc, [a, b, _, _]) = fixture();
    let first = group(&mut doc, &[a]);
    let second = doc
        .create_track_group(
            "Independent family".into(),
            vec![b],
            GroupRouting::RouteMemberMains {
                group_output: Some(first),
            },
        )
        .unwrap();
    assert_eq!(doc.track_group_parent(second), None);
    assert_eq!(doc.track_group_parent(b), Some(second));
    assert_eq!(main(&doc, second).destination(), PortId::BusInput(first));
    let routes = doc.routing().clone();
    // Hierarchy may point in the opposite direction of audio. Only the actual
    // audio/sidechain graph determines a dependency cycle.
    doc.set_track_group_parent(first, Some(second)).unwrap();
    assert_eq!(doc.routing(), &routes);
    doc.validate().unwrap();
}

#[test]
fn malformed_persisted_hierarchy_and_noncanonical_preorder_are_rejected() {
    let (mut doc, [a, b, _, _]) = fixture();
    let inner = group(&mut doc, &[a]);
    let outer = group(&mut doc, &[inner]);
    for link in [
        TrackGroupLink {
            track: a,
            parent: b,
        },
        TrackGroupLink {
            track: a,
            parent: TrackId::new(0),
        },
        TrackGroupLink {
            track: inner,
            parent: inner,
        },
        TrackGroupLink {
            track: outer,
            parent: inner,
        },
    ] {
        let mut bad = doc.clone();
        bad.track_groups.push(link);
        assert!(bad.validate().is_err());
    }
    let mut bad = doc.clone();
    bad.track_groups.push(bad.track_groups[0]);
    assert!(bad.validate().is_err());
    let mut bad = doc.clone();
    let a_index = bad.tracks.iter().position(|t| t.id == a).unwrap();
    let b_index = bad.tracks.iter().position(|t| t.id == b).unwrap();
    bad.tracks.swap(a_index, b_index);
    assert!(bad.validate().is_err());
}
