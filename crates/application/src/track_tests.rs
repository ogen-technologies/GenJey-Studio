use super::*;
use studio_domain::{AssetId, DeviceKind};
use studio_realtime_contracts::{SourceFrame, TICKS_PER_BEAT};

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn asset() -> MediaAsset {
    let hash = "8".repeat(64);
    MediaAsset::new(
        AssetId::new(u64::MAX),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        2,
        SourceFrame(48000),
    )
    .unwrap()
}
fn echo() -> EffectProgram {
    EffectProgram::Delay {
        time_ms: 137.0,
        feedback: 0.5,
        mix: 0.4,
    }
}
fn assert_content(actual: &ProjectDocument, expected: &ProjectDocument) {
    let mut expected = expected.clone();
    expected.retain_identifier_high_water(actual);
    assert_eq!(actual, &expected);
}

#[test]
fn track_effect_commands_undo_redo_every_scope_as_single_edits_with_monotone_revisions() {
    let mut controller = ProjectController::new(ProjectDocument::new("History")).unwrap();
    let mut history = vec![controller.snapshot().document.clone()];
    let mut apply = |controller: &mut ProjectController, command| {
        let revision = controller.snapshot().revision;
        controller.execute(command).unwrap();
        assert_eq!(controller.snapshot().revision.0, revision.0 + 1);
        history.push(controller.snapshot().document.clone());
    };
    apply(
        &mut controller,
        EditCommand::CreateAudioTrack {
            name: "Audio".into(),
        },
    );
    let track = controller.snapshot().document.tracks()[0].id();
    apply(
        &mut controller,
        EditCommand::CreateAudioTrack {
            name: "Destination".into(),
        },
    );
    let destination = controller.snapshot().document.tracks()[1].id();
    apply(
        &mut controller,
        EditCommand::ImportAudioToTrack {
            track,
            asset: asset(),
            start: beat(2),
        },
    );
    let clip = controller.snapshot().document.clips()[0].id();
    apply(
        &mut controller,
        EditCommand::SetTrackIdentity {
            track,
            name: "Voix".into(),
            color: "#de1234".into(),
        },
    );
    apply(
        &mut controller,
        EditCommand::SetTrackSolo { track, solo: true },
    );
    apply(
        &mut controller,
        EditCommand::MoveTrack {
            track: destination,
            before: Some(track),
        },
    );
    apply(
        &mut controller,
        EditCommand::AddEffect {
            track,
            program: echo(),
        },
    );
    let echo_id = controller
        .snapshot()
        .document
        .track(track)
        .unwrap()
        .effects()[0];
    apply(
        &mut controller,
        EditCommand::AddEffect {
            track,
            program: EffectProgram::Drive {
                amount: 4.0,
                mix: 1.0,
            },
        },
    );
    let drive_id = controller
        .snapshot()
        .document
        .track(track)
        .unwrap()
        .effects()[1];
    apply(
        &mut controller,
        EditCommand::SetEffect {
            device: echo_id,
            program: echo(),
            bypassed: true,
        },
    );
    apply(
        &mut controller,
        EditCommand::MoveEffect {
            track,
            device: drive_id,
            before: Some(echo_id),
        },
    );
    apply(&mut controller, EditCommand::DuplicateTrack { track });
    apply(&mut controller, EditCommand::IsolateAudioClip { clip });
    let isolated = controller
        .snapshot()
        .document
        .placement(clip)
        .unwrap()
        .track();
    apply(
        &mut controller,
        EditCommand::MoveClipToTrack {
            clip,
            track: destination,
            start: beat(6),
        },
    );
    apply(
        &mut controller,
        EditCommand::RemoveEffect {
            track,
            device: echo_id,
        },
    );
    apply(
        &mut controller,
        EditCommand::RemoveTrack { track: isolated },
    );
    apply(&mut controller, EditCommand::RemoveTrack { track });
    let final_revision = controller.snapshot().revision.0;
    let max_id = controller
        .snapshot()
        .document
        .tracks()
        .iter()
        .map(|t| t.id().get())
        .chain(
            controller
                .snapshot()
                .document
                .devices()
                .iter()
                .map(|d| d.id().get()),
        )
        .chain(
            controller
                .snapshot()
                .document
                .clips()
                .iter()
                .map(|c| c.id().get()),
        )
        .max()
        .unwrap();
    for expected in history.iter().rev().skip(1) {
        let before = controller.snapshot().revision.0;
        assert!(controller.undo());
        assert_eq!(controller.snapshot().revision.0, before + 1);
        assert_content(&controller.snapshot().document, expected);
    }
    assert!(!controller.can_undo());
    for expected in history.iter().skip(1) {
        assert!(controller.redo());
        assert_content(&controller.snapshot().document, expected);
    }
    assert_eq!(controller.snapshot().revision.0, final_revision * 3);
    assert_eq!(controller.snapshot().document.assets().len(), 1);
    assert!(controller.undo());
    controller
        .execute(EditCommand::DuplicateTrack { track })
        .unwrap();
    assert!(
        controller
            .snapshot()
            .document
            .tracks()
            .iter()
            .any(|t| t.id().get() > max_id)
    );
    assert!(!controller.can_redo());
}

