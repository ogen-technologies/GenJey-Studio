use super::*;
use studio_domain::AssetId;
use studio_realtime_contracts::TICKS_PER_BEAT;

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn fixture() -> (ProjectController, ClipId, ClipId) {
    let mut d = ProjectDocument::new("Montage");
    let mut add = |c: char, start| {
        let hash = c.to_string().repeat(64);
        let source = MediaAsset::new(
            AssetId::new(0),
            hash.clone(),
            format!("media/{hash}.wav"),
            44100,
            2,
            SourceFrame(176400),
        )
        .unwrap();
        d.import_audio(source, format!("Piste {c}"), beat(start))
            .unwrap()
    };
    let a = add('a', 0);
    let b = add('b', 6);
    (ProjectController::new(d).unwrap(), a, b)
}
#[test]
fn edge_resizes_restore_original_frames_forward_and_reversed() {
    for reverse in [false, true] {
        let (mut c, clip, _) = fixture();
        c.execute(EditCommand::SetClipProperties {
            clip,
            gain: 0.6,
            reverse,
        })
        .unwrap();
        let initial = c.snapshot().document.clone();
        c.execute(EditCommand::ResizeAudioClip {
            clip,
            left: beat(2),
            right: beat(1),
        })
        .unwrap();
        let trimmed = c.snapshot().document.clone();
        let audio = trimmed.clip(clip).unwrap();
        assert_eq!(
            audio.source_offset(),
            Some(SourceFrame(if reverse { 22050 } else { 44100 }))
        );
        assert_eq!(audio.source_length(), Some(SourceFrame(110250)));
        assert_eq!(trimmed.placement(clip).unwrap().start(), beat(2));
        let (l, r) = trimmed.extension_limits(clip).unwrap();
        assert_eq!((l, r), (beat(2), beat(1)));
        for left in [beat(-3), beat(5), BeatTime::from_ticks(i64::MAX)] {
            assert!(
                c.execute(EditCommand::ResizeAudioClip {
                    clip,
                    left,
                    right: beat(0)
                })
                .is_err()
            );
            assert_eq!(c.snapshot().document, trimmed);
        }
        c.execute(EditCommand::ResizeAudioClip {
            clip,
            left: beat(-2),
            right: beat(-1),
        })
        .unwrap();
        assert_eq!(c.snapshot().document, initial);
        assert!(c.undo());
        assert_eq!(c.snapshot().document, trimmed);
        assert!(c.redo());
        assert_eq!(c.snapshot().document, initial);
    }
}
#[test]
fn edge_resize_scales_fades_and_restores_only_up_to_timeline_zero() {
    let (mut c, clip, _) = fixture();
    c.execute(EditCommand::SetFades {
        clip,
        fade_in: beat(2),
        fade_out: beat(2),
    })
    .unwrap();
    c.execute(EditCommand::ResizeAudioClip {
        clip,
        left: beat(6),
        right: beat(0),
    })
    .unwrap();
    let audio = c.snapshot().document.clip(clip).unwrap();
    assert_eq!((audio.fade_in(), audio.fade_out()), (beat(1), beat(1)));
    c.execute(EditCommand::MoveClip {
        clip,
        start: beat(1),
    })
    .unwrap();
    assert_eq!(
        c.snapshot().document.extension_limits(clip),
        Some((beat(1), beat(0)))
    );
    let before = c.snapshot().clone();
    assert!(
        c.execute(EditCommand::ResizeAudioClip {
            clip,
            left: beat(-2),
            right: beat(0)
        })
        .is_err()
    );
    assert_eq!(&before, c.snapshot());
}
#[test]
fn range_edits_use_one_transaction_and_leave_unselected_tracks_alone() {
    for (edit, expected) in [
        (RangeEdit::Keep, vec![(2, 3)]),
        (RangeEdit::Remove, vec![(0, 2), (5, 3)]),
        (RangeEdit::Split, vec![(0, 2), (2, 3), (5, 3)]),
    ] {
        let (mut c, clip, other) = fixture();
        let before = c.snapshot().clone();
        c.execute(EditCommand::EditAudioRange {
            clip,
            from: beat(2),
            to: beat(5),
            edit,
        })
        .unwrap();
        let d = c.snapshot().document.clone();
        assert_eq!(c.snapshot().revision.0, 1);
        assert_eq!(d.assets(), before.document.assets());
        assert_eq!(d.placement(other), before.document.placement(other));
        let mut spans = d
            .placements()
            .iter()
            .filter(|p| p.clip() != other)
            .map(|p| {
                let part = d.clip(p.clip()).unwrap();
                assert_eq!(
                    part.source_offset().unwrap().0 as i64,
                    p.start().to_frames(44100, d.tempo_milli_bpm())
                );
                (
                    p.start().ticks() / TICKS_PER_BEAT,
                    part.length().ticks() / TICKS_PER_BEAT,
                )
            })
            .collect::<Vec<_>>();
        spans.sort_unstable();
        assert_eq!(spans, expected);
        assert!(c.undo());
        assert_eq!(c.snapshot().document.clips(), before.document.clips());
        assert!(!c.can_undo());
        assert!(c.redo());
        assert_eq!(c.snapshot().document, d);
    }
}
#[test]
fn automatic_transition_sequences_two_overlaid_sources_and_rolls_back_both_fades() {
    let (mut c, first, second) = fixture();
    c.execute(EditCommand::MoveClip {
        clip: second,
        start: BeatTime::ZERO,
    })
    .unwrap();
    c.execute(EditCommand::SetFades {
        clip: second,
        fade_in: beat(1),
        fade_out: beat(2),
    })
    .unwrap();
    let before = c.snapshot().clone();
    let sequence = |overlap| EditCommand::SequenceAudioClips {
        first,
        second,
        overlap: beat(overlap),
    };
    for edit in [
        sequence(-1),
        sequence(7), // incompatible with the outer fade
        sequence(8),
        EditCommand::SequenceAudioClips {
            first,
            second: first,
            overlap: beat(1),
        },
    ] {
        assert!(c.execute(edit).is_err());
        assert_eq!(c.snapshot(), &before);
    }
    c.execute(sequence(3)).unwrap();
    let next = &c.snapshot().document;
    assert_eq!(next.placement(second).unwrap().start(), beat(5));
    assert_eq!(next.placement(first), before.document.placement(first));
    assert_eq!(
        next.placement(second).unwrap().track(),
        before.document.placement(second).unwrap().track()
    );
    assert_eq!(next.clip(first).unwrap().fade_out(), beat(3));
    assert_eq!(next.clip(second).unwrap().fade_in(), beat(3));
    assert_eq!(next.clip(second).unwrap().fade_out(), beat(2));
    assert!(c.undo());
    assert_eq!(c.snapshot().document, before.document);
    c.execute(sequence(0)).unwrap();
    assert_eq!(
        c.snapshot().document.placement(second).unwrap().start(),
        beat(8)
    );
    assert_eq!(c.snapshot().document.clips(), before.document.clips());
}

