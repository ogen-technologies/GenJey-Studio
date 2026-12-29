// Included in the existing callback fixture module, with its positive allocator
// control and RT allocation/deallocation guard. No physical backend is claimed.
mod midi_recording_tests {
    use super::*;
    use crate::jack::midi_capture::{MIDI_CAPTURE_CAPACITY, MidiArmPacket};
    use studio_audio_engine::{
        LiveInputSender, LiveSafety, MidiCaptureReader, PreparedInstrument, ProgramKey,
        live_input_pair, midi_capture_pair,
    };
    use studio_realtime_contracts::{
        AudioBlock, EventSlice, LiveEvent, LiveFault, LiveMessage, LiveNoteHandle, LivePacket,
        LiveRoute, LiveTarget, MetronomeProgram, MidiCaptureArmRejection as R,
        MidiCaptureEndReason as E, MidiCaptureId, MidiRecordingSpec, ProcessContext, ProcessStatus,
        RtProcessor,
    };
    struct Monitor(usize);
    impl RtProcessor for Monitor {
        fn reset_live(&mut self) {
            self.0 = 0;
        }
        fn process(
            &mut self,
            _: &ProcessContext,
            audio: &mut AudioBlock<'_>,
            _: EventSlice<'_>,
        ) -> ProcessStatus {
            audio.left.fill(0.0);
            audio.right.fill(0.0);
            ProcessStatus::Ok
        }
        fn process_sources(
            &mut self,
            _: &ProcessContext,
            audio: &mut AudioBlock<'_>,
            _: EventSlice<'_>,
            live: &[LiveEvent],
            _: bool,
        ) -> ProcessStatus {
            for e in live {
                match e {
                    LiveEvent::NoteOn { .. } => self.0 += 1,
                    LiveEvent::NoteOff { .. } => self.0 = self.0.saturating_sub(1),
                }
            }
            let sample = if self.0 != 0 { 0.25 } else { 0.0 };
            audio.left.fill(sample);
            audio.right.fill(sample);
            ProcessStatus::Ok
        }
    }
    fn route() -> LiveRoute {
        LiveRoute {
            session: 1,
            stream: 77,
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            target: LiveTarget {
                track: 2,
                device: 200,
            },
        }
    }
    fn recording(safety: &LiveSafety, id: u64) -> MidiRecordingSpec {
        MidiRecordingSpec::new(
            MidiCaptureId(id),
            ProjectRevision(1),
            route(),
            safety.serial(),
            MetronomeProgram::default(),
        )
        .unwrap()
    }
    fn message(sender: &mut LiveInputSender, safety: &LiveSafety, message: LiveMessage) {
        sender
            .try_push(LivePacket {
                route: route(),
                cut_serial: safety.serial(),
                message,
            })
            .unwrap();
    }
    fn on(id: u64) -> LiveMessage {
        LiveMessage::NoteOn {
            id: LiveNoteHandle {
                stream: 77,
                occurrence: id,
            },
            key: 60,
            velocity: 100,
        }
    }
    fn off(id: u64) -> LiveMessage {
        LiveMessage::NoteOff {
            id: LiveNoteHandle {
                stream: 77,
                occurrence: id,
            },
        }
    }
    fn setup() -> (Fixture, LiveInputSender, LiveSafety) {
        let plan = RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48000,
            vec![],
            vec![PreparedInstrument {
                track_id: 2,
                device_id: 200,
                program_key: ProgramKey::synth([1; 8]),
                gain: 1.0,
                pan: 0.0,
                muted: false,
                notes: vec![],
                processor: Box::new(Monitor(0)),
                end_frame: 0,
            }],
        )
        .unwrap();
        let plan = plan
            .with_tracks(vec![
                studio_audio_engine::PreparedTrack {
                    track_id: 1,
                    accepts_audio_input: true,
                    gain: 1.0,
                    pan: 0.0,
                    muted: false,
                    effects: vec![],
                },
                studio_audio_engine::PreparedTrack {
                    track_id: 2,
                    accepts_audio_input: false,
                    gain: 1.0,
                    pan: 0.0,
                    muted: false,
                    effects: vec![],
                },
            ])
            .unwrap();
        let mut f = Fixture::with_plan(plan);
        let safety = LiveSafety::default();
        let (mut sender, input) = live_input_pair(safety.clone(), 1, EngineEpoch(1), 48000);
        assert!(f.context.engine.get_mut().attach_live_input(input).is_ok());
        message(&mut sender, &safety, LiveMessage::Activate);
        assert_eq!(f.process(16), 0);
        assert_eq!(safety.active_stream(), 77);
        (f, sender, safety)
    }
    fn arm(
        f: &mut Fixture,
        id: u64,
        spec: MidiRecordingSpec,
        capacity: usize,
    ) -> MidiCaptureReader {
        let (endpoint, reader, _) = midi_capture_pair(spec, capacity).unwrap();
        f.midi_recording
            .incoming
            .push(MidiArmPacket {
                id,
                tag: tag(1),
                endpoint,
            })
            .ok()
            .unwrap();
        reader
    }
    #[test]
    fn real_callback_arms_before_new_on_and_stop_does_not_cut_monitoring() {
        let (mut f, mut sender, safety) = setup();
        let mut reader = arm(&mut f, 1, recording(&safety, 1), 8);
        let stop = reader.control();
        message(&mut sender, &safety, on(1));
        assert_eq!(f.process(137), 0);
        let ack = f.midi_recording.acks.pop().unwrap();
        assert_eq!(ack.result, Ok(()));
        assert_eq!(ack.capture_id, MidiCaptureId(1));
        assert_eq!(ack.start.unwrap().engine_frame, EngineFrame(16));
        assert_eq!(ack.start.unwrap().transport, TransportPosition(0));
        let first = reader.try_block().unwrap();
        assert_eq!(first.stamp().frames, 137);
        assert_eq!(first.events().len(), 1);
        assert!(f.left[..137].iter().all(|s| *s == 0.25));
        assert!(stop.request_stop(E::UserStop));
        assert_eq!(f.process(64), 0);
        let t = reader.try_terminal().unwrap();
        assert_eq!(t.reason, E::UserStop);
        assert_eq!(t.engine_end, EngineFrame(153));
        assert_eq!(t.transport_end, TransportPosition(137));
        assert!(f.midi_recording.retired.pop().is_ok()); // destructor outside RT
        assert_eq!(safety.active_stream(), 77);
        assert!(f.left[..64].iter().all(|s| *s == 0.25));
        message(&mut sender, &safety, off(1));
        assert_eq!(f.process(64), 0);
        assert!(f.left[..64].iter().all(|s| *s == 0.0));
    }
    #[test]
    fn real_callback_rejects_previously_held_notes_without_starting_transport() {
        let (mut f, mut sender, safety) = setup();
        message(&mut sender, &safety, on(1));
        f.process(32);
        let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
        f.process(32);
        let ack = f.midi_recording.acks.pop().unwrap();
        assert_eq!(ack.result, Err(R::NotesHeld));
        assert!(ack.start.is_none());
        assert!(!f.context.engine.get_mut().is_playing());
        assert_eq!(f.context.engine.get_mut().position(), TransportPosition(0));
        assert_eq!(reader.try_terminal().unwrap().last_sequence, 0);
        assert!(reader.try_block().is_none());
        assert!(f.midi_recording.retired.pop().is_ok());
    }
    #[test]
    fn later_transport_cancellation_rejects_older_arm_and_terminals_precede_seek() {
        for mode in 0..4 {
            let (mut f, _sender, safety) = setup();
            let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
            let command = match mode {
                0 => TransportOperation::Stop,
                1 => TransportOperation::Play(false),
                2 => TransportOperation::Seek(1000),
                _ => TransportOperation::Loop(Some((0, 128))),
            };
            f.enqueue(2, tag(1), command);
            f.process(32);
            assert_eq!(
                f.midi_recording.acks.pop().unwrap().result,
                Err(R::Cancelled)
            );
            assert!(!f.context.engine.get_mut().is_playing());
            assert_eq!(reader.try_terminal().unwrap().last_sequence, 0);
        }
        let (mut f, _sender, safety) = setup();
        let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
        f.process(32);
        f.midi_recording.acks.pop().unwrap();
        f.enqueue(2, tag(1), TransportOperation::Seek(1000));
        f.process(32);
        let t = reader.try_terminal().unwrap();
        assert_eq!(t.reason, E::Seek);
        assert_eq!(t.engine_end, EngineFrame(48));
        assert_eq!(t.transport_end, TransportPosition(32));
        assert_eq!(
            f.context.engine.get_mut().position(),
            TransportPosition(1032)
        );
    }
    #[test]
    fn ack_and_retirement_backpressure_defer_arm_without_drop_or_side_effects() {
        for fill_retired in [false, true] {
            let (mut f, _sender, safety) = setup();
            let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
            let runtime = f.context.midi_recording.get_mut();
            for i in 0..MIDI_CAPTURE_CAPACITY {
                if fill_retired {
                    let (endpoint, _reader, _) =
                        midi_capture_pair(recording(&safety, i as u64 + 2), 2).unwrap();
                    runtime.retired.push(endpoint).ok().unwrap();
                } else {
                    runtime
                        .acks
                        .push(crate::control::MidiCaptureArmAck {
                            id: i as u64 + 2,
                            tag: tag(1),
                            capture_id: MidiCaptureId(i as u64 + 2),
                            start: None,
                            result: Err(R::Busy),
                        })
                        .unwrap();
                }
            }
            f.process(32);
            assert!(!f.context.engine.get_mut().is_playing());
            assert!(reader.try_block().is_none());
            assert!(reader.try_terminal().is_none());
            if fill_retired {
                f.midi_recording.retired.pop().unwrap();
            } else {
                f.midi_recording.acks.pop().unwrap();
            }
            f.process(32);
            assert!(f.context.engine.get_mut().is_playing());
            assert_eq!(
                reader.try_block().unwrap().stamp().engine_start,
                EngineFrame(48)
            );
        }
    }
    #[test]
    fn recording_saturation_preserves_prefix_while_monitoring_off_is_consumed() {
        let (mut f, mut sender, safety) = setup();
        let mut reader = arm(&mut f, 1, recording(&safety, 1), 2);
        message(&mut sender, &safety, on(1));
        f.process(32);
        f.process(64);
        message(&mut sender, &safety, off(1));
        f.process(137);
        let t = reader.try_terminal().unwrap();
        assert_eq!(t.reason, E::QueueFull);
        assert_eq!(t.last_sequence, 2);
        assert_eq!(t.engine_end, EngineFrame(112));
        assert_eq!(t.transport_end, TransportPosition(96));
        assert_eq!(t.first_missing, Some(EngineFrame(112)));
        assert_eq!(t.lost_frames, Some(137));
        assert_eq!(t.events_captured, 1);
        assert_eq!(safety.active_stream(), 77);
        assert!(f.left[..137].iter().all(|s| *s == 0.0));
    }
    #[test]
    fn fifo_equal_offsets_and_empty_callbacks_do_not_consume_or_drop_events() {
        let (mut f, mut sender, safety) = setup();
        let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
        message(&mut sender, &safety, on(1));
        message(&mut sender, &safety, off(1));
        f.process(0);
        assert!(f.midi_recording.acks.pop().is_err());
        assert!(reader.try_block().is_none());
        f.process(32);
        let b = reader.try_block().unwrap();
        assert!(
            matches!(b.events(),[LiveEvent::NoteOn{id:a,..},LiveEvent::NoteOff{id:b,..}] if a==b)
        );
        assert_eq!(b.stamp().engine_start, EngineFrame(16));
        reader.control().request_stop(E::Cancelled);
        f.process(0);
        assert_eq!(reader.try_terminal().unwrap().reason, E::Cancelled);
    }
    #[test]
    fn native_failures_end_recording_at_the_known_boundary_without_time_advance() {
        for mode in 0..5 {
            let (mut f, _sender, safety) = setup();
            let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
            f.process(32);
            let expected = match mode {
                0 => {
                    f.context.ports[1] = ptr::null_mut();
                    E::BackendLost
                }
                1 => {
                    f.context.metrics.shutdown.store(true, Ordering::Release);
                    E::BackendLost
                }
                2 => {
                    let arg = f.arg();
                    rt(|| change_rate(44100, arg));
                    E::InvalidEpoch
                }
                3 => {
                    f.context.gate.as_ref().unwrap().1.fixture_close();
                    E::BackendLost
                }
                _ => E::InvalidInput,
            };
            f.process(if mode == 4 { 4097 } else { 32 });
            let t = reader.try_terminal().unwrap();
            assert_eq!(t.reason, expected);
            assert_eq!(t.last_sequence, 1);
            assert_eq!(t.engine_end, EngineFrame(48));
            assert_eq!(t.transport_end, TransportPosition(32));
            assert_eq!(f.context.engine.get_mut().engine_frame(), EngineFrame(48));
        }
    }
    #[test]
    fn quiescent_close_finishes_queued_unconsumed_endpoint_and_source_cut_is_visible() {
        let (mut f, _sender, safety) = setup();
        let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
        f.context
            .midi_recording
            .get_mut()
            .close(f.context.engine.get_mut()); // owner after quiescence
        assert_eq!(reader.try_terminal().unwrap().reason, E::BackendLost);
        assert!(reader.control().ended());
        let mut reader = arm(&mut f, 2, recording(&safety, 2), 4);
        f.process(32);
        safety.cut(LiveFault::InputLost);
        f.process(32);
        let t = reader.try_terminal().unwrap();
        assert_eq!(t.reason, E::InputLost);
        assert_eq!(t.last_sequence, 1);
        assert_eq!(t.first_missing, Some(EngineFrame(48)));
    }
    #[test]
    fn legacy_stop_cancels_its_queued_prefix_without_inhibiting_future_arms() {
        let (mut f, _sender, safety) = setup();
        let mut old = arm(&mut f, 50, recording(&safety, 1), 4);
        f.commands
            .push(TransportPacket {
                id: 0,
                tag: None,
                operation: TransportOperation::Stop,
            })
            .unwrap();
        f.process(32);
        assert_eq!(
            f.midi_recording.acks.pop().unwrap().result,
            Err(R::Cancelled)
        );
        assert_eq!(old.try_terminal().unwrap().last_sequence, 0);
        assert!(!f.context.engine.get_mut().is_playing());
        let mut next = arm(&mut f, 51, recording(&safety, 2), 4);
        f.process(32);
        assert_eq!(f.midi_recording.acks.pop().unwrap().result, Ok(()));
        assert!(next.try_block().is_some());
    }
    #[test]
    fn prepared_audio_arm_cannot_seek_under_an_existing_midi_capture() {
        let (mut f, _sender, safety) = setup();
        let mut midi_reader = arm(&mut f, 1, recording(&safety, 1), 8);
        f.process(32);
        f.context.input_ready.store(true, Ordering::Release);
        let audio_spec = studio_realtime_contracts::CaptureSpec {
            id: studio_realtime_contracts::CaptureId(10),
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            track: 1,
            channels: studio_realtime_contracts::CaptureChannels::Stereo,
            loop_range: None,
        };
        let program = PreparedRecording::new(
            audio_spec,
            ProjectRevision(1),
            MetronomeProgram::default(),
            TransportPosition(1000),
            None,
            RecordingLeadIn::CountIn { bars: 1 },
        )
        .unwrap();
        let (endpoint, mut audio_reader, _) =
            studio_audio_engine::capture_pair(audio_spec, 2).unwrap();
        enqueue_arm(&mut f, 2, endpoint, program);
        f.process(32);
        assert_eq!(
            f.arm_acks.pop().unwrap().result,
            Err(crate::control::CaptureArmRejection::Busy)
        );
        assert_eq!(audio_reader.try_terminal().unwrap().frames_captured.0, 0);
        assert_eq!(f.context.engine.get_mut().position(), TransportPosition(64));
        assert!(midi_reader.try_terminal().is_none());
        assert_eq!(midi_reader.try_block().unwrap().stamp().sequence, 1);
        assert_eq!(midi_reader.try_block().unwrap().stamp().sequence, 2);
    }
    #[test]
    fn writer_io_stop_wins_before_native_fault_seek_and_invalid_quantum() {
        for mode in 0..4 {
            let (mut f, mut sender, safety) = setup();
            let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
            message(&mut sender, &safety, on(1));
            f.process(32);
            let stop = reader.control();
            assert!(stop.request_stop(E::WriterIo));
            assert!(!stop.request_stop(E::UserStop));
            match mode {
                0 => f.context.metrics.shutdown.store(true, Ordering::Release),
                1 => f.enqueue(2, tag(1), TransportOperation::Seek(1000)),
                2 => {}
                _ => f.context.metrics.fault.store(true, Ordering::Release),
            }
            f.process(if mode == 2 { 4097 } else { 32 });
            let terminal = reader.try_terminal().unwrap();
            assert_eq!(terminal.reason, E::WriterIo);
            assert_eq!(terminal.engine_end, EngineFrame(48));
            assert_eq!(terminal.transport_end, TransportPosition(32));
            assert_eq!(terminal.last_sequence, 1);
            assert_eq!(terminal.events_captured, 1);
            assert_eq!(terminal.first_missing, None);
            assert_eq!(terminal.lost_frames, None);
            assert_eq!(reader.try_block().unwrap().events().len(), 1);
            assert!(reader.try_block().is_none());
            if mode == 1 {
                assert_eq!(
                    f.context.engine.get_mut().position(),
                    TransportPosition(1032)
                );
                assert_eq!(safety.active_stream(), 77);
            } else {
                assert_eq!(f.context.engine.get_mut().position(), TransportPosition(32));
                assert!(
                    f.context.metrics.fault.load(Ordering::Relaxed)
                        || f.context.metrics.shutdown.load(Ordering::Relaxed)
                );
            }
        }
    }
    #[test]
    fn requested_writer_stop_is_preserved_when_the_arm_is_cancelled_or_never_consumed() {
        for close in [false, true] {
            let (mut f, _sender, safety) = setup();
            let mut reader = arm(&mut f, 1, recording(&safety, 1), 4);
            reader.control().request_stop(E::WriterIo);
            if close {
                f.context
                    .midi_recording
                    .get_mut()
                    .close(f.context.engine.get_mut());
            } else {
                f.commands
                    .push(TransportPacket {
                        id: 0,
                        tag: None,
                        operation: TransportOperation::Stop,
                    })
                    .unwrap();
                f.process(32);
                assert_eq!(
                    f.midi_recording.acks.pop().unwrap().result,
                    Err(R::Cancelled)
                );
            }
            let terminal = reader.try_terminal().unwrap();
            assert_eq!(terminal.reason, E::WriterIo);
            assert_eq!(terminal.last_sequence, 0);
            assert_eq!(terminal.engine_end, EngineFrame(16));
            assert_eq!(terminal.transport_end, TransportPosition(0));
            assert!(reader.try_block().is_none());
            assert!(!f.context.engine.get_mut().is_playing());
        }
    }
}
