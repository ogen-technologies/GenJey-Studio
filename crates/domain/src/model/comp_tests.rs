use super::*;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn media(tag: char, rate: u32, frames: u64) -> MediaAsset {
    let hash = tag.to_string().repeat(64);
    MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        rate,
        2,
        SourceFrame(frames),
    )
    .unwrap()
}
fn audio() -> (ProjectDocument, TrackId, ClipId) {
    let mut d = ProjectDocument::new("Prises");
    let track = d.create_audio_track("Voix".into()).unwrap();
    let clip = d
        .import_audio_to_track(track, media('a', 48000, 1200), beat(2))
        .unwrap();
    (d, track, clip)
}
fn comp() -> (ProjectDocument, TrackId, ClipId, TakeSetId) {
    let (mut d, track, clip) = audio();
    let set = d.create_take_set(clip).unwrap();
    (d, track, clip, set)
}
fn two_regions() -> (ProjectDocument, TrackId, ClipId, TakeSetId, CompRegionId) {
    let (mut d, track, clip, set) = comp();
    let left = d.take_set(set).unwrap().regions()[0].id();
    let right = d.split_comp_region(set, left, SourceFrame(600)).unwrap();
    (d, track, clip, set, right)
}

#[test]
fn creating_takes_keeps_trimmed_44100_source_origin_all_instance_properties_and_original_media() {
    let mut d = ProjectDocument::new("Phase");
    let track = d.create_audio_track("Source".into()).unwrap();
    let clip = d
        .import_audio_to_track(track, media('a', 44100, 88200), beat(2))
        .unwrap();
    d.trim_clip(clip, beat(1), beat(1)).unwrap();
    d.set_clip_properties(clip, 0.7, true).unwrap();
    d.set_fades(
        clip,
        BeatTime::from_ticks(TICKS_PER_BEAT / 4),
        BeatTime::from_ticks(TICKS_PER_BEAT / 4),
    )
    .unwrap();
    let before = d.clone();
    let set = d.create_take_set(clip).unwrap();
    let t = d.take_set(set).unwrap();
    assert_eq!(t.sample_rate(), 44100);
    assert_eq!(t.length(), SourceFrame(88200));
    assert_eq!(t.lanes()[0].source_offset(), SourceFrame(0));
    assert_eq!(t.lanes()[0].source_length(), SourceFrame(88200));
    assert_eq!(t.lanes()[0].destination_start(), SourceFrame(0));
    assert_eq!(t.regions()[0].length(), t.length());
    let c = d.clip(clip).unwrap();
    let old = before.clip(clip).unwrap();
    assert_eq!(c.source_offset(), old.source_offset());
    assert_eq!(c.source_length(), old.source_length());
    assert_eq!(
        (c.length(), c.gain(), c.fade_in(), c.fade_out(), c.reverse()),
        (
            old.length(),
            old.gain(),
            old.fade_in(),
            old.fade_out(),
            old.reverse()
        )
    );
    assert_eq!(d.placements, before.placements);
    assert_eq!(d.assets, before.assets);
    assert_eq!(d.next_id, before.next_id + 3);
    assert!(c.asset().is_none());
    let saved = d.clone();
    assert!(d.create_take_set(clip).is_err());
    assert_eq!(d, saved);
}

