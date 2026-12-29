use super::*;
use studio_domain::AssetId;
use studio_realtime_contracts::TICKS_PER_BEAT;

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
    let mut d = ProjectDocument::new("Prises undo");
    let track = d.create_audio_track("Voix".into()).unwrap();
    let clip = d
        .import_audio_to_track(track, media('a', 48000, 1200), beat(2))
        .unwrap();
    (d, track, clip)
}
fn content(actual: &ProjectDocument, expected: &ProjectDocument) {
    let mut expected = expected.clone();
    expected.retain_identifier_high_water(actual);
    assert_eq!(actual, &expected);
    actual.validate().unwrap();
}

#[test]
fn take_comp_and_copy_commands_undo_redo_exact_content_in_single_monotone_transactions() {
    let (d, track, clip) = audio();
    let mut c = ProjectController::new(d).unwrap();
    let mut history = vec![c.snapshot().document.clone()];
    let mut apply = |c: &mut ProjectController, command| {
        let before = c.snapshot().revision;
        c.execute(command).unwrap();
        assert_eq!(c.snapshot().revision.0, before.0 + 1);
        history.push(c.snapshot().document.clone());
    };
    apply(&mut c, EditCommand::CreateTakeSet { clip });
    let set = c
        .snapshot()
        .document
        .clip(clip)
        .unwrap()
        .take_set()
        .unwrap();
    apply(
        &mut c,
        EditCommand::AddTakeLane {
            take_set: set,
            asset: media('b', 48000, 1200),
            name: "Autre".into(),
            source_offset: SourceFrame(0),
            source_length: SourceFrame(1200),
            destination_start: SourceFrame(0),
        },
    );
    let region = c.snapshot().document.take_set(set).unwrap().regions()[0].id();
    let lane = c.snapshot().document.take_set(set).unwrap().lanes()[1].id();
    apply(
        &mut c,
        EditCommand::SplitCompRegion {
            take_set: set,
            region,
            at: SourceFrame(600),
        },
    );
    let right = c.snapshot().document.take_set(set).unwrap().regions()[1].id();
    apply(
        &mut c,
        EditCommand::SelectCompRegion {
            take_set: set,
            region: right,
            lane: Some(lane),
        },
    );
    apply(
        &mut c,
        EditCommand::SetCompCrossfade {
            clip,
            right_region: right,
            frames: SourceFrame(100),
        },
    );
    apply(
        &mut c,
        EditCommand::DuplicateClipLinked {
            clip,
            start: beat(4),
        },
    );
    let linked = c.snapshot().document.clips().last().unwrap().id();
    apply(
        &mut c,
        EditCommand::SetCompCrossfade {
            clip: linked,
            right_region: right,
            frames: SourceFrame(50),
        },
    );
    apply(&mut c, EditCommand::MakeClipIndependent { clip: linked });
    apply(
        &mut c,
        EditCommand::DuplicateClip {
            clip,
            start: beat(8),
        },
    );
    let cut = BeatTime::from_frames(120, 48000, 120000);
    apply(
        &mut c,
        EditCommand::TrimClip {
            clip: linked,
            left: cut,
            right: cut,
        },
    );
    apply(&mut c, EditCommand::SetTempo { milli_bpm: 137123 });
    let at = BeatTime::from_frames(575, 48000, 137123);
    apply(&mut c, EditCommand::SplitClip { clip, at });
    apply(&mut c, EditCommand::RemoveTrack { track });
    assert!(c.snapshot().document.take_sets().is_empty());
    assert_eq!(c.snapshot().document.assets().len(), 2);
    let revision = c.snapshot().revision.0;
    for expected in history.iter().rev().skip(1) {
        let before = c.snapshot().revision;
        assert!(c.undo());
        assert_eq!(c.snapshot().revision.0, before.0 + 1);
        content(&c.snapshot().document, expected);
    }
    assert!(!c.can_undo());
    for expected in history.iter().skip(1) {
        let before = c.snapshot().revision;
        assert!(c.redo());
        assert_eq!(c.snapshot().revision.0, before.0 + 1);
        content(&c.snapshot().document, expected);
    }
    assert_eq!(c.snapshot().revision.0, revision * 3);
    assert!(!c.can_redo());
}

