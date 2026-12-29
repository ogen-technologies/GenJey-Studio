use super::*;
use crate::NoteInput;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn input(name: &str, count: usize) -> NotePatternInput {
    NotePatternInput {
        channel: 0,
        controllers: vec![],
        name: name.into(),
        length: beat(4),
        notes: (0..count)
            .map(|n| NoteInput {
                key: 60 + (n % 3) as u8,
                velocity: 127,
                start: BeatTime::from_ticks(137),
                length: BeatTime::from_ticks(48_001),
            })
            .collect(),
    }
}

#[test]
fn batch_preserves_duplicates_offgrid_order_scope_and_canonical_content() {
    let mut document = ProjectDocument::new("Existing");
    let old_clip = document
        .create_instrument_clip(
            "Existing synth".into(),
            BeatTime::ZERO,
            beat(8),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(old_clip, 36, 91, BeatTime::ZERO, beat(1))
        .unwrap();
    document.set_tempo(137_125).unwrap();
    document.numerator = 7;
    document.denominator = 8;
    let before = document.clone();
    let params = SynthParameters {
        gain: 0.17,
        ..SynthParameters::default()
    };
    let mut first = input("Accord\ncanal 1", 4);
    first.notes[3] = first.notes[0].clone();
    let mut second = input("Deuxième canal", 1);
    second.length = beat(12);
    second.notes[0].start = beat(7);
    let inputs = vec![first, second];
    let clips = document
        .import_note_patterns(inputs.clone(), beat(3), params)
        .unwrap();
    assert_eq!(clips.len(), 2);
    assert_eq!(document.next_id, before.next_id + 4 * 2 + 5);
    assert_eq!(document.time_signature(), (7, 8));
    assert_eq!(document.tempo_milli_bpm(), before.tempo_milli_bpm());
    assert_eq!(document.tracks()[0], before.tracks()[0]);
    assert_eq!(document.devices()[0], before.devices()[0]);
    assert_eq!(document.patterns()[0], before.patterns()[0]);
    assert_eq!(document.clips()[0], before.clips()[0]);
    assert_eq!(document.assets(), before.assets());
    for (clip, expected) in clips.into_iter().zip(&inputs) {
        let placement = document.placement(clip).unwrap();
        assert_eq!(placement.start(), beat(3));
        let track = document.track(placement.track()).unwrap();
        assert_eq!(track.kind(), TrackKind::Instrument);
        let device = document.device(track.device().unwrap()).unwrap();
        assert_eq!(device.kind(), &DeviceKind::SubtractiveSynth(params));
        let pattern = document.pattern_for_clip(clip).unwrap();
        assert_eq!(pattern.name(), expected.name);
        assert_eq!(pattern.length(), expected.length);
        assert_eq!(document.clip(clip).unwrap().length(), expected.length);
        let actual: Vec<_> = pattern
            .notes()
            .iter()
            .map(|n| NoteInput {
                key: n.key(),
                velocity: n.velocity(),
                start: n.start(),
                length: n.length(),
            })
            .collect();
        assert_eq!(actual, expected.notes);
    }
    document.validate().unwrap();

    let mut boundary = ProjectDocument::new("Exact hour");
    let one_beat = NotePatternInput {
        length: beat(1),
        ..input("Last beat", 1)
    };
    boundary
        .import_note_patterns(vec![one_beat], beat(7199), params)
        .unwrap();
    assert_eq!(boundary.end(), beat(7200));
    boundary.validate().unwrap();
}

#[test]
fn every_invalid_late_part_or_note_refuses_without_any_mutation() {
    let mut document = ProjectDocument::new("Atomic");
    let before = document.clone();
    let mut invalid = vec![
        input("Empty notes", 0),
        input("Excess notes", MAX_PATTERN_NOTES + 1),
        input(&"é".repeat(257), 1),
    ];
    for length in [
        BeatTime::ZERO,
        BeatTime::from_ticks(-1),
        BeatTime::from_ticks(i64::MAX),
    ] {
        invalid.push(NotePatternInput {
            length,
            ..input("Invalid length", 1)
        });
    }
    for note in [
        NoteInput {
            key: 128,
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            velocity: 0,
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            velocity: 128,
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            start: BeatTime::from_ticks(-1),
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            start: beat(4),
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            length: BeatTime::ZERO,
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            length: BeatTime::from_ticks(-1),
            ..input("", 1).notes.remove(0)
        },
        NoteInput {
            start: BeatTime::from_ticks(i64::MAX),
            length: BeatTime::from_ticks(1),
            ..input("", 1).notes.remove(0)
        },
    ] {
        let mut bad = input("Bad last note", 2);
        bad.notes.push(note);
        invalid.push(bad);
    }
    for bad in invalid {
        assert!(
            document
                .import_note_patterns(
                    vec![input("First valid", 3), bad],
                    BeatTime::ZERO,
                    SynthParameters::default()
                )
                .is_err()
        );
        assert_eq!(document, before);
    }
    for patterns in [vec![], vec![input("Too many parts", 1); MAX_TRACKS + 1]] {
        assert!(
            document
                .import_note_patterns(patterns, BeatTime::ZERO, SynthParameters::default())
                .is_err()
        );
        assert_eq!(document, before);
    }
    for start in [
        BeatTime::from_ticks(-1),
        beat(32_001),
        BeatTime::from_ticks(i64::MAX),
        beat(7199),
    ] {
        assert!(
            document
                .import_note_patterns(
                    vec![input("Bad position", 1)],
                    start,
                    SynthParameters::default()
                )
                .is_err()
        );
        assert_eq!(document, before);
    }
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
            release_ms: f32::INFINITY,
            ..SynthParameters::default()
        },
    ] {
        assert!(
            document
                .import_note_patterns(vec![input("Bad synth", 1)], BeatTime::ZERO, params)
                .is_err()
        );
        assert_eq!(document, before);
    }
}