#[test]
fn added_takes_deduplicate_only_immutable_matching_media_and_do_not_change_selected_audio() {
    let (mut d, _, _, set) = comp();
    let regions = d.take_set(set).unwrap().regions.clone();
    let first = d
        .add_take_lane(
            set,
            media('b', 48000, 1200),
            "Autre prise".into(),
            SourceFrame(100),
            SourceFrame(600),
            SourceFrame(300),
        )
        .unwrap();
    let second = d
        .add_take_lane(
            set,
            media('b', 48000, 1200),
            "Même original".into(),
            SourceFrame(0),
            SourceFrame(1200),
            SourceFrame(0),
        )
        .unwrap();
    let t = d.take_set(set).unwrap();
    assert_eq!(t.regions, regions);
    assert_ne!(first, second);
    assert_eq!(
        t.lane(first).unwrap().asset(),
        t.lane(second).unwrap().asset()
    );
    assert_eq!(d.assets.len(), 2);
    let original = d.clone();
    for (asset, name, offset, length, destination) in [
        (media('b', 48000, 1199), "Conflict".into(), 0, 100, 0),
        (media('c', 44100, 1200), "Wrong Fs".into(), 0, 100, 0),
        (media('c', 48000, 1200), "".into(), 0, 100, 0),
        (
            media('c', 48000, 1200),
            "Wrong start".into(),
            u64::MAX,
            2,
            0,
        ),
        (media('c', 48000, 1200), "Empty".into(), 0, 0, 0),
        (
            media('c', 48000, 1200),
            "Outside source".into(),
            1100,
            200,
            0,
        ),
        (media('c', 48000, 1200), "Outside set".into(), 0, 100, 1150),
    ] {
        assert!(
            d.add_take_lane(
                set,
                asset,
                name,
                SourceFrame(offset),
                SourceFrame(length),
                SourceFrame(destination)
            )
            .is_err()
        );
        assert_eq!(d, original);
    }
}

#[test]
fn partial_lane_selection_maps_source_and_destination_exactly_and_refuses_uncovered_regions() {
    let (mut d, _, _, set) = comp();
    let lane = d
        .add_take_lane(
            set,
            media('b', 48000, 1200),
            "Fragment".into(),
            SourceFrame(100),
            SourceFrame(600),
            SourceFrame(300),
        )
        .unwrap();
    let first = d.take_set(set).unwrap().regions()[0].id();
    let before = d.clone();
    assert!(d.select_comp_region(set, first, Some(lane)).is_err());
    assert_eq!(d, before);
    let middle = d.split_comp_region(set, first, SourceFrame(300)).unwrap();
    d.split_comp_region(set, middle, SourceFrame(900)).unwrap();
    d.select_comp_region(set, middle, Some(lane)).unwrap();
    let selected = d.take_set(set).unwrap().region(middle).unwrap();
    assert_eq!(selected.start(), SourceFrame(300));
    assert_eq!(selected.length(), SourceFrame(600));
    assert_eq!(selected.lane(), Some(lane));
    let l = d.take_set(set).unwrap().lane(lane).unwrap();
    assert_eq!(
        l.source_offset().0 + selected.start().0 - l.destination_start().0,
        100
    );
    d.select_comp_region(set, middle, None).unwrap();
    assert_eq!(
        d.take_set(set).unwrap().region(middle).unwrap().lane(),
        None
    );
    d.validate().unwrap();
}

#[test]
fn split_regions_keep_left_identity_partition_and_selection_and_reject_stale_requests_atomically() {
    let (mut d, _, _, set) = comp();
    let first = d.take_set(set).unwrap().regions()[0].id();
    let lane = d.take_set(set).unwrap().regions()[0].lane();
    let next_id = d.next_id;
    let right = d.split_comp_region(set, first, SourceFrame(600)).unwrap();
    assert_eq!(right.get(), next_id);
    let t = d.take_set(set).unwrap();
    assert_eq!(t.regions()[0].id(), first);
    assert_eq!(t.regions()[0].length(), SourceFrame(600));
    assert_eq!(t.regions()[1].start(), SourceFrame(600));
    assert_eq!(t.regions()[1].length(), SourceFrame(600));
    assert_eq!(t.regions()[1].lane(), lane);
    let before = d.clone();
    for (s, r, at) in [
        (set, first, 0),
        (set, first, 600),
        (set, right, 1200),
        (TakeSetId::new(0), right, 700),
        (set, CompRegionId::new(0), 700),
    ] {
        assert!(d.split_comp_region(s, r, SourceFrame(at)).is_err());
        assert_eq!(d, before);
    }
    assert!(
        d.select_comp_region(set, right, Some(TakeLaneId::new(0)))
            .is_err()
    );
    assert_eq!(d, before);
}