#[test]
fn stale_and_invalid_comp_commands_preserve_snapshot_revision_and_both_history_branches() {
    let (mut d, _, clip) = audio();
    let set = d.create_take_set(clip).unwrap();
    let left = d.take_set(set).unwrap().regions()[0].id();
    let right = d.split_comp_region(set, left, SourceFrame(600)).unwrap();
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
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::DuplicateClipLinked {
        clip,
        start: beat(4),
    })
    .unwrap();
    c.execute(EditCommand::SetClipProperties {
        clip,
        gain: 0.7,
        reverse: false,
    })
    .unwrap();
    assert!(c.undo());
    let before = c.snapshot().clone();
    for command in [
        EditCommand::CreateTakeSet { clip },
        EditCommand::AddTakeLane {
            take_set: set,
            asset: media('c', 44100, 1200),
            name: "Wrong Fs".into(),
            source_offset: SourceFrame(0),
            source_length: SourceFrame(1200),
            destination_start: SourceFrame(0),
        },
        EditCommand::SplitCompRegion {
            take_set: set,
            region: CompRegionId::new(0),
            at: SourceFrame(700),
        },
        EditCommand::SplitCompRegion {
            take_set: set,
            region: left,
            at: SourceFrame(0),
        },
        EditCommand::SelectCompRegion {
            take_set: set,
            region: right,
            lane: Some(TakeLaneId::new(0)),
        },
        EditCommand::SelectCompRegion {
            take_set: set,
            region: right,
            lane: Some(partial),
        },
        EditCommand::SetCompCrossfade {
            clip,
            right_region: right,
            frames: SourceFrame(1),
        },
        EditCommand::SetCompCrossfade {
            clip,
            right_region: CompRegionId::new(0),
            frames: SourceFrame(0),
        },
        EditCommand::DuplicateClipLinked {
            clip,
            start: beat(-1),
        },
        EditCommand::MakeClipIndependent {
            clip: ClipId::new(0),
        },
    ] {
        assert!(c.execute(command).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(c.can_undo());
        assert!(c.can_redo());
    }
    assert!(c.redo());
    assert_eq!(c.snapshot().document.clip(clip).unwrap().gain(), 0.7);
}

#[test]
fn undo_and_replacement_never_reuse_take_set_lane_or_region_ids() {
    let (d, _, clip) = audio();
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::CreateTakeSet { clip }).unwrap();
    let first = c.snapshot().document.take_sets()[0].clone();
    assert!(c.undo());
    c.execute(EditCommand::CreateTakeSet { clip }).unwrap();
    let second = &c.snapshot().document.take_sets()[0];
    assert!(second.id().get() > first.id().get());
    assert!(second.lanes()[0].id().get() > first.lanes()[0].id().get());
    assert!(second.regions()[0].id().get() > first.regions()[0].id().get());
    assert!(!c.can_redo());
    let set = second.id();
    let left = second.regions()[0].id();
    c.execute(EditCommand::SplitCompRegion {
        take_set: set,
        region: left,
        at: SourceFrame(600),
    })
    .unwrap();
    let old = c.snapshot().document.take_set(set).unwrap().regions()[1].id();
    assert!(c.undo());
    c.execute(EditCommand::SplitCompRegion {
        take_set: set,
        region: left,
        at: SourceFrame(500),
    })
    .unwrap();
    let new = c.snapshot().document.take_set(set).unwrap().regions()[1].id();
    assert!(new.get() > old.get());
    assert!(!c.can_redo());
}