#[test]
fn effect_chain_edits_preserve_links_and_make_each_copy_independent_in_one_undo() {
    use studio_domain::{
        AutomationInterpolation, AutomationPointInput, EffectControlParameter, ParameterAddress,
    };
    let mut document = ProjectDocument::new("Inserts");
    let source = document.create_audio_track("Source".into()).unwrap();
    let track = document.create_audio_track("Cible".into()).unwrap();
    let compressor = document
        .add_effect(
            track,
            EffectProgram::Compressor {
                threshold_db: -18.0,
                ratio: 4.0,
                attack_ms: 5.0,
                release_ms: 100.0,
                makeup_db: 0.0,
                lookahead_ms: 3.0,
                mix: 1.0,
            },
        )
        .unwrap();
    document
        .set_sidechain(compressor, Some(source), 0.5, SendTap::PreFader)
        .unwrap();
    document
        .set_automation(
            ParameterAddress::EffectControl {
                track,
                device: compressor,
                parameter: EffectControlParameter::ThresholdDb,
            },
            true,
            AutomationInterpolation::Linear,
            vec![AutomationPointInput {
                id: None,
                position: beat(0),
                value: -12.0,
            }],
        )
        .unwrap();
    let room = EffectProgram::Reverb {
        room_size: 0.6,
        damping: 0.3,
        mix: 0.2,
    };
    let effects = vec![(echo(), false), (room, true)];
    document.append_effect_chain(source, &effects).unwrap();
    let mut c = ProjectController::new(document.clone()).unwrap();
    c.execute(EditCommand::AppendEffectChain { track, effects })
        .unwrap();
    assert_eq!(c.snapshot().revision.0, 1);
    let applied = c.snapshot().document.clone();
    let ids = applied.track(track).unwrap().effects();
    assert_eq!(ids[0], compressor);
    assert_eq!(ids.len(), 3);
    for (original, copy) in applied
        .track(source)
        .unwrap()
        .effects()
        .iter()
        .zip(&ids[1..])
    {
        assert_ne!(original, copy);
        assert_eq!(
            applied.device(*original).unwrap().kind(),
            applied.device(*copy).unwrap().kind()
        );
    }
    assert_eq!(
        applied.device(ids[1]).unwrap().kind(),
        &DeviceKind::Effect {
            program: echo(),
            bypassed: false
        }
    );
    assert_eq!(
        applied.device(ids[2]).unwrap().kind(),
        &DeviceKind::Effect {
            program: room,
            bypassed: true
        }
    );
    assert!(c.undo());
    assert_content(&c.snapshot().document, &document);
    assert!(!c.can_undo());
    assert!(c.redo());
    assert_eq!(c.snapshot().document, applied);
    for bypassed in [true, false] {
        let before = c.snapshot().clone();
        c.execute(EditCommand::SetEffectChainBypass { track, bypassed })
            .unwrap();
        let after = &c.snapshot().document;
        assert_eq!(c.snapshot().revision.0, before.revision.0 + 1);
        assert_eq!(after.routing(), document.routing());
        assert_eq!(after.automation(), document.automation());
        for id in ids {
            assert!(matches!(after.device(*id).unwrap().kind(),
                DeviceKind::Effect {bypassed: state, ..} if *state == bypassed));
        }
        for id in document.track(source).unwrap().effects() {
            assert_eq!(after.device(*id), document.device(*id));
        }
        let persisted = serde_json::to_string(c.snapshot()).unwrap();
        let loaded: ProjectSnapshot = serde_json::from_str(&persisted).unwrap();
        assert_eq!(loaded, *c.snapshot());
        assert!(c.undo());
        assert_eq!(c.snapshot().document, before.document);
        assert!(c.redo());
        assert_eq!(c.snapshot().document, loaded.document);
    }
}