#[test]
fn shared_selections_validate_every_instance_local_crossfade_before_becoming_visible() {
    let (mut d, _, clip, set, right) = two_regions();
    let partial = d
        .add_take_lane(
            set,
            media('b', 48000, 1200),
            "Fin".into(),
            SourceFrame(600),
            SourceFrame(600),
            SourceFrame(600),
        )
        .unwrap();
    let linked = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    d.set_comp_crossfade(linked, right, SourceFrame(100))
        .unwrap();
    assert!(d.clip(clip).unwrap().comp_crossfades().is_empty());
    let before = d.clone();
    assert!(
        d.select_comp_region(set, right, Some(partial))
            .unwrap_err()
            .to_string()
            .contains("poignées")
    );
    assert_eq!(d, before);
    d.set_comp_crossfade(linked, right, SourceFrame(0)).unwrap();
    d.select_comp_region(set, right, Some(partial)).unwrap();
    d.validate().unwrap();
}

#[test]
fn crossfade_windows_require_handles_and_nonoverlap_and_zero_removes_only_that_instance() {
    let (mut d, _, clip, set, right) = two_regions();
    d.set_comp_crossfade(clip, right, SourceFrame(101)).unwrap();
    assert_eq!(
        d.clip(clip).unwrap().comp_crossfades()[0].frames(),
        SourceFrame(101)
    );
    let next_right = d.split_comp_region(set, right, SourceFrame(800)).unwrap();
    d.set_comp_crossfade(clip, next_right, SourceFrame(100))
        .unwrap();
    let before = d.clone();
    for (boundary, n) in [
        (right, 1),
        (right, 1000),
        (next_right, 400),
        (CompRegionId::new(0), 0),
    ] {
        assert!(
            d.set_comp_crossfade(clip, boundary, SourceFrame(n))
                .is_err()
        );
        assert_eq!(d, before);
    }
    d.set_comp_crossfade(clip, right, SourceFrame(0)).unwrap();
    assert_eq!(d.clip(clip).unwrap().comp_crossfades().len(), 1);
    assert_eq!(
        d.clip(clip).unwrap().comp_crossfades()[0].right_region(),
        next_right
    );
}

#[test]
fn independent_copies_and_detachment_clone_editable_ids_and_remap_local_fades_without_copying_media()
 {
    let (mut d, _, clip, set, right) = two_regions();
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    let original = d.clone();
    let copy = d.duplicate_clip(clip, beat(4)).unwrap();
    let copied_set = d.clip(copy).unwrap().take_set().unwrap();
    assert_ne!(copied_set, set);
    let a = d.take_set(set).unwrap();
    let b = d.take_set(copied_set).unwrap();
    assert_ne!(a.lanes()[0].id(), b.lanes()[0].id());
    assert_eq!(a.lanes()[0].asset(), b.lanes()[0].asset());
    assert_ne!(a.regions()[1].id(), b.regions()[1].id());
    assert_eq!(
        d.clip(copy).unwrap().comp_crossfades()[0].right_region(),
        b.regions()[1].id()
    );
    d.select_comp_region(copied_set, b.regions()[1].id(), None)
        .unwrap();
    assert_eq!(d.take_set(set), original.take_set(set));
    let linked = d.duplicate_clip_linked(clip, beat(6)).unwrap();
    assert_eq!(d.clip(linked).unwrap().take_set(), Some(set));
    d.make_clip_independent(linked).unwrap();
    let detached = d.clip(linked).unwrap().take_set().unwrap();
    assert_ne!(detached, set);
    let t = d.take_set(detached).unwrap();
    assert_eq!(
        d.clip(linked).unwrap().comp_crossfades()[0].right_region(),
        t.regions()[1].id()
    );
    assert_eq!(d.assets, original.assets);
    d.validate().unwrap();
}