#[test]
fn crossing_two_tracks_preserves_outer_fades_and_copy_target_is_atomic() {
    let (mut c, first, second) = fixture();
    c.execute(EditCommand::SetFades {
        clip: first,
        fade_in: beat(1),
        fade_out: beat(0),
    })
    .unwrap();
    c.execute(EditCommand::SetFades {
        clip: second,
        fade_in: beat(0),
        fade_out: beat(7),
    })
    .unwrap();
    let before = c.snapshot().clone();
    for edit in [
        EditCommand::CrossfadeClips { first, second },
        EditCommand::CrossfadeClips {
            first: second,
            second: first,
        },
        EditCommand::CopyClipToTrack {
            clip: first,
            track: TrackId::new(999),
            start: beat(0),
        },
        EditCommand::EditAudioRange {
            clip: first,
            from: BeatTime::from_ticks(1),
            to: beat(4),
            edit: RangeEdit::Split,
        },
        EditCommand::EditAudioRange {
            clip: first,
            from: beat(4),
            to: beat(4),
            edit: RangeEdit::Remove,
        },
    ] {
        assert!(c.execute(edit).is_err());
        assert_eq!(c.snapshot(), &before);
    }
    assert!(c.undo());
    c.execute(EditCommand::CrossfadeClips { first, second })
        .unwrap();
    let d = &c.snapshot().document;
    let a = d.clip(first).unwrap();
    assert_eq!((a.fade_in(), a.fade_out()), (beat(1), beat(2)));
    assert_eq!(d.clip(second).unwrap().fade_in(), beat(2));
    let track = d.placement(second).unwrap().track();
    c.execute(EditCommand::CopyClipToTrack {
        clip: first,
        track,
        start: beat(15),
    })
    .unwrap();
    let d = &c.snapshot().document;
    let copy = d.clips().last().unwrap();
    assert_ne!(copy.id(), first);
    assert_eq!(copy.asset(), d.clip(first).unwrap().asset());
    assert_eq!(d.placement(copy.id()).unwrap().track(), track);
    assert_eq!(d.placement(copy.id()).unwrap().start(), beat(15));
    assert!(c.undo());
    assert_eq!(c.snapshot().document.clips().len(), 2);
}

