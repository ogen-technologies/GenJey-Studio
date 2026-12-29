use studio_domain::{
    AssetId, ClipId, MAX_MARKERS, MAX_PITCH_CENTS, MAX_STRETCH_PPM, MIN_PITCH_CENTS,
    MIN_STRETCH_PPM, MarkerId, MediaAsset, NOMINAL_STRETCH_PPM, ProjectDocument, ProjectId,
    SynthParameters, audio_output_frame, audio_source_frame, audio_source_time,
};
use studio_realtime_contracts::{BeatTime, LaunchQuantization, SourceFrame, TICKS_PER_BEAT};

const FRAMES: i64 = 4_103;

fn audio(rate: u32, tempo: u32, reverse: bool) -> (ProjectDocument, ClipId) {
    let mut d = ProjectDocument::new("Deux titres");
    d.set_tempo(tempo).unwrap();
    let hash = "3".repeat(64);
    let media = MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        rate,
        2,
        SourceFrame(FRAMES as u64),
    )
    .unwrap();
    let id = d
        .import_audio(media, "Départ".into(), BeatTime::ZERO)
        .unwrap();
    d.set_clip_properties(id, 1.0, reverse).unwrap();
    (d, id)
}

#[test]
fn signed_raster_rounds_only_once_and_matches_nominal_projects() {
    for rate in [8_000, 44_100, 48_000, 192_000] {
        for tempo in [20_000, 137_125, 300_000] {
            for stretch in [800_000, 901_231, 1_000_000, 1_249_999, 1_250_000] {
                for frame in [-57, -1, 0, 1, 29, 1_000_007, i64::from(rate) * 3600] {
                    let time = audio_source_time(frame, rate, tempo, stretch);
                    let n = i128::from(frame)
                        * i128::from(TICKS_PER_BEAT)
                        * i128::from(tempo)
                        * i128::from(stretch);
                    let d = i128::from(rate) * 60_000 * 1_000_000;
                    assert_eq!(
                        i128::from(time.ticks()),
                        n.signum() * ((n.abs() + d / 2) / d)
                    );
                    assert_eq!(audio_source_frame(time, rate, tempo, stretch), frame);
                    if stretch == NOMINAL_STRETCH_PPM {
                        assert_eq!(time, BeatTime::from_frames(frame, rate, tempo));
                    }
                    for out in [44_100, 48_000, 192_000] {
                        let ticks = audio_output_frame(frame, rate, out, stretch);
                        let numerator = i128::from(frame) * i128::from(out) * i128::from(stretch);
                        let denominator = i128::from(rate) * 1_000_000;
                        assert!(
                            (numerator - denominator * i128::from(ticks)).abs() * 2 <= denominator
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        audio_output_frame(1, 96_000, 48_000, NOMINAL_STRETCH_PPM),
        1
    );
    assert_eq!(
        audio_output_frame(-1, 96_000, 48_000, NOMINAL_STRETCH_PPM),
        -1
    );
    assert_eq!(audio_source_frame(BeatTime::ZERO, 48_000, 0, 0), 0);
    assert_eq!(
        audio_source_time(i64::MAX, 1, u32::MAX, u32::MAX).ticks(),
        i64::MAX
    );
    assert_eq!(
        audio_output_frame(i64::MIN, 1, u32::MAX, u32::MAX),
        i64::MIN
    );
}

#[test]
fn stretched_trims_and_splits_share_absolute_boundaries_through_tempo_changes() {
    for (rate, old, stretch) in [
        (44_100, 137_125, 1_035_113),
        (48_000, 97_700, MAX_STRETCH_PPM),
        (192_000, 20_000, MIN_STRETCH_PPM),
    ] {
        for reverse in [false, true] {
            let (mut d, id) = audio(rate, old, reverse);
            let original_media = d.assets().to_vec();
            d.set_audio_pitch(id, -137).unwrap();
            d.set_audio_timing(id, stretch, Some(127_501), Some(SourceFrame(1)))
                .unwrap();
            let source = |n: i64| if reverse { FRAMES - n } else { n };
            let edge = |n, tempo| audio_source_time(source(n), rate, tempo, stretch).ticks();
            let span = |a, b, tempo| BeatTime::from_ticks((edge(b, tempo) - edge(a, tempo)).abs());
            let full = d.clone();
            let last = FRAMES - 7;
            d.trim_clip(id, span(0, 13, old), span(last, FRAMES, old))
                .unwrap();
            let (left, right) = d.extension_limits(id).unwrap();
            assert_eq!(left, span(0, 13, old));
            assert_eq!(right, span(last, FRAMES, old));
            let mut restored = d.clone();
            restored
                .resize_audio_clip(
                    id,
                    BeatTime::from_ticks(-left.ticks()),
                    BeatTime::from_ticks(-right.ticks()),
                )
                .unwrap();
            assert_eq!(restored, full);
            d.set_fades(id, span(13, 19, old), span(last - 19, last, old))
                .unwrap();
            d.set_fade_power(id, true, true).unwrap();
            let middle = d.split_clip(id, span(13, 199, old)).unwrap();
            let tail = d.split_clip(middle, span(199, 701, old)).unwrap();
            for tempo in [old, 159_133, 20_000, 300_000, old] {
                d.set_tempo_preserving_audio(tempo).unwrap();
                for (part, a, b) in [(id, 13, 199), (middle, 199, 701), (tail, 701, last)] {
                    let clip = d.clip(part).unwrap();
                    assert_eq!(
                        clip.source_offset(),
                        Some(SourceFrame(source(a).min(source(b)) as u64))
                    );
                    assert_eq!(clip.source_length(), Some(SourceFrame((b - a) as u64)));
                    assert_eq!(clip.length(), span(a, b, tempo));
                    assert_eq!(d.placement(part).unwrap().start(), span(0, a, tempo));
                    assert_eq!(clip.cue(), Some(SourceFrame(1)));
                    assert_eq!(clip.source_bpm_milli(), Some(127_501));
                    assert_eq!(clip.stretch_ppm(), stretch);
                    assert_eq!(clip.pitch_cents(), -137);
                    assert_eq!(clip.reverse(), reverse);
                    assert_eq!(clip.power_in(), part == id);
                    assert_eq!(clip.power_out(), part == tail);
                }
                assert_eq!(d.end(), span(0, last, tempo));
                assert_eq!(d.assets(), original_media);
                d.validate().unwrap();
            }
        }
    }
}

#[test]
fn timing_and_power_follow_copies_and_launcher_but_remain_instance_local() {
    let (mut d, id) = audio(44_100, 137_125, true);
    let full = d.clip(id).unwrap().length();
    let third = BeatTime::from_ticks(full.ticks() / 3);
    d.set_fades(
        id,
        third,
        BeatTime::from_ticks(full.ticks() - third.ticks()),
    )
    .unwrap();
    d.set_fade_power(id, true, false).unwrap();
    d.set_audio_timing(id, MIN_STRETCH_PPM, Some(20_000), Some(SourceFrame(0)))
        .unwrap();
    let original = d.clip(id).unwrap().clone();
    assert_eq!(
        original.fade_in().ticks() + original.fade_out().ticks(),
        original.length().ticks()
    );
    let copy = d.duplicate_clip(id, original.length()).unwrap();
    let c = d.clip(copy).unwrap();
    assert_eq!(c.asset(), original.asset());
    assert_eq!(
        (c.stretch_ppm(), c.source_bpm_milli(), c.cue()),
        (800_000, Some(20_000), Some(SourceFrame(0)))
    );
    assert!(c.power_in() && !c.power_out());
    let scene = d
        .create_scene("Essai".into(), LaunchQuantization::Immediate)
        .unwrap();
    d.move_clip_to_launcher(copy, scene).unwrap();
    d.set_audio_timing(copy, MAX_STRETCH_PPM, Some(300_000), Some(SourceFrame(44)))
        .unwrap();
    d.set_fade_power(copy, false, true).unwrap();
    assert_eq!(d.clip(id).unwrap(), &original);
    assert!(d.placement(copy).is_none());
    d.set_tempo_preserving_audio(125_000).unwrap();
    assert_eq!(
        d.clip(copy).unwrap().length(),
        audio_source_time(FRAMES, 44_100, 125_000, MAX_STRETCH_PPM)
    );
    assert!(d.placement(copy).is_none());
}

#[test]
fn pitch_is_local_to_a_simple_audio_instance_and_preserves_every_time_coordinate() {
    let (mut d, id) = audio(44_100, 137_125, true);
    assert_eq!(d.clip(id).unwrap().pitch_cents(), 0);
    d.set_audio_timing(id, 1_127_309, Some(127_501), Some(SourceFrame(72)))
        .unwrap();
    let before = d.clone();
    for cents in [MIN_PITCH_CENTS, -1, 1, MAX_PITCH_CENTS] {
        d.set_audio_pitch(id, cents).unwrap();
        let clip = d.clip(id).unwrap();
        assert_eq!(clip.pitch_cents(), cents);
        assert_eq!(clip.length(), before.clip(id).unwrap().length());
        assert_eq!(clip.stretch_ppm(), 1_127_309);
        assert!(clip.reverse());
        assert_eq!(d.assets(), before.assets());
        d.validate().unwrap();
        d.set_audio_pitch(id, 0).unwrap();
        assert_eq!(d, before);
    }
    d.set_audio_pitch(id, -339).unwrap();
    let original = d.clip(id).unwrap().clone();
    let copy = d.duplicate_clip(id, original.length()).unwrap();
    assert_eq!(d.clip(copy).unwrap().pitch_cents(), -339);
    d.set_audio_pitch(copy, 127).unwrap();
    assert_eq!(d.clip(copy).unwrap().pitch_cents(), 127);
    assert_eq!(d.clip(id).unwrap(), &original);
    d.validate().unwrap();
}

#[test]
fn invalid_pitch_and_incompatible_takes_leave_the_document_unchanged() {
    let (mut d, id) = audio(48_000, 120_000, false);
    let note = d
        .create_instrument_clip(
            "Instrument".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(TICKS_PER_BEAT),
            SynthParameters::default(),
        )
        .unwrap();
    let before = d.clone();
    for cents in [i16::MIN, -1201, 1201, i16::MAX] {
        assert!(d.set_audio_pitch(id, cents).is_err());
    }
    assert!(d.set_audio_pitch(ClipId::new(u64::MAX), 1).is_err());
    assert!(d.set_audio_pitch(note, 0).is_err());
    assert!(d.set_audio_pitch(note, 1).is_err());
    assert_eq!(d, before);
    d.set_audio_pitch(id, 1).unwrap();
    let shifted = d.clone();
    assert!(d.create_take_set(id).is_err());
    assert_eq!(d, shifted);
    d.set_audio_pitch(id, 0).unwrap();
    d.create_take_set(id).unwrap();
    let comp = d.clone();
    assert!(d.set_audio_pitch(id, 0).is_err());
    assert!(d.set_audio_pitch(id, 1).is_err());
    assert_eq!(d, comp);
}

#[test]
fn invalid_timing_notes_and_incompatible_takes_are_atomic() {
    let (mut d, id) = audio(44_100, 120_000, false);
    let note = d
        .create_instrument_clip(
            "Instrument".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(TICKS_PER_BEAT),
            SynthParameters::default(),
        )
        .unwrap();
    let before = d.clone();
    for (stretch, bpm, cue) in [
        (799_999, None, None),
        (1_250_001, None, None),
        (u32::MAX, None, None),
        (1_000_000, Some(19_999), None),
        (1_000_000, Some(300_001), None),
        (1_000_000, None, Some(SourceFrame(FRAMES as u64))),
        (1_000_000, None, Some(SourceFrame(u64::MAX))),
    ] {
        assert!(d.set_audio_timing(id, stretch, bpm, cue).is_err());
        assert_eq!(d, before);
    }
    assert!(
        d.set_audio_timing(note, NOMINAL_STRETCH_PPM, None, None)
            .is_err()
    );
    assert!(d.set_fade_power(note, true, true).is_err());
    assert_eq!(d, before);
    for (stretch, bpm, cue) in [
        (800_000, None, None),
        (1_000_000, Some(120_000), None),
        (1_000_000, None, Some(SourceFrame(1))),
    ] {
        d.set_audio_timing(id, stretch, bpm, cue).unwrap();
        let before = d.clone();
        assert!(d.create_take_set(id).is_err());
        assert_eq!(d, before);
    }
    d.set_audio_timing(id, NOMINAL_STRETCH_PPM, None, None)
        .unwrap();
    d.create_take_set(id).unwrap();
    d.set_fade_power(id, true, true).unwrap();
    let before = d.clone();
    assert!(d.set_audio_timing(id, 1_000_001, None, None).is_err());
    assert_eq!(d, before);
}

#[test]
fn absolute_tempo_keeps_audio_markers_and_fades_in_seconds_and_notes_in_beats() {
    let (mut d, id) = audio(48_000, 120_000, false);
    let start = BeatTime::from_ticks(TICKS_PER_BEAT * 7);
    d.move_clip(id, start).unwrap();
    d.set_audio_timing(id, 1_100_000, Some(127_501), Some(SourceFrame(72)))
        .unwrap();
    let fade = BeatTime::from_frames(120, 48_000, 120_000);
    d.set_fades(id, fade, fade).unwrap();
    let marker = d.add_marker("Passage".into(), start).unwrap();
    let notes = d
        .create_instrument_clip(
            "Instrument".into(),
            start,
            start,
            SynthParameters::default(),
        )
        .unwrap();
    d.add_note(
        notes,
        62,
        91,
        BeatTime::from_ticks(53),
        BeatTime::from_ticks(353),
    )
    .unwrap();
    let original = d.clone();
    let mut musical = d.clone();
    musical.set_tempo(90_000).unwrap();
    assert_eq!(musical.placements(), d.placements());
    assert_eq!(musical.markers(), d.markers());
    assert_eq!(
        musical.clip(id).unwrap().length(),
        audio_source_time(FRAMES, 48_000, 90_000, 1_100_000)
    );
    for tempo in [90_000, 127_501, 20_000, 300_000] {
        d.set_tempo_preserving_audio(tempo).unwrap();
        let pos = d.placement(id).unwrap().start();
        let c = d.clip(id).unwrap();
        assert_eq!(
            pos.to_frames(48_000, tempo),
            start.to_frames(48_000, 120_000)
        );
        assert_eq!(d.marker(marker).unwrap().position(), pos);
        assert_eq!(
            c.length(),
            audio_source_time(FRAMES, 48_000, tempo, 1_100_000)
        );
        assert_eq!(c.fade_in().to_frames(48_000, tempo), 120);
        assert_eq!(c.fade_out().to_frames(48_000, tempo), 120);
        assert_eq!(d.placement(notes), original.placement(notes));
        assert_eq!(d.pattern_for_clip(notes), original.pattern_for_clip(notes));
    }
    let before = d.clone();
    for tempo in [0, 19_999, 300_001, u32::MAX] {
        assert!(d.set_tempo_preserving_audio(tempo).is_err());
        assert_eq!(d, before);
    }
}

#[test]
fn marker_names_positions_capacity_and_identity_are_validated_atomically() {
    let mut d = ProjectDocument::with_id("Repères", ProjectId::new(2)).unwrap();
    let end = d.end();
    let hour = BeatTime::from_ticks(i64::from(d.tempo_milli_bpm()) * 57_600);
    let a = d.add_marker("Fin".into(), hour).unwrap();
    assert_ne!(a.get(), d.id().get());
    assert_eq!(d.end(), end);
    let b = d.add_marker("Intro".into(), BeatTime::ZERO).unwrap();
    assert_eq!(d.markers()[0].id(), b);
    d.move_marker(a, BeatTime::ZERO).unwrap();
    d.rename_marker(a, "Début".into()).unwrap();
    assert_eq!(d.marker(a).unwrap().name(), "Début");
    d.remove_marker(a).unwrap();
    assert!(d.marker(a).is_none());
    let before = d.clone();
    for name in [String::new(), "  ".into(), "c\n".into(), "é".repeat(257)] {
        assert!(d.add_marker(name.clone(), BeatTime::ZERO).is_err());
        assert!(d.rename_marker(b, name).is_err());
    }
    for pos in [-1, hour.ticks() + 1, i64::MAX] {
        assert!(
            d.add_marker("Cue".into(), BeatTime::from_ticks(pos))
                .is_err()
        );
        assert!(d.move_marker(b, BeatTime::from_ticks(pos)).is_err());
    }
    assert!(d.move_marker(a, hour).is_err());
    assert!(d.rename_marker(a, "Absent".into()).is_err());
    assert!(d.remove_marker(MarkerId::new(0)).is_err());
    assert_eq!(d, before);
    for i in 1..MAX_MARKERS {
        let id = d
            .add_marker(format!("Point {i}"), BeatTime::from_ticks(i as i64))
            .unwrap();
        assert_ne!(id, a);
    }
    assert_eq!(d.markers().len(), MAX_MARKERS);
    let full = d.clone();
    assert!(d.add_marker("En trop".into(), hour).is_err());
    assert_eq!(d, full);
    d.remove_marker(b).unwrap();
    let last = d.add_marker("Dernier".into(), hour).unwrap();
    d.set_tempo_preserving_audio(20_000).unwrap();
    assert_eq!(d.marker(last).unwrap().position().ticks(), 20_000 * 57_600);
}
