use super::*;
use studio_domain::{
    AssetId, AutomationInterpolation, AutomationPointInput, EffectControlParameter,
    MAX_PERFORMANCE_REGIONS, ParameterAddress, PerformanceRegionInput, TrackControlParameter,
};
use studio_realtime_contracts::TICKS_PER_BEAT;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}

fn media(tag: char, channels: u16) -> MediaAsset {
    let hash = tag.to_string().repeat(64);
    MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        48_000,
        channels,
        SourceFrame(48_000),
    )
    .unwrap()
}

fn setup() -> (ProjectDocument, TrackId, ClipId, ClipId, SceneId) {
    let mut d = ProjectDocument::new("Studio");
    let clip = d
        .import_audio(media('a', 1), "Audio".into(), beat(0))
        .unwrap();
    let track = d.placement(clip).unwrap().track();
    let scene = d
        .create_scene("Intro".into(), LaunchQuantization::Bar)
        .unwrap();
    let slot = d.duplicate_clip_to_launcher(clip, track, scene).unwrap();
    let launch = d.launcher_slot(slot).unwrap().clip().unwrap();
    (d, track, clip, launch, scene)
}

fn region(track: TrackId, clip: Option<ClipId>, start: i64, end: i64) -> PerformanceRegionInput {
    PerformanceRegionInput {
        track,
        clip,
        start: beat(start),
        end: beat(end),
        phase: BeatTime::ZERO,
        enabled: true,
    }
}

fn rejected(c: &mut ProjectController, command: EditCommand) {
    let before = c.snapshot().clone();
    let history = (c.can_undo(), c.can_redo());
    c.execute(command).unwrap_err();
    assert_eq!(&before, c.snapshot());
    assert_eq!(history, (c.can_undo(), c.can_redo()));
}

#[test]
fn one_take_covers_two_tracks_stop_and_resume_without_replacing_placements() {
    let (mut d, track, _, launch, scene) = setup();
    let synth = d
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let notes = d.add_note_clip(synth, beat(0), beat(2)).unwrap();
    d.move_clip_to_launcher(notes, scene).unwrap();
    let original = d.clone();
    let mut c = ProjectController::new(d).unwrap();
    let mut music = region(track, Some(launch), 0, 3);
    music.phase = BeatTime::from_ticks(3 * TICKS_PER_BEAT + 1);
    let regions = vec![
        region(track, None, 3, 5), // stop, then arrangement after beat 5
        music,
        region(synth, Some(notes), 1, 8),
    ];
    let command = EditCommand::CommitPerformance {
        regions: regions.clone(),
    };
    let encoded = serde_json::to_string(&command).unwrap();
    c.execute(serde_json::from_str(&encoded).unwrap()).unwrap();
    let committed = c.snapshot().document.clone();
    assert_eq!(c.snapshot().revision.0, 1);
    assert_eq!(committed.placements(), original.placements());
    assert_eq!(committed.clips(), original.clips());
    assert_eq!(committed.end(), beat(8));
    let take = committed.performance_regions();
    assert!(take.iter().map(|r| r.input()).eq(regions));
    assert_ne!(take[0].id(), take[1].id());
    assert!(c.undo());
    assert!(!c.can_undo());
    assert!(c.snapshot().document.performance_regions().is_empty());
    assert!(c.redo());
    assert_eq!(c.snapshot().document, committed);

    let id = take[1].id();
    music.start = beat(5);
    music.end = beat(9);
    c.execute(EditCommand::EditPerformance {
        id,
        region: Some(music),
    })
    .unwrap();
    assert_eq!(c.snapshot().document.performance_regions()[1].id(), id);
    assert_eq!(c.snapshot().document.end(), beat(9));
    c.execute(EditCommand::SetPerformanceEnabled { enabled: false })
        .unwrap();
    assert_eq!(c.snapshot().document.end(), original.end());
    assert!(
        c.snapshot()
            .document
            .performance_regions()
            .iter()
            .all(|r| !r.enabled())
    );
    c.execute(EditCommand::EditPerformance { id, region: None })
        .unwrap();
    assert_eq!(c.snapshot().document.performance_regions().len(), 2);
    assert!(c.snapshot().document.clip(launch).is_some());
    assert!(c.undo());
    assert!(c.undo());
    assert_eq!(
        c.snapshot().document.performance_regions()[1].input(),
        music
    );
}

