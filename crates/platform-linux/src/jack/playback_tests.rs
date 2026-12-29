// Tests share the parent's controlled process callback and allocator observer.
mod playback_tests {
    use super::*;
    use studio_audio_engine::{PreparedLauncherContent, PreparedLauncherSource};
    use studio_realtime_contracts::{
        LaunchQuantization, PlaybackAction, PlaybackRejection, PlaybackRequest,
        TrackPlaybackAuthority,
    };
    pub(super) fn launcher_plan(revision: u64) -> RenderPlan {
        let mut c = PreparedClip {
            id: 2,
            track_id: 1,
            start_frame: 0,
            source_offset: 0,
            length_frames: 3,
            fade_in_frames: 0,
            fade_out_frames: 0,
            power_in: false,
            power_out: false,
            gain: 1.,
            pan: 0.,
            muted: false,
            reverse: false,
            samples: vec![[0.5; 2], [0.75; 2], [1.; 2]].into(),
        };
        c.start_frame = 0;
        plan(revision)
            .with_launcher_sources(
                1,
                vec![PreparedLauncherSource {
                    slot_id: 100,
                    content: PreparedLauncherContent::Audio(c),
                }],
            )
            .unwrap()
    }
    fn launch() -> PlaybackAction {
        PlaybackAction::Launch {
            track: 1,
            slot: 100,
            clip: 2,
        }
    }
    fn request(
        f: &mut Fixture,
        id: u64,
        serial: u64,
        action: PlaybackAction,
        quant: LaunchQuantization,
    ) {
        let scope = f.context.engine.get_mut().playback_scope();
        let request = PlaybackRequest::new(serial, scope, action, quant).unwrap();
        f.playback.send(id, tag(scope.revision.0), request).unwrap();
    }
    #[test]
    fn callback_playback_audio_quantized_mid_block_uses_actual_ack_and_preserves_silent_owner() {
        let mut f = Fixture::with_plan(launcher_plan(1));
        f.enqueue(1, tag(1), TransportOperation::Seek(23995));
        f.enqueue(2, tag(1), TransportOperation::Play(true));
        f.process(0);
        request(&mut f, 3, 70, launch(), LaunchQuantization::Quarter);
        assert!(f.playback.try_ack().is_none());
        assert_eq!(f.process(13), 0);
        assert_eq!(&f.left[..5], &[0.; 5]);
        assert_eq!(&f.left[5..13], &[0.5, 0.75, 1., 0.5, 0.75, 1., 0.5, 0.75]);
        let ack = f.playback.try_ack().unwrap();
        assert_eq!(ack.id, 3);
        assert_eq!(ack.ack.serial, 70);
        assert_eq!(ack.tag, tag(1));
        let actual = ack.ack.result.unwrap();
        assert_eq!(actual.offset, 5);
        assert_eq!(actual.engine_frame, EngineFrame(5));
        assert_eq!(actual.transport, TransportPosition(24000));
        request(
            &mut f,
            4,
            71,
            PlaybackAction::StopClip { track: 1 },
            LaunchQuantization::Immediate,
        );
        f.process(7);
        assert_eq!(&f.left[..7], &[0.; 7]);
        f.playback.try_ack().unwrap().ack.result.unwrap();
        f.enqueue(5, tag(1), TransportOperation::Seek(5));
        f.process(0);
        request(
            &mut f,
            6,
            72,
            PlaybackAction::ResumeArrangement { track: 1 },
            LaunchQuantization::Immediate,
        );
        f.process(7);
        assert_eq!(&f.left[..7], &[0.25; 7]);
        assert_eq!(
            f.playback.try_ack().unwrap().ack.result.unwrap().transport,
            TransportPosition(5)
        );
    }
    #[test]
    fn callback_playback_empty_pause_quantization_and_eight_credits_are_lossless() {
        let mut f = Fixture::with_plan(launcher_plan(1));
        request(&mut f, 1, 99, launch(), LaunchQuantization::Bar);
        f.process(0);
        f.process(4096);
        assert!(f.playback.try_ack().is_none());
        // A second request for the same track gets Busy as a real callback ACK.
        let scope = f.context.engine.get_mut().playback_scope();
        for id in 2..=8 {
            f.playback
                .send(
                    id,
                    tag(1),
                    PlaybackRequest::new(99 + id, scope, launch(), LaunchQuantization::Immediate)
                        .unwrap(),
                )
                .unwrap();
        }
        assert!(
            f.playback
                .send(
                    9,
                    tag(1),
                    PlaybackRequest::new(200, scope, launch(), LaunchQuantization::Immediate)
                        .unwrap()
                )
                .is_err()
        );
        f.process(64);
        for id in 2..=8 {
            let ack = f.playback.try_ack().unwrap();
            assert_eq!(ack.id, id);
            assert_eq!(ack.ack.result, Err(PlaybackRejection::Busy));
        }
        assert!(f.playback.try_ack().is_none());
        f.enqueue(9, tag(1), TransportOperation::Play(true));
        f.process(7);
        let ack = f.playback.try_ack().unwrap();
        assert_eq!(ack.id, 1);
        assert!(ack.ack.result.is_ok());
    }
    #[test]
    fn callback_playback_seek_and_loop_cancel_older_queued_prefix_without_resurrection() {
        for operation in [
            TransportOperation::Seek(17),
            TransportOperation::Loop(Some((0, 1))),
        ] {
            let mut f = Fixture::with_plan(launcher_plan(1));
            request(&mut f, 1, 7, launch(), LaunchQuantization::Immediate);
            f.enqueue(2, tag(1), operation);
            f.enqueue(3, tag(1), TransportOperation::Play(true));
            f.process(7);
            let reason = if matches!(operation, TransportOperation::Seek(_)) {
                PlaybackRejection::Seek
            } else {
                PlaybackRejection::LoopChanged
            };
            assert_eq!(f.playback.try_ack().unwrap().ack.result, Err(reason));
            assert_eq!(&f.left[..7], &[0.25; 7]);
            request(&mut f, 4, 8, launch(), LaunchQuantization::Immediate);
            f.process(7);
            f.playback.try_ack().unwrap().ack.result.unwrap();
            assert_eq!(&f.left[..7], &[0.5, 0.75, 1., 0.5, 0.75, 1., 0.5]);
        }
    }
    #[test]
    fn callback_playback_stale_tags_requests_shutdown_rate_and_invalid_buffers_have_explicit_acks()
    {
        for kind in 0..7 {
            let mut f = Fixture::with_plan(launcher_plan(1));
            let mut scope = f.context.engine.get_mut().playback_scope();
            let mut t = tag(1);
            let reason = match kind {
                0 => {
                    t.generation = 2;
                    PlaybackRejection::StaleGeneration
                }
                1 => {
                    scope.revision = ProjectRevision(2);
                    PlaybackRejection::StaleRevision
                }
                2 => {
                    scope.epoch = EngineEpoch(2);
                    PlaybackRejection::StaleEpoch
                }
                3 => {
                    scope.generation = 2;
                    PlaybackRejection::StaleGeneration
                }
                4 => PlaybackRejection::BackendStopped,
                5 => PlaybackRejection::StaleEpoch,
                _ => PlaybackRejection::BackendStopped,
            };
            f.playback
                .send(
                    1,
                    t,
                    PlaybackRequest::new(10, scope, launch(), LaunchQuantization::Immediate)
                        .unwrap(),
                )
                .unwrap();
            match kind {
                4 => {
                    let arg = f.arg();
                    rt(|| shutdown(arg));
                }
                5 => {
                    let arg = f.arg();
                    rt(|| change_rate(44100, arg));
                }
                6 => {}
                _ => {}
            }
            f.process(if kind == 6 { 4097 } else { 7 });
            let ack = f.playback.try_ack().unwrap();
            assert_eq!(ack.ack.result, Err(reason));
            assert_eq!(
                f.context.engine.get_mut().playback_state(1),
                Some((TrackPlaybackAuthority::Arrangement, None))
            );
        }
    }
    #[test]
    fn callback_playback_snapshots_are_coherent_decimated_and_scope_change_is_immediate() {
        let mut f = Fixture::with_plan(launcher_plan(1));
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        f.process(64);
        let initial = f.playback.try_snapshot().unwrap();
        assert_eq!(initial.engine_frame, EngineFrame(64));
        assert_eq!(initial.transport, TransportPosition(64));
        assert_eq!(initial.scope.revision, ProjectRevision(1));
        assert_eq!(
            initial.tracks[0].unwrap().authority,
            TrackPlaybackAuthority::Arrangement
        );
        request(&mut f, 2, 10, launch(), LaunchQuantization::Immediate);
        f.process(7);
        assert!(f.playback.try_snapshot().is_none());
        f.playback.try_ack().unwrap();
        f.process(1193);
        let actual = f.playback.try_snapshot().unwrap();
        assert_eq!(actual.engine_frame, EngineFrame(1264));
        assert_eq!(actual.tracks[0].unwrap().local_phase_frames, 1200);
        assert!(matches!(
            actual.tracks[0].unwrap().authority,
            TrackPlaybackAuthority::Launcher { .. }
        ));
        f.controller.publish(launcher_plan(2)).unwrap();
        f.process(1);
        let new = f.playback.try_snapshot().unwrap();
        assert_eq!(new.scope.revision, ProjectRevision(2));
        assert_eq!(new.engine_frame, EngineFrame(1265));
        assert_eq!(new.tracks[0].unwrap().local_phase_frames, 1201);
        f.controller.collect_retired();
    }
    #[test]
    fn callback_playback_full_ack_queue_retains_actual_engine_receipt_without_waiting_or_replay() {
        use crate::control::PlaybackDriverAck;
        use studio_realtime_contracts::PlaybackAck;
        let mut f = Fixture::with_plan(launcher_plan(1));
        request(&mut f, 1, 10, launch(), LaunchQuantization::Immediate);
        f.process(0);
        // Controlled invariant violation exercises the defensive error path:
        // real producers cannot enqueue these eight unreserved responses.
        let runtime = f.context.playback.get_mut();
        for id in 100..108 {
            assert!(runtime.inject_unreserved_ack(PlaybackDriverAck {
                id,
                tag: tag(1),
                ack: PlaybackAck {
                    serial: id,
                    revision: ProjectRevision(1),
                    epoch: EngineEpoch(1),
                    generation: 1,
                    track: 1,
                    result: Err(PlaybackRejection::Busy)
                }
            }));
        }
        f.enqueue(2, tag(1), TransportOperation::Play(true));
        f.process(7);
        assert_eq!(&f.left[..7], &[0.5, 0.75, 1., 0.5, 0.75, 1., 0.5]);
        for _ in 0..8 {
            f.playback.try_ack().unwrap();
        }
        assert!(f.playback.try_ack().is_none());
        f.process(0);
        let actual = f.playback.try_ack().unwrap();
        assert_eq!(actual.id, 1);
        assert_eq!(actual.ack.result.unwrap().engine_frame, EngineFrame(0));
        f.process(0);
        assert!(f.playback.try_ack().is_none());
    }
    #[test]
    fn callback_playback_clock_adoption_cancels_pending_and_source_removal_is_in_actual_snapshot() {
        use studio_realtime_contracts::MetronomeProgram;
        let mut f = Fixture::with_plan(launcher_plan(1));
        f.enqueue(1, tag(1), TransportOperation::Seek(1));
        f.process(0);
        request(&mut f, 2, 10, launch(), LaunchQuantization::Bar);
        f.process(0);
        let changed = plan(2)
            .with_metronome_program(MetronomeProgram::new(137125, 7, 8).unwrap())
            .unwrap()
            .with_launcher_sources(1, vec![])
            .unwrap();
        f.controller.publish(changed).unwrap();
        f.process(0);
        assert_eq!(
            f.playback.try_ack().unwrap().ack.result,
            Err(PlaybackRejection::ClockChanged)
        );
        f.controller.collect_retired();
        f.controller.publish(launcher_plan(3)).unwrap();
        f.process(0);
        // Fixture gate intentionally authorizes the new revision, like owner.
        f.context.gate = Some((tag(3), AudioGate::fixture(tag(3))));
        let scope = f.context.engine.get_mut().playback_scope();
        let r = PlaybackRequest::new(11, scope, launch(), LaunchQuantization::Immediate).unwrap();
        f.playback.send(3, tag(3), r).unwrap();
        f.enqueue(4, tag(3), TransportOperation::Play(true));
        f.process(7);
        f.playback.try_ack().unwrap().ack.result.unwrap();
        f.controller.collect_retired();
        f.playback.try_snapshot();
        f.controller.publish(plan(4)).unwrap();
        f.context.gate = Some((tag(4), AudioGate::fixture(tag(4))));
        f.process(1);
        let snapshot = f.playback.try_snapshot().unwrap();
        assert_eq!(snapshot.scope.revision, ProjectRevision(4));
        assert_eq!(
            snapshot.tracks[0].unwrap().authority,
            TrackPlaybackAuthority::LauncherSilent
        );
        assert_eq!(
            snapshot.tracks[0].unwrap().reason,
            Some(PlaybackRejection::MissingSource)
        );
        f.controller.collect_retired();
    }

