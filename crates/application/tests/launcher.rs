use studio_application::{EditCommand, ProjectController};
use studio_domain::{
    AssetId, ClipContext, ClipId, GroupRouting, MediaAsset, ProjectDocument, ProjectSnapshot,
    SceneId, SendTap, SynthParameters, TrackId,
};
use studio_realtime_contracts::{
    BeatTime, EffectProgram, LaunchQuantization, SourceFrame, TICKS_PER_BEAT,
};

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn fixture() -> (ProjectController, TrackId, ClipId, TrackId) {
    let mut d = ProjectDocument::new("Launcher transactions");
    let track = d.create_audio_track("Sample".into()).unwrap();
    let target = d.create_audio_track("Variation".into()).unwrap();
    let bus = d.create_bus_track("Reverb".into()).unwrap();
    d.create_track_group("Music".into(), vec![track, target], GroupRouting::Preserve)
        .unwrap();
    d.add_send(track, bus, 0.4, SendTap::PreFader).unwrap();
    d.add_effect(
        track,
        EffectProgram::Delay {
            time_ms: 137.0,
            feedback: 0.3,
            mix: 0.2,
        },
    )
    .unwrap();
    let hash = "a".repeat(64);
    let media = MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap();
    let clip = d.import_audio_to_track(track, media, beat(3)).unwrap();
    (ProjectController::new(d).unwrap(), track, clip, target)
}
fn transaction(c: &mut ProjectController, command: EditCommand) {
    let before = c.snapshot().clone();
    let encoded = serde_json::to_vec(&command).unwrap();
    c.execute(serde_json::from_slice(&encoded).unwrap())
        .unwrap();
    let after = c.snapshot().clone();
    assert_eq!(after.revision.0, before.revision.0 + 1);
    let decoded: ProjectSnapshot =
        serde_json::from_slice(&serde_json::to_vec(&after).unwrap()).unwrap();
    decoded.document.validate().unwrap();
    assert_eq!(decoded, after);
    assert!(c.undo());
    let mut expected = before.document;
    expected.retain_identifier_high_water(&after.document);
    assert_eq!(c.snapshot().document, expected);
    assert_eq!(c.snapshot().revision.0, after.revision.0 + 1);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after.document);
    assert_eq!(c.snapshot().revision.0, after.revision.0 + 2);
}

#[test]
fn all_scene_and_slot_commands_roundtrip_and_undo_without_touching_track_processing_or_routing() {
    let (mut c, track, clip, target) = fixture();
    let baseline = c.snapshot().document.clone();
    transaction(
        &mut c,
        EditCommand::CreateScene {
            name: "Verse".into(),
            quantization: LaunchQuantization::Bar,
        },
    );
    let scene = c.snapshot().document.scenes()[0].id();
    transaction(
        &mut c,
        EditCommand::SetSceneIdentity {
            scene,
            name: "Couplet".into(),
            quantization: LaunchQuantization::Quarter,
        },
    );
    transaction(&mut c, EditCommand::MoveClipToLauncher { clip, scene });
    let slot = c.snapshot().document.slot_at(track, scene).unwrap().id();
    transaction(
        &mut c,
        EditCommand::DuplicateClipToLauncher {
            clip,
            track: target,
            scene,
        },
    );
    let copied_slot = c.snapshot().document.slot_at(target, scene).unwrap().id();
    let copied = c
        .snapshot()
        .document
        .launcher_slot(copied_slot)
        .unwrap()
        .clip()
        .unwrap();
    transaction(
        &mut c,
        EditCommand::SetClipProperties {
            clip: copied,
            gain: 0.55,
            reverse: true,
        },
    );
    assert_eq!(c.snapshot().document.clip(clip).unwrap().gain(), 1.0);
    transaction(&mut c, EditCommand::ClearLauncherSlot { slot: copied_slot });
    transaction(
        &mut c,
        EditCommand::SetStopSlot {
            track: target,
            scene,
        },
    );
    let stop = c.snapshot().document.slot_at(target, scene).unwrap().id();
    transaction(&mut c, EditCommand::ClearLauncherSlot { slot: stop });
    transaction(
        &mut c,
        EditCommand::MoveLauncherClipToArrangement {
            slot,
            start: beat(9),
        },
    );
    assert_eq!(
        c.snapshot().document.placement(clip).unwrap().start(),
        beat(9)
    );
    transaction(&mut c, EditCommand::RemoveScene { scene });
    let final_doc = &c.snapshot().document;
    assert_eq!(final_doc.tracks(), baseline.tracks());
    assert_eq!(final_doc.devices(), baseline.devices());
    assert_eq!(final_doc.routing(), baseline.routing());
    assert_eq!(final_doc.track_groups(), baseline.track_groups());
    assert_eq!(final_doc.assets(), baseline.assets());
}

