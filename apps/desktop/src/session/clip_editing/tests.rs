use super::*;
use studio_project_worker::{JobContext, WorkerServices};
struct FailedIo;
impl WorkerServices for FailedIo {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        Err("controlled I/O failure".into())
    }
}
fn fixture() -> (Session, String, String) {
    let mut s = Session::new(
        "clip-editing-test".into(),
        ProjectWorker::with_services(FailedIo),
    );
    for name in ["Original", "Other"] {
        s.controller
            .execute(EditCommand::CreateInstrumentClip {
                name: name.into(),
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
                params: studio_domain::SynthParameters::default(),
            })
            .unwrap();
    }
    let a = s.controller.snapshot().document.clips()[0]
        .id()
        .get()
        .to_string();
    let b = s.controller.snapshot().document.clips()[1]
        .id()
        .get()
        .to_string();
    (s, a, b)
}
fn scope(s: &Session, clip: &str) -> serde_json::Value {
    serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"clip":clip})
}
#[test]
fn scoped_rename_targets_captured_clip_and_stale_actions_never_retarget() {
    let (mut s, a, b) = fixture();
    s.dispatch("select", &b, 0., 0.).unwrap();
    let mut p = scope(&s, &a);
    p["name"] = serde_json::json!("Captured source");
    s.dispatch("clip.rename", &p.to_string(), 0., 0.).unwrap();
    assert_eq!(s.selected, b);
    assert_eq!(
        s.controller.snapshot().document.clips()[0].name(),
        Some("Captured source")
    );
    let before = s.controller.snapshot().clone();
    for command in [
        "clip.rename",
        "clip.remove",
        "clip.splitScoped",
        "clip.duplicateScoped",
        "clip.isolateScoped",
        "clip.duplicateLinkedScoped",
        "clip.makeIndependentScoped",
    ] {
        assert!(s.dispatch(command, &p.to_string(), 0., 0.).is_err());
        assert_eq!(s.controller.snapshot(), &before);
        assert_eq!(s.selected, b);
    }
    let mut wrong = scope(&s, &a);
    wrong["session"] = serde_json::json!("obsolete");
    assert!(
        s.dispatch("clip.remove", &wrong.to_string(), 0., 0.)
            .is_err()
    );
    let mut unknown = scope(&s, &a);
    unknown["unexpected"] = serde_json::json!(true);
    assert!(
        s.dispatch("clip.remove", &unknown.to_string(), 0., 0.)
            .is_err()
    );
    assert_eq!(s.controller.snapshot(), &before);
}

#[test]
fn linked_note_commands_use_the_captured_instance_and_detach_without_changing_music() {
    let (mut s, a, b) = fixture();
    let original = ClipId::new(a.parse().unwrap());
    s.controller
        .execute(EditCommand::AddNote {
            clip: original,
            key: 60,
            velocity: 91,
            start: BeatTime::from_ticks(137),
            length: BeatTime::from_ticks(TICKS_PER_BEAT + 421),
        })
        .unwrap();
    let notes = s
        .controller
        .snapshot()
        .document
        .pattern_for_clip(original)
        .unwrap()
        .clone();
    s.dispatch("select", &b, 0., 0.).unwrap();
    let captured = scope(&s, &a);
    s.dispatch("clip.duplicateLinkedScoped", &captured.to_string(), 0., 0.)
        .unwrap();
    let copy = ClipId::new(s.selected.parse().unwrap());
    assert_ne!(copy, original);
    let d = &s.controller.snapshot().document;
    assert_eq!(d.pattern_for_clip(copy), Some(&notes));
    assert_eq!(
        d.placement(copy).unwrap().track(),
        d.placement(original).unwrap().track()
    );
    assert_eq!(
        d.placement(copy).unwrap().start().ticks(),
        4 * TICKS_PER_BEAT
    );
    let stale = scope(&s, &copy.get().to_string());
    s.controller
        .execute(EditCommand::SetClipName {
            clip: original,
            name: Some("Nom local".into()),
        })
        .unwrap();
    let before = s.controller.snapshot().clone();
    assert!(
        s.dispatch("clip.makeIndependentScoped", &stale.to_string(), 0., 0.)
            .is_err()
    );
    assert_eq!(s.controller.snapshot(), &before);
    let captured = scope(&s, &copy.get().to_string());
    s.dispatch("select", &b, 0., 0.).unwrap();
    s.dispatch("clip.makeIndependentScoped", &captured.to_string(), 0., 0.)
        .unwrap();
    assert_eq!(s.selected, b);
    let d = &s.controller.snapshot().document;
    let detached = d.pattern_for_clip(copy).unwrap();
    assert_ne!(detached.id(), notes.id());
    assert_ne!(detached.notes()[0].id(), notes.notes()[0].id());
    assert_eq!(detached.notes()[0].start(), notes.notes()[0].start());
    assert_eq!(detached.notes()[0].length(), notes.notes()[0].length());
    assert_eq!(d.pattern_for_clip(original), Some(&notes));
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    assert_eq!(
        s.controller.snapshot().document.pattern_for_clip(copy),
        Some(&notes)
    );
}
#[test]
fn removal_clears_only_missing_selection_keeps_track_and_undo_restores_identity() {
    let (mut s, a, b) = fixture();
    s.dispatch("select", &a, 0., 0.).unwrap();
    let track = s.selected_track.clone();
    let old = s.controller.snapshot().document.clone();
    let p = scope(&s, &a);
    s.dispatch("clip.remove", &p.to_string(), 0., 0.).unwrap();
    assert!(s.selected.is_empty());
    assert_eq!(s.selected_track, track);
    assert_eq!(s.controller.snapshot().document.clips().len(), 1);
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    assert_eq!(s.controller.snapshot().document, old);
    assert!(s.selected.is_empty());
    assert_eq!(s.selected_track, track);
    s.dispatch("select", &b, 0., 0.).unwrap();
    let p = scope(&s, &a);
    s.dispatch("clip.remove", &p.to_string(), 0., 0.).unwrap();
    assert_eq!(s.selected, b);
}

