use studio_realtime_contracts::*;

fn range(start: i64, end: i64) -> CaptureLoop {
    CaptureLoop {
        start: TransportPosition(start),
        end: TransportPosition(end),
    }
}
#[test]
fn within_block_wrap_and_exact_end_keep_transport_and_pass_distinct() {
    let r = Some(range(100, 356));
    let map = CaptureTimeline::for_block(TransportPosition(300), r, 128, 0).unwrap();
    assert_eq!(
        map.spans(),
        &[
            CaptureSpan::new(0, 56, TransportPosition(300), 0).unwrap(),
            CaptureSpan::new(56, 72, TransportPosition(100), 1).unwrap(),
        ]
    );
    assert_eq!(
        (map.frames(), map.next_transport(), map.next_pass()),
        (128, TransportPosition(172), 1)
    );
    let exact = CaptureTimeline::for_block(TransportPosition(300), r, 56, 0).unwrap();
    assert_eq!(
        (exact.next_transport(), exact.next_pass()),
        (TransportPosition(100), 1)
    );
    assert!(!exact.reached_pass_limit());
}
#[test]
fn last_pass_captures_prefix_and_normalises_without_lost_audio_claim() {
    let r = Some(range(100, 356));
    let map = CaptureTimeline::for_block(TransportPosition(300), r, 128, 63).unwrap();
    assert_eq!(map.frames(), 56);
    assert_eq!(map.spans().len(), 1);
    assert_eq!(map.next_transport(), TransportPosition(100));
    assert_eq!(map.next_pass(), 64);
    assert!(map.reached_pass_limit());
    assert_eq!(
        map,
        CaptureTimeline::try_from_spans(map.start(), r, map.frames(), 63, map.spans()).unwrap()
    );
    map.validate(TransportPosition(300), r, 128, 63).unwrap();
}
#[test]
fn one_frame_loop_bounds_work_by_pass_count_not_callback_size() {
    let map =
        CaptureTimeline::for_block(TransportPosition(137), Some(range(137, 138)), 4096, 0).unwrap();
    assert_eq!(map.frames(), 64);
    assert_eq!(map.spans().len(), 64);
    for (i, span) in map.spans().iter().enumerate() {
        assert_eq!(
            (
                span.offset(),
                span.frames(),
                span.transport_start(),
                span.pass()
            ),
            (i as u32, 1, TransportPosition(137), i as u8)
        );
    }
    assert_eq!(map.next_pass(), 64);
    assert!(map.reached_pass_limit());
}
#[test]
fn beyond_end_normalises_first_pass_without_inventing_a_recorded_pass() {
    let map =
        CaptureTimeline::for_block(TransportPosition(868), Some(range(100, 356)), 12, 7).unwrap();
    assert_eq!(map.start(), TransportPosition(100));
    assert_eq!(map.first_pass(), 7);
    assert_eq!(map.spans()[0].pass(), 7);
    assert_eq!(
        (map.next_transport(), map.next_pass()),
        (TransportPosition(112), 7)
    );
}
#[test]
fn preroll_and_integer_extremes_remain_checked() {
    let map = CaptureTimeline::linear(TransportPosition(-128), 257).unwrap();
    assert_eq!(map.next_transport(), TransportPosition(129));
    assert_eq!(map.next_pass(), 0);
    assert_eq!(
        CaptureTimeline::for_block(TransportPosition(99), Some(range(100, 356)), 1, 0),
        Err(CaptureTimelineError::BeforeLoopStart)
    );
    assert_eq!(
        CaptureTimeline::linear(TransportPosition(i64::MAX - 1), 2),
        Err(CaptureTimelineError::TransportOverflow)
    );
    let map = CaptureTimeline::linear(TransportPosition(i64::MIN), 4096).unwrap();
    assert_eq!(map.next_transport(), TransportPosition(i64::MIN + 4096));
    let map = CaptureTimeline::for_block(
        TransportPosition(i64::MAX - 1),
        Some(range(i64::MAX - 2, i64::MAX)),
        2,
        0,
    )
    .unwrap();
    assert_eq!(map.next_transport(), TransportPosition(i64::MAX - 1));
}
#[test]
fn zero_frames_does_not_normalise_or_change_pass() {
    let map =
        CaptureTimeline::for_block(TransportPosition(356), Some(range(100, 356)), 0, 4).unwrap();
    assert!(map.spans().is_empty());
    assert_eq!(map.start(), TransportPosition(356));
    assert_eq!(
        (map.next_transport(), map.next_pass()),
        (TransportPosition(356), 4)
    );
}
#[test]
fn malformed_dimensions_passes_and_spans_are_refused() {
    assert_eq!(
        CaptureTimeline::linear(TransportPosition(0), 4097),
        Err(CaptureTimelineError::InvalidFrames)
    );
    assert_eq!(
        CaptureTimeline::for_block(TransportPosition(0), None, 1, 1),
        Err(CaptureTimelineError::InvalidPass)
    );
    assert_eq!(
        CaptureTimeline::for_block(TransportPosition(0), Some(range(0, 1)), 1, 64),
        Err(CaptureTimelineError::InvalidPass)
    );
    assert_eq!(
        CaptureTimeline::for_block(TransportPosition(0), Some(range(1, 1)), 1, 0),
        Err(CaptureTimelineError::InvalidLoop)
    );
    assert!(CaptureSpan::new(u32::MAX, 1, TransportPosition(0), 0).is_err());
    assert!(CaptureSpan::new(0, 0, TransportPosition(0), 0).is_err());
    let incorrect = CaptureSpan::new(1, 2, TransportPosition(10), 0).unwrap();
    assert_eq!(
        CaptureTimeline::try_from_spans(TransportPosition(10), None, 2, 0, &[incorrect]),
        Err(CaptureTimelineError::InvalidSpans)
    );
    assert_eq!(
        CaptureTimeline::try_from_spans(TransportPosition(10), None, 2, 0, &[incorrect; 65]),
        Err(CaptureTimelineError::InvalidSpans)
    );
}
#[test]
fn cursor_separates_wrap_before_from_normalisation_after_exact_end() {
    let mut cursor = TransportCursor::new(TransportPosition(868), Some(range(100, 356))).unwrap();
    let first = cursor.next_segment(256).unwrap();
    assert_eq!(
        (
            first.start(),
            first.end(),
            first.frames(),
            first.wrapped_before()
        ),
        (TransportPosition(100), TransportPosition(356), 256, true)
    );
    assert_eq!(cursor.position(), TransportPosition(356));
    assert!(cursor.normalize_exact_end());
    assert!(!cursor.normalize_exact_end());
    assert!(!cursor.next_segment(1).unwrap().wrapped_before());
    let mut cursor = TransportCursor::new(TransportPosition(-20), Some(range(100, 356))).unwrap();
    assert_eq!(
        cursor.next_segment(4).unwrap().start(),
        TransportPosition(-20)
    );
    assert!(cursor.next_segment(0).is_none());
}
#[test]
fn loop_spec_rate_and_duration_are_validated_without_overflow() {
    let mut spec = CaptureSpec {
        id: CaptureId(1),
        epoch: EngineEpoch(1),
        track: 2,
        sample_rate: 48000,
        channels: CaptureChannels::Stereo,
        loop_range: Some(range(0, 48000 * 3600)),
    };
    spec.validate().unwrap();
    spec.loop_range = Some(range(0, 48000 * 3600 + 1));
    assert!(spec.validate().is_err());
    spec.loop_range = Some(range(i64::MIN, i64::MAX));
    assert!(spec.validate().is_err());
}
#[test]
fn subdivision_matches_sample_reference_across_lengths_positions_and_passes() {
    for length in [1, 2, 17, 137, 256, 4096] {
        for initial in [100, 100 + length - 1, 100 + length * 3] {
            for pass in [0, 1, 63] {
                for requested in [1, 56, 128, 4096] {
                    let map = CaptureTimeline::for_block(
                        TransportPosition(initial),
                        Some(range(100, 100 + length)),
                        requested,
                        pass,
                    )
                    .unwrap();
                    let mut position = 100 + (initial - 100) % length;
                    let mut expected_pass = pass;
                    let mut frame = 0;
                    for span in map.spans() {
                        assert_eq!(span.offset(), frame);
                        assert_eq!(span.transport_start().0, position);
                        assert_eq!(span.pass(), expected_pass);
                        for _ in 0..span.frames() {
                            position += 1;
                            frame += 1;
                            if position == 100 + length {
                                position = 100;
                                expected_pass += 1;
                            }
                        }
                        assert!(expected_pass <= 64);
                    }
                    assert_eq!(
                        (frame, position, expected_pass),
                        (map.frames(), map.next_transport().0, map.next_pass())
                    );
                    assert_eq!(map.reached_pass_limit(), expected_pass == 64);
                    assert!(frame == requested || (frame < requested && expected_pass == 64));
                    CaptureTimeline::try_from_spans(
                        map.start(),
                        map.loop_range(),
                        map.frames(),
                        pass,
                        map.spans(),
                    )
                    .unwrap();
                }
            }
        }
    }
}