#[test]
fn effect_chain_accepts_four_slots_and_rejects_edits_on_frozen_tracks() {
    let mut document = ProjectDocument::new("Gel");
    let clip = document
        .create_instrument_clip(
            "Synthé".into(),
            beat(0),
            beat(2),
            SynthParameters::default(),
        )
        .unwrap();
    let track = document.placement(clip).unwrap().track();
    let mut c = ProjectController::new(document).unwrap();
    let append = |count| EditCommand::AppendEffectChain {
        track,
        effects: vec![(echo(), false); count],
    };
    c.execute(append(4)).unwrap();
    assert_eq!(
        c.snapshot().document.track(track).unwrap().effects().len(),
        4
    );
    assert!(c.undo());
    c.execute(append(1)).unwrap();
    c.execute(EditCommand::FreezeTrack {
        track,
        asset: asset(),
    })
    .unwrap();
    let frozen = c.snapshot().clone();
    for edit in [
        append(1),
        EditCommand::SetEffectChainBypass {
            track,
            bypassed: true,
        },
    ] {
        assert!(c.execute(edit).is_err());
        assert_eq!(c.snapshot(), &frozen);
    }
}

#[test]
fn rejected_track_and_insert_edits_preserve_snapshot_revision_and_pending_redo() {
    let mut c = ProjectController::new(ProjectDocument::new("Rejected")).unwrap();
    c.execute(EditCommand::CreateAudioTrack {
        name: "Audio".into(),
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::AddEffect {
        track,
        program: echo(),
    })
    .unwrap();
    let device = c.snapshot().document.track(track).unwrap().effects()[0];
    c.execute(EditCommand::SetEffect {
        device,
        program: echo(),
        bypassed: true,
    })
    .unwrap();
    assert!(c.undo());
    let before = c.snapshot().clone();
    for command in [
        EditCommand::SetTrackIdentity {
            track,
            name: "".into(),
            color: "#112233".into(),
        },
        EditCommand::SetTrackIdentity {
            track,
            name: "Audio".into(),
            color: "blue".into(),
        },
        EditCommand::SetTrackSolo {
            track: TrackId::new(0),
            solo: true,
        },
        EditCommand::MoveTrack {
            track,
            before: Some(TrackId::new(0)),
        },
        EditCommand::DuplicateTrack {
            track: TrackId::new(0),
        },
        EditCommand::RemoveTrack {
            track: TrackId::new(0),
        },
        EditCommand::IsolateAudioClip {
            clip: ClipId::new(0),
        },
        EditCommand::ImportAudioToTrack {
            track: TrackId::new(0),
            asset: asset(),
            start: beat(0),
        },
        EditCommand::MoveClipToTrack {
            clip: ClipId::new(0),
            track,
            start: beat(0),
        },
        EditCommand::AddEffect {
            track,
            program: EffectProgram::LowPass {
                cutoff_hz: f32::NAN,
            },
        },
        EditCommand::AppendEffectChain {
            track,
            effects: vec![],
        },
        EditCommand::AppendEffectChain {
            track,
            effects: vec![(echo(), false); 4],
        },
        EditCommand::AppendEffectChain {
            track,
            effects: vec![
                (echo(), false),
                (EffectProgram::LowPass { cutoff_hz: 0.0 }, true),
            ],
        },
        EditCommand::SetEffectChainBypass {
            track,
            bypassed: false,
        },
        EditCommand::SetEffectChainBypass {
            track: TrackId::new(0),
            bypassed: true,
        },
        EditCommand::SetEffect {
            device,
            program: EffectProgram::Drive {
                amount: 0.0,
                mix: 0.5,
            },
            bypassed: false,
        },
        EditCommand::MoveEffect {
            track,
            device,
            before: Some(DeviceId::new(0)),
        },
        EditCommand::RemoveEffect {
            track,
            device: DeviceId::new(0),
        },
        EditCommand::CreateNoteClip {
            track,
            start: beat(0),
            length: beat(8),
        },
    ] {
        assert!(c.execute(command).is_err());
        assert_eq!(c.snapshot(), &before);
        assert!(c.can_redo());
    }
    assert!(c.redo());
    assert!(matches!(
        c.snapshot().document.device(device).unwrap().kind(),
        DeviceKind::Effect { bypassed: true, .. }
    ));
}

#[test]
fn empty_instrument_pattern_creation_undo_redo_keeps_same_device_and_independent_note_content() {
    let mut c = ProjectController::new(ProjectDocument::new("Instrument")).unwrap();
    c.execute(EditCommand::CreateInstrumentTrack {
        name: "Synth".into(),
        params: SynthParameters::default(),
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    let device = c.snapshot().document.tracks()[0].device().unwrap();
    c.execute(EditCommand::CreateNoteClip {
        track,
        start: beat(0),
        length: beat(8),
    })
    .unwrap();
    let clip = c.snapshot().document.clips()[0].id();
    c.execute(EditCommand::AddNote {
        clip,
        key: 60,
        velocity: 100,
        start: BeatTime::from_ticks(137),
        length: beat(1),
    })
    .unwrap();
    let before = c.snapshot().document.clone();
    c.execute(EditCommand::DuplicateTrack { track }).unwrap();
    let copied = c.snapshot().document.clone();
    assert_ne!(copied.tracks()[1].device().unwrap(), device);
    assert!(c.undo());
    assert_content(&c.snapshot().document, &before);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, copied);
    c.execute(EditCommand::RemoveTrack { track }).unwrap();
    assert!(c.snapshot().document.device(device).is_none());
    assert!(c.undo());
    assert_eq!(c.snapshot().document, copied);
}

#[test]
fn registry_has_unique_ids_and_publishes_track_and_insert_actions() {
    let mut ids = std::collections::HashSet::new();
    for command in COMMAND_REGISTRY {
        assert!(ids.insert(command.id), "Duplicate command {}", command.id);
        assert!(!command.label.is_empty());
        assert!(!command.explanation.is_empty());
    }
    for id in [
        "track.select",
        "track.manager",
        "track.create_audio",
        "track.create_instrument",
        "instrument.addClip",
        "track.rename",
        "track.solo",
        "track.move",
        "track.duplicate",
        "track.remove",
        "clip.moveTrack",
        "clip.isolate",
        "track.importAudio",
        "effect.add",
        "effect.appendChain",
        "effect.bypassAll",
        "effect.set",
        "effect.bypass",
        "effect.move",
        "effect.remove",
    ] {
        assert!(ids.contains(id), "Missing command {id}");
    }
}

fn reverb(mix: f32) -> EffectProgram {
    EffectProgram::Reverb {
        room_size: 0.5,
        damping: 1.0,
        mix,
    }
}

#[test]
fn reverb_return_preserves_device_group_and_direct_signal_in_one_undo() {
    use studio_domain::{PortId, TrackKind};

    let mut document = ProjectDocument::new("Retour");
    let track = document.create_audio_track("Voix".into()).unwrap();
    let other = document.create_audio_track("Chœurs".into()).unwrap();
    let group = document
        .create_track_group(
            "Chant".into(),
            vec![track, other],
            GroupRouting::RouteMemberMains { group_output: None },
        )
        .unwrap();
    document.set_track_mix(track, 1.3, -0.2, false).unwrap();
    let delay = document.add_effect(track, echo()).unwrap();
    let device = document.add_effect(track, reverb(0.25)).unwrap();
    let mut c = ProjectController::new(document.clone()).unwrap();
    c.execute(EditCommand::MoveReverbToReturn { track, device })
        .unwrap();

    let result = &c.snapshot().document;
    assert_eq!(c.snapshot().revision.0, 1);
    let source = result.track(track).unwrap();
    assert_eq!(source.effects(), &[delay]);
    assert_eq!((source.gain(), source.pan()), (1.3, -0.2));
    let bus = &result.tracks()[2];
    assert_eq!(
        result.tracks().iter().map(|t| t.id()).collect::<Vec<_>>(),
        [group, track, bus.id(), other]
    );
    assert_eq!(bus.kind(), TrackKind::Bus);
    assert_eq!(bus.name(), "Retour réverbération");
    assert_eq!(result.track_group_parent(bus.id()), Some(group));
    assert_eq!((bus.gain(), bus.pan()), (1.0, 0.0));
    assert_eq!(bus.effects(), &[device]);
    assert_eq!(result.devices().len(), document.devices().len());
    assert_eq!(
        result.device(device).unwrap().kind(),
        &DeviceKind::Effect {
            program: reverb(1.0),
            bypassed: false,
        }
    );
    let original = document.routing().connections();
    let routes = result.routing().connections();
    assert_eq!(routes.len(), original.len() + 2);
    assert!(original.iter().all(|route| routes.contains(route)));
    let main = routes
        .iter()
        .find(|r| r.id() == ConnectionId::Main(bus.id()))
        .unwrap();
    assert_eq!(main.destination(), PortId::BusInput(group));
    let send = routes
        .iter()
        .find(|r| matches!(r.id(), ConnectionId::Send(_)))
        .unwrap();
    assert_eq!(send.source(), PortId::TrackOutput(track));
    assert_eq!(send.destination(), PortId::BusInput(bus.id()));
    assert_eq!((send.gain(), send.tap()), (1.0, SendTap::PostFader));

    let applied: ProjectSnapshot =
        serde_json::from_str(&serde_json::to_string(c.snapshot()).unwrap()).unwrap();
    assert_eq!(&applied, c.snapshot());
    assert_eq!(applied.document.version(), 12);
    assert!(c.undo());
    assert_content(&c.snapshot().document, &document);
    assert!(!c.can_undo());
    assert!(c.redo());
    assert_eq!(c.snapshot().document, applied.document);
}

#[test]
fn reverb_return_rejects_unsafe_moves_without_mutating_the_project() {
    use studio_domain::{
        AutomationInterpolation, AutomationPointInput, EffectControlParameter, ParameterAddress,
    };
    let rejected = |document, track, device| {
        let mut c = ProjectController::new(document).unwrap();
        let before = c.snapshot().clone();
        assert!(
            c.execute(EditCommand::MoveReverbToReturn { track, device })
                .is_err()
        );
        assert_eq!(c.snapshot(), &before);
        assert!(!c.can_undo());
    };
    let mut document = ProjectDocument::new("Refus");
    let track = document.create_audio_track("Source".into()).unwrap();
    let bus = document.create_bus_track("Aux".into()).unwrap();
    let device = document.add_effect(track, reverb(0.25)).unwrap();
    let other = document.add_effect(bus, reverb(0.5)).unwrap();
    rejected(document.clone(), bus, other);
    rejected(document.clone(), track, other);

    let mut bypassed = document.clone();
    bypassed.set_effect(device, reverb(0.25), true).unwrap();
    rejected(bypassed, track, device);
    let mut longer = document.clone();
    let delay = longer.add_effect(track, echo()).unwrap();
    rejected(longer.clone(), track, device);
    rejected(longer, track, delay);

    let mut automated = document.clone();
    automated
        .set_automation(
            ParameterAddress::EffectControl {
                track,
                device,
                parameter: EffectControlParameter::Mix,
            },
            true,
            AutomationInterpolation::Linear,
            vec![AutomationPointInput {
                id: None,
                position: beat(0),
                value: 0.1,
            }],
        )
        .unwrap();
    rejected(automated, track, device);
    let mut sent = document.clone();
    sent.add_send(track, bus, 0.5, SendTap::PostFader).unwrap();
    rejected(sent, track, device);
    let mut detector = document.clone();
    let compressor = detector
        .add_effect(
            bus,
            EffectProgram::Compressor {
                threshold_db: -18.0,
                ratio: 4.0,
                attack_ms: 5.0,
                release_ms: 100.0,
                makeup_db: 0.0,
                lookahead_ms: 3.0,
                mix: 1.0,
            },
        )
        .unwrap();
    detector
        .set_sidechain(compressor, Some(track), 0.5, SendTap::PreFader)
        .unwrap();
    rejected(detector, track, device);

    for _ in document.tracks().len()..studio_realtime_contracts::MAX_TRACKS {
        document.create_audio_track("Autre".into()).unwrap();
    }
    rejected(document, track, device);

    let mut frozen = ProjectDocument::new("Gel");
    let clip = frozen
        .create_instrument_clip(
            "Synthé".into(),
            beat(0),
            beat(2),
            SynthParameters::default(),
        )
        .unwrap();
    let track = frozen.placement(clip).unwrap().track();
    let device = frozen.add_effect(track, reverb(0.25)).unwrap();
    frozen.freeze_track(track, asset()).unwrap();
    rejected(frozen, track, device);
}