#[test]
fn isolating_an_unselected_launcher_clip_keeps_context_and_selects_that_exact_instance() {
    use studio_domain::{AssetId, MediaAsset};
    use studio_realtime_contracts::{LaunchQuantization, SourceFrame};
    let (mut s, other, _) = fixture();
    let h = "a".repeat(64);
    let asset = MediaAsset::new(
        AssetId::new(0),
        h.clone(),
        format!("media/{h}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap();
    s.controller
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Launcher sample".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let clip = s
        .controller
        .snapshot()
        .document
        .clips()
        .last()
        .unwrap()
        .id();
    s.controller
        .execute(EditCommand::CreateScene {
            name: "Scene".into(),
            quantization: LaunchQuantization::Immediate,
        })
        .unwrap();
    let scene = s.controller.snapshot().document.scenes()[0].id();
    s.controller
        .execute(EditCommand::MoveClipToLauncher { clip, scene })
        .unwrap();
    s.dispatch("select", &other, 0., 0.).unwrap();
    let p = scope(&s, &clip.get().to_string());
    s.dispatch("clip.isolateScoped", &p.to_string(), 0., 0.)
        .unwrap();
    assert_eq!(s.selected, clip.get().to_string());
    assert!(
        matches!(s.controller.snapshot().document.clip_context(clip),Some(studio_domain::ClipContext::Launcher{scene:actual,..}) if actual==scene)
    );
}

#[test]
fn multiple_selection_is_revision_and_primary_scoped_and_keeps_midi_copies_independent() {
    let (mut s, a, b) = fixture();
    s.dispatch("select", &b, 0., 0.).unwrap();
    let p = serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"ids":[b,a],"operation":"duplicate","delta":0.0});
    let before = s.controller.snapshot().clone();
    for (key, bad) in [
        ("ids", serde_json::json!([a])),
        ("ids", serde_json::json!([a, b, b])),
        ("session", serde_json::json!("old")),
        ("revision", serde_json::json!("old")),
        ("ids", serde_json::json!([a, b, "999999"])),
        ("extra", serde_json::json!(true)),
    ] {
        let mut invalid = p.clone();
        invalid[key] = bad;
        assert!(
            s.dispatch("clip.group", &invalid.to_string(), 0., 0.)
                .is_err()
        );
        assert_eq!(&before, s.controller.snapshot());
    }
    s.dispatch("clip.group", &p.to_string(), 0., 0.).unwrap();
    let d = &s.controller.snapshot().document;
    assert_eq!(d.clips().len(), 4);
    assert_eq!(d.patterns().len(), 4);
    assert_eq!(s.selected, d.clips()[2].id().get().to_string());
    assert!(s.dispatch("clip.group", &p.to_string(), 0., 0.).is_err());
    assert_eq!(s.controller.snapshot().revision.0, before.revision.0 + 1);
    let mut expected = before.document;
    expected.retain_identifier_high_water(&s.controller.snapshot().document);
    assert!(s.controller.undo());
    assert_eq!(s.controller.snapshot().document, expected);
}

#[test]
fn clipboard_survives_cut_and_pastes_two_independent_patterns_in_one_undo() {
    let (mut s, a, b) = fixture();
    s.dispatch("select", &a, 0., 0.).unwrap();
    let action = |s: &mut Session, op: &str, ids: Vec<&str>, delta: f64| {
        let p = serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),
           "operation":op,"ids":ids,"delta":delta});
        s.dispatch("clip.group", &p.to_string(), 0., 0.)
    };
    let original = s.controller.snapshot().clone();
    action(&mut s, "clipboard", vec![&a, &b], 0.).unwrap();
    assert_eq!(s.controller.snapshot(), &original);
    action(&mut s, "cut", vec![&a, &b], 0.).unwrap();
    assert!(s.controller.snapshot().document.clips().is_empty());
    assert!(action(&mut s, "paste", vec![], 32000.).is_err());
    action(&mut s, "paste", vec![], 9.).unwrap();
    let d = &s.controller.snapshot().document;
    assert_eq!(d.clips().len(), 2);
    for (before, after) in original.document.placements().iter().zip(d.placements()) {
        assert_eq!(before.track(), after.track());
        assert_ne!(before.clip(), after.clip());
        assert_eq!(after.start(), beat(9.).unwrap());
        assert_ne!(
            original
                .document
                .pattern_for_clip(before.clip())
                .unwrap()
                .id(),
            d.pattern_for_clip(after.clip()).unwrap().id()
        );
    }
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    assert!(s.controller.snapshot().document.clips().is_empty());
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    assert_eq!(
        s.controller.snapshot().document.clips(),
        original.document.clips()
    );
}
