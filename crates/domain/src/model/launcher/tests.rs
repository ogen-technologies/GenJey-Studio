use super::*;
use studio_realtime_contracts::EffectProgram;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn media() -> MediaAsset {
    let hash = "a".repeat(64);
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
fn audio() -> (ProjectDocument, TrackId, ClipId, SceneId) {
    let mut d = ProjectDocument::new("Launcher");
    let track = d.create_audio_track("Voix".into()).unwrap();
    let clip = d.import_audio_to_track(track, media(), beat(3)).unwrap();
    let scene = d
        .create_scene("Couplet".into(), LaunchQuantization::Bar)
        .unwrap();
    (d, track, clip, scene)
}
fn delay() -> EffectProgram {
    EffectProgram::Delay {
        time_ms: 137.0,
        feedback: 0.4,
        mix: 0.3,
    }
}

#[test]
fn scene_names_capacity_missing_ids_and_identifier_exhaustion_are_atomic() {
    let mut d = ProjectDocument::new("Scenes");
    for name in ["".to_string(), " \t".to_string(), "é".repeat(257)] {
        let before = d.clone();
        assert!(d.create_scene(name, LaunchQuantization::Quarter).is_err());
        assert_eq!(d, before);
    }
    let first = d
        .create_scene("é".repeat(256), LaunchQuantization::Immediate)
        .unwrap();
    d.set_scene_identity(first, "Finale".into(), LaunchQuantization::Bar)
        .unwrap();
    assert_eq!(d.scene(first).unwrap().name(), "Finale");
    assert_eq!(
        d.scene(first).unwrap().quantization(),
        LaunchQuantization::Bar
    );
    let before = d.clone();
    assert!(
        d.set_scene_identity(first, "".into(), LaunchQuantization::Quarter)
            .is_err()
    );
    assert!(
        d.set_scene_identity(
            SceneId::new(0),
            "Missing".into(),
            LaunchQuantization::Quarter
        )
        .is_err()
    );
    assert!(d.remove_scene(SceneId::new(0)).is_err());
    assert_eq!(d, before);
    for i in 1..MAX_SCENES {
        d.create_scene(format!("Scene {i}"), LaunchQuantization::Quarter)
            .unwrap();
    }
    let before = d.clone();
    assert!(
        d.create_scene("65".into(), LaunchQuantization::Quarter)
            .is_err()
    );
    assert_eq!(d, before);
    let mut exhausted = ProjectDocument::new("Exhausted");
    exhausted.next_id = u64::MAX - 10;
    exhausted.validate().unwrap();
    let before = exhausted.clone();
    assert!(
        exhausted
            .create_scene("Too late".into(), LaunchQuantization::Bar)
            .is_err()
    );
    assert_eq!(exhausted, before);
}

#[test]
fn launcher_copy_preflights_clip_capacity_and_rolls_back_when_slot_ids_exhaust_after_pattern_copy()
{
    let (mut d, track, clip, scene) = audio();
    for _ in 1..MAX_CLIPS {
        d.duplicate_clip(clip, beat(0)).unwrap();
    }
    d.validate().unwrap();
    let before = d.clone();
    assert!(d.duplicate_clip_to_launcher(clip, track, scene).is_err());
    assert!(d.duplicate_track(track).is_err());
    assert_eq!(d, before);
    // A context move consumes a slot identity, never an additional clip.
    d.move_clip_to_launcher(clip, scene).unwrap();
    assert_eq!(d.clips().len(), MAX_CLIPS);
    let mut notes = ProjectDocument::new("IDs");
    let track = notes
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let clip = notes.add_note_clip(track, beat(0), beat(4)).unwrap();
    notes.add_note(clip, 60, 100, beat(0), beat(1)).unwrap();
    let scene = notes
        .create_scene("Copy".into(), LaunchQuantization::Bar)
        .unwrap();
    // Exactly enough for pattern+note+clip and its guard, but not the slot.
    notes.next_id = u64::MAX - 14;
    notes.validate().unwrap();
    let before = notes.clone();
    assert!(
        notes
            .duplicate_clip_to_launcher(clip, track, scene)
            .is_err()
    );
    assert_eq!(notes, before);
}

#[test]
fn moving_between_contexts_keeps_exact_instance_and_refuses_occupied_or_stop_slots() {
    let (mut d, track, clip, scene) = audio();
    d.set_clip_properties(clip, 0.7, true).unwrap();
    d.set_fades(clip, BeatTime::from_ticks(137), BeatTime::from_ticks(211))
        .unwrap();
    let original = d.clip(clip).unwrap().clone();
    let slot = d.move_clip_to_launcher(clip, scene).unwrap();
    assert_eq!(d.clip(clip), Some(&original));
    assert!(d.placement(clip).is_none());
    assert_eq!(
        d.clip_context(clip),
        Some(ClipContext::Launcher { track, scene, slot })
    );
    let before = d.clone();
    assert!(d.move_clip_to_launcher(clip, scene).is_err());
    assert!(d.set_stop_slot(track, scene).is_err());
    assert!(
        d.move_clip(clip, beat(4))
            .unwrap_err()
            .0
            .contains("lanceur")
    );
    assert!(d.split_clip(clip, beat(1)).unwrap_err().0.contains("slot"));
    assert!(d.move_launcher_clip_to_arrangement(slot, beat(-1)).is_err());
    assert!(
        d.move_launcher_clip_to_arrangement(slot, beat(7199))
            .is_err()
    );
    assert_eq!(d, before);
    let copy = d.duplicate_clip(clip, beat(8)).unwrap();
    assert_eq!(d.placement(copy).unwrap().track(), track);
    assert_eq!(d.clip(copy).unwrap().gain(), original.gain());
    d.move_launcher_clip_to_arrangement(slot, beat(6)).unwrap();
    assert!(d.launcher_slot(slot).is_none());
    assert_eq!(d.clip(clip), Some(&original));
    assert_eq!(d.placement(clip).unwrap().start(), beat(6));
    let stop = d.set_stop_slot(track, scene).unwrap();
    assert_eq!(
        d.launcher_slot(stop).unwrap().content(),
        LauncherSlotContent::Stop
    );
    let before = d.clone();
    assert!(d.move_launcher_clip_to_arrangement(stop, beat(0)).is_err());
    assert_eq!(d, before);
    d.clear_launcher_slot(stop).unwrap();
    assert!(d.slot_at(track, scene).is_none());
    assert!(d.clip(clip).is_some());
    d.validate().unwrap();
}

#[test]
fn local_launcher_trim_matches_arrangement_source_edit_without_creating_placement() {
    let (mut arrangement, track, clip, scene) = audio();
    arrangement.set_clip_properties(clip, 0.45, false).unwrap();
    arrangement
        .set_fades(
            clip,
            BeatTime::from_ticks(TICKS_PER_BEAT / 8),
            BeatTime::from_ticks(TICKS_PER_BEAT / 8),
        )
        .unwrap();
    let mut launcher = arrangement.clone();
    let slot = launcher.move_clip_to_launcher(clip, scene).unwrap();
    let left = BeatTime::from_ticks(TICKS_PER_BEAT / 4);
    let right = BeatTime::from_ticks(TICKS_PER_BEAT / 2);
    arrangement.trim_clip(clip, left, right).unwrap();
    launcher.trim_clip(clip, left, right).unwrap();
    assert_eq!(launcher.clip(clip), arrangement.clip(clip));
    assert_eq!(
        launcher.clip(clip).unwrap().source_offset(),
        Some(SourceFrame(6000))
    );
    assert_eq!(
        launcher.clip(clip).unwrap().source_length(),
        Some(SourceFrame(30000))
    );
    assert_eq!(
        launcher.clip_context(clip),
        Some(ClipContext::Launcher { track, scene, slot })
    );
    assert!(launcher.placements().is_empty());
    assert_eq!(launcher.assets(), arrangement.assets());
    launcher
        .set_fades(clip, BeatTime::from_ticks(173), BeatTime::from_ticks(199))
        .unwrap();
    assert_eq!(
        launcher.clip(clip).unwrap().fade_in(),
        BeatTime::from_ticks(173)
    );
    assert_eq!(
        launcher.clip(clip).unwrap().fade_out(),
        BeatTime::from_ticks(199)
    );
    let before = launcher.clone();
    assert!(launcher.trim_clip(clip, beat(2), beat(0)).is_err());
    assert_eq!(launcher, before);
}

#[test]
fn launcher_notes_use_same_pattern_and_ordinary_copies_have_independent_note_identities() {
    let mut d = ProjectDocument::new("Notes");
    let track = d
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let clip = d.add_note_clip(track, beat(2), beat(4)).unwrap();
    let note = d
        .add_note(clip, 60, 100, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    let scene = d
        .create_scene("Theme".into(), LaunchQuantization::Quarter)
        .unwrap();
    let second_scene = d
        .create_scene("Variation".into(), LaunchQuantization::Bar)
        .unwrap();
    let pattern = d.pattern_for_clip(clip).unwrap().id();
    let device = d.track(track).unwrap().device();
    d.move_clip_to_launcher(clip, scene).unwrap();
    d.set_note(clip, note, 62, 80, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    d.quantize_notes(clip, BeatTime::from_ticks(TICKS_PER_BEAT / 4), 0.5)
        .unwrap();
    assert_eq!(d.pattern_for_clip(clip).unwrap().id(), pattern);
    assert_eq!(d.pattern_for_clip(clip).unwrap().notes()[0].id(), note);
    assert_eq!(
        d.pattern_for_clip(clip).unwrap().notes()[0].start(),
        BeatTime::ZERO
    );
    let copied_slot = d
        .duplicate_clip_to_launcher(clip, track, second_scene)
        .unwrap();
    let copied = d.launcher_slot(copied_slot).unwrap().clip().unwrap();
    let copied_note = d.pattern_for_clip(copied).unwrap().notes()[0].id();
    assert_ne!(d.pattern_for_clip(copied).unwrap().id(), pattern);
    assert_ne!(copied_note, note);
    d.set_note(copied, copied_note, 67, 91, beat(1), beat(2))
        .unwrap();
    assert_eq!(d.pattern_for_clip(clip).unwrap().notes()[0].key(), 62);
    assert_eq!(d.track(track).unwrap().device(), device);
    let before = d.clone();
    assert!(d.duplicate_clip_to_launcher(clip, track, scene).is_err());
    assert!(
        d.duplicate_clip_to_launcher(clip, TrackId::new(0), second_scene)
            .is_err()
    );
    assert_eq!(d, before);
    d.remove_scene(second_scene).unwrap();
    assert!(d.clip(copied).is_none());
    assert!(d.pattern_for_clip(clip).is_some());
    assert_eq!(d.patterns().len(), 1);
    d.remove_scene(scene).unwrap();
    assert!(d.clips().is_empty());
    assert!(d.patterns().is_empty());
    assert_eq!(d.devices().len(), 1);
}

#[test]
fn comp_copies_remap_regions_and_fades_and_clearing_retains_referenced_shared_content() {
    let (mut d, track, clip, scene) = audio();
    let set = d.create_take_set(clip).unwrap();
    let original_region = d.take_set(set).unwrap().regions()[0].id();
    let right = d
        .split_comp_region(set, original_region, SourceFrame(24000))
        .unwrap();
    d.set_comp_crossfade(clip, right, SourceFrame(137)).unwrap();
    d.set_fades(clip, BeatTime::from_ticks(111), BeatTime::from_ticks(222))
        .unwrap();
    let copied_slot = d.duplicate_clip_to_launcher(clip, track, scene).unwrap();
    let copied = d.launcher_slot(copied_slot).unwrap().clip().unwrap();
    let copied_set = d.clip(copied).unwrap().take_set().unwrap();
    assert_ne!(copied_set, set);
    let copied_right = d.take_set(copied_set).unwrap().regions()[1].id();
    assert_ne!(copied_right, right);
    assert_eq!(
        d.clip(copied).unwrap().comp_crossfades()[0].right_region(),
        copied_right
    );
    assert_eq!(
        d.clip(copied).unwrap().comp_crossfades()[0].frames(),
        SourceFrame(137)
    );
    d.select_comp_region(copied_set, copied_right, None)
        .unwrap();
    assert!(
        d.take_set(set)
            .unwrap()
            .region(right)
            .unwrap()
            .lane()
            .is_some()
    );
    let shared = d.duplicate_clip_linked(copied, beat(8)).unwrap();
    d.clear_launcher_slot(copied_slot).unwrap();
    assert_eq!(d.clip(shared).unwrap().take_set(), Some(copied_set));
    assert!(d.take_set(copied_set).is_some());
    assert_eq!(d.assets().len(), 1);
    d.validate().unwrap();
}

#[test]
fn slot_compatibility_and_exact_context_ownership_are_checked_without_partial_edits() {
    let (mut d, track, clip, scene) = audio();
    let instrument = d
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let bus = d.create_bus_track("Return".into()).unwrap();
    let group = d
        .create_track_group("Visual".into(), vec![track], GroupRouting::Preserve)
        .unwrap();
    let before = d.clone();
    for target in [instrument, bus, group, TrackId::new(0)] {
        assert!(d.duplicate_clip_to_launcher(clip, target, scene).is_err());
        assert_eq!(d, before);
    }
    for target in [bus, group, TrackId::new(0)] {
        assert!(d.set_stop_slot(target, scene).is_err());
        assert_eq!(d, before);
    }
    assert!(d.move_clip_to_launcher(clip, SceneId::new(0)).is_err());
    assert_eq!(d, before);
    let slot = d.move_clip_to_launcher(clip, scene).unwrap();
    let mut invalid = d.clone();
    invalid.placements.push(ArrangementPlacement {
        clip,
        track,
        start: beat(0),
    });
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    invalid.launcher_slots.clear();
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    let mut duplicate = invalid.launcher_slot(slot).unwrap().clone();
    duplicate.id = SlotId::new(invalid.next());
    invalid.launcher_slots.push(duplicate);
    assert!(invalid.validate().is_err());
    let mut invalid = d.clone();
    invalid.scenes[0].id = SceneId::new(track.get());
    assert!(invalid.validate().is_err());
}

#[test]
fn slot_transfer_requires_empty_compatible_cell_and_zero_timeline_position() {
    let (mut d, source, clip, scene) = audio();
    let target = d.create_audio_track("Destination".into()).unwrap();
    let slot = d.move_clip_to_launcher(clip, scene).unwrap();
    let stop = d.set_stop_slot(target, scene).unwrap();
    let before = d.clone();
    assert!(d.move_clip_to_track(clip, target, beat(0)).is_err());
    assert!(d.move_clip_to_track(clip, source, beat(1)).is_err());
    assert_eq!(d, before);
    d.clear_launcher_slot(stop).unwrap();
    let content = d.clip(clip).unwrap().clone();
    d.move_clip_to_track(clip, target, BeatTime::ZERO).unwrap();
    assert_eq!(
        d.clip_context(clip),
        Some(ClipContext::Launcher {
            track: target,
            scene,
            slot
        })
    );
    assert_eq!(d.clip(clip), Some(&content));
    assert!(d.slot_at(source, scene).is_none());
    d.move_clip_to_track(clip, target, BeatTime::ZERO).unwrap();
    d.validate().unwrap();
}

#[test]
fn duplicating_and_removing_grouped_track_handles_both_contexts_and_stop_slots() {
    let (mut d, track, clip, scene) = audio();
    let stop_scene = d
        .create_scene("Stop".into(), LaunchQuantization::Bar)
        .unwrap();
    let group = d
        .create_track_group("Mix".into(), vec![track], GroupRouting::Preserve)
        .unwrap();
    let bus = d.create_bus_track("Echo".into()).unwrap();
    d.add_effect(track, delay()).unwrap();
    d.add_send(track, bus, 0.4, crate::SendTap::PreFader)
        .unwrap();
    d.move_clip_to_launcher(clip, scene).unwrap();
    d.set_stop_slot(track, stop_scene).unwrap();
    let arranged = d.duplicate_clip(clip, beat(8)).unwrap();
    let copied = d.duplicate_track(track).unwrap();
    assert_eq!(d.track_group_parent(copied), Some(group));
    assert!(matches!(
        d.slot_at(copied, stop_scene).unwrap().content(),
        LauncherSlotContent::Stop
    ));
    let copied_clip = d.slot_at(copied, scene).unwrap().clip().unwrap();
    assert_ne!(copied_clip, clip);
    assert_ne!(
        d.slot_at(copied, scene).unwrap().id(),
        d.slot_at(track, scene).unwrap().id()
    );
    assert_ne!(
        d.track(copied).unwrap().effects()[0],
        d.track(track).unwrap().effects()[0]
    );
    assert_eq!(
        d.placements()
            .iter()
            .filter(|p| p.track() == copied)
            .count(),
        1
    );
    assert!(
        d.routing()
            .connections()
            .iter()
            .any(|c| c.source() == crate::PortId::TrackOutput(copied)
                && c.destination() == crate::PortId::BusInput(bus))
    );
    d.remove_track(track).unwrap();
    assert!(d.clip(clip).is_none());
    assert!(d.clip(arranged).is_none());
    assert!(d.launcher_slots().iter().all(|s| s.track() != track));
    assert!(d.clip(copied_clip).is_some());
    assert_eq!(d.scenes().len(), 2);
    assert_eq!(d.assets().len(), 1);
    d.validate().unwrap();
}

#[test]
fn isolation_keeps_launcher_identity_group_and_linear_processing_and_refuses_drive_scope_change() {
    let (mut d, track, clip, scene) = audio();
    let group = d
        .create_track_group("Voix".into(), vec![track], GroupRouting::Preserve)
        .unwrap();
    let bus = d.create_bus_track("Echo".into()).unwrap();
    d.add_effect(track, delay()).unwrap();
    d.add_send(track, bus, 0.4, crate::SendTap::PostFader)
        .unwrap();
    d.set_track_mix(track, 0.8, -0.25, false).unwrap();
    let slot = d.move_clip_to_launcher(clip, scene).unwrap();
    let original = d.clip(clip).unwrap().clone();
    let isolated = d.isolate_audio_clip(clip).unwrap();
    assert_eq!(
        d.clip_context(clip),
        Some(ClipContext::Launcher {
            track: isolated,
            scene,
            slot
        })
    );
    assert_eq!(d.clip(clip), Some(&original));
    assert_eq!(d.track_group_parent(isolated), Some(group));
    assert_eq!(d.track(isolated).unwrap().gain(), 0.8);
    assert_eq!(d.track(isolated).unwrap().pan(), -0.25);
    assert_ne!(
        d.track(isolated).unwrap().effects(),
        d.track(track).unwrap().effects()
    );
    assert!(
        d.routing()
            .connections()
            .iter()
            .any(|c| c.source() == crate::PortId::TrackOutput(isolated)
                && c.destination() == crate::PortId::BusInput(bus))
    );
    let (mut driven, track, clip, scene) = audio();
    driven
        .add_effect(
            track,
            EffectProgram::Drive {
                amount: 2.0,
                mix: 0.5,
            },
        )
        .unwrap();
    driven.duplicate_clip(clip, beat(8)).unwrap();
    driven.move_clip_to_launcher(clip, scene).unwrap();
    let before = driven.clone();
    assert!(driven.isolate_audio_clip(clip).is_err());
    assert_eq!(driven, before);
}