    #[test]
    fn callback_playback_notes_countin_live_and_raw_capture_share_one_physical_block() {
        use studio_audio_engine::{
            LiveSafety, PreparedBeatNote, PreparedInstrument, PreparedTrack, ProgramKey,
            live_input_pair,
        };
        use studio_realtime_contracts::{
            AudioBlock, BeatTime, Event, LiveEvent, LiveMessage, LiveNoteHandle, LivePacket,
            LiveRoute, LiveTarget, ProcessContext, ProcessStatus, RtProcessor, SequenceRunWindow,
            TICKS_PER_BEAT,
        };
        struct Probe {
            sequence: f32,
            live: f32,
            calls: Arc<AtomicU64>,
        }
        impl RtProcessor for Probe {
            fn reset_sequence(&mut self) {
                self.sequence = 0.;
            }
            fn reset_live(&mut self) {
                self.live = 0.;
            }
            fn process(
                &mut self,
                _: &ProcessContext,
                a: &mut AudioBlock<'_>,
                _: &[Event],
            ) -> ProcessStatus {
                a.left.fill(0.);
                a.right.fill(0.);
                ProcessStatus::Ok
            }
            fn process_sources_window(
                &mut self,
                _: &ProcessContext,
                a: &mut AudioBlock<'_>,
                events: &[Event],
                live: &[LiveEvent],
                window: SequenceRunWindow,
            ) -> ProcessStatus {
                self.calls.fetch_add(1, Ordering::Relaxed);
                let mut seq = 0;
                let mut input = 0;
                for frame in 0..a.left.len() {
                    while seq < events.len()
                        && match events[seq] {
                            Event::NoteOn { offset, .. }
                            | Event::NoteOff { offset, .. }
                            | Event::AllNotesOff { offset } => offset as usize == frame,
                        }
                    {
                        self.sequence = match events[seq] {
                            Event::NoteOn { .. } => 0.7,
                            _ => 0.,
                        };
                        seq += 1;
                    }
                    while input < live.len() && live[input].offset() as usize == frame {
                        self.live = match live[input] {
                            LiveEvent::NoteOn { .. } => 0.2,
                            _ => 0.,
                        };
                        input += 1;
                    }
                    let value = self.live
                        + if window.runs_at(frame as u32) {
                            self.sequence
                        } else {
                            0.
                        };
                    a.left[frame] = value;
                    a.right[frame] = value;
                }
                ProcessStatus::Ok
            }
        }
        let calls = Arc::new(AtomicU64::new(0));
        let clock = studio_realtime_contracts::MetronomeProgram::new(300000, 1, 32).unwrap();
        let instrument = PreparedInstrument {
            track_id: 2,
            device_id: 200,
            program_key: ProgramKey::synth([1; 8]),
            gain: 1.,
            pan: 0.,
            muted: false,
            notes: vec![],
            end_frame: 0,
            processor: Box::new(Probe {
                sequence: 0.,
                live: 0.,
                calls: calls.clone(),
            }),
        };
        let audio = PreparedTrack {
            track_id: 1,
            accepts_audio_input: true,
            gain: 1.,
            pan: 0.,
            muted: false,
            effects: vec![],
        };
        let music = PreparedTrack {
            track_id: 2,
            accepts_audio_input: false,
            gain: 1.,
            pan: 0.,
            muted: false,
            effects: vec![],
        };
        let prepared = RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48000,
            vec![],
            vec![instrument],
        )
        .unwrap()
        .with_tracks(vec![audio, music])
        .unwrap()
        .with_metronome_program(clock)
        .unwrap()
        .with_launcher_sources(
            1,
            vec![PreparedLauncherSource {
                slot_id: 100,
                content: PreparedLauncherContent::Notes {
                    track_id: 2,
                    clip_id: 3,
                    length: BeatTime::from_ticks(TICKS_PER_BEAT),
                    notes: vec![PreparedBeatNote {
                        id: studio_realtime_contracts::RtNoteHandle { clip: 3, note: 4 },
                        key: 60,
                        velocity: 127,
                        gain: 1.,
                        start: BeatTime::ZERO,
                        end: BeatTime::from_ticks(TICKS_PER_BEAT),
                    }],
                },
            }],
        )
        .unwrap();
        let mut f = Fixture::with_plan(prepared);
        f.context.input_ready.store(true, Ordering::Release);
        f.context
            .engine
            .get_mut()
            .set_metronome(studio_realtime_contracts::MetronomeControl::new(false, 0).unwrap());
        let safety = LiveSafety::default();
        let (mut tx, rx) = live_input_pair(safety.clone(), 1, EngineEpoch(1), 48000);
        assert!(f.context.engine.get_mut().attach_live_input(rx).is_ok());
        let route = LiveRoute {
            session: 1,
            stream: 77,
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            target: LiveTarget {
                track: 2,
                device: 200,
            },
        };
        for message in [
            LiveMessage::Activate,
            LiveMessage::NoteOn {
                id: LiveNoteHandle {
                    stream: 77,
                    occurrence: 1,
                },
                key: 60,
                velocity: 127,
            },
        ] {
            tx.try_push(LivePacket {
                route,
                cut_serial: safety.serial(),
                message,
            })
            .unwrap();
        }
        let (endpoint, mut reader, capture, program) = planned_pair(
            &f,
            1,
            7000,
            Some(7064),
            RecordingLeadIn::CountIn { bars: 1 },
        );
        enqueue_arm(&mut f, 1, endpoint, program);
        request(
            &mut f,
            2,
            50,
            PlaybackAction::Launch {
                track: 2,
                slot: 100,
                clip: 3,
            },
            LaunchQuantization::Immediate,
        );
        assert_eq!(f.process(4096), 0);
        assert_eq!(&f.left[..1200], &[0.2; 1200]);
        assert_eq!(&f.left[1200..4096], &[0.7f32 + 0.2; 2896]);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let applied = f.playback.try_ack().unwrap().ack.result.unwrap();
        assert_eq!(applied.offset, 1200);
        assert_eq!(applied.engine_frame, EngineFrame(1200));
        assert_eq!(applied.transport, TransportPosition(7000));
        assert_eq!(capture.captured_frames(), 64);
        let raw = reader.try_block().unwrap();
        assert_eq!(raw.samples(), &[[0.25, -0.5]; 64]);
        drop(raw);
        assert_eq!(safety.active_stream(), 77);
        request(
            &mut f,
            3,
            51,
            PlaybackAction::StopClip { track: 2 },
            LaunchQuantization::Immediate,
        );
        assert_eq!(f.process(137), 0);
        assert_eq!(&f.left[..137], &[0.2; 137]);
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        f.playback.try_ack().unwrap().ack.result.unwrap();
        assert_eq!(safety.active_stream(), 77);
        // Same instrument, live stream and completed raw capture now exercise
        // the Batch packet path with both an instrument and an Audio target.
        scene_request(
            &mut f,
            4,
            52,
            &[
                PlaybackAction::Launch {
                    track: 2,
                    slot: 100,
                    clip: 3,
                },
                PlaybackAction::StopClip { track: 1 },
            ],
            LaunchQuantization::Immediate,
        );
        assert_eq!(f.process(257), 0);
        assert_eq!(&f.left[..257], &[0.7f32 + 0.2; 257]);
        assert_eq!(calls.load(Ordering::Relaxed), 3);
        let applied = f
            .playback
            .try_receipt()
            .unwrap()
            .receipt
            .as_batch()
            .unwrap()
            .result
            .unwrap();
        assert_eq!(applied.offset, 0);
        assert_eq!(applied.transitions[0].unwrap().track, 2);
        assert_eq!(
            applied.transitions[1].unwrap().after,
            TrackPlaybackAuthority::LauncherSilent
        );
        assert_eq!(capture.captured_frames(), 64);
        assert!(reader.try_block().is_none());
        scene_request(
            &mut f,
            5,
            53,
            &[
                PlaybackAction::StopClip { track: 2 },
                PlaybackAction::ResumeArrangement { track: 1 },
            ],
            LaunchQuantization::Immediate,
        );
        assert_eq!(f.process(137), 0);
        assert_eq!(&f.left[..137], &[0.2; 137]);
        assert_eq!(calls.load(Ordering::Relaxed), 4);
        f.playback
            .try_receipt()
            .unwrap()
            .receipt
            .as_batch()
            .unwrap()
            .result
            .unwrap();
        assert_eq!(safety.active_stream(), 77);
    }
    #[test]
    fn callback_playback_later_recording_arm_cancels_the_older_queued_launch_prefix() {
        let clock = studio_realtime_contracts::MetronomeProgram::new(300000, 1, 32).unwrap();
        let mut audio = studio_audio_engine::PreparedTrack {
            track_id: 1,
            accepts_audio_input: true,
            gain: 1.,
            pan: 0.,
            muted: false,
            effects: vec![],
        };
        audio.gain = 1.;
        let p = plan(1)
            .with_tracks(vec![audio])
            .unwrap()
            .with_metronome_program(clock)
            .unwrap()
            .with_launcher_sources(
                1,
                vec![PreparedLauncherSource {
                    slot_id: 100,
                    content: PreparedLauncherContent::Audio(PreparedClip {
                        id: 2,
                        track_id: 1,
                        start_frame: 0,
                        source_offset: 0,
                        length_frames: 3,
                        fade_in_frames: 0,
                        fade_out_frames: 0,
                        power_in: false,
                        power_out: false,
                        gain: 1.,
                        pan: 0.,
                        muted: false,
                        reverse: false,
                        samples: vec![[0.5; 2]; 3].into(),
                    }),
                }],
            )
            .unwrap();
        let mut f = Fixture::with_plan(p);
        f.context.input_ready.store(true, Ordering::Release);
        f.context
            .engine
            .get_mut()
            .set_metronome(studio_realtime_contracts::MetronomeControl::new(false, 0).unwrap());
        request(&mut f, 1, 10, launch(), LaunchQuantization::Immediate);
        let (endpoint, _reader, _capture, program) =
            planned_pair(&f, 1, 7000, None, RecordingLeadIn::None);
        enqueue_arm(&mut f, 2, endpoint, program);
        f.process(7);
        assert_eq!(
            f.playback.try_ack().unwrap().ack.result,
            Err(PlaybackRejection::Seek)
        );
        assert_eq!(&f.left[..7], &[0.; 7]);
        assert_eq!(
            f.context.engine.get_mut().playback_state(1),
            Some((TrackPlaybackAuthority::Arrangement, None))
        );
        request(&mut f, 3, 11, launch(), LaunchQuantization::Immediate);
        f.process(7);
        f.playback.try_ack().unwrap().ack.result.unwrap();
        assert_eq!(&f.left[..7], &[0.5; 7]);
    }
    #[test]
    fn callback_playback_snapshot_backpressure_retries_new_scope_without_mixing_or_losing_acks() {
        let mut f = Fixture::with_plan(launcher_plan(1));
        f.process(0);
        f.process(1200);
        f.controller.publish(launcher_plan(2)).unwrap();
        f.process(0);
        let old = f.playback.try_snapshot().unwrap();
        assert_eq!(old.scope.revision, ProjectRevision(1));
        assert_eq!(old.engine_frame, EngineFrame(1200));
        f.process(0);
        let actual = f.playback.try_snapshot().unwrap();
        assert_eq!(actual.scope.revision, ProjectRevision(2));
        assert_eq!(actual.engine_frame, EngineFrame(1200));
        assert!(f.playback.try_snapshot().is_none());
        f.controller.collect_retired();
        f.context.metrics.shutdown.store(true, Ordering::Release);
        f.process(64);
        assert!(f.playback.try_snapshot().is_none());
        f.process(64);
        assert!(f.playback.try_snapshot().is_none());
    }
    fn scene_action(track: u64) -> PlaybackAction {
        PlaybackAction::Launch {
            track,
            slot: 100 + track,
            clip: 200 + track,
        }
    }
    pub(super) fn scene_plan(revision: u64, count: u64) -> RenderPlan {
        let audio = |id, track, samples: Vec<[f32; 2]>| PreparedClip {
            id,
            track_id: track,
            start_frame: 0,
            source_offset: 0,
            length_frames: samples.len() as u64,
            fade_in_frames: 0,
            fade_out_frames: 0,
            power_in: false,
            power_out: false,
            gain: 1.,
            pan: 0.,
            muted: false,
            reverse: false,
            samples: samples.into(),
        };
        let arrangement = (1..=count)
            .map(|track| audio(track, track, vec![[1. / 128.; 2]; 30000]))
            .collect();
        let sources = (1..=count)
            .map(|track| PreparedLauncherSource {
                slot_id: 100 + track,
                content: PreparedLauncherContent::Audio(audio(
                    200 + track,
                    track,
                    vec![[1. / 64.; 2], [1. / 128.; 2], [1. / 32.; 2]],
                )),
            })
            .collect();
        RenderPlan::new(
            ProjectRevision(revision),
            EngineEpoch(1),
            48000,
            arrangement,
        )
        .unwrap()
        .with_launcher_sources(1, sources)
        .unwrap()
    }
    fn scene_request(
        f: &mut Fixture,
        id: u64,
        serial: u64,
        actions: &[PlaybackAction],
        q: LaunchQuantization,
    ) {
        let scope = f.context.engine.get_mut().playback_scope();
        let request =
            studio_realtime_contracts::PlaybackBatchRequest::new(serial, scope, actions, q)
                .unwrap();
        f.playback
            .send_batch(id, tag(scope.revision.0), request)
            .unwrap();
    }

    #[test]
    fn callback_routes_all_128_scene_members_and_emits_one_ordered_receipt() {
        let mut f = Fixture::with_plan(scene_plan(1, 128));
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        f.process(0);
        let actions: Vec<_> = (1..=128).rev().map(scene_action).collect();
        scene_request(&mut f, 2, 1, &actions, LaunchQuantization::Immediate);
        f.process(3);
        assert_eq!(&f.left[..3], &[2., 1., 4.]);
        assert_eq!(&f.right[..3], &[2., 1., 4.]);
        let receipt = f.playback.try_receipt().unwrap().receipt;
        let applied = receipt.as_batch().unwrap().result.unwrap();
        for (i, action) in actions.iter().enumerate() {
            assert_eq!(applied.transitions[i].unwrap().track, action.track());
        }
        assert!(f.playback.try_receipt().is_none());
    }

    #[test]
    fn callback_scenes_share_eight_credits_with_singles_and_legacy_drain_retains_batch() {
        let mut f = Fixture::with_plan(scene_plan(1, 17));
        f.enqueue(1, tag(1), TransportOperation::Seek(23995));
        f.enqueue(2, tag(1), TransportOperation::Play(true));
        f.process(0);
        for serial in 1..=8 {
            let track = serial * 2 - 1;
            if serial % 2 == 1 {
                scene_request(
                    &mut f,
                    serial + 2,
                    serial,
                    &[scene_action(track + 1), scene_action(track)],
                    LaunchQuantization::Quarter,
                );
            } else {
                request(
                    &mut f,
                    serial + 2,
                    serial,
                    scene_action(track),
                    LaunchQuantization::Quarter,
                );
            }
        }
        let r = studio_realtime_contracts::PlaybackBatchRequest::new(
            99,
            f.context.engine.get_mut().playback_scope(),
            &[scene_action(17)],
            LaunchQuantization::Immediate,
        )
        .unwrap();
        assert!(f.playback.send_batch(99, tag(1), r).is_err());
        f.process(13);
        assert!(f.playback.send_batch(99, tag(1), r).is_err());
        // Four singles omitted their even-numbered partner, which keeps its
        // Arrangement source. This independently verifies the actual mix.
        assert_eq!(&f.left[..5], &[17. / 128.; 5]);
        for (offset, value) in f.left[5..13].iter().enumerate() {
            assert_eq!(
                *value,
                12. * [1. / 64., 1. / 128., 1. / 32.][offset % 3] + 5. / 128.
            );
        }
        let single = f.playback.try_ack().unwrap();
        assert_eq!(single.ack.serial, 2);
        assert_eq!(single.ack.result.unwrap().offset, 5);
        assert!(f.playback.send_batch(99, tag(1), r).is_ok());
        for serial in [1, 3, 4, 5, 6, 7, 8] {
            let ack = f.playback.try_receipt().unwrap();
            assert_eq!(ack.receipt.serial(), serial);
            if let Some(batch) = ack.receipt.as_batch() {
                let value = batch.result.unwrap();
                assert_eq!(value.offset, 5);
                assert_eq!(value.engine_frame, EngineFrame(5));
                assert_eq!(value.transport, TransportPosition(24000));
                assert_eq!(value.transitions[0].unwrap().track, serial * 2);
                assert_eq!(value.transitions[1].unwrap().track, serial * 2 - 1);
                assert!(value.transitions[2..].iter().all(Option::is_none));
            } else {
                assert!(ack.receipt.as_single().unwrap().result.is_ok());
            }
        }
        f.process(1);
        assert_eq!(
            f.playback
                .try_receipt()
                .unwrap()
                .receipt
                .as_batch()
                .unwrap()
                .serial,
            99
        );
        assert!(f.playback.try_receipt().is_none());
    }

    #[test]
    fn callback_scene_cancel_after_transport_read_preserves_newer_admitted_and_applied_requests() {
        let mut f = Fixture::with_plan(scene_plan(1, 6));
        f.enqueue(1, tag(1), TransportOperation::Seek(1));
        f.enqueue(2, tag(1), TransportOperation::Play(true));
        f.process(0);
        scene_request(
            &mut f,
            9,
            90,
            &[scene_action(1), scene_action(2)],
            LaunchQuantization::Immediate,
        );
        f.process(7); // Keep Applied9 unread in the real native response channel.
        scene_request(
            &mut f,
            10,
            100,
            &[scene_action(3), scene_action(4)],
            LaunchQuantization::Bar,
        );
        f.process(0); // Old10 is already active, while the transport queue is empty.
        let scope = f.context.engine.get_mut().playback_scope();
        let newer = studio_realtime_contracts::PlaybackBatchRequest::new(
            120,
            scope,
            &[scene_action(5), scene_action(6)],
            LaunchQuantization::Quarter,
        )
        .unwrap();
        let arg = f.arg();
        let commands = &mut f.commands;
        let ports = &mut f.playback;
        // Publish after the real callback has exhausted its transport read.
        // The next playback adopt admits12 before Cancel11 is read next time.
        assert_eq!(
            rt(|| process_block(0, arg, || {
                assert!(
                    commands
                        .push(TransportPacket {
                            id: 11,
                            tag: Some(tag(1)),
                            operation: TransportOperation::CancelPlayback
                        })
                        .is_ok()
                );
                assert!(ports.send_batch(12, tag(1), newer).is_ok());
            })),
            0
        );
        let before = f.context.engine.get_mut().playback_snapshot();
        f.process(0);
        assert_eq!(f.context.engine.get_mut().playback_snapshot(), before);
        let cancel = f.acks.pop().unwrap();
        assert_eq!(cancel.id, 1); // Earlier Seek and Play transport receipts remain.
        assert_eq!(f.acks.pop().unwrap().id, 2);
        let cancel = f.acks.pop().unwrap();
        assert_eq!(cancel.id, 11);
        assert_eq!(cancel.result, Ok(()));
        let applied = f.playback.try_receipt().unwrap();
        assert_eq!(applied.id, 9);
        assert!(applied.receipt.as_batch().unwrap().result.is_ok());
        let rejected = f.playback.try_receipt().unwrap();
        assert_eq!(rejected.id, 10);
        assert_eq!(
            rejected.receipt.as_batch().unwrap().result,
            Err(PlaybackRejection::Cancelled)
        );
        assert!(
            f.playback.try_receipt().is_none(),
            "newer12 must remain pending"
        );
        while f.context.engine.get_mut().position().0 < 24000 {
            let n = 4096.min((24000 - f.context.engine.get_mut().position().0) as u32);
            f.process(n);
        }
        f.process(1); //12 now actually applies; retain its receipt across Cancel14.
        // Also cover an older and newer packet still in the input queue.
        scene_request(
            &mut f,
            13,
            130,
            &[scene_action(3), scene_action(4)],
            LaunchQuantization::Bar,
        );
        scene_request(
            &mut f,
            15,
            150,
            &[PlaybackAction::StopClip { track: 1 }],
            LaunchQuantization::Quarter,
        );
        f.enqueue(14, tag(1), TransportOperation::CancelPlayback);
        f.process(0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        let historical = f.playback.try_receipt().unwrap();
        assert_eq!(historical.id, 12);
        let applied = historical.receipt.as_batch().unwrap().result.unwrap();
        assert_eq!(applied.transport, TransportPosition(24000));
        assert_eq!(applied.transitions[0].unwrap().track, 5);
        let queued_cancelled = f.playback.try_receipt().unwrap();
        assert_eq!(queued_cancelled.id, 13);
        assert_eq!(
            queued_cancelled.receipt.as_batch().unwrap().result,
            Err(PlaybackRejection::Cancelled)
        );
        assert!(f.playback.try_receipt().is_none());
        while f.context.engine.get_mut().position().0 < 48000 {
            let n = 4096.min((48000 - f.context.engine.get_mut().position().0) as u32);
            f.process(n);
        }
        f.process(1);
        let newer = f.playback.try_receipt().unwrap();
        assert_eq!(newer.id, 15);
        assert!(newer.receipt.as_batch().unwrap().result.is_ok());
        assert!(f.playback.try_receipt().is_none());
    }

    #[test]
    fn callback_scene_cancel_accepts_preparing_revision_without_changing_capture_or_source() {
        let mut audio = studio_audio_engine::PreparedTrack {
            track_id: 1,
            accepts_audio_input: true,
            gain: 1.,
            pan: 0.,
            muted: false,
            effects: vec![],
        };
        audio.gain = 1.;
        let prepared = plan(1)
            .with_tracks(vec![audio])
            .unwrap()
            .with_metronome_program(
                studio_realtime_contracts::MetronomeProgram::new(300000, 1, 32).unwrap(),
            )
            .unwrap()
            .with_launcher_sources(
                1,
                vec![PreparedLauncherSource {
                    slot_id: 100,
                    content: PreparedLauncherContent::Audio(PreparedClip {
                        id: 2,
                        track_id: 1,
                        start_frame: 0,
                        source_offset: 0,
                        length_frames: 3,
                        fade_in_frames: 0,
                        fade_out_frames: 0,
                        power_in: false,
                        power_out: false,
                        gain: 1.,
                        pan: 0.,
                        muted: false,
                        reverse: false,
                        samples: vec![[0.5; 2]; 3].into(),
                    }),
                }],
            )
            .unwrap();
        let mut f = Fixture::with_plan(prepared);
        f.context.input_ready.store(true, Ordering::Release);
        let (endpoint, mut reader, capture, program) =
            planned_pair(&f, 1, 17, None, RecordingLeadIn::None);
        enqueue_arm(&mut f, 1, endpoint, program);
        f.process(7);
        assert_eq!(f.arm_acks.pop().unwrap().result, Ok(()));
        assert_eq!(capture.captured_frames(), 7);
        scene_request(&mut f, 10, 100, &[launch()], LaunchQuantization::Bar);
        f.process(0);
        let before = f.context.engine.get_mut().playback_snapshot();
        let phase = f.context.engine.get_mut().recording_phase();
        f.context.gate.as_ref().unwrap().1.fixture_desire(tag(2));
        f.enqueue(11, tag(2), TransportOperation::CancelPlayback);
        f.process(0);
        let ack = f.acks.pop().unwrap();
        assert_eq!(ack.tag, tag(2));
        assert_eq!(ack.result, Ok(()));
        assert_eq!(f.context.engine.get_mut().playback_snapshot(), before);
        assert_eq!(f.context.engine.get_mut().recording_phase(), phase);
        assert_eq!(
            f.playback
                .try_receipt()
                .unwrap()
                .receipt
                .as_batch()
                .unwrap()
                .result,
            Err(PlaybackRejection::Cancelled)
        );
        f.process(13);
        assert_eq!(capture.captured_frames(), 20);
        let first = reader.try_block().unwrap();
        assert_eq!(first.samples(), &[[0.25, -0.5]; 7]);
        drop(first);
        let second = reader.try_block().unwrap();
        assert_eq!(second.samples(), &[[0.25, -0.5]; 13]);
        assert_eq!(&f.left[..13], &[0.25; 13]);
        assert_eq!(&f.right[..13], &[0.5; 13]);
        assert_eq!(f.context.engine.get_mut().revision(), ProjectRevision(1));
        assert_eq!(f.context.engine.get_mut().position(), TransportPosition(37));
        assert!(f.playback.try_receipt().is_none());
    }
    #[test]
    fn callback_scene_cancel_still_rejects_stale_generation_epoch_and_rate_without_cancelling() {
        for kind in 0..3 {
            let mut f = Fixture::with_plan(scene_plan(1, 2));
            scene_request(
                &mut f,
                10,
                100,
                &[scene_action(1), scene_action(2)],
                LaunchQuantization::Bar,
            );
            f.process(0);
            let before = f.context.engine.get_mut().playback_snapshot();
            let mut stale = tag(1);
            match kind {
                0 => stale.generation += 1,
                1 => stale.epoch.0 += 1,
                _ => stale.rate = 44100,
            }
            f.enqueue(11, stale, TransportOperation::CancelPlayback);
            f.process(0);
            let refused = f.acks.pop().unwrap();
            assert_eq!(refused.id, 11);
            assert_eq!(refused.result, Err(TransportRejection::StaleTag));
            assert_eq!(f.context.engine.get_mut().playback_snapshot(), before);
            assert!(f.playback.try_receipt().is_none());
            f.enqueue(12, tag(1), TransportOperation::CancelPlayback);
            f.process(0);
            assert_eq!(f.acks.pop().unwrap().result, Ok(()));
            assert_eq!(
                f.playback
                    .try_receipt()
                    .unwrap()
                    .receipt
                    .as_batch()
                    .unwrap()
                    .result,
                Err(PlaybackRejection::Cancelled)
            );
            assert!(f.playback.try_receipt().is_none());
        }
    }
    #[test]
    fn callback_scene_last_source_refusal_is_one_batch_receipt_and_never_applies_earlier_audio() {
        let mut f = Fixture::with_plan(scene_plan(1, 2));
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        scene_request(
            &mut f,
            2,
            100,
            &[
                scene_action(1),
                PlaybackAction::Launch {
                    track: 2,
                    slot: 999,
                    clip: 202,
                },
            ],
            LaunchQuantization::Immediate,
        );
        f.process(7);
        assert_eq!(&f.left[..7], &[1. / 64.; 7]);
        assert_eq!(
            f.playback
                .try_receipt()
                .unwrap()
                .receipt
                .as_batch()
                .unwrap()
                .result,
            Err(PlaybackRejection::MissingSource)
        );
        assert!(
            f.context
                .engine
                .get_mut()
                .playback_snapshot()
                .tracks
                .iter()
                .flatten()
                .all(|state| state.authority == TrackPlaybackAuthority::Arrangement)
        );
        scene_request(
            &mut f,
            3,
            101,
            &[scene_action(2), scene_action(1)],
            LaunchQuantization::Immediate,
        );
        f.process(7);
        assert_eq!(
            &f.left[..7],
            &[
                1. / 32.,
                1. / 64.,
                1. / 16.,
                1. / 32.,
                1. / 64.,
                1. / 16.,
                1. / 32.
            ]
        );
        let value = f
            .playback
            .try_receipt()
            .unwrap()
            .receipt
            .as_batch()
            .unwrap()
            .result
            .unwrap();
        assert_eq!(value.engine_frame, EngineFrame(7));
        assert_eq!(value.offset, 0);
        assert_eq!(value.transitions.iter().flatten().count(), 2);
        assert!(f.playback.try_receipt().is_none());
    }
}

