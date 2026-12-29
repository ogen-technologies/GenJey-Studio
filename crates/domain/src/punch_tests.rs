use crate::*;
use studio_realtime_contracts::{BeatTime, SourceFrame};
fn media(frames: u64) -> MediaAsset {
    MediaAsset::new(
        AssetId::new(0),
        "a".repeat(64),
        format!("media/{}.wav", "a".repeat(64)),
        44100,
        2,
        SourceFrame(frames),
    )
    .unwrap()
}
fn take(offset: u64, length: u64, destination: u64) -> RecordedTakeInput {
    RecordedTakeInput {
        name: format!("Passage {offset}"),
        source_offset: SourceFrame(offset),
        source_length: SourceFrame(length),
        destination_start: SourceFrame(destination),
    }
}
fn document() -> (ProjectDocument, TrackId) {
    let mut d = ProjectDocument::new("Punch non destructif");
    let track = d.create_audio_track("Voix".into()).unwrap();
    (d, track)
}
#[test]
fn punch_last_covering_lane_wins_over_a_later_partial_without_trimming_raw_passes() {
    let (mut d, track) = document();
    let takes = vec![take(0, 600, 400), take(600, 1000, 0), take(1600, 250, 0)];
    let clip = d
        .import_punched_loop(
            track,
            media(1850),
            BeatTime::from_ticks(1234567),
            SourceFrame(1000),
            SourceFrame(137),
            SourceFrame(800),
            takes.clone(),
        )
        .unwrap();
    let instance = d.clip(clip).unwrap();
    let set = d.take_set(instance.take_set().unwrap()).unwrap();
    assert_eq!(set.length(), SourceFrame(1000));
    assert_eq!(set.lanes().len(), 3);
    assert_eq!(d.assets()[0].frames(), SourceFrame(1850));
    for (lane, original) in set.lanes().iter().zip(&takes) {
        assert_eq!(lane.source_offset(), original.source_offset);
        assert_eq!(lane.source_length(), original.source_length);
        assert_eq!(lane.destination_start(), original.destination_start);
    }
    assert_eq!(instance.source_offset(), Some(SourceFrame(137)));
    assert_eq!(instance.source_length(), Some(SourceFrame(663)));
    assert_eq!(
        instance.length().ticks(),
        BeatTime::from_frames(800, 44100, 120000).ticks()
            - BeatTime::from_frames(137, 44100, 120000).ticks()
    );
    assert_eq!(
        d.placement(clip).unwrap().start(),
        BeatTime::from_ticks(1234567)
    );
    let regions = set.regions();
    assert_eq!(regions.len(), 3);
    assert_eq!(
        (regions[0].start(), regions[0].length(), regions[0].lane()),
        (SourceFrame(0), SourceFrame(137), None)
    );
    assert_eq!(
        (regions[1].start(), regions[1].length(), regions[1].lane()),
        (
            SourceFrame(137),
            SourceFrame(663),
            Some(set.lanes()[1].id())
        )
    );
    assert_eq!(
        (regions[2].start(), regions[2].length(), regions[2].lane()),
        (SourceFrame(800), SourceFrame(200), None)
    );
    d.validate().unwrap();
}
#[test]
fn punch_partial_covering_only_punch_is_complete_even_when_not_a_complete_loop() {
    let (mut d, track) = document();
    let clip = d
        .import_punched_loop(
            track,
            media(600),
            BeatTime::ZERO,
            SourceFrame(1000),
            SourceFrame(500),
            SourceFrame(800),
            vec![take(0, 600, 400)],
        )
        .unwrap();
    let set = d
        .take_set(d.clip(clip).unwrap().take_set().unwrap())
        .unwrap();
    assert_eq!(set.lanes()[0].source_length(), SourceFrame(600));
    assert_eq!(
        (
            set.regions()[1].start(),
            set.regions()[1].length(),
            set.regions()[1].lane()
        ),
        (
            SourceFrame(500),
            SourceFrame(300),
            Some(set.lanes()[0].id())
        )
    );
}
#[test]
fn punch_latest_nonempty_intersection_is_chosen_with_explicit_silence() {
    let (mut d, track) = document();
    let clip = d
        .import_punched_loop(
            track,
            media(850),
            BeatTime::ZERO,
            SourceFrame(1000),
            SourceFrame(100),
            SourceFrame(800),
            vec![take(0, 600, 400), take(600, 250, 0)],
        )
        .unwrap();
    let instance = d.clip(clip).unwrap();
    assert_eq!(instance.source_offset(), Some(SourceFrame(100)));
    assert_eq!(instance.source_length(), Some(SourceFrame(700)));
    let set = d.take_set(instance.take_set().unwrap()).unwrap();
    assert_eq!(
        (
            set.regions()[1].start(),
            set.regions()[1].length(),
            set.regions()[1].lane()
        ),
        (
            SourceFrame(100),
            SourceFrame(150),
            Some(set.lanes()[1].id())
        )
    );
    assert_eq!(
        (
            set.regions()[2].start(),
            set.regions()[2].length(),
            set.regions()[2].lane()
        ),
        (SourceFrame(250), SourceFrame(750), None)
    );
}
#[test]
fn punch_no_intersection_invalid_mask_and_raw_gap_preserve_document_atomically() {
    let (mut d, track) = document();
    let before = d.clone();
    for (start, end, takes, frames) in [
        (400, 600, vec![take(0, 100, 0)], 100),
        (1, 1, vec![take(0, 1000, 0)], 1000),
        (800, 500, vec![take(0, 1000, 0)], 1000),
        (0, 1001, vec![take(0, 1000, 0)], 1000),
        (0, 800, vec![take(1, 1000, 0)], 1000),
        (0, 800, vec![take(0, 1000, 0)], 999),
    ] {
        assert!(
            d.import_punched_loop(
                track,
                media(frames),
                BeatTime::ZERO,
                SourceFrame(1000),
                SourceFrame(start),
                SourceFrame(end),
                takes
            )
            .is_err()
        );
        assert_eq!(d, before);
    }
    assert!(
        d.import_punched_loop(
            track,
            media(1000),
            BeatTime::from_ticks(-1),
            SourceFrame(1000),
            SourceFrame(0),
            SourceFrame(800),
            vec![take(0, 1000, 0)]
        )
        .is_err()
    );
    assert_eq!(d, before);
}
#[test]
fn punch_whole_mask_is_identical_to_normal_recorded_loop_for_complete_and_partial_takes() {
    for takes in [
        vec![take(0, 600, 400), take(600, 1000, 0), take(1600, 250, 0)],
        vec![take(0, 600, 400), take(600, 250, 0)],
    ] {
        let frames = takes.iter().map(|t| t.source_length.0).sum();
        let (mut normal, track) = document();
        let mut punched = normal.clone();
        normal
            .import_recorded_loop(
                track,
                media(frames),
                BeatTime::ZERO,
                SourceFrame(1000),
                takes.clone(),
            )
            .unwrap();
        punched
            .import_punched_loop(
                track,
                media(frames),
                BeatTime::ZERO,
                SourceFrame(1000),
                SourceFrame(0),
                SourceFrame(1000),
                takes,
            )
            .unwrap();
        assert_eq!(punched, normal);
    }
}
#[test]
fn punch_64_original_lanes_and_capacity_rejection_keep_stable_media() {
    let (mut d, track) = document();
    let takes: Vec<_> = (0..64).map(|n| take(n * 1000, 1000, 0)).collect();
    let clip = d
        .import_punched_loop(
            track,
            media(64000),
            BeatTime::ZERO,
            SourceFrame(1000),
            SourceFrame(1),
            SourceFrame(999),
            takes,
        )
        .unwrap();
    let set = d
        .take_set(d.clip(clip).unwrap().take_set().unwrap())
        .unwrap();
    assert_eq!(set.lanes().len(), 64);
    assert_eq!(set.regions()[1].lane(), Some(set.lanes()[63].id()));
    let before = d.clone();
    let oversized: Vec<_> = (0..65).map(|n| take(n * 1000, 1000, 0)).collect();
    assert!(
        d.import_punched_loop(
            track,
            media(65000),
            BeatTime::ZERO,
            SourceFrame(1000),
            SourceFrame(1),
            SourceFrame(999),
            oversized
        )
        .is_err()
    );
    assert_eq!(d, before);
}
