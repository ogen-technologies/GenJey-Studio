use studio_application::{AudioImportItem, EditCommand, ProjectController};
use studio_domain::{
    AssetId, ClipId, MediaAsset, ProjectDocument, ProjectSnapshot, SynthParameters,
};
use studio_realtime_contracts::{BeatTime, SourceFrame, TICKS_PER_BEAT};
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn asset() -> MediaAsset {
    let h = "a".repeat(64);
    MediaAsset::new(
        AssetId::new(0),
        h.clone(),
        format!("media/{h}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap()
}
fn apply(c: &mut ProjectController, command: EditCommand) {
    let before = c.snapshot().clone();
    let json = serde_json::to_vec(&command).unwrap();
    c.execute(serde_json::from_slice(&json).unwrap()).unwrap();
    let after = c.snapshot().clone();
    assert_eq!(after.revision.0, before.revision.0 + 1);
    assert!(c.undo());
    let mut expected = before.document;
    expected.retain_identifier_high_water(&after.document);
    assert_eq!(&c.snapshot().document, &expected);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after.document);
    assert_eq!(c.snapshot().revision.0, before.revision.0 + 3);
}
#[test]
fn batch_names_survive_target_track_and_each_instance_edit_is_independent() {
    let mut d = ProjectDocument::new("Clip edits");
    let t = d.create_audio_track("Piste commune".into()).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    apply(
        &mut c,
        EditCommand::ImportAudioBatch {
            items: vec![
                AudioImportItem {
                    asset: asset(),
                    name: "Été <&>".into(),
                },
                AudioImportItem {
                    asset: asset(),
                    name: "Second".into(),
                },
            ],
            track: Some(t),
            start: beat(0),
        },
    );
    let first = c.snapshot().document.clips()[0].id();
    let second = c.snapshot().document.clips()[1].id();
    assert_eq!(
        c.snapshot().document.clip(first).unwrap().name(),
        Some("Été <&>")
    );
    assert_eq!(
        c.snapshot().document.clip(second).unwrap().name(),
        Some("Second")
    );
    apply(
        &mut c,
        EditCommand::DuplicateClip {
            clip: first,
            start: beat(5),
        },
    );
    let copy = c.snapshot().document.clips().last().unwrap().id();
    apply(
        &mut c,
        EditCommand::SetClipName {
            clip: copy,
            name: Some("Copie indépendante".into()),
        },
    );
    assert_eq!(
        c.snapshot().document.clip(first).unwrap().name(),
        Some("Été <&>")
    );
    assert_eq!(
        c.snapshot().document.track(t).unwrap().name(),
        "Piste commune"
    );
    apply(
        &mut c,
        EditCommand::SplitClip {
            clip: copy,
            at: beat(1),
        },
    );
    assert_eq!(
        c.snapshot().document.clips().last().unwrap().name(),
        Some("Copie indépendante")
    );
    let assets = c.snapshot().document.assets().to_vec();
    let tracks = c.snapshot().document.tracks().to_vec();
    let devices = c.snapshot().document.devices().to_vec();
    let routing = c.snapshot().document.routing().clone();
    apply(&mut c, EditCommand::RemoveClip { clip: second });
    let d = &c.snapshot().document;
    assert!(d.clip(second).is_none());
    assert_eq!(d.assets(), assets);
    assert_eq!(d.tracks(), tracks);
    assert_eq!(d.devices(), devices);
    assert_eq!(d.routing(), &routing);
    d.validate().unwrap();
}
#[test]
fn note_name_is_local_and_removal_prunes_only_unreferenced_content_in_both_contexts() {
    let mut d = ProjectDocument::new("Notes");
    let clip = d
        .create_instrument_clip(
            "Pattern source".into(),
            beat(0),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    d.add_note(clip, 60, 100, beat(0), beat(1)).unwrap();
    let source = d.clone();
    let mut c = ProjectController::new(d).unwrap();
    apply(
        &mut c,
        EditCommand::SetClipName {
            clip,
            name: Some("Nom local".into()),
        },
    );
    assert_eq!(c.snapshot().document.patterns(), source.patterns());
    assert_eq!(c.snapshot().document.devices(), source.devices());
    assert_eq!(c.snapshot().document.tracks(), source.tracks());
    apply(&mut c, EditCommand::SetClipName { clip, name: None });
    assert!(c.snapshot().document.clip(clip).unwrap().name().is_none());
    c.execute(EditCommand::CreateScene {
        name: "Scène".into(),
        quantization: studio_realtime_contracts::LaunchQuantization::Immediate,
    })
    .unwrap();
    let scene = c.snapshot().document.scenes().last().unwrap().id();
    c.execute(EditCommand::MoveClipToLauncher { clip, scene })
        .unwrap();
    apply(&mut c, EditCommand::RemoveClip { clip });
    assert!(c.snapshot().document.launcher_slots().is_empty());
    assert!(c.snapshot().document.patterns().is_empty());
    assert_eq!(c.snapshot().document.tracks(), source.tracks());
    assert_eq!(c.snapshot().document.devices(), source.devices());
}
#[test]
fn comp_removal_preserves_shared_takes_and_all_original_assets() {
    let mut d = ProjectDocument::new("Comp");
    let clip = d.import_audio(asset(), "Voix".into(), beat(0)).unwrap();
    d.create_take_set(clip).unwrap();
    let copy = d.duplicate_clip_linked(clip, beat(4)).unwrap();
    let set = d.clip(clip).unwrap().take_set().unwrap();
    let assets = d.assets().to_vec();
    let mut c = ProjectController::new(d).unwrap();
    apply(&mut c, EditCommand::RemoveClip { clip });
    assert!(c.snapshot().document.take_set(set).is_some());
    assert_eq!(
        c.snapshot().document.clip(copy).unwrap().take_set(),
        Some(set)
    );
    apply(&mut c, EditCommand::RemoveClip { clip: copy });
    assert!(c.snapshot().document.take_sets().is_empty());
    assert_eq!(c.snapshot().document.assets(), assets);
}
#[test]
fn invalid_labels_and_missing_clip_preserve_snapshot_and_history() {
    let mut d = ProjectDocument::new("Strict");
    let clip = d.import_audio(asset(), "Original".into(), beat(0)).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    for name in [
        "".into(),
        "   ".into(),
        "x\ny".into(),
        "a".repeat(513),
        "é".repeat(257),
    ] {
        let before = c.snapshot().clone();
        assert!(
            c.execute(EditCommand::SetClipName {
                clip,
                name: Some(name)
            })
            .is_err()
        );
        assert_eq!(c.snapshot(), &before);
        assert!(!c.can_undo());
    }
    let before = c.snapshot().clone();
    assert!(
        c.execute(EditCommand::RemoveClip {
            clip: ClipId::new(u64::MAX)
        })
        .is_err()
    );
    assert_eq!(c.snapshot(), &before);
    let mut json = serde_json::to_value(c.snapshot()).unwrap();
    json["document"]["clips"][0]
        .as_object_mut()
        .unwrap()
        .remove("name");
    assert!(serde_json::from_value::<ProjectSnapshot>(json).is_err());
}
