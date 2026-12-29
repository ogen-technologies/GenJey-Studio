use studio_domain::{AssetId, ClipId, MediaAsset, ProjectDocument};
use studio_realtime_contracts::{BeatTime, LaunchQuantization, SourceFrame};

const RATE: u32 = 44_100;
const TEMPO: u32 = 137_125;
const FRAMES: i64 = 4_103;
const START: i64 = 24_111;

fn time(frame: i64) -> BeatTime {
    BeatTime::from_frames(frame, RATE, TEMPO)
}

fn reversed() -> (ProjectDocument, ClipId) {
    let hash = "a".repeat(64);
    let media = MediaAsset::new(
        AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        RATE,
        2,
        SourceFrame(FRAMES as u64),
    )
    .unwrap();
    let mut document = ProjectDocument::new("Inversion");
    document.set_tempo(TEMPO).unwrap();
    let id = document
        .import_audio(media, "Pont".into(), BeatTime::from_ticks(START))
        .unwrap();
    document.set_clip_properties(id, 0.65, true).unwrap();
    (document, id)
}

#[test]
fn repeated_reverse_cuts_keep_adjacent_windows_and_only_the_outer_fades() {
    let (mut d, id) = reversed();
    let original = d.clone();
    d.trim_clip(id, time(33), time(17)).unwrap();
    d.trim_clip(id, time(57), time(12)).unwrap();
    let (left, right) = d.extension_limits(id).unwrap();
    let mut restored = d.clone();
    restored
        .resize_audio_clip(
            id,
            BeatTime::from_ticks(-left.ticks()),
            BeatTime::from_ticks(-right.ticks()),
        )
        .unwrap();
    assert_eq!(restored, original);

    d.set_fades(id, time(13), time(31)).unwrap();
    let third = d.split_clip(id, time(301)).unwrap();
    let second = d.split_clip(id, time(129)).unwrap();
    let fourth = d.split_clip(third, time(277)).unwrap();
    let high = FRAMES - 90;
    for (part, lo, hi, fade_in, fade_out) in [
        (id, high - 129, high, 13, 0),
        (second, high - 301, high - 129, 0, 0),
        (third, high - 578, high - 301, 0, 0),
        (fourth, 29, high - 578, 0, 31),
    ] {
        let c = d.clip(part).unwrap();
        let p = d.placement(part).unwrap();
        assert_eq!(c.asset(), original.clip(id).unwrap().asset());
        assert_eq!(c.name(), Some("Pont"));
        assert_eq!(c.gain(), 0.65);
        assert!(c.reverse());
        assert_eq!(c.source_offset(), Some(SourceFrame(lo as u64)));
        assert_eq!(c.source_length(), Some(SourceFrame((hi - lo) as u64)));
        assert_eq!(c.length().ticks(), time(hi).ticks() - time(lo).ticks());
        assert_eq!((c.fade_in(), c.fade_out()), (time(fade_in), time(fade_out)));
        assert_eq!(p.track(), original.placement(id).unwrap().track());
        assert_eq!(
            p.start().ticks(),
            START + time(FRAMES).ticks() - time(hi).ticks()
        );
    }
    assert_eq!(d.assets(), original.assets());
    d.validate().unwrap();
}

#[test]
fn invalid_reverse_cuts_are_atomic_and_one_sided_trims_preserve_the_other_fade() {
    let (mut d, id) = reversed();
    d.set_fades(id, time(19), time(57)).unwrap();
    let before = d.clone();
    for at in [time(-1), time(0), time(18), time(FRAMES - 56), time(FRAMES)] {
        assert!(d.split_clip(id, at).is_err());
        assert_eq!(d, before);
    }
    for (left, right) in [
        (time(-1), time(0)),
        (BeatTime::from_ticks(1), time(0)),
        (time(18), time(0)),
        (time(0), time(56)),
        (time(FRAMES - 100), time(100)),
        (
            BeatTime::from_ticks(i64::MAX),
            BeatTime::from_ticks(i64::MAX),
        ),
    ] {
        assert!(d.trim_clip(id, left, right).is_err());
        assert_eq!(d, before);
    }
    d.trim_clip(id, time(0), time(73)).unwrap();
    let clip = d.clip(id).unwrap();
    assert_eq!((clip.fade_in(), clip.fade_out()), (time(19), time(0)));
    assert_eq!(clip.source_offset(), Some(SourceFrame(73)));
    assert_eq!(d.placement(id), before.placement(id));

    let mut d = before;
    d.trim_clip(id, time(31), time(0)).unwrap();
    let clip = d.clip(id).unwrap();
    assert_eq!((clip.fade_in(), clip.fade_out()), (time(0), time(57)));
    assert_eq!(clip.source_offset(), Some(SourceFrame(0)));
    assert_eq!(d.end().ticks(), START + time(FRAMES).ticks());
}

#[test]
fn reverse_launcher_trim_is_local_and_split_still_requires_a_placement() {
    let (mut d, id) = reversed();
    let scene = d
        .create_scene("Scène".into(), LaunchQuantization::Immediate)
        .unwrap();
    let slot = d.move_clip_to_launcher(id, scene).unwrap();
    d.trim_clip(id, time(71), time(29)).unwrap();
    assert!(d.placement(id).is_none());
    assert_eq!(d.launcher_slot(slot).unwrap().clip(), Some(id));
    let clip = d.clip(id).unwrap();
    assert_eq!(clip.source_offset(), Some(SourceFrame(29)));
    assert_eq!(
        clip.source_length(),
        Some(SourceFrame((FRAMES - 100) as u64))
    );
    let before = d.clone();
    assert!(d.split_clip(id, time(75)).is_err());
    assert_eq!(d, before);
}