#[test]
fn undo_track_removal_restores_comp_references_and_local_fades_without_losing_any_media() {
    let (mut d, track, clip) = audio();
    let set = d.create_take_set(clip).unwrap();
    let left = d.take_set(set).unwrap().regions()[0].id();
    let right = d.split_comp_region(set, left, SourceFrame(600)).unwrap();
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    let linked = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    let other = d.create_audio_track("Autre piste".into()).unwrap();
    d.move_clip_to_track(linked, other, beat(4)).unwrap();
    let original = d.clone();
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::RemoveTrack { track }).unwrap();
    assert!(c.snapshot().document.take_set(set).is_some());
    assert_eq!(c.snapshot().document.assets(), original.assets());
    c.execute(EditCommand::RemoveTrack { track: other })
        .unwrap();
    let removed = c.snapshot().document.clone();
    assert!(removed.take_sets().is_empty());
    assert_eq!(removed.assets(), original.assets());
    assert!(c.undo());
    assert!(c.undo());
    content(&c.snapshot().document, &original);
    assert!(c.redo());
    assert!(c.redo());
    content(&c.snapshot().document, &removed);
}

#[test]
fn independent_copy_selection_and_fades_do_not_edit_the_original_or_its_linked_view() {
    let (mut d, _, clip) = audio();
    let set = d.create_take_set(clip).unwrap();
    let left = d.take_set(set).unwrap().regions()[0].id();
    let right = d.split_comp_region(set, left, SourceFrame(600)).unwrap();
    d.set_comp_crossfade(clip, right, SourceFrame(100)).unwrap();
    let linked = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    let original = d.clone();
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::MakeClipIndependent { clip: linked })
        .unwrap();
    let new_set = c
        .snapshot()
        .document
        .clip(linked)
        .unwrap()
        .take_set()
        .unwrap();
    let new_right = c.snapshot().document.take_set(new_set).unwrap().regions()[1].id();
    c.execute(EditCommand::SelectCompRegion {
        take_set: new_set,
        region: new_right,
        lane: None,
    })
    .unwrap();
    c.execute(EditCommand::SetCompCrossfade {
        clip: linked,
        right_region: new_right,
        frames: SourceFrame(50),
    })
    .unwrap();
    assert_eq!(c.snapshot().document.take_set(set), original.take_set(set));
    assert_eq!(c.snapshot().document.clip(clip), original.clip(clip));
    assert_eq!(c.snapshot().document.assets(), original.assets());
}

#[test]
fn adding_an_immutable_take_is_one_undo_step_and_restores_the_same_ids_on_redo() {
    let (mut d, _, clip) = audio();
    let set = d.create_take_set(clip).unwrap();
    let before = d.clone();
    let mut c = ProjectController::new(d).unwrap();
    c.execute(EditCommand::AddTakeLane {
        take_set: set,
        asset: media('b', 48000, 1200),
        name: "Deuxième".into(),
        source_offset: SourceFrame(0),
        source_length: SourceFrame(1200),
        destination_start: SourceFrame(0),
    })
    .unwrap();
    let after = c.snapshot().document.clone();
    assert_eq!(after.assets().len(), 2);
    assert_eq!(after.take_set(set).unwrap().lanes().len(), 2);
    assert!(c.undo());
    content(&c.snapshot().document, &before);
    assert!(c.redo());
    content(&c.snapshot().document, &after);
}

#[test]
fn command_registry_has_the_seven_comp_actions_and_describes_shared_and_local_scopes() {
    let mut ids = std::collections::HashSet::new();
    for item in COMMAND_REGISTRY {
        assert!(ids.insert(item.id));
    }
    for id in [
        "take.create",
        "take.add",
        "comp.split",
        "comp.select",
        "comp.crossfade",
        "clip.duplicateLinked",
        "clip.makeIndependent",
    ] {
        assert!(ids.contains(id));
    }
    assert!(
        COMMAND_REGISTRY
            .iter()
            .find(|c| c.id == "comp.select")
            .unwrap()
            .explanation
            .contains("copies liées")
    );
    assert!(
        COMMAND_REGISTRY
            .iter()
            .find(|c| c.id == "comp.crossfade")
            .unwrap()
            .explanation
            .contains("instance uniquement")
    );
}