#[test]
fn invalid_takes_leave_ids_history_and_required_sources_intact() {
    let (mut d, track, clip, launch, scene) = setup();
    let slot = d.slot_at(track, scene).unwrap().id();
    let other = d.create_audio_track("Autre".into()).unwrap();
    let bus = d.create_bus_track("Bus".into()).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    let stop = region(track, None, 0, 1);
    let mut valid = region(track, Some(launch), 1, 3);
    valid.enabled = false;
    for invalid in [
        region(track, Some(launch), 0, 1),
        region(other, Some(launch), 1, 3),
        region(track, Some(clip), 1, 3),
        region(track, Some(ClipId::new(99)), 1, 3),
        region(bus, None, 1, 2),
        region(track, None, -1, 1),
        region(track, None, 1, 1),
        region(track, None, 1, 7201),
        PerformanceRegionInput {
            phase: beat(-1),
            ..valid
        },
        PerformanceRegionInput {
            clip: None,
            phase: beat(1),
            ..valid
        },
    ] {
        rejected(
            &mut c,
            EditCommand::CommitPerformance {
                regions: vec![stop, invalid],
            },
        );
    }
    rejected(&mut c, EditCommand::CommitPerformance { regions: vec![] });
    rejected(
        &mut c,
        EditCommand::CommitPerformance {
            regions: vec![stop; MAX_PERFORMANCE_REGIONS + 1],
        },
    );
    c.execute(EditCommand::CommitPerformance {
        regions: vec![valid, stop],
    })
    .unwrap();
    let id = c.snapshot().document.performance_regions()[0].id();
    for command in [
        EditCommand::EditPerformance {
            id,
            region: Some(stop),
        },
        EditCommand::CommitPerformance {
            regions: vec![valid],
        },
        EditCommand::RemoveScene { scene },
        EditCommand::ClearLauncherSlot { slot },
        EditCommand::MoveLauncherClipToArrangement {
            slot,
            start: beat(4),
        },
        EditCommand::MoveClipToTrack {
            clip: launch,
            track: other,
            start: beat(0),
        },
        EditCommand::RemoveTrack { track },
    ] {
        rejected(&mut c, command);
    }
    c.execute(EditCommand::EditPerformance { id, region: None })
        .unwrap();
    c.execute(EditCommand::ClearLauncherSlot { slot }).unwrap();
}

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

fn automate(address: ParameterAddress, value: f32) -> EditCommand {
    EditCommand::SetAutomation {
        address,
        enabled: true,
        interpolation: AutomationInterpolation::Linear,
        points: vec![AutomationPointInput {
            id: None,
            position: beat(0),
            value,
        }],
    }
}

