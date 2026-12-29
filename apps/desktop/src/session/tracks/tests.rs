use super::*;
use studio_project_worker::{JobContext, WorkerServices};
struct FailedIo;
impl WorkerServices for FailedIo {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        Err("controlled I/O failure".into())
    }
}
fn settle(s: &mut Session) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !s.jobs.is_empty() && std::time::Instant::now() < end {
        s.poll();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(s.jobs.is_empty());
}
fn payload(s: &Session, track: &str, extra: serde_json::Value) -> String {
    let mut p = serde_json::json!({"session":s.generation.to_string(),"track":track});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p.to_string()
}
#[test]
fn launcher_clip_selection_reconciles_its_track_without_editing_or_arming() {
    use studio_realtime_contracts::LaunchQuantization;
    let mut s = Session::new(
        "launcher-selection-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    let mut document = studio_domain::ProjectDocument::new("Clip context selection");
    let first = document
        .create_instrument_clip(
            "A".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(960),
            studio_domain::SynthParameters::default(),
        )
        .unwrap();
    let second = document
        .create_instrument_clip(
            "B".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(960),
            studio_domain::SynthParameters::default(),
        )
        .unwrap();
    let a = document.clip_context(first).unwrap().track();
    let b = document.clip_context(second).unwrap().track();
    let scene = document
        .create_scene("Scene".into(), LaunchQuantization::Immediate)
        .unwrap();
    document.move_clip_to_launcher(second, scene).unwrap();
    s.controller = ProjectController::new(document).unwrap();
    let before = s.controller.snapshot().clone();
    let midi = s.live_midi_projection.clone();
    s.select_track(a).unwrap();
    s.dispatch("select", &second.get().to_string(), 0., 0.)
        .unwrap();
    assert_eq!(s.selected_track, b.get().to_string());
    s.select_track(b).unwrap();
    assert_eq!(s.selected, second.get().to_string());
    s.select_track(a).unwrap();
    assert!(s.selected.is_empty());
    s.dispatch("select", &first.get().to_string(), 0., 0.)
        .unwrap();
    assert_eq!(s.selected_track, a.get().to_string());
    assert_eq!(s.controller.snapshot(), &before);
    assert_eq!(s.live_midi_projection, midi);
    assert!(!s.dirty);
}
#[test]
fn routing_commands_keep_captured_scope_and_reject_cycles_or_foreign_sends_atomically() {
    let mut s = Session::new(
        "routing-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    s.dispatch(
        "track.create_audio",
        &payload(&s, "", serde_json::json!({"name":"Source"})),
        0.,
        0.,
    )
    .unwrap();
    settle(&mut s);
    let source = s.selected_track.clone();
    s.dispatch(
        "track.create_bus",
        &payload(&s, "", serde_json::json!({"name":"Bus"})),
        0.,
        0.,
    )
    .unwrap();
    settle(&mut s);
    let bus = s.selected_track.clone();
    s.dispatch(
        "routing.output",
        &payload(&s, &source, serde_json::json!({"destination":bus})),
        0.,
        0.,
    )
    .unwrap();
    settle(&mut s);
    s.dispatch(
        "routing.add_send",
        &payload(
            &s,
            &source,
            serde_json::json!({"destination":bus,"gain":0.25,"tap":"PostFader"}),
        ),
        0.,
        0.,
    )
    .unwrap();
    settle(&mut s);
    let ConnectionId::Send(id) = s
        .controller
        .snapshot()
        .document
        .routing()
        .connections()
        .last()
        .unwrap()
        .id()
    else {
        panic!("send absent");
    };
    let before = s.controller.snapshot().clone();
    for command in ["routing.set_send", "routing.remove_send"] {
        assert!(
            s.dispatch(
                command,
                &payload(
                    &s,
                    &bus,
                    serde_json::json!({"connection":id.to_string(),"gain":0.5,"tap":"PreFader"})
                ),
                0.,
                0.
            )
            .is_err()
        );
        assert_eq!(*s.controller.snapshot(), before);
    }
    assert!(
        s.dispatch(
            "routing.output",
            &payload(&s, &bus, serde_json::json!({"destination":bus})),
            0.,
            0.
        )
        .is_err()
    );
    assert_eq!(*s.controller.snapshot(), before);
    s.dispatch(
        "routing.set_send",
        &payload(
            &s,
            &source,
            serde_json::json!({"connection":id.to_string(),"gain":0.5,"tap":"PreFader"}),
        ),
        0.,
        0.,
    )
    .unwrap();
    settle(&mut s);
    assert!(
        s.controller
            .snapshot()
            .document
            .routing()
            .connections()
            .iter()
            .any(|c| c.id() == ConnectionId::Send(id)
                && c.gain() == 0.5
                && c.tap() == SendTap::PreFader)
    );
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    settle(&mut s);
    assert_eq!(
        s.controller.snapshot().document.routing(),
        before.document.routing()
    );
    assert_eq!(s.selected_track, bus);
    assert!(s.selected.is_empty());
}
#[test]
fn track_selection_scope_and_admission_preserve_project_and_midi_while_fx_are_undoable() {
    let mut s = Session::new(
        "track-control-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    s.dispatch(
        "track.create_audio",
        &payload(&s, "", serde_json::json!({"name":"Audio"})),
        0.0,
        0.0,
    )
    .unwrap();
    settle(&mut s);
    let track = s.selected_track.clone();
    let before = s.controller.snapshot().clone();
    let midi = s.live_midi_projection.clone();
    s.dispatch(
        "track.select",
        &payload(&s, &track, serde_json::json!({})),
        0.0,
        0.0,
    )
    .unwrap();
    assert_eq!(s.controller.snapshot(), &before);
    assert_eq!(s.live_midi_projection, midi);
    assert!(s.selected.is_empty());
    let params = payload(
        &s,
        &track,
        serde_json::json!({"program":{"kind":"Delay","time_ms":100.0,"feedback":0.4,"mix":0.5}}),
    );
    let credits: Vec<_> = (0..8).map(|_| s.reserve().unwrap()).collect();
    assert!(s.dispatch("effect.add", &params, 0.0, 0.0).is_err());
    assert_eq!(s.controller.snapshot(), &before);
    drop(credits);
    let mut stale: serde_json::Value = serde_json::from_str(&params).unwrap();
    stale["session"] = serde_json::json!((s.generation + 1).to_string());
    let stale = stale.to_string();
    assert!(s.dispatch("effect.add", &stale, 0.0, 0.0).is_err());
    assert_eq!(s.controller.snapshot(), &before);
    s.dispatch("effect.add", &params, 0.0, 0.0).unwrap();
    settle(&mut s);
    let wet = s.controller.snapshot().clone();
    let device = wet.document.tracks()[0].effects()[0];
    // Parameter application keeps bypass unless it is explicitly changed.
    let values = payload(
        &s,
        &track,
        serde_json::json!({"device":device.get().to_string(),"program":{"kind":"Delay","time_ms":100.0,"feedback":0.4,"mix":0.5}}),
    );
    s.dispatch("effect.set", &values, 0.0, 0.0).unwrap();
    settle(&mut s);
    assert_eq!(
        s.controller.snapshot().document.devices(),
        wet.document.devices()
    );
    assert!(
        s.dispatch(
            "effect.set",
            &payload(
                &s,
                &track,
                serde_json::json!({"device":device.get().to_string()})
            ),
            0.0,
            0.0
        )
        .is_err()
    );
    // Remove this no-op transaction before exercising the AddEffect inverse.
    assert!(s.controller.undo());
    assert_eq!(
        wet.document
            .track(TrackId::new(track.parse().unwrap()))
            .unwrap()
            .effects()
            .len(),
        1
    );
    s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
    settle(&mut s);
    // Undo reserves the effect ID forever; compare all editable fields
    // exactly while checking the intentionally monotone high-water mark.
    let mut undone = serde_json::to_value(&s.controller.snapshot().document).unwrap();
    let mut expected = serde_json::to_value(&before.document).unwrap();
    assert!(undone["next_id"].as_u64().unwrap() > expected["next_id"].as_u64().unwrap());
    undone.as_object_mut().unwrap().remove("next_id");
    expected.as_object_mut().unwrap().remove("next_id");
    assert_eq!(undone, expected);
    s.dispatch("edit.redo", "", 0.0, 0.0).unwrap();
    settle(&mut s);
    assert_eq!(s.controller.snapshot().document, wet.document);
    s.dispatch(
        "track.duplicate",
        &payload(&s, &track, serde_json::json!({})),
        0.0,
        0.0,
    )
    .unwrap();
    settle(&mut s);
    assert_ne!(s.selected_track, track);
    assert_eq!(s.controller.snapshot().document.tracks().len(), 2);
}
#[test]
fn empty_instrument_accepts_pattern_on_same_track_without_implicit_midi_arm() {
    let mut s = Session::new(
        "track-pattern-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    s.dispatch(
        "track.create_instrument",
        &payload(&s, "", serde_json::json!({"name":"Synth"})),
        0.0,
        0.0,
    )
    .unwrap();
    settle(&mut s);
    let track = s.selected_track.clone();
    assert!(s.controller.snapshot().document.clips().is_empty());
    s.dispatch(
        "instrument.addClip",
        &payload(&s, &track, serde_json::json!({"start":2.0})),
        0.0,
        0.0,
    )
    .unwrap();
    settle(&mut s);
    assert_eq!(s.controller.snapshot().document.tracks().len(), 1);
    assert_eq!(s.selected_track, track);
    assert!(!s.selected.is_empty());
    assert_ne!(
        serde_json::from_str::<serde_json::Value>(&s.live_midi_projection).unwrap()["phase"],
        "Active"
    );
    assert_eq!(
        s.controller.snapshot().document.placements()[0].start(),
        beat(2.0).unwrap()
    );
}

#[test]
fn effect_chain_requires_current_scope_and_admission_then_preserves_clip_selection() {
    use serde_json::json;
    let mut s = Session::new(
        "chain-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    s.dispatch("instrument.create", "", 0., 0.).unwrap();
    settle(&mut s);
    let before = s.controller.snapshot().clone();
    let track = s.selected_track.clone();
    let clip = s.selected.clone();
    assert!(!clip.is_empty());
    let revision = s.document_revision().to_string();
    let effects = json!([
        {"program":{"kind":"Delay","time_ms":250,"feedback":0.25,"mix":0.18}},
        {"program":{"kind":"Reverb","room_size":0.6,"damping":0.3,"mix":0.2},"bypassed":true}
    ]);
    let request = payload(&s, &track, json!({"revision":revision, "effects":effects}));
    for bad in [
        json!({"effects":effects}),
        json!({"session":"0","revision":revision,"effects":effects}),
        json!({"revision":revision,"effects":[]}),
        json!({"revision":revision,"effects":[{"program":effects[0]["program"],"id":"12"}]}),
        json!({"revision":revision,"effects":effects,"bypassed":true}),
    ] {
        let invalid = payload(&s, &track, bad);
        assert!(s.dispatch("effect.appendChain", &invalid, 0., 0.).is_err());
    }
    let credits: Vec<_> = (0..8).map(|_| s.reserve().unwrap()).collect();
    assert!(s.dispatch("effect.appendChain", &request, 0., 0.).is_err());
    drop(credits);
    s.jobs.insert(
        99,
        Intent::ImportRecording {
            track: before.document.tracks()[0].id(),
            start: BeatTime::ZERO,
            loop_length: None,
            punch: None,
            takes: vec![],
            tempo: 120_000,
            expected: studio_media::WavExpectation {
                sample_rate: 48_000,
                channels: 2,
                frames: 480,
            },
        },
    );
    assert!(s.dispatch("effect.appendChain", &request, 0., 0.).is_err());
    s.jobs.remove(&99);
    assert_eq!(s.controller.snapshot(), &before);
    s.dispatch("effect.appendChain", &request, 0., 0.).unwrap();
    assert_eq!(s.jobs.len(), 1);
    settle(&mut s);
    let applied = s.controller.snapshot().clone();
    assert_eq!(applied.revision.0, before.revision.0 + 1);
    let view: serde_json::Value = serde_json::from_str(&s.projection()).unwrap();
    let inserts = &view["tracks"][0]["effects"];
    assert_eq!(inserts[0]["bypassed"], false);
    assert_eq!(inserts[1]["bypassed"], true);
    assert!(s.dispatch("effect.appendChain", &request, 0., 0.).is_err());
    let missing = payload(
        &s,
        &track,
        json!({"revision":s.document_revision().to_string()}),
    );
    assert!(s.dispatch("effect.bypassAll", &missing, 0., 0.).is_err());
    assert_eq!(s.controller.snapshot(), &applied);
    let bypass = payload(
        &s,
        &track,
        json!({"revision":s.document_revision().to_string(),"bypassed":true}),
    );
    s.dispatch("effect.bypassAll", &bypass, 0., 0.).unwrap();
    settle(&mut s);
    assert_eq!(s.document_revision(), applied.revision.0 + 1);
    assert_eq!(s.selected_track, track);
    assert_eq!(s.selected, clip);
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    settle(&mut s);
    assert_eq!(s.controller.snapshot().document, applied.document);
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    settle(&mut s);
    assert!(
        s.controller.snapshot().document.tracks()[0]
            .effects()
            .is_empty()
    );
}

#[test]
fn mix_effects_and_detector_commands_keep_owner_session_scope_and_exact_undo() {
    let mut s = Session::new("mix-fixture".into(), ProjectWorker::with_services(FailedIo));
    for name in ["Batterie", "Basse"] {
        s.dispatch(
            "track.create_audio",
            &payload(&s, "", serde_json::json!({"name":name})),
            0.0,
            0.0,
        )
        .unwrap();
        settle(&mut s);
    }
    let source = s.controller.snapshot().document.tracks()[0]
        .id()
        .get()
        .to_string();
    let target = s.selected_track.clone();
    s.dispatch("effect.add",&payload(&s,&target,serde_json::json!({"program":{"kind":"Compressor","threshold_db":-18.0,"ratio":4.0,"attack_ms":5.0,"release_ms":150.0,"makeup_db":0.0,"lookahead_ms":5.0,"mix":1.0}})),0.0,0.0).unwrap();
    settle(&mut s);
    let device = s.controller.snapshot().document.tracks()[1].effects()[0]
        .get()
        .to_string();
    s.dispatch(
        "track.select",
        &payload(&s, &source, serde_json::json!({})),
        0.0,
        0.0,
    )
    .unwrap();
    let before = s.controller.snapshot().clone();
    let command = payload(
        &s,
        &target,
        serde_json::json!({"device":device,"source":source,"gain":0.75,"tap":"PreFader"}),
    );
    s.dispatch("effect.sidechain", &command, 0.0, 0.0).unwrap();
    settle(&mut s);
    let valid = s.controller.snapshot().clone();
    assert_eq!(valid.revision.0, before.revision.0 + 1);
    assert_eq!(valid.document.routing().sidechains().len(), 1);
    assert_eq!(
        valid.document.routing().sidechains()[0].source(),
        PortId::TrackOutput(TrackId::new(source.parse().unwrap()))
    );
    let p: serde_json::Value = serde_json::from_str(&s.projection()).unwrap();
    assert_eq!(p["tracks"][1]["effects"][0]["sidechain"]["source"], source);
    for bad in [
        payload(
            &s,
            &source,
            serde_json::json!({"device":device,"source":target,"gain":1.0,"tap":"PreFader"}),
        ),
        payload(
            &s,
            &target,
            serde_json::json!({"device":device,"source":target,"gain":1.0,"tap":"PreFader"}),
        ),
        command.replace(
            &format!("\"session\":\"{}\"", s.generation),
            "\"session\":\"999999\"",
        ),
    ] {
        assert!(s.dispatch("effect.sidechain", &bad, 0.0, 0.0).is_err());
        assert_eq!(*s.controller.snapshot(), valid);
    }
    s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
    settle(&mut s);
    let mut expected = serde_json::to_value(&before.document).unwrap();
    let actual = serde_json::to_value(&s.controller.snapshot().document).unwrap();
    assert!(actual["next_id"].as_u64().unwrap() >= expected["next_id"].as_u64().unwrap());
    expected["next_id"] = actual["next_id"].clone(); // undo preserves allocated identity high-water
    assert_eq!(actual, expected);
    s.dispatch("edit.redo", "", 0.0, 0.0).unwrap();
    settle(&mut s);
    assert_eq!(s.controller.snapshot().document, valid.document);
    s.dispatch(
        "effect.sidechain",
        &payload(
            &s,
            &target,
            serde_json::json!({"device":device,"source":"","gain":1.0,"tap":"PreFader"}),
        ),
        0.0,
        0.0,
    )
    .unwrap();
    settle(&mut s);
    assert!(
        s.controller
            .snapshot()
            .document
            .routing()
            .sidechains()
            .is_empty()
    );
    s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
    settle(&mut s);
    assert_eq!(s.controller.snapshot().document, valid.document);
}

#[test]
fn group_targets_keep_full_width_ids_and_require_explicit_string_scope() {
    let raw = r#"{"session":"7","track":"18446744073709551613","name":"Groupe","members":["18446744073709551614","9007199254740993"],"parent":"18446744073709551615","routing":"RouteMemberMains","destination":"18446744073709551612"}"#;
    let target: Target = serde_json::from_str(raw).unwrap();
    assert_eq!(target.track().unwrap().get(), u64::MAX - 2);
    assert_eq!(
        target.members().unwrap(),
        vec![
            TrackId::new(u64::MAX - 1),
            TrackId::new(9_007_199_254_740_993)
        ]
    );
    assert_eq!(target.parent().unwrap(), Some(TrackId::new(u64::MAX)));
    assert_eq!(
        target.group_routing().unwrap(),
        GroupRouting::RouteMemberMains {
            group_output: Some(TrackId::new(u64::MAX - 3))
        }
    );
    let root: Target =
        serde_json::from_str(r#"{"session":"7","parent":"","routing":"Preserve"}"#).unwrap();
    assert_eq!(root.parent().unwrap(), None);
    assert_eq!(root.group_routing().unwrap(), GroupRouting::Preserve);
    assert!(root.members().is_err());
    for bad in [
        r#"{"session":"7","members":[9007199254740993]}"#,
        r#"{"session":"7","parent":18446744073709551615}"#,
        r#"{"session":"7","members":["1"],"implicit":true}"#,
    ] {
        assert!(serde_json::from_str::<Target>(bad).is_err());
    }
    for bad in [
        r#"{"session":"7","members":[]}"#,
        r#"{"session":"7","members":["18446744073709551616"]}"#,
        r#"{"session":"7","members":["1.5"]}"#,
    ] {
        assert!(
            serde_json::from_str::<Target>(bad)
                .unwrap()
                .members()
                .is_err()
        );
    }
    let unspecified: Target =
        serde_json::from_str(r#"{"session":"7","routing":"Automatic"}"#).unwrap();
    assert!(unspecified.group_routing().is_err());
}

#[test]
fn shared_mixer_requires_current_revision_and_rejects_stale_members() {
    let mut s = Session::new(
        "mixer-scope-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    s.dispatch(
        "track.create_audio",
        &payload(&s, "", serde_json::json!({"name":"Source"})),
        0.,
        0.,
    )
    .unwrap();
    settle(&mut s);
    let id = s.selected_track.clone();
    let before = s.controller.snapshot().clone();
    let rev = s.document_revision().to_string();
    for invalid in [
        serde_json::json!({"members":[id],"destination":"","name":"Bus"}),
        serde_json::json!({"revision":"0","members":[id],"destination":"","name":"Bus"}),
        serde_json::json!({"revision":rev,"members":[id,"9999"],"destination":"","name":"Bus"}),
        serde_json::json!({"revision":rev,"members":[],"destination":"","replace_inputs":true}),
        serde_json::json!({"revision":rev,"members":[id],"destination":id}),
    ] {
        let target = payload(&s, &id, invalid);
        assert!(s.dispatch("routing.batch", &target, 0., 0.).is_err());
        assert_eq!(*s.controller.snapshot(), before);
        assert_eq!(s.selected_track, id);
    }
    let valid = payload(
        &s,
        &id,
        serde_json::json!({"revision":rev,"members":[id],"destination":"","name":"Bus"}),
    );
    s.dispatch("routing.batch", &valid, 0., 0.).unwrap();
    settle(&mut s);
    assert_ne!(s.selected_track, id);
    assert_eq!(s.controller.snapshot().document.tracks().len(), 2);
    assert!(s.dispatch("routing.batch", &valid, 0., 0.).is_err());
    assert_eq!(s.controller.snapshot().document.tracks().len(), 2);
}

#[test]
fn group_commands_reject_stale_session_or_implicit_members_without_document_mutation() {
    let mut session = Session::new(
        "group-target-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    session
        .dispatch(
            "track.create_audio",
            &payload(&session, "", serde_json::json!({"name":"Audio"})),
            0.,
            0.,
        )
        .unwrap();
    settle(&mut session);
    let track = session.selected_track.clone();
    let before = session.controller.snapshot().clone();
    for command in [
        "track.create_group",
        "track.group_parent",
        "track.dissolve_group",
    ] {
        let mut stale: serde_json::Value = serde_json::from_str(&payload(
            &session,
            &track,
            serde_json::json!({"name":"Groupe","members":[track],"routing":"Preserve","parent":""}),
        ))
        .unwrap();
        stale["session"] = serde_json::json!("18446744073709551615");
        let error = session
            .dispatch(command, &stale.to_string(), 0., 0.)
            .unwrap_err();
        assert!(error.contains("ancien projet"), "{error}");
        assert_eq!(*session.controller.snapshot(), before);
    }
    let error = session
        .dispatch(
            "track.create_group",
            &payload(
                &session,
                &track,
                serde_json::json!({"name":"Groupe","routing":"Preserve"}),
            ),
            0.,
            0.,
        )
        .unwrap_err();
    assert!(error.contains("explicitement"), "{error}");
    assert_eq!(*session.controller.snapshot(), before);
    assert_eq!(session.selected_track, track);
}

#[test]
fn group_controller_operations_preserve_selection_routing_and_one_step_history() {
    let mut session = Session::new(
        "group-commands-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    let mut ids = Vec::new();
    for name in ["Kick", "Basse", "Retour"] {
        session
            .dispatch(
                "track.create_audio",
                &payload(&session, "", serde_json::json!({"name":name})),
                0.,
                0.,
            )
            .unwrap();
        settle(&mut session);
        ids.push(session.selected_track.clone());
    }
    session
        .dispatch(
            "track.select",
            &payload(&session, &ids[0], serde_json::json!({})),
            0.,
            0.,
        )
        .unwrap();
    let before = session.controller.snapshot().clone();
    let midi_before = session.live_midi_projection.clone();
    session
        .dispatch(
            "track.create_group",
            &payload(
                &session,
                &ids[0],
                serde_json::json!({"name":"Rythmique","members":[ids[0],ids[1]],"routing":"Preserve"}),
            ),
            0.,
            0.,
        )
        .unwrap();
    settle(&mut session);
    let grouped = session.controller.snapshot().clone();
    let group = grouped.document.tracks()[0].id();
    assert_eq!(grouped.revision.0, before.revision.0 + 1);
    assert_eq!(
        grouped.document.track(group).unwrap().kind(),
        studio_domain::TrackKind::Group
    );
    assert_eq!(session.selected_track, ids[0]);
    assert_eq!(session.live_midi_projection, midi_before);
    assert_eq!(grouped.document.track_group_descendants(group).len(), 2);
    for connection in before.document.routing().connections() {
        assert!(
            grouped
                .document
                .routing()
                .connections()
                .contains(connection)
        );
    }
    session.dispatch("edit.undo", "", 0., 0.).unwrap();
    settle(&mut session);
    let mut expected = before.document.clone();
    expected.retain_identifier_high_water(&grouped.document);
    assert_eq!(session.controller.snapshot().document, expected);
    session.dispatch("edit.redo", "", 0., 0.).unwrap();
    settle(&mut session);
    assert_eq!(session.controller.snapshot().document, grouped.document);

    session
        .dispatch(
            "track.group_parent",
            &payload(
                &session,
                &ids[2],
                serde_json::json!({"parent":group.get().to_string()}),
            ),
            0.,
            0.,
        )
        .unwrap();
    settle(&mut session);
    assert_eq!(
        session
            .controller
            .snapshot()
            .document
            .track_group_descendants(group)
            .len(),
        3
    );
    assert_eq!(
        session.controller.snapshot().document.routing(),
        grouped.document.routing()
    );
    let reparented = session.controller.snapshot().clone();
    for (command, extra) in [
        (
            "track.group_parent",
            serde_json::json!({"parent":group.get().to_string()}),
        ),
        ("track.duplicate", serde_json::json!({})),
        ("track.remove", serde_json::json!({})),
    ] {
        assert!(
            session
                .dispatch(
                    command,
                    &payload(&session, &group.get().to_string(), extra),
                    0.,
                    0.
                )
                .is_err()
        );
        assert_eq!(*session.controller.snapshot(), reparented);
    }
    session
        .dispatch(
            "track.dissolve_group",
            &payload(&session, &group.get().to_string(), serde_json::json!({})),
            0.,
            0.,
        )
        .unwrap();
    settle(&mut session);
    let dissolved = session.controller.snapshot().clone();
    assert_eq!(
        dissolved.document.track(group).unwrap().kind(),
        studio_domain::TrackKind::Bus
    );
    assert_eq!(dissolved.document.routing(), grouped.document.routing());
    assert!(dissolved.document.track_groups().is_empty());
    assert_eq!(session.selected_track, ids[0]);
    session.dispatch("edit.undo", "", 0., 0.).unwrap();
    settle(&mut session);
    assert_eq!(session.controller.snapshot().document, reparented.document);
}

#[test]
fn reverb_return_requires_a_current_target_and_keeps_source_selection() {
    use serde_json::json;
    let mut s = Session::new(
        "return-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    s.dispatch("instrument.create", "", 0., 0.).unwrap();
    settle(&mut s);
    let clip = s.selected.clone();
    let track = s.selected_track.clone();
    assert!(!clip.is_empty());
    let insert = payload(
        &s,
        &track,
        json!({
            "program":{"kind":"Reverb","room_size":0.5,"damping":1.0,"mix":0.25}
        }),
    );
    s.dispatch("effect.add", &insert, 0., 0.).unwrap();
    settle(&mut s);
    let before = s.controller.snapshot().clone();
    let device = before.document.tracks()[0].effects()[0].get().to_string();
    let revision = s.document_revision().to_string();
    let request = payload(&s, &track, json!({"revision":revision, "device":device}));
    let command = "effect.reverbReturn";
    for bad in [
        json!({"device":device}),
        json!({"revision":revision}),
        json!({"session":"0","revision":revision,"device":device}),
        json!({"revision":"0","device":device}),
        json!({"track":"0","revision":revision,"device":device}),
        json!({"revision":revision,"device":device.parse::<u64>().unwrap()}),
        json!({"revision":revision,"device":device,"bypassed":false}),
    ] {
        let invalid = payload(&s, &track, bad);
        assert!(s.dispatch(command, &invalid, 0., 0.).is_err());
    }
    let array = json!([s.generation.to_string(), revision, track, device]).to_string();
    assert!(s.dispatch(command, &array, 0., 0.).is_err());
    let credits: Vec<_> = (0..8).map(|_| s.reserve().unwrap()).collect();
    assert!(s.dispatch(command, &request, 0., 0.).is_err());
    drop(credits);
    assert_eq!(s.controller.snapshot(), &before);
    assert!(s.jobs.is_empty());

    s.dispatch(command, &request, 0., 0.).unwrap();
    assert_eq!(s.jobs.len(), 1);
    settle(&mut s);
    let applied = s.controller.snapshot().clone();
    assert_eq!(applied.revision.0, before.revision.0 + 1);
    assert_eq!(s.selected, clip);
    assert_eq!(s.selected_track, track);
    let tracks = applied.document.tracks();
    assert_eq!(tracks.len(), 2);
    assert!(tracks[0].effects().is_empty());
    assert_eq!(tracks[1].effects(), before.document.tracks()[0].effects());
    assert!(s.dispatch(command, &request, 0., 0.).is_err());
    assert_eq!(s.controller.snapshot(), &applied);
    s.dispatch("edit.undo", "", 0., 0.).unwrap();
    settle(&mut s);
    let restored = &s.controller.snapshot().document;
    assert_eq!(restored.tracks(), before.document.tracks());
    assert_eq!(restored.devices(), before.document.devices());
    assert_eq!(restored.routing(), before.document.routing());
    assert_eq!(s.selected, clip);
    assert_eq!(s.selected_track, track);
}