#[test]
fn splitting_a_comp_clip_keeps_source_phase_and_fades_but_makes_right_content_independent() {
    let (mut d, _, clip, set, right) = two_regions();
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    let before = d.clone();
    let at = BeatTime::from_frames(575, 48000, d.tempo_milli_bpm());
    let split = d.split_clip(clip, at).unwrap();
    assert_eq!(d.clip(clip).unwrap().source_offset(), Some(SourceFrame(0)));
    assert_eq!(
        d.clip(clip).unwrap().source_length(),
        Some(SourceFrame(575))
    );
    assert_eq!(
        d.clip(split).unwrap().source_offset(),
        Some(SourceFrame(575))
    );
    assert_eq!(
        d.clip(split).unwrap().source_length(),
        Some(SourceFrame(625))
    );
    assert_eq!(d.clip(clip).unwrap().take_set(), Some(set));
    let copied = d.clip(split).unwrap().take_set().unwrap();
    assert_ne!(copied, set);
    assert_eq!(d.take_set(copied).unwrap().sample_rate(), 48000);
    assert_eq!(
        d.clip(split).unwrap().comp_crossfades()[0].frames(),
        SourceFrame(100)
    );
    assert_eq!(
        d.clip(split).unwrap().comp_crossfades()[0].right_region(),
        d.take_set(copied).unwrap().regions()[1].id()
    );
    assert_eq!(
        d.placement(split).unwrap().start(),
        BeatTime::from_ticks(before.placement(clip).unwrap().start().ticks() + at.ticks())
    );
    assert_eq!(d.assets, before.assets);
    d.validate().unwrap();
}

#[test]
fn comp_trim_and_tempo_keep_source_frames_crossfades_and_origin_and_reverse_rejections_are_atomic()
{
    let (mut d, _, clip, set, right) = two_regions();
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    let before = d.clone();
    let cut = BeatTime::from_frames(120, 48000, d.tempo_milli_bpm());
    d.trim_clip(clip, cut, cut).unwrap();
    assert_eq!(
        d.clip(clip).unwrap().source_offset(),
        Some(SourceFrame(120))
    );
    assert_eq!(
        d.clip(clip).unwrap().source_length(),
        Some(SourceFrame(960))
    );
    assert_eq!(d.take_set(set), before.take_set(set));
    assert_eq!(
        d.clip(clip).unwrap().comp_crossfades(),
        before.clip(clip).unwrap().comp_crossfades()
    );
    let trimmed = d.clone();
    for tempo in [20000, 137123, 300000, 120000] {
        d.set_tempo(tempo).unwrap();
        assert_eq!(
            d.clip(clip).unwrap().source_offset(),
            Some(SourceFrame(120))
        );
        assert_eq!(
            d.clip(clip).unwrap().source_length(),
            Some(SourceFrame(960))
        );
        assert_eq!(d.take_set(set), trimmed.take_set(set));
        assert_eq!(d.placements, trimmed.placements);
    }
    assert_eq!(d, trimmed);
    d.set_clip_properties(clip, 0.7, true).unwrap();
    let before = d.clone();
    assert!(d.trim_clip(clip, cut, cut).is_err());
    assert!(d.split_clip(clip, cut).is_err());
    assert_eq!(d, before);
}

#[test]
fn tempo_change_that_would_exceed_project_duration_keeps_entire_comp_document_unchanged() {
    let (mut d, _, clip, _) = comp();
    d.move_clip(clip, beat(7199)).unwrap();
    d.validate().unwrap();
    let before = d.clone();
    assert!(d.set_tempo(20000).is_err());
    assert_eq!(d, before);
}