#[test]
fn refused_launcher_command_preserves_redo_and_revision_and_undo_never_reuses_scene_or_slot_ids() {
    let (mut c, track, clip, _) = fixture();
    c.execute(EditCommand::CreateScene {
        name: "First".into(),
        quantization: LaunchQuantization::Bar,
    })
    .unwrap();
    let first = c.snapshot().document.scenes()[0].id();
    assert!(c.undo());
    let before = c.snapshot().clone();
    assert!(
        c.execute(EditCommand::CreateScene {
            name: " ".into(),
            quantization: LaunchQuantization::Bar
        })
        .is_err()
    );
    assert!(
        c.execute(EditCommand::MoveClipToLauncher { clip, scene: first })
            .is_err()
    );
    assert_eq!(c.snapshot(), &before);
    assert!(c.can_redo());
    c.execute(EditCommand::CreateScene {
        name: "Second".into(),
        quantization: LaunchQuantization::Bar,
    })
    .unwrap();
    let scene = c.snapshot().document.scenes()[0].id();
    assert!(scene.get() > first.get());
    assert!(!c.can_redo());
    c.execute(EditCommand::MoveClipToLauncher { clip, scene })
        .unwrap();
    let first_slot = c.snapshot().document.slot_at(track, scene).unwrap().id();
    assert!(c.undo());
    c.execute(EditCommand::MoveClipToLauncher { clip, scene })
        .unwrap();
    let slot = c.snapshot().document.slot_at(track, scene).unwrap().id();
    assert!(slot.get() > first_slot.get());
    c.execute(EditCommand::SetSceneIdentity {
        scene,
        name: "After".into(),
        quantization: LaunchQuantization::Immediate,
    })
    .unwrap();
    assert!(c.undo());
    let before = c.snapshot().clone();
    for command in [
        EditCommand::SetStopSlot { track, scene },
        EditCommand::DuplicateClipToLauncher { clip, track, scene },
        EditCommand::RemoveScene {
            scene: SceneId::new(0),
        },
        EditCommand::MoveClipToTrack {
            clip,
            track,
            start: beat(1),
        },
    ] {
        assert!(c.execute(command).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(c.can_redo());
    }
}

#[test]
fn scene_removal_and_track_removal_restore_launcher_notes_as_one_transaction_and_preserve_devices()
{
    let mut d = ProjectDocument::new("Compose");
    let track = d
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let arranged = d.add_note_clip(track, beat(4), beat(4)).unwrap();
    let launched = d.add_note_clip(track, beat(0), beat(4)).unwrap();
    d.add_note(launched, 64, 91, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    let scene = d
        .create_scene("Play".into(), LaunchQuantization::Bar)
        .unwrap();
    let stop_scene = d
        .create_scene("Silence".into(), LaunchQuantization::Bar)
        .unwrap();
    d.move_clip_to_launcher(launched, scene).unwrap();
    d.set_stop_slot(track, stop_scene).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    transaction(&mut c, EditCommand::DuplicateTrack { track });
    let copied_track = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .find(|t| t.id() != track)
        .unwrap()
        .id();
    let copied = c
        .snapshot()
        .document
        .slot_at(copied_track, scene)
        .unwrap()
        .clip()
        .unwrap();
    assert_ne!(
        c.snapshot().document.pattern_for_clip(copied).unwrap().id(),
        c.snapshot()
            .document
            .pattern_for_clip(launched)
            .unwrap()
            .id()
    );
    assert_ne!(
        c.snapshot()
            .document
            .pattern_for_clip(copied)
            .unwrap()
            .notes()[0]
            .id(),
        c.snapshot()
            .document
            .pattern_for_clip(launched)
            .unwrap()
            .notes()[0]
            .id()
    );
    let baseline = c.snapshot().document.clone();
    transaction(&mut c, EditCommand::RemoveScene { scene });
    assert!(c.snapshot().document.clip(launched).is_none());
    assert!(c.snapshot().document.clip(copied).is_none());
    assert!(c.snapshot().document.clip(arranged).is_some());
    assert_eq!(c.snapshot().document.devices(), baseline.devices());
    assert_eq!(c.snapshot().document.tracks(), baseline.tracks());
    assert!(c.undo());
    let restored = c.snapshot().document.clone();
    transaction(&mut c, EditCommand::RemoveTrack { track });
    assert!(c.snapshot().document.clip(launched).is_none());
    assert!(c.snapshot().document.clip(arranged).is_none());
    assert!(c.snapshot().document.clip(copied).is_some());
    assert!(
        c.snapshot()
            .document
            .launcher_slots()
            .iter()
            .all(|s| s.track() != track)
    );
    assert!(c.undo());
    assert_eq!(c.snapshot().document, restored);
    assert_eq!(
        c.snapshot()
            .document
            .clip_context(launched)
            .unwrap()
            .track(),
        track
    );
}

#[test]
fn durable_launcher_schema_rejects_unknown_slot_fields_and_duplicate_context_ownership() {
    let (mut c, track, clip, _) = fixture();
    c.execute(EditCommand::CreateScene {
        name: "Play".into(),
        quantization: LaunchQuantization::Bar,
    })
    .unwrap();
    let scene = c.snapshot().document.scenes()[0].id();
    c.execute(EditCommand::MoveClipToLauncher { clip, scene })
        .unwrap();
    let mut value = serde_json::to_value(c.snapshot()).unwrap();
    value["document"]["launcher_slots"][0]["active"] = true.into();
    assert!(serde_json::from_value::<ProjectSnapshot>(value).is_err());
    let mut value = serde_json::to_value(c.snapshot()).unwrap();
    value["document"]["placements"] =
        serde_json::json!([{ "clip": clip, "track": track, "start": BeatTime::ZERO }]);
    let invalid: ProjectSnapshot = serde_json::from_value(value).unwrap();
    assert!(invalid.document.validate().is_err());
    assert_eq!(
        c.snapshot().document.clip_context(clip),
        Some(ClipContext::Launcher {
            track,
            scene,
            slot: c.snapshot().document.slot_at(track, scene).unwrap().id()
        })
    );
}
