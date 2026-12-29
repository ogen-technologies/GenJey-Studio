//! GUI-side orchestration. All native calls and native destruction belong to AudioControl.
use super::*;
use std::time::Instant;
use studio_platform_linux::{
    AUDIO_CONTROL_CAPACITY, AUDIO_OPERATION_DEADLINE, AudioControl, AudioOutcome, AudioReply,
    AudioTag, TransportOperation,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioIntent {
    Probe,
    Activate,
    Publish,
    Transport,
    Launch,
    Seek { play_after: Option<bool> },
    Playback(studio_realtime_contracts::PlaybackRequest),
    PlaybackBatch,
}

impl AudioIntent {
    fn is_transport(self) -> bool {
        matches!(self, Self::Transport | Self::Launch | Self::Seek { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::VecDeque,
        rc::Rc,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };
    use studio_audio_engine::RenderPlan;
    use studio_platform_linux::{AudioGate, AudioStatus, ControlDriver, DriverClose, TransportAck};
    use studio_project_worker::{JobContext, WorkerServices};
    struct NoDisk;
    impl WorkerServices for NoDisk {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("independent test port".into())
        }
    }
    fn session() -> Session {
        Session::new("fixture".into(), ProjectWorker::with_services(NoDisk))
    }
    #[test]
    fn pending_cancel_projection_remains_available_during_revision_preparation_or_removed_target() {
        use studio_realtime_contracts::{
            LaunchQuantization, MetronomeProgram, PlaybackAction, PlaybackBatchRequest,
            PlaybackScope, ProjectRevision,
        };
        let mut s = session();
        s.audio.enabled = true;
        s.audio.started = true;
        s.audio_ready = false;
        let request = PlaybackBatchRequest::new(
            1,
            PlaybackScope {
                revision: ProjectRevision(1),
                epoch: s.epoch,
                generation: s.generation,
                rate: 48000,
                clock: MetronomeProgram::new(120000, 4, 4).unwrap(),
            },
            &[PlaybackAction::StopClip { track: 999 }],
            LaunchQuantization::Bar,
        )
        .unwrap();
        s.audio.batch_jobs.insert(
            1,
            PendingScenePlayback {
                request,
                kind: "StopAll",
                scene: None,
            },
        );
        let p: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(p["available"], false);
        assert_eq!(p["canCancelPending"], true);
        assert_eq!(p["tracks"], serde_json::json!([]));
        assert_eq!(p["batchPending"][0]["tracks"], serde_json::json!(["999"]));
        s.audio.started = false;
        let p: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(p["canCancelPending"], false);
    }
    fn until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !ready() {
            assert!(Instant::now() < deadline, "test owner did not complete");
            thread::sleep(Duration::from_millis(1));
        }
    }
    struct Driver {
        _not_send: Rc<()>,
        enter: mpsc::Sender<thread::ThreadId>,
        release: mpsc::Receiver<()>,
        destroyed: mpsc::Sender<thread::ThreadId>,
        ack_allowed: Arc<AtomicBool>,
        observed: mpsc::Sender<TransportOperation>,
        plan: Option<RenderPlan>,
        ack: VecDeque<TransportAck>,
    }
    impl Drop for Driver {
        fn drop(&mut self) {
            let _ = self.destroyed.send(thread::current().id());
        }
    }
    impl ControlDriver for Driver {
        fn probe(&mut self) -> Result<(u32, u32), String> {
            self.enter.send(thread::current().id()).unwrap();
            self.release.recv().map_err(|e| e.to_string())?;
            Ok((48000, 256))
        }
        fn activate(&mut self, _: AudioTag, plan: RenderPlan, _: AudioGate) -> Result<(), String> {
            assert!(self.plan.is_none());
            self.plan = Some(plan);
            Ok(())
        }
        fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan> {
            self.plan = Some(plan);
            Ok(())
        }
        fn transport(
            &mut self,
            id: u64,
            tag: AudioTag,
            operation: TransportOperation,
        ) -> Result<(), String> {
            let _ = self.observed.send(operation);
            self.ack.push_back(TransportAck {
                id,
                tag,
                operation,
                result: Ok(()),
            });
            Ok(())
        }
        fn try_ack(&mut self) -> Option<TransportAck> {
            if self.ack_allowed.load(Ordering::Acquire) {
                self.ack.pop_front()
            } else {
                None
            }
        }
        fn status(&mut self) -> Option<AudioStatus> {
            self.plan.as_ref().map(|p| AudioStatus {
                recording_phase: None,
                playing: None,
                position: 123,
                peak: 0.0,
                xruns: 0,
                fault: false,
                shutdown: false,
                revision: p.revision().0,
                sample_rate: p.sample_rate(),
                quantum: 256,
                outputs: vec![],
                sequence_overflows: 0,
                effect_failures: 0,
            })
        }
        fn collect_retired(&mut self) {}
        fn close(&mut self) -> DriverClose {
            self.plan = None;
            self.ack.clear();
            DriverClose::complete()
        }
    }
    struct AudioFixture {
        control: AudioControl,
        entered: mpsc::Receiver<thread::ThreadId>,
        release: mpsc::Sender<()>,
        dropped: mpsc::Receiver<thread::ThreadId>,
        received: mpsc::Receiver<TransportOperation>,
        ack_allowed: Arc<AtomicBool>,
    }
    fn audio_fixture() -> AudioFixture {
        // The real control service is process-wide. Its lease is released
        // asynchronously after the other test's driver has been dropped.
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let (enter, entered) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            let (destroyed, dropped) = mpsc::channel();
            let (observed, received) = mpsc::channel();
            let ack_allowed = Arc::new(AtomicBool::new(false));
            let driver_ack = Arc::clone(&ack_allowed);
            match AudioControl::spawn_with(move || Driver {
                _not_send: Rc::new(()),
                enter,
                release: wait,
                destroyed,
                ack_allowed: driver_ack,
                observed,
                plan: None,
                ack: VecDeque::new(),
            }) {
                Ok(control) => {
                    return AudioFixture {
                        control,
                        entered,
                        release,
                        dropped,
                        received,
                        ack_allowed,
                    };
                }
                Err(error) if error.contains("déjà propriétaire") && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(error) => panic!("{error}"),
            }
        }
    }
    #[test]
    fn session_remains_editable_during_probe_and_transport_changes_only_after_audio_receipts() {
        let AudioFixture {
            control,
            entered,
            release,
            dropped,
            ack_allowed,
            ..
        } = audio_fixture();
        let mut s = session();
        s.audio.control = Some(control);
        s.audio.enabled = true;
        s.audio.probe_needed = true;
        s.sync_audio_tag();
        let start = Instant::now();
        s.try_probe_audio();
        assert!(start.elapsed() < Duration::from_millis(100));
        let owner = entered.recv_timeout(Duration::from_secs(4)).unwrap();
        assert_ne!(owner, thread::current().id());
        let start = Instant::now();
        s.dispatch("transport.tempo", "", 123.0, 0.0).unwrap();
        s.poll_audio();
        assert!(start.elapsed() < Duration::from_millis(100));
        assert_eq!(s.document_revision(), 1);
        release.send(()).unwrap();
        until(|| {
            s.poll_audio();
            s.audio_rate == Some(48000)
        });
        // The probe's old revision supplies dimensions, then the latest revision
        // is prepared. Use a real empty RenderPlan, independent of the disk fake.
        let tag = s.tag();
        s.accept_plan(
            tag,
            RenderPlan::new(tag.revision, tag.epoch, tag.sample_rate, vec![]).unwrap(),
        );
        until(|| {
            s.poll_audio();
            s.audio.started && s.audio_ready
        });
        s.dispatch("transport.toggle", "", 0.0, 0.0).unwrap();
        assert!(!s.playing);
        for _ in 0..5 {
            s.poll_audio();
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!s.playing);
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            s.playing
        });
        let clock_scope = format!("{{\"session\":\"{}\"}}", s.generation);
        ack_allowed.store(false, Ordering::Release);
        let snapshot_before_clock = serde_json::to_vec(s.controller.snapshot()).unwrap();
        s.dispatch("transport.metronome", &clock_scope, 0.0, 0.0)
            .unwrap();
        assert!(!s.audio.metronome.enabled());
        assert!(
            s.dispatch("transport.metronome_level", &clock_scope, 777.0, 0.0)
                .is_err()
        );
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            s.audio.metronome.enabled()
        });
        ack_allowed.store(false, Ordering::Release);
        s.dispatch("transport.metronome_level", &clock_scope, 777.0, 0.0)
            .unwrap();
        assert_eq!(s.audio.metronome.level_milli(), 200);
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            s.audio.metronome.level_milli() == 777
        });
        assert_eq!(
            serde_json::to_vec(s.controller.snapshot()).unwrap(),
            snapshot_before_clock
        );
        ack_allowed.store(false, Ordering::Release);
        s.dispatch("transport.tempo", "", 124.0, 0.0).unwrap();
        assert!(!s.audio_ready); // DSP still adopts the previous revision.
        assert!(s.clock_projection()["canToggle"].as_bool().unwrap());
        assert!(!s.clock_projection()["canListen"].as_bool().unwrap());
        s.dispatch("transport.metronome", &clock_scope, 0.0, 0.0)
            .unwrap();
        assert!(s.audio.metronome.enabled()); // pending disable is not an ACK
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            !s.audio.metronome.enabled()
        });
        ack_allowed.store(false, Ordering::Release);
        s.dispatch("transport.stop", "", 0.0, 0.0).unwrap();
        assert!(s.playing);
        assert!(s.dispatch("transport.loop", "", 0.0, 0.0).is_err());
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            !s.playing
        });
        assert_eq!(s.position, 0.0);
        let start = Instant::now();
        s.close_audio();
        assert_eq!(
            s.audio.metronome,
            studio_realtime_contracts::MetronomeControl::default()
        );
        drop(s);
        assert!(start.elapsed() < Duration::from_millis(100));
        assert_eq!(dropped.recv_timeout(Duration::from_secs(4)).unwrap(), owner);
    }
    #[test]
    fn selection_loop_seeks_once_after_receipt_at_absolute_clip_offset() {
        use studio_domain::{AssetId, MediaAsset};
        use studio_realtime_contracts::SourceFrame;
        let mut s = session();
        let mut document = ProjectDocument::new("Montage");
        let hash = "a".repeat(64);
        let media = MediaAsset::new(
            AssetId::new(0),
            hash.clone(),
            format!("media/{hash}.wav"),
            48000,
            2,
            SourceFrame(48000),
        )
        .unwrap();
        let id = document
            .import_audio(
                media,
                "Extrait".into(),
                BeatTime::from_ticks(2 * TICKS_PER_BEAT),
            )
            .unwrap()
            .get()
            .to_string();
        s.controller = ProjectController::new(document).unwrap();
        let AudioFixture {
            control,
            entered: _entered,
            release,
            received,
            ack_allowed,
            ..
        } = audio_fixture();
        s.audio.control = Some(control);
        s.audio.enabled = true;
        s.audio.probe_needed = true;
        s.sync_audio_tag();
        release.send(()).unwrap();
        s.try_probe_audio();
        until(|| {
            s.poll_audio();
            s.audio_rate == Some(48000)
        });
        let tag = s.tag();
        s.accept_plan(
            tag,
            RenderPlan::new(tag.revision, tag.epoch, tag.sample_rate, vec![]).unwrap(),
        );
        until(|| {
            s.poll_audio();
            s.audio.started && s.audio_ready
        });
        let command = "transport.loopSelection";
        assert!(s.dispatch(command, &id, 1.0, 1.0).is_err());
        assert!(s.dispatch(command, &id, 0.0, 2.25).is_err());
        s.dispatch(command, &id, 0.25, 1.25).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(4)).unwrap(),
            TransportOperation::Loop(Some((54000, 78000)))
        );
        s.poll_audio();
        assert!(!s.looping && s.audio.loop_range.is_none());
        assert!(s.dispatch(command, &id, 0.0, 1.0).is_err());
        assert!(received.try_recv().is_err());
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            s.looping && !s.audio_transport_pending()
        });
        assert_eq!(
            received.try_recv().unwrap(),
            TransportOperation::Seek(54000)
        );
        assert_eq!(s.audio.loop_range, Some((54000, 78000)));
        s.poll_recording();
        let state: serde_json::Value = serde_json::from_str(&s.capture_projection).unwrap();
        assert_eq!(state["loopStartBeat"], 2.25);
        assert_eq!(state["loopLengthBeats"], 1.);
        s.dispatch("transport.loop", "", 0., 0.).unwrap();
        until(|| {
            s.poll_audio();
            !s.looping && !s.audio_transport_pending()
        });
        assert_eq!(received.try_recv().unwrap(), TransportOperation::Loop(None));
        assert!(received.try_recv().is_err());
        let scope = format!("{}/{}", s.generation, s.document_revision());
        assert!(
            s.dispatch("transport.loopRange", "obsolete", 1., 3.)
                .is_err()
        );
        assert!(s.dispatch("transport.loopRange", &scope, 1., 4.1).is_err());
        s.dispatch("transport.loopRange", &scope, 1., 3.).unwrap();
        until(|| {
            s.poll_audio();
            s.poll_loop_range();
            s.looping && !s.audio_transport_pending()
        });
        assert_eq!(
            received.try_recv().unwrap(),
            TransportOperation::Loop(Some((24000, 72000)))
        );
        assert_eq!(
            received.try_recv().unwrap(),
            TransportOperation::Seek(24000)
        );
        assert_eq!(s.audio.loop_range, Some((24000, 72000)));
        assert!(!s.dirty);
        assert_eq!(s.tag(), tag);
    }
    #[test]
    fn space_after_seek_waits_for_the_cursor_and_respects_stop() {
        let AudioFixture {
            control,
            entered: _entered,
            release,
            received,
            ack_allowed,
            ..
        } = audio_fixture();
        let mut s = session();
        s.audio.control = Some(control);
        s.audio.enabled = true;
        s.audio.probe_needed = true;
        s.sync_audio_tag();
        release.send(()).unwrap();
        s.try_probe_audio();
        until(|| {
            s.poll_audio();
            s.audio_rate == Some(48000)
        });
        let tag = s.tag();
        s.accept_plan(
            tag,
            RenderPlan::new(tag.revision, tag.epoch, tag.sample_rate, vec![]).unwrap(),
        );
        until(|| {
            s.poll_audio();
            s.audio.started && s.audio_ready
        });
        let before = s.controller.snapshot().clone();
        for start in [true, false] {
            ack_allowed.store(false, Ordering::Release);
            s.dispatch("transport.seek", "", 2., 0.).unwrap();
            s.dispatch("transport.toggle", "", 0., 0.).unwrap();
            assert_eq!(
                received.recv_timeout(Duration::from_secs(4)).unwrap(),
                TransportOperation::Seek(48000)
            );
            assert_ne!(s.playing, start);
            assert!(s.audio_transport_pending() && received.try_recv().is_err());
            ack_allowed.store(true, Ordering::Release);
            until(|| {
                s.poll_audio();
                !s.audio_transport_pending()
            });
            assert_eq!(
                received.try_recv().unwrap(),
                TransportOperation::Play(start)
            );
            assert_eq!(s.playing, start);
        }
        // A delayed play receipt and a later scrub must not move the launch point.
        ack_allowed.store(false, Ordering::Release);
        s.dispatch("transport.space", "", 0., 0.).unwrap();
        s.dispatch("transport.space", "", 0., 0.).unwrap();
        ack_allowed.store(true, Ordering::Release);
        until(|| {
            s.poll_audio();
            !s.audio_transport_pending()
        });
        assert_eq!(received.try_recv().unwrap(), TransportOperation::Play(true));
        assert_eq!(
            received.try_recv().unwrap(),
            TransportOperation::StopAt(48000)
        );
        assert!(!s.playing);
        for cancel in ["transport.stop", "transport.toggle"] {
            ack_allowed.store(false, Ordering::Release);
            s.dispatch("transport.seek", "", 1., 0.).unwrap();
            s.dispatch("transport.toggle", "", 0., 0.).unwrap();
            s.dispatch(cancel, "", 0., 0.).unwrap();
            ack_allowed.store(true, Ordering::Release);
            until(|| {
                s.poll_audio();
                !s.audio_transport_pending()
            });
            assert_eq!(
                received.try_recv().unwrap(),
                TransportOperation::Seek(24000)
            );
            if cancel == "transport.stop" {
                assert_eq!(received.try_recv().unwrap(), TransportOperation::Stop);
            }
            assert!(received.try_recv().is_err() && !s.playing);
        }
        assert_eq!(s.controller.snapshot(), &before);
    }

    #[test]
    fn launcher_presentation_waits_for_actual_receipt_and_snapshot_and_has_no_wall_deadline() {
        use studio_realtime_contracts::{LaunchQuantization, PlaybackAction, PlaybackRequest};
        let mut s = session();
        let mut document = ProjectDocument::new("Actual source");
        let clip = document
            .create_instrument_clip(
                "Synth".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(TICKS_PER_BEAT),
                studio_domain::SynthParameters::default(),
            )
            .unwrap();
        document
            .add_note(
                clip,
                60,
                91,
                BeatTime::ZERO,
                BeatTime::from_ticks(TICKS_PER_BEAT / 2),
            )
            .unwrap();
        let track = document.placement(clip).unwrap().track();
        let scene = document
            .create_scene("Variation".into(), LaunchQuantization::Immediate)
            .unwrap();
        let slot = document.move_clip_to_launcher(clip, scene).unwrap();
        s.controller = ProjectController::new(document).unwrap();
        s.audio_rate = Some(48000);
        s.audio.enabled = true;
        s.audio.started = true;
        s.audio_ready = true;
        let plan = studio_graph_compiler::compile(
            s.controller.snapshot(),
            std::path::Path::new("."),
            48000,
            s.epoch,
        )
        .unwrap();
        let mut engine = studio_audio_engine::AudioEngine::new(plan);
        let before = engine.playback_snapshot();
        s.audio.launcher_snapshot = Some(studio_platform_linux::CachedPlaybackSnapshot {
            snapshot: before,
            observed_at: Instant::now(),
        });
        let request = PlaybackRequest::new(
            9,
            before.scope,
            PlaybackAction::Launch {
                track: track.get(),
                slot: slot.get(),
                clip: clip.get(),
            },
            LaunchQuantization::Immediate,
        )
        .unwrap();
        engine.request_playback(request).unwrap();
        s.remember_audio(71, s.audio_tag(), AudioIntent::Playback(request));
        s.audio.jobs.get_mut(&71).unwrap().submitted = Instant::now() - Duration::from_secs(6);
        let projection: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(projection["tracks"][0]["authority"], "Arrangement");
        assert_eq!(projection["tracks"][0]["pending"]["status"], "Waiting");
        assert_eq!(projection["lastReceipt"], serde_json::Value::Null);
        s.poll_audio();
        assert!(!s.engine_status.contains("Action audio toujours en cours"));
        assert_eq!(s.audio.jobs.len(), 1);
        engine.play(true);
        engine.process(&mut [0.0; 64], &mut [0.0; 64]);
        let ack = engine.try_playback_ack().unwrap();
        assert!(ack.result.is_ok());
        s.audio_reply(AudioReply {
            id: 71,
            tag: s.audio_tag(),
            outcome: AudioOutcome::PlaybackApplied(ack),
        });
        let projection: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(projection["lastReceipt"]["applied"], true);
        assert_eq!(projection["tracks"][0]["pending"], serde_json::Value::Null);
        // Historical ACK is visible, but only a newer actual snapshot publishes
        // the track authority; an optimistic UI never invents active playback.
        assert_eq!(projection["tracks"][0]["authority"], "Arrangement");
        s.audio.launcher_snapshot = Some(studio_platform_linux::CachedPlaybackSnapshot {
            snapshot: engine.playback_snapshot(),
            observed_at: Instant::now(),
        });
        let projection: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(projection["tracks"][0]["authority"], "Launcher");
        assert_eq!(projection["tracks"][0]["clip"], clip.get().to_string());
        s.controller
            .execute(EditCommand::AddNote {
                clip,
                key: 67,
                velocity: 91,
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(TICKS_PER_BEAT / 4),
            })
            .unwrap();
        assert!(
            s.audio_playback(request.action(), LaunchQuantization::Immediate)
                .is_err()
        );
        let projection: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(projection["available"], false);
        assert_eq!(
            projection["engineRevision"],
            before.scope.revision.0.to_string()
        );
    }
    #[test]
    fn stale_start_is_cut_and_acknowledged_transport_survives_only_its_lifecycle() {
        let mut s = session();
        s.audio.enabled = true;
        s.audio_rate = Some(48000);
        let tag = s.audio_tag();
        s.remember_audio(1, tag, AudioIntent::Activate);
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 123000 })
            .unwrap();
        s.audio_reply(AudioReply {
            id: 1,
            tag,
            outcome: AudioOutcome::Started,
        });
        assert!(!s.audio.started);
        assert!(!s.audio_ready);
        s.playing = true;
        s.remember_audio(2, tag, AudioIntent::Transport);
        s.audio_reply(AudioReply {
            id: 2,
            tag,
            outcome: AudioOutcome::TransportApplied(TransportOperation::Play(false)),
        });
        assert!(!s.playing);
        s.remember_audio(3, tag, AudioIntent::Transport);
        s.generation += 1;
        s.audio_reply(AudioReply {
            id: 3,
            tag,
            outcome: AudioOutcome::TransportApplied(TransportOperation::Play(true)),
        });
        assert!(!s.playing);
        s.remember_audio(4, s.audio_tag(), AudioIntent::Probe);
        s.audio.jobs.get_mut(&4).unwrap().submitted = Instant::now() - Duration::from_secs(6);
        s.poll_audio();
        assert!(s.engine_status.contains("toujours en cours"));
        assert!(s.audio.jobs.contains_key(&4)); // Deadline never cancels a native FFI call.
    }
}
#[cfg(test)]
mod playback_order_tests {
    use super::*;
    use studio_project_worker::{JobContext, JobOutput, WorkerServices};
    struct NoDisk;
    impl WorkerServices for NoDisk {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("unused".into())
        }
    }
    #[test]
    fn newer_stop_ack_cannot_be_undone_by_an_older_audio_or_midi_recording_arm() {
        let mut s = Session::new(
            "ack-order-fixture".into(),
            ProjectWorker::with_services(NoDisk),
        );
        s.audio.enabled = true;
        s.audio_rate = Some(48000);
        s.playing = true;
        let tag = s.audio_tag();
        s.remember_audio(2, tag, AudioIntent::Transport);
        s.audio_reply(AudioReply {
            id: 2,
            tag,
            outcome: AudioOutcome::TransportApplied(TransportOperation::Stop),
        });
        assert!(!s.playing);
        let receipt = s.audio.transport_receipt;
        s.recording_playback_ack(1);
        assert!(!s.playing);
        assert_eq!(s.audio.transport_receipt, receipt);
        s.recording_playback_ack(3);
        assert!(s.playing);
        s.remember_audio(2, tag, AudioIntent::Transport);
        s.audio_reply(AudioReply {
            id: 2,
            tag,
            outcome: AudioOutcome::TransportApplied(TransportOperation::Play(false)),
        });
        assert!(s.playing, "older pause must not override the newer arm");
    }
}
struct PendingAudio {
    tag: AudioTag,
    intent: AudioIntent,
    submitted: Instant,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingScenePlayback {
    pub request: studio_realtime_contracts::PlaybackBatchRequest,
    pub kind: &'static str,
    pub scene: Option<studio_domain::SceneId>,
}
#[derive(Default)]
pub(super) struct NativeAudio {
    pub(super) published_launcher: Option<Box<super::launcher::PublishedLauncher>>,
    pub(super) control: Option<AudioControl>,
    pub(super) launcher_snapshot: Option<studio_platform_linux::CachedPlaybackSnapshot>,
    pub(super) last_launcher_receipt: Option<studio_realtime_contracts::PlaybackAck>,
    pub(super) batch_jobs: HashMap<u64, PendingScenePlayback>,
    pub(super) last_batch_receipt: Option<(
        PendingScenePlayback,
        studio_realtime_contracts::PlaybackBatchAck,
    )>,
    playback_serial: u64,
    enabled: bool,
    pub(super) started: bool,
    jobs: HashMap<u64, PendingAudio>,
    probe_needed: bool,
    prepare_needed: bool,
    closing_since: Option<Instant>,
    launch_frame: i64,
    pub(super) transport_receipt: Option<Instant>,
    pub(super) last_playback_reply_id: u64,
    pub(super) loop_range: Option<(i64, i64)>,
    selection_loop: Option<(i64, i64)>,
    pending_loop: Option<(AudioTag, BeatTime, BeatTime, Instant)>,
    meter_expiry: Option<(AudioTag, Instant)>,
    pub(super) metronome: studio_realtime_contracts::MetronomeControl,
}
impl Session {
    // Separate from the project projection. A quiet device reports zeroes,
    // a disconnected or stalled device explicitly publishes no reading.
    pub(crate) fn take_meter_projection(&mut self) -> Option<String> {
        let tag = self.audio_tag();
        if self.audio.started
            && self.audio.enabled
            && self.audio_ready
            && let Some(control) = &self.audio.control
            && let Some(reading) = control.take_meters()
        {
            let frame = reading.snapshot;
            let scope = frame.scope;
            let quantum = control.cached_status().map_or(0, |s| s.status.quantum);
            let lifetime = std::time::Duration::from_secs_f64(
                (3.0 * f64::from(quantum) / f64::from(tag.rate.max(1))).max(0.25),
            );
            if scope.epoch == tag.epoch
                && scope.revision == tag.revision
                && scope.rate == tag.rate
                && scope.generation == tag.generation
                && reading.observed_at.elapsed() <= lifetime
            {
                self.audio.meter_expiry = Some((tag, reading.observed_at + lifetime));
                let tracks = frame
                    .tracks
                    .iter()
                    .flatten()
                    .map(|t| (t.track.to_string(), t.peak))
                    .collect::<std::collections::BTreeMap<_, _>>();
                // Log conversion and JSON stay on the control side of the meter queue.
                let compressors = frame
                    .compressors
                    .iter()
                    .flatten()
                    .filter(|v| v.device != 0)
                    .map(|v| {
                        (
                            v.device.to_string(),
                            [
                                20. * v.detector.max(1e-8).log10(),
                                -20. * v.gain.max(1e-8).log10(),
                            ],
                        )
                    })
                    .collect::<std::collections::BTreeMap<_, _>>();
                return Some(
                    serde_json::json!({
                        "compressors":compressors,
                        "scope":format!("{}/{}/{}",tag.generation,tag.epoch.0,tag.rate),
                        "serial":frame.engine_frame.0.to_string(),
                        "master":frame.master,"tracks":tracks
                    })
                    .to_string(),
                );
            }
        }
        if self.audio_ready
            && self.audio.enabled
            && self.audio.started
            && self
                .audio
                .meter_expiry
                .is_some_and(|(previous, expiry)| previous == tag && expiry >= Instant::now())
        {
            return None;
        }
        self.audio.meter_expiry = None;
        Some("null".into())
    }