#[test]
fn capacities_and_identifier_reservation_are_checked_for_the_whole_batch() {
    let mut full = ProjectDocument::new("Tracks");
    full.import_note_patterns(
        vec![input("All tracks", 1); MAX_TRACKS],
        BeatTime::ZERO,
        SynthParameters::default(),
    )
    .unwrap();
    full.validate().unwrap();
    let before = full.clone();
    assert!(
        full.import_note_patterns(
            vec![input("Extra", 1)],
            BeatTime::ZERO,
            SynthParameters::default()
        )
        .is_err()
    );
    assert_eq!(full, before);

    let mut almost_full = ProjectDocument::new("One track left");
    almost_full
        .import_note_patterns(
            vec![input("Existing", 1); MAX_TRACKS - 1],
            BeatTime::ZERO,
            SynthParameters::default(),
        )
        .unwrap();
    let before = almost_full.clone();
    assert!(
        almost_full
            .import_note_patterns(
                vec![input("Batch", 1); 2],
                BeatTime::ZERO,
                SynthParameters::default()
            )
            .is_err()
    );
    assert_eq!(almost_full, before);
    almost_full
        .import_note_patterns(
            vec![input("Last slot", 1)],
            BeatTime::ZERO,
            SynthParameters::default(),
        )
        .unwrap();
    assert_eq!(almost_full.tracks().len(), MAX_TRACKS);

    let mut exhausted = ProjectDocument::new("IDs");
    exhausted.next_id = u64::MAX - 15;
    exhausted.validate().unwrap();
    let before = exhausted.clone();
    assert!(
        exhausted
            .import_note_patterns(
                vec![input("No IDs", 1)],
                BeatTime::ZERO,
                SynthParameters::default()
            )
            .is_err()
    );
    assert_eq!(exhausted, before);

    let mut reserved = ProjectDocument::with_id("Skip project ID", ProjectId::new(5)).unwrap();
    reserved
        .import_note_patterns(
            vec![input("Unique IDs", 1)],
            BeatTime::ZERO,
            SynthParameters::default(),
        )
        .unwrap();
    reserved.validate().unwrap();
    assert_eq!(reserved.next_id, 8);

    // A valid document can have unassigned devices/patterns. Their capacity is
    // consumed too; count all entities, not just tracks with visible clips.
    for capacity in ["devices", "patterns", "clips"] {
        let mut document = ProjectDocument::new(capacity);
        if capacity == "devices" {
            for _ in 0..MAX_TRACKS {
                let id = DeviceId::new(document.next());
                document.devices.push(DeviceInstance {
                    id,
                    kind: DeviceKind::SubtractiveSynth(SynthParameters::default()),
                });
            }
        } else if capacity == "patterns" {
            for _ in 0..MAX_CLIPS {
                let id = PatternId::new(document.next());
                document.patterns.push(NotePattern {
                    channel: 0,
                    controllers: vec![],
                    id,
                    name: "Unused".into(),
                    length: beat(4),
                    notes: vec![],
                });
            }
        } else {
            let hash = "7".repeat(64);
            let asset = MediaAsset::new(
                AssetId::new(0),
                hash.clone(),
                format!("media/{hash}.wav"),
                8000,
                1,
                SourceFrame(8000),
            )
            .unwrap();
            let clip = document
                .import_audio(asset, "Original".into(), BeatTime::ZERO)
                .unwrap();
            for _ in 1..MAX_CLIPS {
                document.duplicate_clip(clip, BeatTime::ZERO).unwrap();
            }
        }
        document.validate().unwrap();
        let before = document.clone();
        assert!(
            document
                .import_note_patterns(
                    vec![input("Extra", 1)],
                    BeatTime::ZERO,
                    SynthParameters::default()
                )
                .is_err(),
            "{capacity}"
        );
        assert_eq!(document, before);
    }
}

#[test]
fn exact_note_budget_is_accepted_without_dropping_duplicates_and_plus_one_is_atomic() {
    let mut document = ProjectDocument::new("100k batch");
    let mut patterns = vec![input("Full pattern", MAX_PATTERN_NOTES); 24];
    patterns.push(input(
        "Remaining",
        MAX_PROJECT_NOTES - 24 * MAX_PATTERN_NOTES,
    ));
    document
        .import_note_patterns(patterns, BeatTime::ZERO, SynthParameters::default())
        .unwrap();
    assert_eq!(document.note_count(), MAX_PROJECT_NOTES);
    assert_eq!(document.patterns()[0].notes().len(), MAX_PATTERN_NOTES);
    document.validate().unwrap();
    let before = document.clone();
    assert!(
        document
            .import_note_patterns(
                vec![input("Extra note", 1)],
                BeatTime::ZERO,
                SynthParameters::default()
            )
            .is_err()
    );
    assert_eq!(document, before);

    let mut document = ProjectDocument::new("100001 batch");
    let before = document.clone();
    let mut patterns = vec![input("Full pattern", MAX_PATTERN_NOTES); 24];
    patterns.push(input(
        "One too many",
        MAX_PROJECT_NOTES - 24 * MAX_PATTERN_NOTES + 1,
    ));
    assert!(
        document
            .import_note_patterns(patterns, BeatTime::ZERO, SynthParameters::default())
            .is_err()
    );
    assert_eq!(document, before);
}
