use super::*;
use studio_realtime_contracts::{EffectProgram, MAX_TRACK_EFFECTS};

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn source() -> MediaAsset {
    let hash = "7".repeat(64);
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
fn audio() -> (ProjectDocument, TrackId, ClipId) {
    let mut doc = ProjectDocument::new("Tracks");
    let track = doc.create_audio_track("Sample".into()).unwrap();
    let clip = doc.import_audio_to_track(track, source(), beat(2)).unwrap();
    (doc, track, clip)
}
fn delay() -> EffectProgram {
    EffectProgram::Delay {
        time_ms: 137.0,
        feedback: 0.5,
        mix: 0.4,
    }
}

#[test]
fn empty_tracks_have_stable_identities_and_reordering_only_changes_visual_order() {
    let mut doc = ProjectDocument::new("Empty");
    let a = doc.create_audio_track("Voix".into()).unwrap();
    let b = doc.create_audio_track("Basse".into()).unwrap();
    let c = doc.create_audio_track("Batterie".into()).unwrap();
    assert!(doc.clips().is_empty());
    assert!(doc.devices().is_empty());
    doc.set_track_identity(b, "Basse électrique".into(), "#A012fe".into())
        .unwrap();
    let expected = doc.clone();
    doc.move_track(c, Some(a)).unwrap();
    assert_eq!(
        doc.tracks().iter().map(Track::id).collect::<Vec<_>>(),
        [c, a, b]
    );
    doc.move_track(c, None).unwrap();
    assert_eq!(doc, expected);
    doc.move_track(a, Some(a)).unwrap();
    assert_eq!(doc, expected);
    for (name, color) in [
        ("", "#112233"),
        ("   ", "#112233"),
        ("Bass", "red"),
        ("Bass", "#12xz34"),
        ("Bass", "#11223344"),
    ] {
        assert!(
            doc.set_track_identity(b, name.into(), color.into())
                .is_err()
        );
        assert_eq!(doc, expected);
    }
    assert!(
        doc.set_track_identity(b, "é".repeat(257), "#112233".into())
            .is_err()
    );
    assert_eq!(doc, expected);
    assert!(doc.move_track(a, Some(TrackId::new(0))).is_err());
    assert_eq!(doc, expected);
    expected.validate().unwrap();
}

#[test]
fn empty_instrument_can_receive_independent_patterns_without_new_tracks_or_devices() {
    let mut doc = ProjectDocument::new("Compose");
    let track = doc
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    assert!(doc.clips().is_empty());
    let device = doc.track(track).unwrap().device().unwrap();
    let first = doc.add_note_clip(track, beat(0), beat(8)).unwrap();
    let second = doc.add_note_clip(track, beat(8), beat(8)).unwrap();
    let note = doc
        .add_note(first, 60, 100, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    assert_ne!(
        doc.pattern_for_clip(first).unwrap().id(),
        doc.pattern_for_clip(second).unwrap().id()
    );
    assert_eq!(doc.pattern_for_clip(first).unwrap().notes()[0].id(), note);
    assert!(doc.pattern_for_clip(second).unwrap().notes().is_empty());
    assert_eq!(doc.tracks().len(), 1);
    assert_eq!(doc.devices().len(), 1);
    assert_eq!(doc.track(track).unwrap().device(), Some(device));
    doc.validate().unwrap();
    let before = doc.clone();
    for (start, length) in [
        (beat(-1), beat(1)),
        (beat(0), beat(0)),
        (beat(1), BeatTime::from_ticks(i64::MAX)),
    ] {
        assert!(doc.add_note_clip(track, start, length).is_err());
        assert_eq!(doc, before);
    }
    assert!(
        doc.add_note_clip(TrackId::new(0), beat(0), beat(1))
            .is_err()
    );
    assert_eq!(doc, before);
}

#[test]
fn solo_does_not_rewrite_mutes_gains_pans_or_other_solos() {
    let mut doc = ProjectDocument::new("Solo");
    let a = doc.create_audio_track("A".into()).unwrap();
    let b = doc.create_audio_track("B".into()).unwrap();
    doc.set_track_mix(a, 0.7, -0.25, true).unwrap();
    doc.set_track_mix(b, 0.4, 0.75, false).unwrap();
    let mut expected = doc.clone();
    expected.tracks[0].solo = true;
    doc.set_track_solo(a, true).unwrap();
    assert_eq!(doc, expected);
    doc.set_track_solo(b, true).unwrap();
    assert!(doc.track(a).unwrap().solo());
    assert!(doc.track(a).unwrap().muted());
    doc.set_track_solo(a, false).unwrap();
    assert!(doc.track(b).unwrap().solo());
    assert_eq!(doc.track(b).unwrap().gain(), 0.4);
    doc.validate().unwrap();
}

#[test]
fn scoped_audio_import_reuses_only_matching_immutable_media_and_rejects_conflicts_atomically() {
    let (mut doc, track, first) = audio();
    let original_asset = doc.assets()[0].clone();
    let second = doc.import_audio_to_track(track, source(), beat(4)).unwrap();
    assert_ne!(first, second);
    assert_eq!(doc.assets(), std::slice::from_ref(&original_asset));
    assert_eq!(doc.tracks().len(), 1);
    let before = doc.clone();
    let mut contradictory = source();
    contradictory.channels = 1;
    assert!(
        doc.import_audio_to_track(track, contradictory, beat(0))
            .is_err()
    );
    assert_eq!(doc, before);
    assert!(
        doc.import_audio_to_track(track, source(), beat(7199))
            .is_err()
    );
    assert_eq!(doc, before);
    let instrument = doc
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let before = doc.clone();
    assert!(
        doc.import_audio_to_track(instrument, source(), beat(0))
            .is_err()
    );
    assert!(doc.add_note_clip(track, beat(0), beat(4)).is_err());
    assert_eq!(doc, before);
}

#[test]
fn clip_transfer_keeps_instance_identity_and_properties_and_rejects_incompatible_track() {
    let (mut doc, source_track, clip) = audio();
    doc.set_clip_properties(clip, 0.35, true).unwrap();
    let destination = doc.create_audio_track("FX".into()).unwrap();
    let instrument = doc
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let original = doc.clip(clip).unwrap().clone();
    doc.move_clip_to_track(clip, destination, beat(10)).unwrap();
    assert_eq!(doc.clip(clip).unwrap(), &original);
    assert_eq!(doc.placement(clip).unwrap().track(), destination);
    assert_eq!(doc.placement(clip).unwrap().start(), beat(10));
    let before = doc.clone();
    for (target, start) in [
        (instrument, beat(0)),
        (TrackId::new(0), beat(0)),
        (source_track, beat(-1)),
        (source_track, BeatTime::from_ticks(i64::MAX)),
    ] {
        assert!(doc.move_clip_to_track(clip, target, start).is_err());
        assert_eq!(doc, before);
    }
    let notes = doc.add_note_clip(instrument, beat(0), beat(4)).unwrap();
    let before = doc.clone();
    assert!(doc.move_clip_to_track(notes, destination, beat(0)).is_err());
    assert_eq!(doc, before);
}

#[test]
fn isolated_audio_clip_keeps_exact_instance_media_mix_and_independent_insert_state() {
    let (mut doc, track, clip) = audio();
    let sibling = doc.duplicate_clip(clip, beat(6)).unwrap();
    doc.set_track_mix(track, 0.7, -0.2, true).unwrap();
    doc.set_track_solo(track, true).unwrap();
    doc.set_fades(clip, BeatTime::from_ticks(137), BeatTime::from_ticks(337))
        .unwrap();
    doc.set_clip_properties(clip, 0.35, true).unwrap();
    let effect = doc.add_effect(track, delay()).unwrap();
    doc.set_effect(effect, delay(), true).unwrap();
    let original = doc.clone();
    let isolated = doc.isolate_audio_clip(clip).unwrap();
    assert_eq!(doc.clip(clip), original.clip(clip));
    assert_eq!(doc.assets(), original.assets());
    assert_eq!(
        doc.placement(clip).unwrap().start(),
        original.placement(clip).unwrap().start()
    );
    assert_eq!(doc.placement(clip).unwrap().track(), isolated);
    assert_eq!(doc.placement(sibling).unwrap().track(), track);
    let target = doc.track(isolated).unwrap();
    let source = original.track(track).unwrap();
    assert_eq!(
        (
            target.gain(),
            target.pan(),
            target.muted(),
            target.solo(),
            target.color()
        ),
        (
            source.gain(),
            source.pan(),
            source.muted(),
            source.solo(),
            source.color()
        )
    );
    let copied_effect = target.effects()[0];
    assert_ne!(copied_effect, effect);
    assert_eq!(
        doc.device(copied_effect).unwrap().kind(),
        original.device(effect).unwrap().kind()
    );
    doc.set_effect(
        copied_effect,
        EffectProgram::Drive {
            amount: 4.0,
            mix: 1.0,
        },
        false,
    )
    .unwrap();
    assert_eq!(doc.device(effect), original.device(effect));
    doc.validate().unwrap();
}

#[test]
fn duplicate_audio_track_shares_only_immutable_media_and_all_copied_clips_edit_independently() {
    let (mut doc, track, clip) = audio();
    doc.duplicate_clip(clip, beat(6)).unwrap();
    let effect = doc.add_effect(track, delay()).unwrap();
    let original = doc.clone();
    let copied = doc.duplicate_track(track).unwrap();
    assert_eq!(doc.tracks()[1].id(), copied);
    assert_eq!(doc.assets(), original.assets());
    let copied_clips: Vec<_> = doc
        .placements()
        .iter()
        .filter(|p| p.track() == copied)
        .map(|p| p.clip())
        .collect();
    assert_eq!(copied_clips.len(), 2);
    for id in &copied_clips {
        assert!(original.clip(*id).is_none());
    }
    assert_eq!(doc.track(copied).unwrap().effects().len(), 1);
    assert_ne!(doc.track(copied).unwrap().effects()[0], effect);
    doc.set_clip_properties(copied_clips[0], 0.25, false)
        .unwrap();
    assert_eq!(doc.clip(clip), original.clip(clip));
    doc.validate().unwrap();
}

#[test]
fn duplicate_drum_track_allocates_fresh_pad_pattern_note_device_clip_and_track_ids() {
    let mut doc = ProjectDocument::new("Rack");
    let clip = doc
        .create_drum_rack_clip(
            [36, 38]
                .into_iter()
                .map(|note| DrumPadImport {
                    note,
                    name: format!("Pad {note}"),
                    asset: source(),
                    params: SampleParameters::default(),
                })
                .collect(),
            "Drums".into(),
            beat(0),
            beat(8),
        )
        .unwrap();
    doc.add_note(clip, 36, 109, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    doc.duplicate_clip(clip, beat(8)).unwrap();
    let track = doc.placement(clip).unwrap().track();
    doc.add_effect(track, EffectProgram::LowPass { cutoff_hz: 2000.0 })
        .unwrap();
    let original = doc.clone();
    let copy = doc.duplicate_track(track).unwrap();
    let old_ids: std::collections::HashSet<_> = original
        .tracks()
        .iter()
        .map(|t| t.id().get())
        .chain(original.clips().iter().map(|c| c.id().get()))
        .chain(original.devices().iter().map(|d| d.id().get()))
        .chain(original.patterns().iter().map(|p| p.id().get()))
        .chain(
            original
                .patterns()
                .iter()
                .flat_map(|p| p.notes().iter().map(|n| n.id().get())),
        )
        .chain(
            original
                .devices()
                .iter()
                .filter_map(|d| match d.kind() {
                    DeviceKind::DrumRack(pads) => Some(pads),
                    _ => None,
                })
                .flatten()
                .map(|p| p.id().get()),
        )
        .collect();
    let copied_device = doc.track(copy).unwrap().device().unwrap();
    assert!(!old_ids.contains(&copy.get()));
    assert!(!old_ids.contains(&copied_device.get()));
    let DeviceKind::DrumRack(pads) = doc.device(copied_device).unwrap().kind() else {
        panic!("Rack");
    };
    let pads = pads.clone();
    assert!(pads.iter().all(|p| !old_ids.contains(&p.id().get())));
    assert_eq!(doc.assets(), original.assets());
    let copied_clips: Vec<_> = doc
        .placements()
        .iter()
        .filter(|p| p.track() == copy)
        .map(|p| p.clip())
        .collect();
    for id in copied_clips {
        let pattern = doc.pattern_for_clip(id).unwrap();
        assert!(!old_ids.contains(&id.get()));
        assert!(!old_ids.contains(&pattern.id().get()));
        assert!(
            pattern
                .notes()
                .iter()
                .all(|n| !old_ids.contains(&n.id().get()))
        );
        let note = pattern.notes()[0].id();
        doc.set_note(id, note, 38, 60, beat(1), beat(1)).unwrap();
    }
    assert_eq!(doc.pattern_for_clip(clip), original.pattern_for_clip(clip));
    doc.set_drum_pad_parameters(
        copied_device,
        pads[0].id(),
        SampleParameters {
            gain: 0.25,
            ..SampleParameters::default()
        },
    )
    .unwrap();
    assert_eq!(
        doc.device(original.track(track).unwrap().device().unwrap()),
        original.device(original.track(track).unwrap().device().unwrap())
    );
    doc.validate().unwrap();
}

#[test]
fn removing_track_discards_only_owned_editable_objects_and_retains_every_media_asset() {
    let (mut doc, audio_track, _) = audio();
    let synth = doc
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let clip = doc.add_note_clip(synth, beat(0), beat(8)).unwrap();
    doc.add_note(clip, 60, 100, beat(0), beat(1)).unwrap();
    doc.add_effect(synth, delay()).unwrap();
    let before = doc.clone();
    doc.remove_track(synth).unwrap();
    assert!(doc.track(synth).is_none());
    assert!(doc.patterns().is_empty());
    assert!(doc.devices().is_empty());
    assert_eq!(doc.assets(), before.assets());
    assert_eq!(doc.clips().len(), 1);
    doc.remove_track(audio_track).unwrap();
    assert!(doc.tracks().is_empty());
    assert!(doc.clips().is_empty());
    assert!(doc.placements().is_empty());
    assert_eq!(doc.assets(), before.assets());
    doc.validate().unwrap();
}

#[test]
fn effect_chain_orders_all_programs_bypasses_and_enforces_ownership_and_capacity() {
    let (mut doc, track, _) = audio();
    let other = doc.create_audio_track("Other".into()).unwrap();
    let filter = doc
        .add_effect(track, EffectProgram::LowPass { cutoff_hz: 2000.0 })
        .unwrap();
    let drive = doc
        .add_effect(
            track,
            EffectProgram::Drive {
                amount: 4.0,
                mix: 0.25,
            },
        )
        .unwrap();
    let echo = doc.add_effect(track, delay()).unwrap();
    doc.move_effect(track, echo, Some(filter)).unwrap();
    assert_eq!(doc.track(track).unwrap().effects(), [echo, filter, drive]);
    doc.move_effect(track, echo, None).unwrap();
    assert_eq!(doc.track(track).unwrap().effects(), [filter, drive, echo]);
    let before = doc.clone();
    doc.move_effect(track, echo, Some(echo)).unwrap();
    assert_eq!(doc, before);
    doc.set_effect(echo, delay(), true).unwrap();
    assert!(matches!(
        doc.device(echo).unwrap().kind(),
        DeviceKind::Effect { bypassed: true, .. }
    ));
    doc.add_effect(track, delay()).unwrap();
    assert_eq!(doc.track(track).unwrap().effects().len(), MAX_TRACK_EFFECTS);
    let before = doc.clone();
    assert!(doc.add_effect(track, delay()).is_err());
    assert!(doc.move_effect(other, echo, None).is_err());
    assert!(
        doc.move_effect(track, echo, Some(DeviceId::new(0)))
            .is_err()
    );
    assert!(doc.remove_effect(other, echo).is_err());
    assert!(doc.set_effect(DeviceId::new(0), delay(), false).is_err());
    assert_eq!(doc, before);
    doc.remove_effect(track, drive).unwrap();
    assert!(doc.device(drive).is_none());
    assert_eq!(doc.track(track).unwrap().effects().len(), 3);
    doc.validate().unwrap();
}

#[test]
fn invalid_effect_scalars_do_not_consume_ids_or_edit_state() {
    let (mut doc, track, _) = audio();
    let effect = doc.add_effect(track, delay()).unwrap();
    let before = doc.clone();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for program in [
            EffectProgram::LowPass { cutoff_hz: value },
            EffectProgram::Drive {
                amount: value,
                mix: 0.5,
            },
            EffectProgram::Drive {
                amount: 4.0,
                mix: value,
            },
            EffectProgram::Delay {
                time_ms: value,
                feedback: 0.5,
                mix: 0.5,
            },
            EffectProgram::Delay {
                time_ms: 20.0,
                feedback: value,
                mix: 0.5,
            },
            EffectProgram::Delay {
                time_ms: 20.0,
                feedback: 0.5,
                mix: value,
            },
        ] {
            assert!(doc.add_effect(track, program).is_err());
            assert!(doc.set_effect(effect, program, false).is_err());
            assert_eq!(doc, before);
        }
    }
    for program in [
        EffectProgram::LowPass { cutoff_hz: 19.9 },
        EffectProgram::LowPass { cutoff_hz: 20001.0 },
        EffectProgram::Drive {
            amount: 16.1,
            mix: 0.5,
        },
        EffectProgram::Delay {
            time_ms: 1001.0,
            feedback: 0.5,
            mix: 0.5,
        },
        EffectProgram::Delay {
            time_ms: 20.0,
            feedback: 0.751,
            mix: 0.5,
        },
    ] {
        assert!(doc.set_effect(effect, program, false).is_err());
        assert_eq!(doc, before);
    }
}

#[test]
fn persisted_insert_references_reject_absent_shared_wrong_kind_and_excessive_chain() {
    let (mut doc, track, _) = audio();
    let other = doc.create_audio_track("Other".into()).unwrap();
    let effect = doc.add_effect(track, delay()).unwrap();
    let valid = doc.clone();
    doc.tracks[1].effects.push(effect);
    assert!(doc.validate().is_err());
    let mut doc = valid.clone();
    doc.tracks[0].effects.push(effect);
    assert!(doc.validate().is_err());
    let mut doc = valid.clone();
    doc.tracks[0].effects[0] = DeviceId::new(0);
    assert!(doc.validate().is_err());
    let mut doc = valid.clone();
    let synth = doc
        .create_instrument_track("Synth".into(), SynthParameters::default())
        .unwrap();
    let device = doc.track(synth).unwrap().device().unwrap();
    doc.tracks
        .iter_mut()
        .find(|t| t.id == other)
        .unwrap()
        .effects
        .push(device);
    assert!(doc.validate().is_err());
    let mut doc = valid;
    for _ in 1..MAX_TRACK_EFFECTS {
        doc.add_effect(track, delay()).unwrap();
    }
    doc.tracks[0].effects.push(effect);
    assert!(doc.validate().is_err());
}

#[test]
fn track_limits_identifier_exhaustion_and_long_utf8_copy_names_leave_rejections_atomic() {
    let (mut doc, track, clip) = audio();
    doc.set_track_identity(track, "é".repeat(256), "#112233".into())
        .unwrap();
    let copied = doc.duplicate_track(track).unwrap();
    assert!(doc.track(copied).unwrap().name().len() <= 512);
    while doc.tracks.len() < MAX_TRACKS {
        doc.create_audio_track("Empty".into()).unwrap();
    }
    let before = doc.clone();
    assert!(doc.create_audio_track("One more".into()).is_err());
    assert!(
        doc.create_instrument_track("One more".into(), SynthParameters::default())
            .is_err()
    );
    assert!(doc.duplicate_track(track).is_err());
    assert!(doc.isolate_audio_clip(clip).is_err());
    assert_eq!(doc, before);
    let (mut doc, track, _) = audio();
    doc.next_id = u64::MAX - 11;
    let before = doc.clone();
    assert!(doc.duplicate_track(track).is_err());
    assert!(
        doc.create_instrument_track("Synth".into(), SynthParameters::default())
            .is_err()
    );
    assert_eq!(doc, before);
}

#[test]
fn isolating_overlapping_samples_with_active_drive_is_rejected_without_changing_sound_or_ids() {
    let (mut doc, track, clip) = audio();
    let sibling = doc.duplicate_clip(clip, beat(3)).unwrap();
    let drive = doc
        .add_effect(
            track,
            EffectProgram::Drive {
                amount: 4.0,
                mix: 0.5,
            },
        )
        .unwrap();
    let before = doc.clone();
    let error = doc.isolate_audio_clip(clip).unwrap_err();
    assert!(error.to_string().contains("somme saturée"));
    assert_eq!(doc, before);
    doc.set_effect(
        drive,
        EffectProgram::Drive {
            amount: 4.0,
            mix: 0.5,
        },
        true,
    )
    .unwrap();
    assert!(doc.isolate_audio_clip(clip).is_ok());
    assert_eq!(doc.placement(sibling).unwrap().track(), track);
    let (mut doc, track, clip) = audio();
    doc.duplicate_clip(clip, beat(4)).unwrap(); // Exact adjacent boundary is not overlap.
    doc.add_effect(
        track,
        EffectProgram::Drive {
            amount: 4.0,
            mix: 0.5,
        },
    )
    .unwrap();
    assert!(doc.isolate_audio_clip(clip).is_ok());
}

#[test]
fn stateful_insert_before_drive_rejects_multiclip_isolation_even_without_raw_overlap() {
    for stateful in [EffectProgram::LowPass { cutoff_hz: 2000.0 }, delay()] {
        let (mut doc, track, clip) = audio();
        doc.duplicate_clip(clip, beat(4)).unwrap();
        let pre = doc.add_effect(track, stateful).unwrap();
        doc.add_effect(
            track,
            EffectProgram::Drive {
                amount: 4.0,
                mix: 0.5,
            },
        )
        .unwrap();
        let before = doc.clone();
        assert!(
            doc.isolate_audio_clip(clip)
                .unwrap_err()
                .to_string()
                .contains("queues")
        );
        assert_eq!(doc, before);
        doc.set_effect(pre, stateful, true).unwrap();
        assert!(doc.isolate_audio_clip(clip).is_ok());
    }
    let (mut doc, track, clip) = audio();
    doc.duplicate_clip(clip, beat(4)).unwrap();
    doc.add_effect(
        track,
        EffectProgram::Drive {
            amount: 4.0,
            mix: 0.5,
        },
    )
    .unwrap();
    doc.add_effect(track, delay()).unwrap();
    assert!(doc.isolate_audio_clip(clip).is_ok());
}