#[test]
fn track_copy_move_isolate_and_removal_keep_comp_links_and_never_remove_original_media() {
    let (mut d, track, clip, set) = comp();
    let copy_track = d.duplicate_track(track).unwrap();
    let copied_clip = d
        .placements()
        .iter()
        .find(|p| p.track() == copy_track)
        .unwrap()
        .clip();
    assert_ne!(d.clip(copied_clip).unwrap().take_set(), Some(set));
    let linked = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    let destination = d.create_audio_track("Autre".into()).unwrap();
    d.move_clip_to_track(linked, destination, beat(4)).unwrap();
    let isolated = d.isolate_audio_clip(clip).unwrap();
    assert_eq!(d.placement(clip).unwrap().track(), isolated);
    assert_eq!(d.clip(clip).unwrap().take_set(), Some(set));
    let media = d.assets.clone();
    d.remove_track(isolated).unwrap();
    assert!(d.take_set(set).is_some());
    d.remove_track(destination).unwrap();
    assert!(d.take_set(set).is_none());
    d.remove_track(copy_track).unwrap();
    assert!(d.take_sets.is_empty());
    assert_eq!(d.assets, media);
}

#[test]
fn audio_linked_copy_has_independent_properties_and_notes_cannot_become_audio_takes() {
    let (mut d, _, clip) = audio();
    let copy = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    assert_eq!(d.clip(copy).unwrap().asset(), d.clip(clip).unwrap().asset());
    d.set_clip_properties(copy, 0.5, true).unwrap();
    assert_eq!(d.clip(clip).unwrap().gain(), 1.0);
    assert!(!d.clip(clip).unwrap().reverse());
    let original = d.clone();
    d.make_clip_independent(copy).unwrap();
    assert_eq!(d, original);
    let notes = d
        .create_instrument_clip(
            "Synth".into(),
            BeatTime::ZERO,
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    let before = d.clone();
    assert!(d.create_take_set(notes).is_err());
    assert_eq!(d, before);
}

#[test]
fn malformed_take_ids_partition_lane_references_and_crossfade_collection_are_rejected() {
    let (mut d, _, clip, set, right) = two_regions();
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    for kind in 0..8 {
        let mut bad = d.clone();
        match kind {
            0 => bad.take_sets[0].id = TakeSetId::new(clip.get()),
            1 => bad.take_sets[0].lanes[0].id = TakeLaneId::new(set.get()),
            2 => bad.take_sets[0].regions[0].id = CompRegionId::new(bad.next_id),
            3 => bad.take_sets[0].regions[1].start = SourceFrame(601),
            4 => bad.take_sets[0].regions[1].lane = Some(TakeLaneId::new(0)),
            5 => bad.take_sets[0].lanes[0].destination_start = SourceFrame(1),
            6 => {
                let fade = bad.clips[0].comp_crossfades[0].clone();
                bad.clips[0].comp_crossfades.push(fade);
            }
            _ => {
                bad.clips[0].content = ClipContent::CompAudio {
                    take_set: TakeSetId::new(0),
                    source_offset: SourceFrame(0),
                    source_length: SourceFrame(1200),
                }
            }
        }
        assert!(bad.validate().is_err());
    }
}

#[test]
fn take_lane_and_set_capacities_refuse_copy_detachment_or_add_without_partial_changes() {
    let (mut d, _, clip, set) = comp();
    for i in 1..MAX_TAKE_LANES {
        d.add_take_lane(
            set,
            media('a', 48000, 1200),
            format!("Prise {i}"),
            SourceFrame(0),
            SourceFrame(1200),
            SourceFrame(0),
        )
        .unwrap();
    }
    let before = d.clone();
    assert!(
        d.add_take_lane(
            set,
            media('a', 48000, 1200),
            "Too many".into(),
            SourceFrame(0),
            SourceFrame(1200),
            SourceFrame(0)
        )
        .is_err()
    );
    assert_eq!(d, before);
    while d.take_sets.len() < MAX_PROJECT_TAKE_LANES / MAX_TAKE_LANES {
        d.duplicate_clip(clip, beat(4)).unwrap();
    }
    let before = d.clone();
    assert_eq!(
        d.take_sets.iter().map(|t| t.lanes.len()).sum::<usize>(),
        MAX_PROJECT_TAKE_LANES
    );
    assert!(d.duplicate_clip(clip, beat(4)).is_err());
    assert_eq!(d, before);
    let (mut d, _, clip, set) = comp();
    while d.take_sets.len() < MAX_TAKE_SETS {
        d.duplicate_clip(clip, beat(4)).unwrap();
    }
    let linked = d.duplicate_clip_linked(clip, beat(6)).unwrap();
    let before = d.clone();
    assert!(d.make_clip_independent(linked).is_err());
    assert!(
        d.split_clip(clip, BeatTime::from_frames(600, 48000, d.tempo_milli_bpm()))
            .is_err()
    );
    assert_eq!(d, before);
    assert_eq!(d.clip(linked).unwrap().take_set(), Some(set));
}

#[test]
fn new_take_and_region_ids_respect_allocator_exhaustion_without_changing_any_existing_state() {
    let (mut d, _, clip) = audio();
    d.next_id = u64::MAX - 11;
    let before = d.clone();
    assert!(d.create_take_set(clip).is_err());
    assert_eq!(d, before);
    let (mut d, _, clip, set) = comp();
    d.next_id = u64::MAX - 11;
    let before = d.clone();
    let region = d.take_set(set).unwrap().regions()[0].id();
    assert!(d.split_comp_region(set, region, SourceFrame(600)).is_err());
    assert!(d.duplicate_clip(clip, beat(4)).is_err());
    assert!(d.duplicate_clip_linked(clip, beat(4)).is_err());
    assert_eq!(d, before);
}

#[test]
fn per_set_and_global_region_capacities_are_checked_before_a_split_or_conversion_can_commit() {
    let (mut d, track, clip, set) = comp();
    // Valid dense fixture at the documented per-set maximum. It consumes real
    // project IDs and covers the entire source, rather than bypassing admission.
    let original = d.take_set(set).unwrap().regions()[0].clone();
    let mut regions = vec![CompRegion {
        length: SourceFrame(1),
        ..original.clone()
    }];
    for start in 1..MAX_COMP_REGIONS {
        d.reserve_ids(1).unwrap();
        regions.push(CompRegion {
            id: CompRegionId::new(d.next()),
            start: SourceFrame(start as u64),
            length: SourceFrame(if start + 1 == MAX_COMP_REGIONS {
                1200 - start as u64
            } else {
                1
            }),
            lane: original.lane,
        });
    }
    d.take_sets[0].regions = regions;
    d.validate().unwrap();
    let last = d.take_set(set).unwrap().regions().last().unwrap().id();
    let before = d.clone();
    assert!(d.split_comp_region(set, last, SourceFrame(1000)).is_err());
    assert_eq!(d, before);
    while d.take_sets.len() < MAX_PROJECT_COMP_REGIONS / MAX_COMP_REGIONS {
        d.duplicate_clip(clip, beat(4)).unwrap();
    }
    // Merge two fixture regions, leaving one global slot for another real comp.
    let last_set = d.take_sets.last_mut().unwrap();
    let tail = last_set.regions.pop().unwrap();
    last_set.regions.last_mut().unwrap().length.0 += tail.length.0;
    d.validate().unwrap();
    let raw = d
        .import_audio_to_track(track, media('a', 48000, 1200), beat(8))
        .unwrap();
    let final_set = d.create_take_set(raw).unwrap();
    assert_eq!(
        d.take_sets.iter().map(|t| t.regions.len()).sum::<usize>(),
        MAX_PROJECT_COMP_REGIONS
    );
    let final_region = d.take_set(final_set).unwrap().regions()[0].id();
    let before = d.clone();
    assert!(
        d.split_comp_region(final_set, final_region, SourceFrame(600))
            .is_err()
    );
    assert!(d.duplicate_clip(clip, beat(4)).is_err());
    assert_eq!(d, before);
}
