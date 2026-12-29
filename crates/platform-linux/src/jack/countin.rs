// Controlled callback tests share the parent fixture/positive allocator probe.
fn planned_fixture() -> Fixture {
    let plan = plan(1)
        .with_tracks(vec![studio_audio_engine::PreparedTrack {
            track_id: 1,
            accepts_audio_input: true,
            gain: 1.0,
            pan: 0.0,
            muted: false,
            effects: vec![],
        }])
        .unwrap()
        .with_metronome_program(
            studio_realtime_contracts::MetronomeProgram::new(300000, 1, 32).unwrap(),
        ).unwrap();
    let mut f = Fixture::with_plan(plan);
    f.context.input_ready.store(true, Ordering::Release);
    f.context
        .engine
        .get_mut()
        .set_metronome(studio_realtime_contracts::MetronomeControl::new(false, 0).unwrap());
    f
}
fn planned_pair(
    f: &Fixture,
    id: u64,
    at: i64,
    end: Option<i64>,
    lead: RecordingLeadIn,
) -> (
    CaptureRt,
    studio_audio_engine::CaptureReader,
    studio_audio_engine::CaptureControl,
    PreparedRecording,
) {
    let engine = unsafe { &*f.context.engine.get() };
    let spec = studio_realtime_contracts::CaptureSpec {
        id: studio_realtime_contracts::CaptureId(id),
        epoch: engine.epoch(),
        sample_rate: engine.sample_rate(),
        track: 1,
        channels: studio_realtime_contracts::CaptureChannels::Stereo,
        loop_range: engine.loop_range(),
    };
    let clock = studio_realtime_contracts::MetronomeProgram::new(300000, 1, 32).unwrap();
    let p = PreparedRecording::new(
        spec,
        ProjectRevision(1),
        clock,
        TransportPosition(at),
        end.map(TransportPosition),
        lead,
    )
    .unwrap();
    let (endpoint, reader, control) = studio_audio_engine::capture_pair(spec, 2).unwrap();
    (endpoint, reader, control, p)
}
fn enqueue_arm(f: &mut Fixture, id: u64, endpoint: CaptureRt, program: PreparedRecording) {
    assert!(
        f.inputs
            .push(InputPacket::Arm {
                id,
                tag: tag(1),
                session: CaptureSession {
                    endpoint,
                    program: Some(program)
                }
            })
            .is_ok()
    );
}
#[test]
fn planned_countin_opens_capture_and_sequence_inside_one_block_and_punches_out_exactly() {
    let mut f = planned_fixture();
    let (endpoint, mut reader, control, p) =
        planned_pair(&f, 1, 0, Some(17), RecordingLeadIn::CountIn { bars: 1 });
    enqueue_arm(&mut f, 1, endpoint, p);
    assert_eq!(f.process(1199), 0);
    assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
    assert!(reader.try_block().is_none());
    assert_eq!(f.context.metrics.recording_phase.load(Ordering::Acquire), 2);
    assert_eq!(f.context.engine.get_mut().position().0, 0);
    for n in 0..128 {
        f.input_left[n] = n as f32;
        f.input_right[n] = -(n as f32);
    }
    assert_eq!(f.process(128), 0);
    let block = reader.try_block().unwrap();
    assert_eq!(block.stamp().engine_start.0, 1200);
    assert_eq!(block.stamp().frames, 17);
    assert_eq!(block.stamp().transport_start.0, 0);
    assert_eq!(block.samples()[0], [1.0, -1.0]);
    assert_eq!(block.samples()[16], [17.0, -17.0]);
    reader.recycle(block).unwrap();
    let terminal = reader.try_terminal().unwrap();
    assert_eq!(terminal.reason, CaptureEndReason::PunchOut);
    assert_eq!(terminal.engine_end.0, 1217);
    assert_eq!(terminal.transport_end.0, 17);
    assert_eq!(terminal.frames_captured.0, 17);
    assert_eq!(f.left[0], 0.0);
    assert_eq!(f.left[1], 0.25);
    assert_eq!(f.context.engine.get_mut().position().0, 127);
    assert!(f.context.engine.get_mut().is_playing());
    assert_eq!(f.context.metrics.recording_phase.load(Ordering::Acquire), 4);
    assert!(control.ended());
    assert_eq!(f.process(16), 0);
    assert!(f.retired.pop().is_ok());
    assert_eq!(f.context.metrics.recording_phase.load(Ordering::Acquire), 0);
}
#[test]
fn planned_preroll_boundaries_and_two_gates_in_one_block_capture_the_exact_input_range() {
    for (start, at, end, n) in [
        (0, 0, 17, 64),
        (0, 17, 37, 64),
        (-17, 0, 1, 64),
        (0, 64, 81, 64),
        (0, 63, 64, 64),
        (0, 0, 64, 64),
    ] {
        let mut f = planned_fixture();
        let (endpoint, mut reader, _, p) = planned_pair(
            &f,
            1,
            at,
            Some(end),
            RecordingLeadIn::PreRoll {
                start: TransportPosition(start),
            },
        );
        enqueue_arm(&mut f, 1, endpoint, p);
        for i in 0..4096 {
            f.input_left[i] = i as f32;
            f.input_right[i] = -(i as f32);
        }
        let count = (at - start) as usize;
        assert_eq!(f.process(n), 0);
        assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
        if count == n as usize {
            assert!(reader.try_block().is_none());
            assert_eq!(f.process(32), 0);
        }
        let block = reader.try_block().unwrap();
        let offset = if count == n as usize { 0 } else { count };
        assert_eq!(block.stamp().frames, (end - at) as u32);
        assert_eq!(block.stamp().engine_start.0, count as u64);
        assert_eq!(block.samples()[0], [offset as f32, -(offset as f32)]);
        reader.recycle(block).unwrap();
        let terminal = reader.try_terminal().unwrap();
        assert_eq!(terminal.reason, CaptureEndReason::PunchOut);
        assert_eq!(terminal.transport_end.0, end);
        assert_eq!(terminal.engine_end.0, (end - start) as u64);
        assert!(f.context.engine.get_mut().is_playing());
    }
}
#[test]
fn planned_cancelling_id_prevents_old_arm_but_new_explicit_arm_after_stop_starts() {
    for operation in [
        TransportOperation::Stop,
        TransportOperation::Play(false),
        TransportOperation::Seek(91),
        TransportOperation::Loop(Some((0, 1))),
    ] {
        let mut f = planned_fixture();
        let (endpoint, mut reader, _, p) = planned_pair(&f, 1, 17, None, RecordingLeadIn::None);
        enqueue_arm(&mut f, 10, endpoint, p);
        f.enqueue(11, tag(1), operation);
        assert_eq!(f.process(16), 0);
        assert_eq!(
            f.arm_acks.pop().unwrap().result,
            Err(crate::control::CaptureArmRejection::Cancelled)
        );
        assert_eq!(reader.try_terminal().unwrap().frames_captured.0, 0);
        assert!(reader.try_block().is_none());
        assert!(!f.context.engine.get_mut().is_playing());
        assert_eq!(
            f.context.engine.get_mut().position().0,
            if matches!(operation, TransportOperation::Seek(_)) {
                91
            } else {
                0
            }
        );
    }
    let mut f = planned_fixture();
    let (endpoint, mut reader, _, p) = planned_pair(&f, 1, 17, Some(18), RecordingLeadIn::None);
    enqueue_arm(&mut f, 12, endpoint, p);
    f.enqueue(11, tag(1), TransportOperation::Stop);
    assert_eq!(f.process(16), 0);
    assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
    assert_eq!(reader.try_terminal().unwrap().frames_captured.0, 1);
    assert_eq!(f.context.engine.get_mut().position().0, 33);
}
#[test]
fn planned_stop_requested_before_adoption_or_while_waiting_is_zero_without_transport_rearm() {
    for lead in [
        RecordingLeadIn::CountIn { bars: 1 },
        RecordingLeadIn::PreRoll {
            start: TransportPosition(-17),
        },
    ] {
        for before_adoption in [false, true] {
            let mut f = planned_fixture();
            let (endpoint, mut reader, control, p) = planned_pair(&f, 1, 17, None, lead);
            if before_adoption {
                control.request_stop(CaptureEndReason::Cancelled);
            }
            enqueue_arm(&mut f, 1, endpoint, p);
            assert_eq!(f.process(1), 0);
            if !before_adoption {
                assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
                control.request_stop(CaptureEndReason::WriterIo);
                assert_eq!(f.process(0), 0);
            } else {
                assert_eq!(
                    f.arm_acks.pop().unwrap().result,
                    Err(crate::control::CaptureArmRejection::Cancelled)
                );
            }
            let terminal = reader.try_terminal().unwrap();
            assert_eq!(terminal.frames_captured.0, 0);
            assert_eq!(
                terminal.reason,
                if before_adoption {
                    CaptureEndReason::Cancelled
                } else {
                    CaptureEndReason::WriterIo
                }
            );
            assert!(reader.try_block().is_none());
            assert_eq!(f.context.engine.get_mut().recording_phase(), None);
            assert_eq!(
                f.context.engine.get_mut().is_playing(),
                !before_adoption && matches!(lead, RecordingLeadIn::PreRoll { .. })
            );
        }
    }
}
#[test]
fn planned_no_transport_mutation_on_invalid_busy_or_stale_endpoint() {
    for cause in 0..4 {
        let mut f = planned_fixture();
        let (endpoint, mut reader, _, p) =
            planned_pair(&f, 1, 17, None, RecordingLeadIn::CountIn { bars: 1 });
        let packet_tag = if cause == 0 { tag(2) } else { tag(1) };
        let program = if cause == 1 {
            PreparedRecording::new(
                studio_realtime_contracts::CaptureSpec {
                    track: 99,
                    ..p.spec()
                },
                p.revision(),
                p.clock(),
                p.record_at(),
                p.stop_at(),
                p.lead_in(),
            )
            .unwrap()
        } else {
            p
        };
        if cause == 2 {
            f.context.engine.get_mut().play(true);
        }
        if cause == 3 {
            f.context.capture.get_mut().cancel_serial = 7;
        }
        let playing = f.context.engine.get_mut().is_playing();
        assert!(
            f.inputs
                .push(InputPacket::Arm {
                    id: 1,
                    tag: packet_tag,
                    session: CaptureSession {
                        endpoint,
                        program: Some(program)
                    }
                })
                .is_ok()
        );
        assert_eq!(f.process(0), 0);
        assert!(f.arm_acks.pop().unwrap().result.is_err());
        assert_eq!(f.context.engine.get_mut().position().0, 0);
        assert_eq!(f.context.engine.get_mut().is_playing(), playing);
        assert_eq!(f.context.engine.get_mut().engine_frame().0, 0);
        assert_eq!(reader.try_terminal().unwrap().frames_captured.0, 0);
    }
}
#[test]
fn planned_return_and_ack_saturation_defer_without_mutating_or_dropping_owned_endpoint() {
    for saturate_ack in [false, true] {
        let mut f = planned_fixture();
        let (endpoint, mut reader, control, p) =
            planned_pair(&f, 1, 17, None, RecordingLeadIn::None);
        let mut filler_readers = Vec::new();
        for id in 0..INPUT_CAPACITY {
            if saturate_ack {
                let ack = crate::control::CaptureArmAck {
                    id: id as u64 + 50,
                    tag: tag(1),
                    capture_id: p.spec().id,
                    result: Ok(()),
                };
                assert!(f.context.capture.get_mut().arm_acks.push(ack).is_ok());
            } else {
                let (ep, r, _, _) =
                    planned_pair(&f, id as u64 + 50, 17, None, RecordingLeadIn::None);
                filler_readers.push(r);
                assert!(
                    f.context
                        .capture
                        .get_mut()
                        .retired
                        .push(CaptureSession {
                            endpoint: ep,
                            program: Some(p)
                        })
                        .is_ok()
                );
            }
        }
        enqueue_arm(&mut f, 1, endpoint, p);
        assert_eq!(f.process(0), 0);
        assert_eq!(f.context.engine.get_mut().position().0, 0);
        assert!(!f.context.engine.get_mut().is_playing());
        assert!(!control.ended());
        assert!(reader.try_terminal().is_none());
        if saturate_ack {
            while f.arm_acks.pop().is_ok() {}
        } else {
            while f.retired.pop().is_ok() {}
        }
        assert_eq!(f.process(16), 0);
        assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
        assert_eq!(reader.try_block().unwrap().stamp().frames, 16);
        assert!(f.context.engine.get_mut().is_playing());
    }
}
#[test]
fn planned_loop_raw_stays_continuous_and_one_frame_loop_preserves_voluntary_pass_limit() {
    for lead in [
        RecordingLeadIn::CountIn { bars: 1 },
        RecordingLeadIn::PreRoll {
            start: TransportPosition(-3),
        },
    ] {
        let lead_frames = if matches!(lead, RecordingLeadIn::CountIn { .. }) {
            1200u32
        } else {
            3
        };
        for length in [1, 17, 64] {
            let mut f = planned_fixture();
            f.context.engine.get_mut().set_loop(Some((0, length)));
            let (endpoint, mut reader, _, p) = planned_pair(&f, 1, 0, None, lead);
            enqueue_arm(&mut f, 1, endpoint, p);
            assert_eq!(f.process(lead_frames - 1), 0);
            let block_frames = if length == 1 { 128 } else { 137 };
            assert_eq!(f.process(block_frames), 0);
            let block = reader.try_block().unwrap();
            let expected = (block_frames - 1).min(64 * length as u32);
            assert_eq!(block.stamp().frames, expected);
            assert_eq!(block.stamp().engine_start.0, u64::from(lead_frames));
            assert!(block.samples().iter().all(|s| *s == [0.25, -0.5]));
            assert_eq!(block.spans()[0].pass(), 0);
            reader.recycle(block).unwrap();
            if length == 1 {
                let terminal = reader.try_terminal().unwrap();
                assert_eq!(terminal.reason, CaptureEndReason::PassLimit);
                assert_eq!(terminal.frames_captured.0, 64);
                assert_eq!(terminal.lost_frames, None);
            } else {
                assert_eq!(f.process(128), 0);
                let block = reader.try_block().unwrap();
                assert_eq!(
                    block.stamp().engine_start.0,
                    u64::from(lead_frames - 1) + u64::from(block_frames)
                );
                assert_eq!(block.stamp().source_start.0, u64::from(expected));
                reader.recycle(block).unwrap();
            }
        }
    }
}
#[test]
fn planned_waiting_cancellation_causes_and_idempotent_loop_release_gate_and_publish_play_state() {
    for lead in [
        RecordingLeadIn::CountIn { bars: 1 },
        RecordingLeadIn::PreRoll {
            start: TransportPosition(0),
        },
    ] {
        for cause in 0..8 {
            let mut f = planned_fixture();
            let (endpoint, mut reader, _, p) = planned_pair(&f, 1, 91, None, lead);
            enqueue_arm(&mut f, 1, endpoint, p);
            assert_eq!(f.process(16), 0);
            assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
            f.enqueue(2, tag(1), TransportOperation::Loop(None));
            assert_eq!(f.process(0), 0);
            assert!(reader.try_terminal().is_none());
            assert_eq!(
                f.context.capture.get_mut().cancel_serial,
                0,
                "same bounds never cancel Arm"
            );
            let expected = match cause {
                0 => {
                    f.enqueue(3, tag(1), TransportOperation::Stop);
                    CaptureEndReason::TransportStopped
                }
                1 => {
                    f.enqueue(3, tag(1), TransportOperation::Play(false));
                    CaptureEndReason::TransportStopped
                }
                2 => {
                    f.enqueue(3, tag(1), TransportOperation::Seek(211));
                    CaptureEndReason::Seek
                }
                3 => {
                    f.enqueue(3, tag(1), TransportOperation::Loop(Some((0, 32))));
                    CaptureEndReason::LoopChanged
                }
                4 => {
                    f.context.input_ready.store(false, Ordering::Release);
                    CaptureEndReason::InputLost
                }
                5 => {
                    f.input_left[0] = f32::NAN;
                    CaptureEndReason::InvalidInput
                }
                6 => {
                    f.context.metrics.fault.store(true, Ordering::Relaxed);
                    f.context.metrics.capture_fault.store(1, Ordering::Release);
                    CaptureEndReason::InvalidEpoch
                }
                _ => {
                    f.context.metrics.shutdown.store(true, Ordering::Relaxed);
                    CaptureEndReason::BackendLost
                }
            };
            f.process(16);
            let terminal = reader.try_terminal().unwrap();
            assert_eq!(terminal.reason, expected);
            assert_eq!(terminal.frames_captured.0, 0);
            assert_eq!(terminal.engine_end.0, 16);
            assert!(reader.try_block().is_none());
            assert_eq!(f.context.engine.get_mut().recording_phase(), None);
            assert_eq!(f.context.metrics.recording_phase.load(Ordering::Acquire), 0);
            assert_eq!(
                f.context.metrics.playing.load(Ordering::Acquire),
                f.context.engine.get_mut().is_playing()
            );
            if matches!(lead, RecordingLeadIn::CountIn { .. }) {
                assert!(!f.context.engine.get_mut().is_playing());
            }
        }
    }
}
#[test]
fn planned_pool_exhaustion_after_start_preserves_prefix_and_first_missing_without_heap() {
    let mut f = planned_fixture();
    let (endpoint, mut reader, _, p) = planned_pair(&f, 1, 0, None, RecordingLeadIn::None);
    enqueue_arm(&mut f, 1, endpoint, p);
    for _ in 0..3 {
        assert_eq!(f.process(16), 0);
    }
    let terminal = reader.try_terminal().unwrap();
    assert_eq!(terminal.reason, CaptureEndReason::PoolExhausted);
    assert_eq!(terminal.frames_captured.0, 32);
    assert_eq!(terminal.first_missing, Some(EngineFrame(32)));
    assert_eq!(terminal.lost_frames, Some(16));
    assert!(f.context.engine.get_mut().is_playing());
    for start in [0, 16] {
        let block = reader.try_block().unwrap();
        assert_eq!(block.stamp().engine_start.0, start);
        reader.recycle(block).unwrap();
    }
}
#[test]
fn planned_compatible_publication_preserves_gate_but_clock_change_cancels_waiting_without_raw() {
    for change_clock in [false, true] {
        let mut f = planned_fixture();
        let (endpoint, mut reader, _, p) =
            planned_pair(&f, 1, 91, None, RecordingLeadIn::CountIn { bars: 1 });
        enqueue_arm(&mut f, 1, endpoint, p);
        assert_eq!(f.process(16), 0);
        let program = if change_clock {
            studio_realtime_contracts::MetronomeProgram::default()
        } else {
            p.clock()
        };
        let next = plan(2)
            .with_tracks(vec![studio_audio_engine::PreparedTrack {
                track_id: 1,
                accepts_audio_input: true,
                gain: 1.0,
                pan: 0.0,
                muted: false,
                effects: vec![],
            }])
            .unwrap()
            .with_metronome_program(program).unwrap();
        assert!(f.controller.publish(next).is_ok());
        assert_eq!(f.process(16), 0);
        assert_eq!(f.context.engine.get_mut().revision(), ProjectRevision(2));
        if change_clock {
            assert_eq!(
                reader.try_terminal().unwrap().reason,
                CaptureEndReason::InvalidTimeline
            );
            assert_eq!(f.context.engine.get_mut().recording_phase(), None);
            assert!(!f.context.engine.get_mut().is_playing());
        } else {
            assert!(reader.try_terminal().is_none());
            assert_eq!(
                f.context.engine.get_mut().recording_phase(),
                Some(RecordingPhase::Counting)
            );
            assert_eq!(
                f.context
                    .engine
                    .get_mut()
                    .preview_block(64)
                    .unwrap()
                    .held_frames(),
                64
            );
            assert_eq!(f.context.engine.get_mut().position().0, 91);
        }
        assert!(reader.try_block().is_none());
    }
}
#[test]
fn planned_already_lost_or_invalid_input_refuses_arm_before_repositioning() {
    for lost in [true, false] {
        let mut f = planned_fixture();
        let (endpoint, mut reader, _, p) = planned_pair(&f, 1, 91, None, RecordingLeadIn::None);
        enqueue_arm(&mut f, 1, endpoint, p);
        if lost {
            f.context.input_ready.store(false, Ordering::Release);
        } else {
            f.input_right[0] = f32::NAN;
        }
        assert_eq!(f.process(16), 0);
        assert_eq!(f.context.engine.get_mut().position().0, 0);
        assert!(!f.context.engine.get_mut().is_playing());
        assert!(f.arm_acks.pop().unwrap().result.is_err());
        let terminal = reader.try_terminal().unwrap();
        assert_eq!(
            terminal.reason,
            if lost {
                CaptureEndReason::InputLost
            } else {
                CaptureEndReason::InvalidInput
            }
        );
        assert_eq!(terminal.frames_captured.0, 0);
        assert!(reader.try_block().is_none());
    }
}
