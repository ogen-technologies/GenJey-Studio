use super::*;
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn instrument() -> (ProjectDocument, ClipId) {
    let mut project = ProjectDocument::new("Notes");
    let clip = project
        .create_instrument_clip(
            "Synth".into(),
            BeatTime::ZERO,
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    (project, clip)
}
#[test]
fn off_grid_simultaneous_and_variable_notes_survive_canonical_view_reads() {
    let (mut document, clip) = instrument();
    let id = document
        .add_note(
            clip,
            60,
            100,
            BeatTime::from_ticks(137),
            BeatTime::from_ticks(11_337),
        )
        .unwrap();
    let other = document
        .add_note(clip, 60, 23, BeatTime::from_ticks(137), beat(2))
        .unwrap();
    let before = document.clone();
    for _ in 0..20 {
        let pattern = document.pattern_for_clip(clip).unwrap();
        assert_eq!(pattern.notes()[0].id(), id);
        assert_eq!(pattern.notes()[1].id(), other);
        assert_eq!(pattern.notes()[0].start().ticks(), 137);
        assert_eq!(pattern.notes()[0].length().ticks(), 11_337);
        assert_eq!(document.clip(clip).unwrap().asset(), None);
        assert_eq!(document.clip(clip).unwrap().source_offset(), None);
    }
    assert_eq!(document, before);
    document.validate().unwrap();
}
#[test]
fn duplication_detaches_pattern_and_note_ids_but_uses_same_track_program() {
    let (mut document, clip) = instrument();
    let note = document.add_note(clip, 60, 90, beat(1), beat(1)).unwrap();
    let copy = document.duplicate_clip(clip, beat(8)).unwrap();
    let original = document.pattern_for_clip(clip).unwrap().clone();
    let duplicate = document.pattern_for_clip(copy).unwrap().clone();
    assert_ne!(original.id(), duplicate.id());
    assert_ne!(note, duplicate.notes()[0].id());
    assert_eq!(
        document.placement(clip).unwrap().track(),
        document.placement(copy).unwrap().track()
    );
    document
        .set_note(copy, duplicate.notes()[0].id(), 67, 40, beat(2), beat(1))
        .unwrap();
    assert_eq!(document.pattern_for_clip(clip).unwrap(), &original);
    assert_eq!(document.devices().len(), 1);
    document.validate().unwrap();
}

#[test]
fn synth_program_edit_changes_only_its_device_and_preserves_all_clip_and_note_identities() {
    let (mut document, clip) = instrument();
    document
        .add_note(clip, 60, 90, BeatTime::from_ticks(137), beat(1))
        .unwrap();
    let copy = document.duplicate_clip(clip, beat(8)).unwrap();
    document
        .create_instrument_clip(
            "Other synth".into(),
            BeatTime::ZERO,
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    let device = document.tracks()[0].device().unwrap();
    for id in [clip, copy] {
        let track = document.placement(id).unwrap().track();
        assert_eq!(document.track(track).unwrap().device(), Some(device));
    }
    let params = SynthParameters {
        waveform: crate::SynthWaveform::Square,
        attack_ms: 17.25,
        decay_ms: 239.125,
        sustain: 0.45,
        release_ms: 1888.75,
        cutoff_hz: 9312.375,
        gain: 0.375,
    };
    let before = document.clone();
    let mut expected = before.clone();
    expected.devices[0].kind = DeviceKind::SubtractiveSynth(params);
    document.set_synth_parameters(device, params).unwrap();
    assert_eq!(document, expected);
    assert_eq!(document.next_id, before.next_id);
    assert_eq!(document.patterns(), before.patterns());
    assert_eq!(document.devices()[1], before.devices()[1]);
    document.validate().unwrap();
    document.set_synth_parameters(device, params).unwrap();
    assert_eq!(document, expected);
}

#[test]
fn synth_program_invalid_ids_and_each_invalid_scalar_leave_document_unchanged() {
    let (mut document, clip) = instrument();
    let note = document.add_note(clip, 60, 90, beat(1), beat(1)).unwrap();
    let device = document.tracks()[0].device().unwrap();
    let before = document.clone();
    for id in [
        0,
        u64::MAX,
        document.tracks()[0].id().get(),
        clip.get(),
        note.get(),
        document.pattern_for_clip(clip).unwrap().id().get(),
    ] {
        assert!(
            document
                .set_synth_parameters(DeviceId::new(id), SynthParameters::default())
                .is_err()
        );
        assert_eq!(document, before);
    }
    for (index, (below, above)) in [
        (0.49, 5000.5),
        (0.49, 5000.5),
        (-0.001, 1.001),
        (0.49, 10000.5),
        (19.99, 20000.5),
        (-0.001, 1.001),
    ]
    .into_iter()
    .enumerate()
    {
        for value in [below, above, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut params = SynthParameters::default();
            let field = match index {
                0 => &mut params.attack_ms,
                1 => &mut params.decay_ms,
                2 => &mut params.sustain,
                3 => &mut params.release_ms,
                4 => &mut params.cutoff_hz,
                _ => &mut params.gain,
            };
            *field = value;
            assert!(document.set_synth_parameters(device, params).is_err());
            assert_eq!(
                document, before,
                "scalar {index}={value} mutated the project"
            );
        }
    }
}

#[test]
fn synth_program_accepts_parameter_boundaries_and_preserves_float_bits() {
    let (mut document, _) = instrument();
    let device = document.tracks()[0].device().unwrap();
    for params in [
        SynthParameters {
            waveform: crate::SynthWaveform::Sine,
            attack_ms: 0.5,
            decay_ms: 0.5,
            sustain: -0.0,
            release_ms: 0.5,
            cutoff_hz: 20.0,
            gain: f32::from_bits(1),
        },
        SynthParameters {
            waveform: crate::SynthWaveform::Square,
            attack_ms: 5000.0,
            decay_ms: 5000.0,
            sustain: 1.0,
            release_ms: 10000.0,
            cutoff_hz: 20000.0,
            gain: 1.0,
        },
    ] {
        document.set_synth_parameters(device, params).unwrap();
        let DeviceKind::SubtractiveSynth(actual) = document.device(device).unwrap().kind() else {
            panic!("Expected synth device");
        };
        assert_eq!(*actual, params);
        assert_eq!(actual.sustain.to_bits(), params.sustain.to_bits());
        assert_eq!(actual.gain.to_bits(), params.gain.to_bits());
        document.validate().unwrap();
    }
}
#[test]
fn quantization_has_forward_ties_and_odd_grid_swing_and_preserves_other_properties() {
    let (mut document, clip) = instrument();
    for start in [499, 500, 1499, 1500] {
        document
            .add_note(
                clip,
                72,
                77,
                BeatTime::from_ticks(start),
                BeatTime::from_ticks(100),
            )
            .unwrap();
    }
    let old = document.pattern_for_clip(clip).unwrap().notes().to_vec();
    document
        .quantize_notes(clip, BeatTime::from_ticks(1000), 0.5)
        .unwrap();
    let notes = document.pattern_for_clip(clip).unwrap().notes();
    assert_eq!(
        notes.iter().map(|n| n.start().ticks()).collect::<Vec<_>>(),
        [0, 1250, 1250, 2000]
    );
    for (old, new) in old.iter().zip(notes) {
        assert_eq!(
            (new.id(), new.key(), new.velocity(), new.length()),
            (old.id(), old.key(), old.velocity(), old.length())
        );
    }
}
#[test]
fn rejected_quantization_and_note_edits_are_atomic_and_never_shorten() {
    let mut document = ProjectDocument::new("Limits");
    let clip = document
        .create_instrument_clip(
            "Short".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(3000),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(
            clip,
            64,
            100,
            BeatTime::from_ticks(500),
            BeatTime::from_ticks(100),
        )
        .unwrap();
    let id = document
        .add_note(
            clip,
            70,
            100,
            BeatTime::from_ticks(2700),
            BeatTime::from_ticks(300),
        )
        .unwrap();
    let before = document.clone();
    assert!(
        document
            .quantize_notes(clip, BeatTime::from_ticks(1000), 0.0)
            .is_err()
    );
    assert_eq!(document, before);
    for (key, velocity, start, length) in [
        (128, 100, 0, 100),
        (60, 0, 0, 100),
        (60, 100, -1, 100),
        (60, 100, 0, 0),
        (60, 100, i64::MAX, 1),
    ] {
        assert!(
            document
                .set_note(
                    clip,
                    id,
                    key,
                    velocity,
                    BeatTime::from_ticks(start),
                    BeatTime::from_ticks(length)
                )
                .is_err()
        );
        assert_eq!(document, before);
    }
}
#[test]
fn audio_only_transformations_on_notes_fail_without_any_mutation() {
    let (mut document, clip) = instrument();
    let before = document.clone();
    assert!(
        document
            .set_fades(clip, BeatTime::ZERO, BeatTime::ZERO)
            .is_err()
    );
    assert!(document.split_clip(clip, beat(1)).is_err());
    assert!(document.trim_clip(clip, beat(1), BeatTime::ZERO).is_err());
    assert!(document.set_clip_properties(clip, 0.5, true).is_err());
    assert_eq!(document, before);
    document.set_clip_properties(clip, 0.5, false).unwrap();
    document.validate().unwrap();
}
#[test]
fn validation_accepts_shared_pattern_and_rejects_null_counter_and_cross_type_identity() {
    let (mut document, clip) = instrument();
    document
        .add_note(clip, 60, 90, BeatTime::ZERO, beat(1))
        .unwrap();
    let copy = document.duplicate_clip(clip, beat(8)).unwrap();
    let original_content = document.clip(clip).unwrap().content;
    let mut linked = document.clone();
    linked
        .clips
        .iter_mut()
        .find(|c| c.id == copy)
        .unwrap()
        .content = original_content;
    linked.validate().unwrap();
    let mut invalid = ProjectDocument::new("Bad counter");
    invalid.next_id = 0;
    assert!(invalid.validate().is_err());
    let mut invalid = document.clone();
    invalid.patterns[0].notes[0].id = NoteId::new(invalid.devices[0].id().get());
    assert!(invalid.validate().is_err());
}
#[test]
fn synth_params_time_and_pattern_note_budgets_are_validated_before_mutation() {
    let (mut document, clip) = instrument();
    for i in 0..4096 {
        document
            .add_note(
                clip,
                60,
                90,
                BeatTime::from_ticks(i),
                BeatTime::from_ticks(1),
            )
            .unwrap();
    }
    let before = document.clone();
    assert!(
        document
            .add_note(clip, 60, 90, BeatTime::ZERO, beat(1))
            .is_err()
    );
    assert_eq!(document, before);
    for params in [
        SynthParameters {
            gain: f32::NAN,
            ..SynthParameters::default()
        },
        SynthParameters {
            attack_ms: 0.0,
            ..SynthParameters::default()
        },
        SynthParameters {
            cutoff_hz: 20001.0,
            ..SynthParameters::default()
        },
    ] {
        assert!(
            document
                .create_instrument_clip("Bad".into(), BeatTime::ZERO, beat(4), params)
                .is_err()
        );
        assert_eq!(document, before);
    }
    assert!(
        document
            .duplicate_clip(clip, BeatTime::from_ticks(i64::MAX))
            .is_err()
    );
    assert_eq!(document, before);
}
#[test]
fn tempo_changes_leave_note_beats_and_durations_exact() {
    let (mut document, clip) = instrument();
    document
        .add_note(clip, 60, 90, BeatTime::from_ticks(1357), beat(2))
        .unwrap();
    let pattern = document.pattern_for_clip(clip).unwrap().clone();
    for tempo in [20_000, 137_123, 300_000, 120_000] {
        document.set_tempo(tempo).unwrap();
        assert_eq!(document.pattern_for_clip(clip).unwrap(), &pattern);
        document.validate().unwrap();
    }
}

#[test]
fn persisted_track_color_is_bounded_before_project_admission() {
    let (mut document, _) = instrument();
    document.tracks[0].color = "x".repeat(65);
    assert!(document.validate().is_err());
    document.tracks[0].color = "x".repeat(64);
    assert!(document.validate().is_ok());
}

#[test]
fn musical_hour_limit_uses_exact_ticks_independent_of_sample_rate() {
    for offset in [-19, -6, -1, 0, 1, 6, 19] {
        let mut document = ProjectDocument::new("Exact hour");
        let before = document.clone();
        let result = document.create_instrument_clip(
            "Synth".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(7200 * TICKS_PER_BEAT + offset),
            SynthParameters::default(),
        );
        if offset > 0 {
            assert!(result.is_err(), "offset {offset}");
            assert_eq!(document, before);
        } else {
            result.unwrap();
            document.validate().unwrap();
        }
    }
}