#[test]
fn freeze_protects_sources_and_inserts_but_keeps_live_mix_and_reversible_history() {
    let (mut d, track, clip, launch, _) = setup();
    let device = d.add_effect(track, compressor()).unwrap();
    let bus = d.create_bus_track("Bus".into()).unwrap();
    let other = d.create_audio_track("Autre".into()).unwrap();
    d.commit_performance(vec![region(track, Some(launch), 0, 2)])
        .unwrap();
    let original = d.clone();
    let mut c = ProjectController::new(d).unwrap();
    let freeze = EditCommand::FreezeTrack {
        track,
        asset: media('b', 2),
    };
    c.execute(freeze.clone()).unwrap();
    let frozen = c.snapshot().document.clone();
    let asset = frozen.frozen_track(track).unwrap().asset();
    assert_ne!(asset.get(), 0);
    assert_eq!(frozen.asset(asset).unwrap().channels(), 2);
    assert_eq!(frozen.clips(), original.clips());
    assert_eq!(frozen.devices(), original.devices());
    assert!(c.undo());
    assert!(c.snapshot().document.frozen_tracks().is_empty());
    assert!(c.redo());
    assert_eq!(c.snapshot().document, frozen);
    for command in [
        freeze.clone(),
        EditCommand::ImportAudio {
            asset: media('b', 1),
            name: "Conflit".into(),
            start: beat(0),
        },
        EditCommand::MoveClip {
            clip,
            start: beat(1),
        },
        EditCommand::SetClipProperties {
            clip: launch,
            gain: 0.5,
            reverse: false,
        },
        EditCommand::SetPerformanceEnabled { enabled: false },
        EditCommand::RemoveEffect { track, device },
        EditCommand::SetEffect {
            device,
            program: compressor(),
            bypassed: true,
        },
        EditCommand::SetTempo { milli_bpm: 100_000 },
        EditCommand::SetSidechain {
            device,
            source: Some(other),
            gain: 1.0,
            tap: SendTap::PreFader,
        },
        automate(
            ParameterAddress::ClipControl {
                track,
                clip,
                parameter: TrackControlParameter::Gain,
            },
            0.75,
        ),
        automate(
            ParameterAddress::EffectControl {
                track,
                device,
                parameter: EffectControlParameter::ThresholdDb,
            },
            -14.0,
        ),
    ] {
        rejected(&mut c, command);
    }
    for command in [
        EditCommand::SetTrackMix {
            track,
            gain: 0.3,
            pan: -0.75,
            muted: true,
        },
        EditCommand::SetTrackSolo { track, solo: true },
        EditCommand::SetTrackOutput {
            track,
            bus: Some(bus),
        },
        automate(
            ParameterAddress::TrackControl {
                track,
                parameter: TrackControlParameter::Pan,
            },
            0.8,
        ),
        EditCommand::AddEffect {
            track: other,
            program: compressor(),
        },
    ] {
        c.execute(command).unwrap();
    }
    c.execute(EditCommand::UnfreezeTrack { track }).unwrap();
    assert!(c.snapshot().document.asset(asset).is_some());
    assert!(c.undo());
    assert_eq!(
        c.snapshot().document.frozen_track(track).unwrap().asset(),
        asset
    );
    assert!(c.redo());
    c.execute(freeze).unwrap();
    assert_eq!(c.snapshot().document.assets(), frozen.assets());
    c.execute(EditCommand::UnfreezeTrack { track }).unwrap();
    c.execute(EditCommand::MoveClip {
        clip,
        start: beat(1),
    })
    .unwrap();
    c.execute(EditCommand::RemoveEffect { track, device })
        .unwrap();
}

#[test]
fn external_detector_empty_bus_mono_and_conflicting_metadata_refuse_freeze() {
    let (mut d, track, _, _, _) = setup();
    let other = d.create_audio_track("Vide".into()).unwrap();
    let bus = d.create_bus_track("Bus".into()).unwrap();
    let device = d.add_effect(track, compressor()).unwrap();
    assert!(d.validate_freeze(other).is_err());
    assert!(d.validate_freeze(bus).is_err());
    let mut c = ProjectController::new(d).unwrap();
    rejected(&mut c, EditCommand::UnfreezeTrack { track });
    for asset in [media('b', 1), media('a', 2)] {
        rejected(&mut c, EditCommand::FreezeTrack { track, asset });
    }
    c.execute(EditCommand::SetSidechain {
        device,
        source: Some(other),
        gain: 1.0,
        tap: SendTap::PostFader,
    })
    .unwrap();
    assert!(c.snapshot().document.validate_freeze(track).is_err());
    rejected(
        &mut c,
        EditCommand::FreezeTrack {
            track,
            asset: media('b', 2),
        },
    );
}