#[test]
fn selection_preserves_relative_starts_tracks_and_media_and_undo_is_atomic() {
    use studio_domain::SelectionEdit::*;
    for edit in [
        MoveBy(beat(1)),
        CopyBy(beat(2)),
        DuplicateAfter,
        Remove,
        SplitAt(beat(7)),
    ] {
        let (mut c, a, b) = fixture();
        let mut initial = c.snapshot().document.clone();
        c.execute(EditCommand::EditSelection {
            clips: vec![b, a],
            edit,
        })
        .unwrap();
        assert_eq!(c.snapshot().revision.0, 1);
        let d = &c.snapshot().document;
        assert_eq!(d.assets(), initial.assets());
        assert_eq!(d.tracks(), initial.tracks());
        match edit {
            MoveBy(_) => {
                assert_eq!(d.placement(a).unwrap().start(), beat(1));
                assert_eq!(d.placement(b).unwrap().start(), beat(7));
            }
            CopyBy(_) | DuplicateAfter => {
                assert_eq!(d.clips().len(), 4);
                let delta = if edit == DuplicateAfter { 14 } else { 2 };
                for (i, id, start) in [(2, b, 6), (3, a, 0)] {
                    let copy = &d.clips()[i];
                    let placement = d.placement(copy.id()).unwrap();
                    assert_ne!(copy.id(), id);
                    assert_eq!(copy.asset(), d.clip(id).unwrap().asset());
                    assert_eq!(placement.track(), initial.placement(id).unwrap().track());
                    assert_eq!(placement.start(), beat(start + delta));
                }
            }
            SplitAt(_) => {
                assert_eq!(d.clips().len(), 4);
                assert_eq!(d.clip(a).unwrap().length(), beat(7));
                assert_eq!(d.clip(b).unwrap().length(), beat(1));
                for part in &d.clips()[2..] {
                    assert_eq!(d.placement(part.id()).unwrap().start(), beat(7));
                }
            }
            Remove => assert!(d.clips().is_empty() && d.placements().is_empty()),
        }
        let after = d.clone();
        initial.retain_identifier_high_water(&after);
        assert!(c.undo());
        assert_eq!(c.snapshot().document, initial);
        assert!(c.redo());
        assert_eq!(c.snapshot().document, after);
    }
}

#[test]
fn second_failure_does_not_publish_partial_move_copy_or_cut() {
    use studio_domain::SelectionEdit::*;
    let (mut c, a, b) = fixture();
    c.execute(EditCommand::SetFades {
        clip: b,
        fade_in: beat(2),
        fade_out: beat(0),
    })
    .unwrap();
    let before = c.snapshot().clone();
    for (clips, edit) in [
        (vec![a, b], SplitAt(beat(7))),
        (vec![a, b], SplitAt(beat(14))),
        (vec![b, a], MoveBy(beat(-1))),
        (vec![b, a], CopyBy(beat(-1))),
        (vec![b, a], MoveBy(BeatTime::from_ticks(i64::MAX))),
        (vec![a, b], CopyBy(beat(7188))),
        (vec![a, b], MoveBy(beat(7188))),
        (vec![a, a], Remove),
        (vec![a, ClipId::new(999999)], Remove),
        (vec![], Remove),
        (vec![a], MoveBy(BeatTime::ZERO)),
    ] {
        assert!(
            c.execute(EditCommand::EditSelection { clips, edit })
                .is_err(),
            "{edit:?}"
        );
        assert_eq!(&before, c.snapshot());
    }
    c.execute(EditCommand::EditSelection {
        clips: vec![a, b],
        edit: SplitAt(beat(5)),
    })
    .unwrap();
    assert_eq!(c.snapshot().document.clips().len(), 3);
    assert_eq!(c.snapshot().document.clip(b), before.document.clip(b));
}

#[test]
fn reversed_ranges_keep_the_audible_source_interval() {
    for edit in [RangeEdit::Keep, RangeEdit::Remove, RangeEdit::Split] {
        let (mut c, a, _) = fixture();
        c.execute(EditCommand::SetClipProperties {
            clip: a,
            gain: 1.,
            reverse: true,
        })
        .unwrap();
        let mut before = c.snapshot().document.clone();
        c.execute(EditCommand::EditAudioRange {
            clip: a,
            from: beat(1),
            to: beat(5),
            edit,
        })
        .unwrap();
        let d = &c.snapshot().document;
        let mut spans = d
            .placements()
            .iter()
            .filter_map(|p| {
                let part = d.clip(p.clip()).unwrap();
                part.reverse().then(|| {
                    (
                        p.start().ticks() / TICKS_PER_BEAT,
                        part.source_offset().unwrap().0 / 22050,
                        part.source_length().unwrap().0 / 22050,
                    )
                })
            })
            .collect::<Vec<_>>();
        spans.sort();
        assert_eq!(
            spans,
            match edit {
                RangeEdit::Keep => vec![(1, 3, 4)],
                RangeEdit::Remove => vec![(0, 7, 1), (5, 0, 3)],
                RangeEdit::Split => vec![(0, 7, 1), (1, 3, 4), (5, 0, 3)],
            }
        );
        before.retain_identifier_high_water(d);
        assert!(c.undo());
        assert_eq!(c.snapshot().document, before);
    }
}