    pub(super) fn can_cancel_playback(&self) -> bool {
        self.audio.enabled
            && self.audio.started
            && !self.closing
            && !self.audio_transport_pending()
            && (!self.audio.batch_jobs.is_empty()
                || self
                    .audio
                    .jobs
                    .values()
                    .any(|p| matches!(p.intent, AudioIntent::Playback(_))))
    }
    pub(super) fn audio_tag(&self) -> AudioTag {
        AudioTag {
            generation: self.generation,
            revision: self.controller.snapshot().revision,
            epoch: self.epoch,
            rate: self.audio_rate.unwrap_or(0),
        }
    }
    pub(super) fn sync_audio_tag(&mut self) {
        let tag = self.audio_tag();
        if self.audio.enabled
            && !self.closing
            && !self.opening
            && let Some(control) = &mut self.audio.control
        {
            control.set_desired_tag(tag);
        }
    }
    fn remember_audio(&mut self, id: u64, tag: AudioTag, intent: AudioIntent) {
        self.audio.jobs.insert(
            id,
            PendingAudio {
                tag,
                intent,
                submitted: Instant::now(),
            },
        );
    }
    pub(super) fn close_audio(&mut self) {
        self.close_recording_inputs();
        self.close_performance();
        self.disable_midi_output();
        self.live_midi_cut(false);
        if let Some(control) = &self.audio.control {
            control.request_close(); // Independent of queue capacity and any blocked native call.
            self.audio.closing_since = Some(Instant::now());
            self.engine_status =
                "Sortie coupée au prochain bloc ; fermeture native demandée, non confirmée".into();
        }
        self.audio.launcher_snapshot = None;
        self.audio.last_launcher_receipt = None;
        self.audio.last_batch_receipt = None;
        self.audio.enabled = false;
        self.audio.started = false;
        self.audio.probe_needed = false;
        self.audio.prepare_needed = false;
        self.audio_ready = false;
        self.pending = None;
        self.audio_rate = None;
        self.audio.pending_loop = None;
        self.audio.meter_expiry = None;
        self.audio.loop_range = None;
        self.audio.selection_loop = None;
        self.audio.metronome = studio_realtime_contracts::MetronomeControl::default();
    }
    pub(super) fn start_audio(&mut self) {
        self.audio_ready = false;
        self.looping = false;
        self.audio.loop_range = None;
        self.audio.selection_loop = None;
        self.audio.metronome = studio_realtime_contracts::MetronomeControl::default();
        self.position = 0.0;
        self.peak = 0.0;
        self.engine_status = "Aucune sortie active — mode sans périphérique".into();
        if self.closing || std::env::var_os("STUDIO_NO_AUDIO").is_some() {
            return;
        }
        let Some(epoch) = self.epoch.0.checked_add(1) else {
            self.engine_status = "Époques audio épuisées : ouverture refusée".into();
            return;
        };
        if self.audio.control.is_none() {
            let control = match self.midi_connector() {
                Ok(connector) => {
                    self.live_midi.audio_linked = true;
                    AudioControl::spawn_with_midi(connector)
                }
                Err(e) => {
                    self.live_midi.audio_linked = false;
                    self.status =
                        format!("Service MIDI indisponible : {e} ; démarrage audio indépendant");
                    AudioControl::spawn()
                }
            };
            match control {
                Ok(control) => self.audio.control = Some(control),
                Err(e) => {
                    self.engine_status = e;
                    return;
                }
            }
        }
        self.epoch = EngineEpoch(epoch);
        self.audio_rate = None;
        self.audio.enabled = true;
        self.audio.started = false;
        self.audio.probe_needed = true;
        self.sync_audio_tag();
        self.try_probe_audio();
    }
    fn try_probe_audio(&mut self) {
        if !self.audio.enabled || !self.audio.probe_needed {
            return;
        }
        let tag = self.audio_tag();
        let Some(control) = &mut self.audio.control else {
            return;
        };
        match control.try_probe(tag) {
            Ok(id) => {
                self.remember_audio(id, tag, AudioIntent::Probe);
                self.audio.probe_needed = false;
                self.engine_status = "Détection JACK/PipeWire sur le propriétaire audio…".into();
            }
            Err(e) => {
                self.engine_status = format!("Détection audio différée : {e}");
            }
        }
    }
    fn try_prepare_audio(&mut self) {
        if !self.audio.enabled || !self.audio.prepare_needed || self.closing {
            return;
        }
        let Some(rate) = self.audio_rate else {
            return;
        };
        let result = self.reserve().and_then(|admission| {
            self.queue(
                admission,
                self.tag(),
                Task::Prepare {
                    dir: self.dir.clone(),
                    snapshot: self.controller.snapshot().clone(),
                    rate,
                    epoch: self.epoch,
                },
                Intent::Prepare,
            )
        });
        match result {
            Ok(_) => {
                self.audio.prepare_needed = false;
                self.status = "Préparation audio hors interface…".into();
            }
            Err(e) => {
                self.status = format!("Préparation audio différée : {e}");
            }
        }
    }
    pub(super) fn accept_plan(&mut self, tag: JobTag, mut plan: studio_audio_engine::RenderPlan) {
        if self.closing
            || !self.audio.enabled
            || !tag.matches(self.tag())
            || plan.revision() != tag.revision
            || plan.epoch() != tag.epoch
            || plan.sample_rate() != tag.sample_rate
        {
            return;
        }
        self.attach_gestures(&mut plan);
        self.attach_performance(&mut plan);
        self.attach_sequence(&mut plan);
        self.pending = Some(plan);
        self.audio_ready = false;
        self.try_send_plan();
    }
    fn try_send_plan(&mut self) {
        if !self.audio.enabled
            || self
                .audio
                .jobs
                .values()
                .any(|p| p.intent == AudioIntent::Activate)
        {
            return;
        }
        let tag = self.audio_tag();
        let Some(plan) = self.pending.take() else {
            return;
        };
        if plan.revision() != tag.revision
            || plan.epoch() != tag.epoch
            || plan.sample_rate() != tag.rate
        {
            return;
        }
        let Some(control) = &mut self.audio.control else {
            self.pending = Some(plan);
            return;
        };
        let intent = if self.audio.started {
            AudioIntent::Publish
        } else {
            AudioIntent::Activate
        };
        let result = if self.audio.started {
            control.try_publish(tag, plan)
        } else {
            control.try_activate(tag, plan)
        };
        match result {
            Ok(id) => {
                self.remember_audio(id, tag, intent);
                self.engine_status = if self.audio.started {
                    "Publication audio demandée ; adoption à confirmer"
                } else {
                    "Activation JACK demandée sur le propriétaire audio…"
                }
                .into();
            }
            Err((plan, e)) => {
                self.pending = Some(plan);
                self.status = format!("Édition conservée ; adoption audio différée : {e}");
            }
        }
    }
    fn same_audio_lifecycle(&self, tag: AudioTag) -> bool {
        let now = self.audio_tag();
        tag.generation == now.generation && tag.epoch == now.epoch && tag.rate == now.rate
    }
    fn audio_reply(&mut self, reply: AudioReply) {
        if self.midi_recording_reply(&reply) {
            return;
        }
        if self.recording_reply(&reply) {
            return;
        }
        let batch = self.audio.batch_jobs.remove(&reply.id);
        let Some(request) = self.audio.jobs.remove(&reply.id) else {
            return;
        };
        if reply.tag != request.tag || !self.audio.enabled || self.closing {
            return;
        }
        let now = self.audio_tag();
        if request.intent == AudioIntent::Probe {
            if reply.tag.generation != now.generation || reply.tag.epoch != now.epoch {
                return;
            }
        } else if !self.same_audio_lifecycle(reply.tag) {
            return;
        }
        match reply.outcome {
            AudioOutcome::PlaybackBatchApplied(ack)
                if request.intent == AudioIntent::PlaybackBatch =>
            {
                if let Some(batch) = batch {
                    self.audio.last_batch_receipt = Some((batch, *ack));
                    self.status = match ack.result {
                        Ok(applied) => format!(
                            "{} appliquée atomiquement : {} pistes • sample moteur {} • offset {}",
                            batch.kind,
                            batch.request.actions().len(),
                            applied.engine_frame.0,
                            applied.offset
                        ),
                        Err(reason) => {
                            format!("{} refusée pour toutes ses pistes : {reason:?}", batch.kind)
                        }
                    };
                }
            }
            AudioOutcome::PlaybackApplied(ack)
                if matches!(request.intent, AudioIntent::Playback(_)) =>
            {
                self.audio.last_launcher_receipt = Some(ack);
                self.status = match ack.result {
                    Ok(applied) => format!(
                        "Lecture appliquée : piste {} • sample moteur {} • offset {}",
                        ack.track, applied.engine_frame.0, applied.offset
                    ),
                    Err(reason) => format!("Lecture refusée : piste {} • {reason:?}", ack.track),
                };
            }
            AudioOutcome::Probed {
                sample_rate,
                quantum,
            } => {
                if !(8000..=192000).contains(&sample_rate) || !(1..=4096).contains(&quantum) {
                    self.close_audio();
                    self.engine_status =
                        "Dimensions JACK non prises en charge (8–192 kHz, 1–4096 frames)".into();
                    return;
                }
                self.audio_rate = Some(sample_rate);
                self.sync_audio_tag();
                self.audio.prepare_needed = true; // Capture the latest revision, not the one probed.
            }
            AudioOutcome::Started if reply.tag == now => {
                self.audio.started = true;
                self.audio.closing_since = None;
                self.engine_status = "JACK activé ; attente du premier état audio confirmé".into();
            }
            AudioOutcome::Started => {
                // A valid activation may complete before the GUI changes revision, with
                // its reply still queued. Cut that client and reactivate the latest plan;
                // never infer that a stale Started authorizes a second native client.
                if let Some(control) = &self.audio.control {
                    control.request_close();
                }
                self.audio.started = false;
                self.audio_ready = false;
                self.sync_audio_tag();
                self.engine_status =
                    "Activation précédente dépassée ; fermeture puis révision courante".into();
            }
            AudioOutcome::PublicationQueued if reply.tag == now => {
                self.engine_status =
                    "Plan publié ; adoption DSP à confirmer au prochain état audio".into();
            }
            AudioOutcome::TransportApplied(operation) => {
                if matches!(
                    operation,
                    TransportOperation::Play(_)
                        | TransportOperation::Stop
                        | TransportOperation::StopAt(_)
                ) {
                    if reply.id < self.audio.last_playback_reply_id {
                        return;
                    }
                    self.audio.last_playback_reply_id = reply.id;
                }
                self.audio.transport_receipt = Some(Instant::now());
                // This receipt proves an application that occurred while its tag was
                // current. A later edit within the same lifecycle does not undo it.
                // Project/epoch/rate changes above still discard that receipt.
                match operation {
                    TransportOperation::Play(value) => self.playing = value,
                    TransportOperation::Stop => {
                        self.playing = false;
                        self.position = 0.0;
                    }
                    TransportOperation::StopAt(frame) => {
                        self.playing = false;
                        self.position = self.frame_beat(frame, reply.tag.rate);
                    }
                    TransportOperation::Seek(frame) => {
                        self.position = self.frame_beat(frame, reply.tag.rate);
                        // Only the latest successful seek may start playback. Stop, a
                        // later seek, a project edit or a stalled device cancels it.
                        if let AudioIntent::Seek {
                            play_after: Some(play),
                        } = request.intent
                            && reply.tag == now
                            && reply.id > self.audio.last_playback_reply_id
                            && !self.audio_transport_pending()
                            && request.submitted.elapsed() <= AUDIO_OPERATION_DEADLINE
                        {
                            if let Err(message) = self.set_audio_playing(play) {
                                self.status = message;
                            }
                            return;
                        }
                    }
                    TransportOperation::Loop(range) => {
                        self.looping = range.is_some();
                        self.audio.loop_range = range;
                        if let Some((start, _)) = range
                            && self.audio.selection_loop.take() == range
                            && reply.tag == now
                            && !self.audio_transport_pending()
                            && !self.closing
                        {
                            if let Err(error) =
                                self.audio_transport(TransportOperation::Seek(start))
                            {
                                self.status =
                                    format!("Boucle appliquée, curseur inchangé · {error}");
                            }
                            return;
                        }
                    }
                    TransportOperation::Metronome(control) => self.audio.metronome = control,
                    TransportOperation::CancelPlayback => {}
                }
                self.status = if operation == TransportOperation::CancelPlayback {
                    "Demandes de lancement en attente annulées au bloc audio"
                } else {
                    "Transport appliqué au bloc audio"
                }
                .into();
            }
            AudioOutcome::Failed(e) => {
                if matches!(request.intent, AudioIntent::Probe | AudioIntent::Activate) {
                    self.close_audio();
                    self.audio_rate = None;
                    self.engine_status = format!("Sans périphérique : {e}");
                }
                self.status = format!("Action audio refusée ; projet conservé : {e}");
            }
            AudioOutcome::Superseded if request.intent.is_transport() => {
                self.status =
                    "Transport dépassé par une nouvelle révision ou fermeture ; non confirmé"
                        .into();
            }
            _ => {}
        }
    }
    fn frame_beat(&self, frame: i64, rate: u32) -> f64 {
        BeatTime::from_frames(
            frame,
            rate,
            self.controller.snapshot().document.tempo_milli_bpm(),
        )
        .ticks() as f64
            / TICKS_PER_BEAT as f64
    }
    /// Recording arms can complete through a separate ACK queue after a newer
    /// pause/Stop. Acknowledging that arm must not regress the visible playback.
    pub(super) fn recording_playback_ack(&mut self, id: u64) {
        if id >= self.audio.last_playback_reply_id {
            self.audio.last_playback_reply_id = id;
            if !self.playing {
                self.audio.launch_frame = self.current_launch_frame();
            }
            self.playing = true;
            self.audio.transport_receipt = Some(Instant::now());
        }
    }
    pub(super) fn poll_audio(&mut self) {
        for _ in 0..AUDIO_CONTROL_CAPACITY {
            let Some(reply) = self.audio.control.as_mut().and_then(AudioControl::try_recv) else {
                break;
            };
            self.audio_reply(reply);
        }
        self.try_probe_audio();
        self.try_prepare_audio();
        self.try_send_plan();
        if let Some(cached) = self
            .audio
            .control
            .as_ref()
            .and_then(AudioControl::cached_playback)
            && self.audio.enabled
            && self.same_audio_lifecycle(AudioTag {
                generation: cached.snapshot.scope.generation,
                revision: cached.snapshot.scope.revision,
                epoch: cached.snapshot.scope.epoch,
                rate: cached.snapshot.scope.rate,
            })
            && self.audio.launcher_snapshot.is_none_or(|old| {
                cached.snapshot.scope.revision >= old.snapshot.scope.revision
                    && cached.snapshot.engine_frame >= old.snapshot.engine_frame
            })
        {
            self.audio.launcher_snapshot = Some(cached);
        }
        if let Some(cached) = self
            .audio
            .control
            .as_ref()
            .and_then(AudioControl::cached_status)
        {
            let age = cached.observed_at.elapsed();
            if self.audio.enabled && self.same_audio_lifecycle(cached.tag) && self.audio.started {
                if age > AUDIO_OPERATION_DEADLINE {
                    self.audio_ready = false;
                    self.peak = 0.0;
                    self.engine_status = format!(
                        "État audio ancien ({:.1} s) ; routage actuel non confirmé, appel natif toujours en cours",
                        age.as_secs_f64()
                    );
                } else {
                    let state = &cached.status;
                    self.audio_ready = state.revision == self.document_revision()
                        && !state.fault
                        && !state.shutdown;
                    self.engine_status = format!(
                        "JACK {} Hz / {} frames • révision audio {} / document {} • {} xruns • état {:.0} ms → {}",
                        state.sample_rate,
                        state.quantum,
                        state.revision,
                        self.document_revision(),
                        state.xruns,
                        age.as_secs_f64() * 1000.0,
                        if state.outputs.is_empty() {
                            "aucune sortie connectée".into()
                        } else {
                            state.outputs.join(", ")
                        }
                    );
                    if state.sequence_overflows != 0 {
                        self.engine_status.push_str(&format!(
                            " • {} rejets instrument/bloc : densité d'événements séquencés excessive ; live préservé",
                            state.sequence_overflows
                        ));
                    }
                    if state.effect_failures != 0 {
                        self.engine_status.push_str(&format!(
                            " • {} erreurs d’insert : piste concernée silencieuse",
                            state.effect_failures
                        ));
                    }
                    if self
                        .audio
                        .transport_receipt
                        .is_none_or(|received| cached.observed_at >= received)
                    {
                        self.position = self.frame_beat(state.position, state.sample_rate);
                        if let Some(playing) = state.playing {
                            self.playing = playing;
                        }
                    }
                    self.peak = state.peak;
                    if state.fault || state.shutdown {
                        self.close_audio();
                        self.playing = false;
                        self.status = "Moteur arrêté : fréquence/quantum modifié ou serveur fermé ; rouvrir le projet".into();
                    }
                }
            } else if !self.audio.enabled
                && self.audio.closing_since.is_some()
                && cached.status.shutdown
                && cached.observed_at >= self.audio.closing_since.unwrap()
            {
                self.audio.closing_since = None;
                self.engine_status = "Fermeture native confirmée ; aucune sortie active".into();
            }
        }
        if let Some(oldest) = self
            .audio
            .jobs
            .values()
            .filter(|j| {
                !matches!(
                    j.intent,
                    AudioIntent::Playback(_) | AudioIntent::PlaybackBatch
                )
            })
            .map(|j| j.submitted)
            .min()
            && oldest.elapsed() > AUDIO_OPERATION_DEADLINE
        {
            self.engine_status = format!(
                "Action audio toujours en cours ({:.1} s) ; interface disponible, arrêt natif non confirmé",
                oldest.elapsed().as_secs_f64()
            );
        } else if let Some(start) = self.audio.closing_since
            && start.elapsed() > AUDIO_OPERATION_DEADLINE
        {
            self.engine_status =
                "Sortie coupée au prochain bloc ; fermeture native toujours non confirmée".into();
        }
    }
    pub(super) fn playback_pending(&self) -> Vec<studio_realtime_contracts::PlaybackRequest> {
        self.audio
            .jobs
            .values()
            .filter_map(|job| match job.intent {
                AudioIntent::Playback(request) => Some(request),
                _ => None,
            })
            .collect()
    }
    pub(super) fn audio_playback(
        &mut self,
        action: studio_realtime_contracts::PlaybackAction,
        quantization: studio_realtime_contracts::LaunchQuantization,
    ) -> Result<(), String> {
        if !self.audio_ready || !self.audio.enabled || !self.audio.started {
            return Err(
                "Lecture indisponible : activer JACK et attendre la révision audio courante".into(),
            );
        }
        let cached = self
            .audio
            .launcher_snapshot
            .ok_or("État du séquenceur encore non confirmé")?;
        let tag = self.audio_tag();
        let scope = cached.snapshot.scope;
        if cached.observed_at.elapsed() > std::time::Duration::from_secs(2)
            || scope.revision != tag.revision
            || scope.generation != tag.generation
            || scope.epoch != tag.epoch
            || scope.rate != tag.rate
        {
            return Err(
                "Préparation audio en cours ou état ancien : relancer après adoption".into(),
            );
        }
        let serial = self
            .audio
            .playback_serial
            .checked_add(1)
            .ok_or("Identifiants de lancement épuisés")?;
        let request =
            studio_realtime_contracts::PlaybackRequest::new(serial, scope, action, quantization)
                .map_err(|r| format!("Demande de lecture invalide : {r:?}"))?;
        self.sync_audio_tag();
        let id = self
            .audio
            .control
            .as_mut()
            .ok_or("Service audio indisponible")?
            .try_playback(tag, request)?;
        self.audio.playback_serial = serial;
        self.remember_audio(id, tag, AudioIntent::Playback(request));
        self.status = format!(
            "Lecture demandée : piste {} • {quantization:?} • attente de la frontière musicale",
            action.track()
        );
        Ok(())
    }
    pub(super) fn audio_playback_batch(
        &mut self,
        actions: &[studio_realtime_contracts::PlaybackAction],
        quantization: studio_realtime_contracts::LaunchQuantization,
        kind: &'static str,
        scene: Option<studio_domain::SceneId>,
    ) -> Result<(), String> {
        if !self.audio_ready || !self.audio.enabled || !self.audio.started {
            return Err("Lecture indisponible : attendre un moteur audio confirmé".into());
        }
        let cached = self
            .audio
            .launcher_snapshot
            .ok_or("État du séquenceur non confirmé")?;
        let tag = self.audio_tag();
        let scope = cached.snapshot.scope;
        if cached.observed_at.elapsed() > std::time::Duration::from_secs(2)
            || scope.revision != tag.revision
            || scope.generation != tag.generation
            || scope.epoch != tag.epoch
            || scope.rate != tag.rate
        {
            return Err("Préparation audio en cours ou état ancien : scène différée".into());
        }
        if actions.iter().any(|a| {
            !cached
                .snapshot
                .tracks
                .iter()
                .flatten()
                .any(|t| t.track == a.track())
        }) {
            return Err("Une piste de cette scène n'est pas préparée : aucune piste lancée".into());
        }
        let serial = self
            .audio
            .playback_serial
            .checked_add(1)
            .ok_or("Identifiants de lancement épuisés")?;
        let request = studio_realtime_contracts::PlaybackBatchRequest::new(
            serial,
            scope,
            actions,
            quantization,
        )
        .map_err(|e| format!("Scène invalide : {e:?}"))?;
        let id = self
            .audio
            .control
            .as_mut()
            .ok_or("Service audio indisponible")?
            .try_playback_batch(tag, request)?;
        self.audio.playback_serial = serial;
        self.audio.batch_jobs.insert(
            id,
            PendingScenePlayback {
                request,
                kind,
                scene,
            },
        );
        self.remember_audio(id, tag, AudioIntent::PlaybackBatch);
        self.status = format!(
            "{} demandée : {} pistes • {quantization:?} • attente du reçu atomique",
            kind,
            actions.len()
        );
        Ok(())
    }
    pub(super) fn audio_transport(&mut self, operation: TransportOperation) -> Result<(), String> {
        if !self.audio.enabled || !self.audio.started {
            return Err("Sans périphérique : lecture sonore exige JACK/PipeWire activé".into());
        }
        let tag = self.audio_tag();
        self.sync_audio_tag();
        let id = self
            .audio
            .control
            .as_mut()
            .ok_or("Service audio indisponible")?
            .try_transport(tag, operation)?;
        let intent = match operation {
            TransportOperation::Seek(_) => AudioIntent::Seek { play_after: None },
            TransportOperation::Play(true) => {
                self.audio.launch_frame = self.current_launch_frame();
                AudioIntent::Launch
            }
            _ => AudioIntent::Transport,
        };
        self.remember_audio(id, tag, intent);
        self.status = "Transport demandé ; application au bloc audio à confirmer".into();
        Ok(())
    }
    pub(super) fn metronome_audio(
        &mut self,
        control: studio_realtime_contracts::MetronomeControl,
    ) -> Result<(), String> {
        if self.audio_transport_pending() {
            return Err("Transport en attente ; attendre son application".into());
        }
        if control.enabled() {
            self.require_audio_revision()?;
        }
        self.audio_transport(TransportOperation::Metronome(control))
    }
    pub(super) fn require_audio_revision(&self) -> Result<(), String> {
        let current = self
            .audio
            .control
            .as_ref()
            .and_then(AudioControl::cached_status)
            .is_some_and(|c| {
                self.same_audio_lifecycle(c.tag)
                    && c.observed_at.elapsed() <= AUDIO_OPERATION_DEADLINE
                    && c.status.revision == self.document_revision()
                    && !c.status.fault
                    && !c.status.shutdown
            });
        if !self.audio_ready || !current {
            return Err("Révision audio courante non prête ; transport refusé".into());
        }
        Ok(())
    }
    pub(super) fn audio_transport_pending(&self) -> bool {
        self.audio.jobs.values().any(|p| p.intent.is_transport())
    }
    fn set_audio_playing(&mut self, play: bool) -> Result<(), String> {
        if play {
            self.require_audio_revision()?;
        }
        self.audio_transport(TransportOperation::Play(play))
    }
    fn current_launch_frame(&self) -> i64 {
        BeatTime::from_ticks((self.position * TICKS_PER_BEAT as f64).round() as i64).to_frames(
            self.audio_tag().rate,
            self.controller.snapshot().document.tempo_milli_bpm(),
        )
    }
    pub(super) fn space_audio(&mut self) -> Result<(), String> {
        // A rapid second press may precede the receipt of the play command.
        // Queue one atomic stop + rewind, even if the user has scrubbed since.
        if self.playing
            || self
                .audio
                .jobs
                .values()
                .any(|job| job.intent == AudioIntent::Launch)
        {
            self.audio_transport(TransportOperation::StopAt(self.audio.launch_frame))?;
            self.gestures.cancel_preview();
            self.send_midi_output(0, studio_platform_linux::MidiOutputMessage::Panic)
        } else {
            self.toggle_audio()
        }
    }
    pub(super) fn toggle_audio(&mut self) -> Result<(), String> {
        // A ruler click and Space can arrive in the same GUI frame. Attach the
        // toggle to that seek instead of playing from the previous position.
        let tag = self.audio_tag();
        let mut latest = None;
        for (&id, job) in &mut self.audio.jobs {
            if !job.intent.is_transport() {
                continue;
            }
            if job.tag != tag
                || matches!(job.intent, AudioIntent::Transport | AudioIntent::Launch)
                || job.submitted.elapsed() > AUDIO_OPERATION_DEADLINE
            {
                return Err(
                    "Transport en attente ; attendre son application ou demander Stop".into(),
                );
            }
            if latest.as_ref().is_none_or(|(last, _)| id > *last) {
                latest = Some((id, &mut job.intent));
            }
        }
        if let Some((_, AudioIntent::Seek { play_after })) = latest {
            *play_after = match *play_after {
                None => Some(!self.playing),
                Some(_) => None,
            };
            self.status = match *play_after {
                Some(true) => "Lecture au curseur après le déplacement",
                Some(false) => "Pause après le déplacement",
                None => "Déplacement du curseur sans changement de lecture",
            }
            .into();
            return Ok(());
        }
        self.set_audio_playing(!self.playing)
    }
    pub(super) fn stop_audio(&mut self) -> Result<(), String> {
        if self.audio.enabled && self.audio.started {
            self.audio_transport(TransportOperation::Stop)
        } else {
            self.position = 0.0;
            self.playing = false;
            Ok(())
        }
    }
    pub(super) fn request_loop_range(
        &mut self,
        scope: &str,
        from: BeatTime,
        to: BeatTime,
    ) -> Result<(), String> {
        if scope != format!("{}/{}", self.generation, self.document_revision()) {
            return Err("Projet modifié, choisissez à nouveau la transition".into());
        }
        if from < BeatTime::ZERO || to <= from || to > self.controller.snapshot().document.end() {
            return Err("Plage de boucle hors de l’arrangement".into());
        }
        if !self.audio.enabled || !self.audio.started {
            return Err("Activez la sortie audio pour utiliser la boucle".into());
        }
        if self.capture_busy() || self.midi_recording_busy() || self.audio_transport_pending() {
            return Err("Terminez la prise ou attendez la confirmation du transport".into());
        }
        // Never set the loop on the previous render revision.
        self.audio.pending_loop = Some((self.audio_tag(), from, to, Instant::now()));
        self.status = "Boucle de transition en attente de la nouvelle révision audio".into();
        self.poll_loop_range();
        Ok(())
    }