#[test]
fn instrument_freeze_protects_the_shared_pattern_even_on_another_track() {
    let mut d = ProjectDocument::new("Liens");
    let clip = d
        .create_instrument_clip("Piano".into(), beat(0), beat(2), SynthParameters::default())
        .unwrap();
    let track = d.placement(clip).unwrap().track();
    let other = d
        .create_instrument_track("Autre".into(), SynthParameters::default())
        .unwrap();
    let linked = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    d.move_clip_to_track(linked, other, beat(0)).unwrap();
    let scene = d
        .create_scene("Intro".into(), LaunchQuantization::Bar)
        .unwrap();
    d.move_clip_to_launcher(clip, scene).unwrap();
    d.commit_performance(vec![region(track, Some(clip), 0, 2)])
        .unwrap();
    d.freeze_track(track, media('a', 2)).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    let edit = EditCommand::AddNote {
        clip: linked,
        key: 63,
        velocity: 113,
        start: beat(0),
        length: beat(1),
    };
    rejected(&mut c, edit.clone());
    c.execute(EditCommand::MakeClipIndependent { clip: linked })
        .unwrap();
    c.execute(edit).unwrap();
    assert!(
        c.snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .notes()
            .is_empty()
    );
}

#[test]
fn duplicating_a_frozen_track_copies_the_take_with_fresh_launcher_references() {
    let (mut d, track, _, launch, scene) = setup();
    d.commit_performance(vec![
        region(track, Some(launch), 0, 1),
        region(track, None, 1, 2),
    ])
    .unwrap();
    d.freeze_track(track, media('b', 2)).unwrap();
    let copy = d.duplicate_track(track).unwrap();
    assert!(d.frozen_track(copy).is_none());
    let copied_clip = d.slot_at(copy, scene).unwrap().clip().unwrap();
    assert_ne!(copied_clip, launch);
    let regions = d.performance_regions();
    assert_ne!(regions[0].id(), regions[2].id());
    assert_eq!(regions[2].input(), region(copy, Some(copied_clip), 0, 1));
    assert_eq!(regions[3].input(), region(copy, None, 1, 2));
}

#[test]
fn durable_schema_requires_explicit_silence_unique_ids_and_a_stereo_freeze() {
    let (mut d, track, clip, launch, _) = setup();
    d.commit_performance(vec![
        region(track, Some(launch), 0, 1),
        region(track, None, 1, 2),
    ])
    .unwrap();
    d.freeze_track(track, media('b', 2)).unwrap();
    let value = serde_json::to_value(&d).unwrap();
    assert_eq!(
        serde_json::from_value::<ProjectDocument>(value.clone()).unwrap(),
        d
    );
    let mut missing = value.clone();
    missing["performance_regions"][1]
        .as_object_mut()
        .unwrap()
        .remove("clip");
    assert!(serde_json::from_value::<ProjectDocument>(missing).is_err());
    let mut missing = value.clone();
    missing.as_object_mut().unwrap().remove("frozen_tracks");
    assert!(serde_json::from_value::<ProjectDocument>(missing).is_err());
    for (key, field, invalid) in [
        ("performance_regions", "id", track.get()),
        ("performance_regions", "clip", clip.get()),
        (
            "frozen_tracks",
            "asset",
            d.clip(clip).unwrap().asset().unwrap().get(),
        ),
        ("frozen_tracks", "track", 0),
    ] {
        let mut bad = value.clone();
        bad[key][0][field] = invalid.into();
        let corrupt: ProjectDocument = serde_json::from_value(bad).unwrap();
        assert!(corrupt.validate().is_err());
    }
    let missing_edit = serde_json::json!({"EditPerformance": {"id": 13}});
    assert!(serde_json::from_value::<EditCommand>(missing_edit).is_err());
}