#[test]
fn native_playback_managed_generation_close_and_unconsumed_requests() {
    const CHILD: &str = "STUDIO_JACK_PLAYBACK_CHILD";
    if std::env::var_os(CHILD).is_some() {
        use studio_realtime_contracts::{
            LaunchQuantization, PlaybackAction, PlaybackRejection, PlaybackRequest,
        };
        let mut t = tag(1);
        t.generation = 9;
        let path = std::env::var("STUDIO_JACK_LIBRARY").unwrap();
        // SAFETY: this child loads only its compiled controlled JACK ABI fixture.
        let library = unsafe { Library::new(path) }.unwrap();
        let run =
            unsafe { library.get::<unsafe extern "C" fn(u32) -> c_int>(b"fixture_run\0") }.unwrap();
        let output = unsafe {
            library.get::<unsafe extern "C" fn(c_int, c_int) -> f32>(b"fixture_output\0")
        }
        .unwrap();
        let mut backend =
            JackBackend::open_control(t, playback_tests::launcher_plan(1), AudioGate::fixture(t))
                .map_err(|error| error.0)
                .unwrap();
        backend
            .send_tagged(10, t, TransportOperation::Seek(23995))
            .unwrap();
        assert_eq!(rt(|| unsafe { run(0) }), 0);
        backend.try_transport_ack().unwrap();
        let initial = backend.try_playback_snapshot().unwrap();
        assert_eq!(initial.scope.generation, 9);
        assert_eq!(initial.engine_frame, EngineFrame(0));
        backend
            .send_tagged(11, t, TransportOperation::Play(true))
            .unwrap();
        let launch = PlaybackRequest::new(
            99,
            initial.scope,
            PlaybackAction::Launch {
                track: 1,
                slot: 100,
                clip: 2,
            },
            LaunchQuantization::Quarter,
        )
        .unwrap();
        backend.request_playback(12, t, launch).unwrap();
        assert!(backend.request_playback(12, t, launch).is_err());
        assert_eq!(rt(|| unsafe { run(13) }), 0);
        assert_eq!(unsafe { output(0, 4) }, 0.);
        assert_eq!(unsafe { output(0, 5) }, 0.5);
        backend.try_transport_ack().unwrap();
        // Keep the actual Applied receipt unread while pending and never-read
        // requests are canceled by a real native deactivate/close boundary.
        let stop = PlaybackRequest::new(
            100,
            initial.scope,
            PlaybackAction::StopClip { track: 1 },
            LaunchQuantization::Bar,
        )
        .unwrap();
        backend.request_playback(13, t, stop).unwrap();
        assert_eq!(rt(|| unsafe { run(64) }), 0);
        let resume = PlaybackRequest::new(
            101,
            initial.scope,
            PlaybackAction::ResumeArrangement { track: 1 },
            LaunchQuantization::Immediate,
        )
        .unwrap();
        backend.request_playback(14, t, resume).unwrap();
        assert!(backend.close_control().quiescent);
        let first = backend.try_playback_ack().unwrap();
        assert_eq!(first.id, 12);
        assert_eq!(first.tag, t);
        assert_eq!(first.ack.serial, 99);
        let applied = first.ack.result.unwrap();
        assert_eq!(applied.offset, 5);
        assert_eq!(applied.engine_frame, EngineFrame(5));
        assert_eq!(applied.transport, TransportPosition(24000));
        for id in [13, 14] {
            let ack = backend.try_playback_ack().unwrap();
            assert_eq!(ack.id, id);
            assert_eq!(ack.ack.result, Err(PlaybackRejection::BackendStopped));
        }
        assert!(backend.try_playback_ack().is_none());
        assert!(backend.request_playback(15, t, resume).is_err());
        drop(backend);
        drop(library);
        return;
    }
    let directory =
        std::env::temp_dir().join(format!("studio-playback-native-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let library = directory.join("jack.so");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/jack_capture.c");
    let cc = std::process::Command::new("cc")
        .args([
            "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra", "-Werror",
        ])
        .arg(source)
        .arg("-o")
        .arg(&library)
        .output()
        .expect("cc required for native playback ABI fixture");
    assert!(
        cc.status.success(),
        "{}",
        String::from_utf8_lossy(&cc.stderr)
    );
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "jack::tests::native_playback_managed_generation_close_and_unconsumed_requests",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("STUDIO_JACK_LIBRARY", &library)
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > std::time::Duration::from_secs(8) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("native playback child exceeded deadline");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn native_scene_managed_sixty_four_members_close_drains_applied_pending_and_unconsumed_batches() {
    const CHILD: &str = "STUDIO_JACK_SCENE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        use studio_realtime_contracts::{
            LaunchQuantization, PlaybackAction, PlaybackBatchRequest, PlaybackRejection,
        };
        let mut t = tag(1);
        t.generation = 9;
        let path = std::env::var("STUDIO_JACK_LIBRARY").unwrap();
        // SAFETY: compiled controlled JACK ABI fixture, in its own child process.
        let library = unsafe { Library::new(path) }.unwrap();
        let run =
            unsafe { library.get::<unsafe extern "C" fn(u32) -> c_int>(b"fixture_run\0") }.unwrap();
        let output = unsafe {
            library.get::<unsafe extern "C" fn(c_int, c_int) -> f32>(b"fixture_output\0")
        }
        .unwrap();
        let mut backend =
            JackBackend::open_control(t, playback_tests::scene_plan(1, 64), AudioGate::fixture(t))
                .map_err(|e| e.0)
                .unwrap();
        assert_eq!(rt(|| unsafe { run(0) }), 0);
        let scope = backend.try_playback_snapshot().unwrap().scope;
        assert_eq!(scope.generation, 9);
        backend
            .send_tagged(1, t, TransportOperation::Play(true))
            .unwrap();
        let actions: Vec<_> = (1..=64)
            .rev()
            .map(|track| PlaybackAction::Launch {
                track,
                slot: 100 + track,
                clip: 200 + track,
            })
            .collect();
        let request =
            PlaybackBatchRequest::new(10, scope, &actions, LaunchQuantization::Immediate).unwrap();
        backend.request_playback_batch(10, t, request).unwrap();
        assert_eq!(rt(|| unsafe { run(7) }), 0);
        assert_eq!(unsafe { output(0, 0) }, 1.);
        assert_eq!(unsafe { output(1, 1) }, 0.5);
        let stop: Vec<_> = (1..=64)
            .map(|track| PlaybackAction::StopClip { track })
            .collect();
        backend
            .request_playback_batch(
                11,
                t,
                PlaybackBatchRequest::new(11, scope, &stop, LaunchQuantization::Bar).unwrap(),
            )
            .unwrap();
        assert_eq!(rt(|| unsafe { run(0) }), 0); //11 admitted,10 Applied still unread.
        let resume: Vec<_> = (1..=64)
            .map(|track| PlaybackAction::ResumeArrangement { track })
            .collect();
        backend
            .request_playback_batch(
                12,
                t,
                PlaybackBatchRequest::new(12, scope, &resume, LaunchQuantization::Immediate)
                    .unwrap(),
            )
            .unwrap();
        assert!(backend.close_control().quiescent);
        assert!(
            backend.try_playback_ack().is_none(),
            "legacy drainer must retain all Batch receipts"
        );
        let applied = backend.try_playback_receipt().unwrap();
        assert_eq!(applied.id, 10);
        assert_eq!(applied.tag, t);
        let actual = applied.receipt.as_batch().unwrap().result.unwrap();
        assert_eq!(actual.engine_frame, EngineFrame(0));
        assert_eq!(actual.transport, TransportPosition(0));
        assert_eq!(actual.offset, 0);
        for (transition, action) in actual.transitions.into_iter().zip(actions) {
            let transition = transition.unwrap();
            assert_eq!(transition.track, action.track());
            assert_eq!(
                transition.before,
                studio_realtime_contracts::TrackPlaybackAuthority::Arrangement
            );
        }
        for id in [11, 12] {
            let cancelled = backend.try_playback_receipt().unwrap();
            assert_eq!(cancelled.id, id);
            assert_eq!(
                cancelled.receipt.as_batch().unwrap().result,
                Err(PlaybackRejection::BackendStopped)
            );
        }
        assert!(backend.try_playback_receipt().is_none());
        assert!(backend.request_playback_batch(13, t, request).is_err());
        drop(backend);
        drop(library);
        return;
    }
    let directory =
        std::env::temp_dir().join(format!("studio-scene-native-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let library = directory.join("jack.so");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/jack_capture.c");
    let result = std::process::Command::new("cc")
        .args([
            "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra", "-Werror",
        ])
        .arg(source)
        .arg("-o")
        .arg(&library)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let mut child = std::process::Command::new(std::env::current_exe().unwrap()).args([
        "--exact", "jack::tests::native_scene_managed_sixty_four_members_close_drains_applied_pending_and_unconsumed_batches", "--nocapture",
    ]).env(CHILD, "1").env("STUDIO_JACK_LIBRARY", &library).spawn().unwrap();
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if started.elapsed() > std::time::Duration::from_secs(8) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("scene native child deadline");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    std::fs::remove_dir_all(directory).unwrap();
}