    pub(super) fn poll_loop_range(&mut self) {
        let Some((tag, from, to, requested)) = self.audio.pending_loop.take() else {
            return;
        };
        if tag != self.audio_tag()
            || !self.audio.started
            || !self.audio.enabled
            || self.capture_busy()
            || self.midi_recording_busy()
            || self.audio_transport_pending()
        {
            return;
        }
        if self.require_audio_revision().is_err() {
            if requested.elapsed().as_secs() < 30 {
                self.audio.pending_loop = Some((tag, from, to, requested));
            } else {
                self.status = "Transition conservée · délai dépassé pour la boucle audio".into();
            }
            return;
        }
        let tempo = self.controller.snapshot().document.tempo_milli_bpm();
        if let Err(e) = self.submit_loop((
            from.to_frames(tag.rate, tempo),
            to.to_frames(tag.rate, tempo),
        )) {
            self.status = e;
        }
    }

    pub(super) fn loop_selection(
        &mut self,
        clip: ClipId,
        from: BeatTime,
        to: BeatTime,
    ) -> Result<(), String> {
        if self.capture_busy() || self.midi_recording_busy() || self.audio_transport_pending() {
            return Err("Terminez la prise ou attendez la confirmation du transport".into());
        }
        let d = &self.controller.snapshot().document;
        let c = d.clip(clip).ok_or("Clip absent")?;
        let p = d.placement(clip).ok_or("Boucle réservée à l’arrangement")?;
        if c.source_length().is_none() || from < BeatTime::ZERO || to > c.length() || to <= from {
            return Err("Sélectionnez une plage audio dans le clip".into());
        }
        self.require_audio_revision()?;
        let rate = self.audio_rate.ok_or("Fréquence audio inconnue")?;
        let frame = |value: BeatTime| {
            BeatTime::from_ticks(p.start().ticks() + value.ticks())
                .to_frames(rate, d.tempo_milli_bpm())
        };
        self.submit_loop((frame(from), frame(to)))
    }
    fn submit_loop(&mut self, range: (i64, i64)) -> Result<(), String> {
        if range.1 <= range.0 {
            return Err("La boucle doit contenir au moins un échantillon".into());
        }
        self.audio_transport(TransportOperation::Loop(Some(range)))?;
        // Do not announce a seek or change position before the engine receipt.
        self.audio.selection_loop = Some(range);
        Ok(())
    }
    pub(super) fn loop_audio(&mut self) -> Result<(), String> {
        self.require_audio_revision()?;
        if self.audio_transport_pending() {
            return Err("Transport en attente".into());
        }
        let end = self.controller.snapshot().document.end().to_frames(
            self.audio_rate.ok_or("Fréquence audio inconnue")?,
            self.controller.snapshot().document.tempo_milli_bpm(),
        );
        self.audio.selection_loop = None;
        self.audio_transport(TransportOperation::Loop(
            (!self.looping).then_some((0, end)),
        ))
    }
    pub(super) fn seek_audio(&mut self, position: BeatTime) -> Result<(), String> {
        if self.audio.enabled {
            if !self.audio.started {
                return Err("Activation audio en attente ; déplacement sonore non prêt".into());
            }
            self.require_audio_revision()?;
            self.audio_transport(TransportOperation::Seek(position.to_frames(
                self.audio_rate.ok_or("Fréquence audio inconnue")?,
                self.controller.snapshot().document.tempo_milli_bpm(),
            )))
        } else {
            self.position = position.ticks() as f64 / TICKS_PER_BEAT as f64;
            Ok(())
        }
    }
    pub(super) fn audio_error(&mut self, error: String) {
        self.pending = None;
        self.audio_ready = false;
        if self.audio.started && self.audio.enabled {
            match self.audio_transport(TransportOperation::Play(false)) {
                Ok(()) => {
                    self.status = format!("Édition conservée ; pause audio demandée : {error}")
                }
                Err(e) => {
                    self.close_audio();
                    self.status = format!(
                        "Édition conservée ; sortie coupée, fermeture native non confirmée ({e}) : {error}"
                    );
                }
            }
        } else {
            self.status = format!("Édition conservée ; préparation audio refusée : {error}");
        }
    }
}
