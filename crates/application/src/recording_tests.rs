use super::*;
use studio_domain::{AssetId, TrackKind};

fn source(frames: u64) -> MediaAsset {
    MediaAsset::new(
        AssetId::new(0),
        "a".repeat(64),
        format!("media/{}.wav", "a".repeat(64)),
        48000,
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
fn controller() -> (ProjectController, TrackId) {
    let mut d = ProjectDocument::new("Boucle prises");
    let track = d.create_audio_track("Voix".into()).unwrap();
    (ProjectController::new(d).unwrap(), track)
}
fn import(track: TrackId, frames: u64, takes: Vec<RecordedTakeInput>) -> EditCommand {
    EditCommand::ImportRecordedLoop {
        track,
        asset: source(frames),
        start: BeatTime::from_ticks(4 * 960000),
        length: SourceFrame(1000),
        takes,
    }
}
#[test]
fn recorded_first_and_last_partial_passes_keep_raw_mapping_and_choose_latest_complete() {
    let (mut c, track) = controller();
    c.execute(import(
        track,
        2850,
        vec![
            take(0, 600, 400),
            take(600, 1000, 0),
            take(1600, 1000, 0),
            take(2600, 250, 0),
        ],
    ))
    .unwrap();
    let d = &c.snapshot().document;
    assert_eq!(d.version(), 12);
    assert_eq!(d.tracks().len(), 1);
    assert_eq!(d.track(track).unwrap().kind(), TrackKind::Audio);
    assert_eq!(d.assets().len(), 1);
    assert_eq!(d.clips().len(), 1);
    let clip = &d.clips()[0];
    let set = d.take_set(clip.take_set().unwrap()).unwrap();
    assert_eq!(set.length(), SourceFrame(1000));
    assert_eq!(set.lanes().len(), 4);
    assert_eq!(set.lanes()[0].destination_start(), SourceFrame(400));
    assert_eq!(set.lanes()[3].source_offset(), SourceFrame(2600));
    assert!(set.lanes().iter().all(|l| l.asset() == d.assets()[0].id()));
    assert_eq!(set.regions().len(), 1);
    assert_eq!(set.regions()[0].lane(), Some(set.lanes()[2].id()));
    assert_eq!(clip.source_offset(), Some(SourceFrame(0)));
    assert_eq!(clip.source_length(), Some(SourceFrame(1000)));
    assert_eq!(
        d.placement(clip.id()).unwrap().start(),
        BeatTime::from_ticks(4 * 960000)
    );
    d.validate().unwrap();
}
#[test]
fn one_partial_middle_take_preserves_explicit_silence_before_and_after() {
    let (mut c, track) = controller();
    c.execute(import(track, 250, vec![take(0, 250, 400)]))
        .unwrap();
    let set = &c.snapshot().document.take_sets()[0];
    let regions = set.regions();
    assert_eq!(regions.len(), 3);
    assert_eq!(
        (regions[0].start(), regions[0].length(), regions[0].lane()),
        (SourceFrame(0), SourceFrame(400), None)
    );
    assert_eq!(
        (regions[1].start(), regions[1].length(), regions[1].lane()),
        (
            SourceFrame(400),
            SourceFrame(250),
            Some(set.lanes()[0].id())
        )
    );
    assert_eq!(
        (regions[2].start(), regions[2].length(), regions[2].lane()),
        (SourceFrame(650), SourceFrame(350), None)
    );
}
#[test]
fn no_complete_pass_uses_latest_partial_and_keeps_the_first_partial() {
    let (mut c, track) = controller();
    c.execute(import(
        track,
        850,
        vec![take(0, 600, 400), take(600, 250, 0)],
    ))
    .unwrap();
    let set = &c.snapshot().document.take_sets()[0];
    assert_eq!(set.lanes().len(), 2);
    assert_eq!(set.regions()[0].lane(), Some(set.lanes()[1].id()));
    assert_eq!(set.regions()[0].length(), SourceFrame(250));
    assert_eq!(set.regions()[1].lane(), None);
    assert_eq!(set.regions()[1].length(), SourceFrame(750));
}
#[test]
fn recorded_loop_is_one_serializable_undo_transaction_with_monotone_ids_and_revision() {
    let (mut c, track) = controller();
    let before = c.snapshot().document.clone();
    let command = import(track, 2000, vec![take(0, 1000, 0), take(1000, 1000, 0)]);
    let json = serde_json::to_vec(&command).unwrap();
    c.execute(serde_json::from_slice(&json).unwrap()).unwrap();
    let after = c.snapshot().document.clone();
    let old = after.clips()[0].id().get();
    assert_eq!(c.snapshot().revision.0, 1);
    assert!(c.undo());
    let mut expected = before;
    expected.retain_identifier_high_water(&after);
    assert_eq!(c.snapshot().document, expected);
    assert_eq!(c.snapshot().revision.0, 2);
    assert!(c.redo());
    assert_eq!(c.snapshot().document, after);
    assert_eq!(c.snapshot().revision.0, 3);
    assert!(c.undo());
    c.execute(command).unwrap();
    assert!(c.snapshot().document.clips()[0].id().get() > old);
}
#[test]
fn malformed_passes_refuse_atomically_and_preserve_undo_and_identifier_high_water() {
    let (mut c, track) = controller();
    let before = c.snapshot().clone();
    for (frames, takes) in [
        (1000, vec![]),
        (1000, vec![take(1, 1000, 0)]),
        (999, vec![take(0, 1000, 0)]),
        (1000, vec![take(0, 0, 0)]),
        (1000, vec![take(0, 1000, 1)]),
        (1500, vec![take(0, 500, 0), take(500, 1000, 0)]),
        (2000, vec![take(0, 1000, 0), take(1000, 1000, 1)]),
        (2000, vec![take(0, 1000, 0), take(999, 1000, 0)]),
        (
            1000,
            vec![RecordedTakeInput {
                name: " ".into(),
                ..take(0, 1000, 0)
            }],
        ),
        (
            1000,
            vec![RecordedTakeInput {
                name: "x".repeat(513),
                ..take(0, 1000, 0)
            }],
        ),
    ] {
        assert!(c.execute(import(track, frames, takes)).is_err());
        assert_eq!(*c.snapshot(), before);
        assert!(!c.can_undo());
        assert!(!c.can_redo());
    }
}
#[test]
fn pass_limit64_is_admitted_but65_and_wrong_track_are_rejected() {
    let (mut c, track) = controller();
    let before = c.snapshot().clone();
    let takes: Vec<_> = (0..64).map(|n| take(n * 1000, 1000, 0)).collect();
    c.execute(import(track, 64000, takes)).unwrap();
    assert_eq!(c.snapshot().document.take_sets()[0].lanes().len(), 64);
    assert_eq!(
        c.snapshot().document.take_sets()[0].regions()[0].lane(),
        Some(c.snapshot().document.take_sets()[0].lanes()[63].id())
    );
    let imported = c.snapshot().clone();
    let takes: Vec<_> = (0..65).map(|n| take(n * 1000, 1000, 0)).collect();
    assert!(c.execute(import(track, 65000, takes)).is_err());
    assert_eq!(*c.snapshot(), imported);
    let mut c = ProjectController::from_snapshot(before).unwrap();
    assert!(
        c.execute(import(TrackId::new(999), 1000, vec![take(0, 1000, 0)]))
            .is_err()
    );
}
#[test]
fn duplicate_of_recorded_comp_is_independent_and_does_not_copy_raw_media() {
    let (mut c, track) = controller();
    c.execute(import(
        track,
        2000,
        vec![take(0, 1000, 0), take(1000, 1000, 0)],
    ))
    .unwrap();
    let original = c.snapshot().document.clips()[0].id();
    c.execute(EditCommand::DuplicateClip {
        clip: original,
        start: BeatTime::from_ticks(8 * 960000),
    })
    .unwrap();
    let d = &c.snapshot().document;
    assert_eq!(d.assets().len(), 1);
    assert_eq!(d.take_sets().len(), 2);
    assert_ne!(d.clips()[0].take_set(), d.clips()[1].take_set());
    let a = &d.take_sets()[0];
    let b = &d.take_sets()[1];
    for (a, b) in a.lanes().iter().zip(b.lanes()) {
        assert_ne!(a.id(), b.id());
        assert_eq!(a.asset(), b.asset());
    }
}
