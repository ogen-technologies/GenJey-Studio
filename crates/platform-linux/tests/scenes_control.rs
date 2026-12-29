//! NRT owner contract tests with an exclusively owned, genuinely executed audio
//! engine. This controllable driver is a software fixture, not JACK hardware.
use std::{
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{
    AudioEngine, EngineController, PreparedClip, PreparedLauncherContent, PreparedLauncherSource,
    RenderPlan, engine_pair,
};
use studio_platform_linux::{
    AudioControl, AudioGate, AudioOutcome, AudioReply, AudioStatus, AudioTag, ControlDriver,
    DriverClose, PlaybackDriverReceipt, TransportAck, TransportOperation,
};
use studio_realtime_contracts::{
    EngineEpoch, EngineFrame, LaunchQuantization, MetronomeProgram, PlaybackAck, PlaybackAction,
    PlaybackApplied, PlaybackBatchAck, PlaybackBatchRequest, PlaybackReceipt, PlaybackRejection,
    PlaybackScope, PlaybackSnapshot, ProjectRevision, TrackPlaybackAuthority, TransportPosition,
};

static SERIAL: Mutex<()> = Mutex::new(());
const WAIT: Duration = Duration::from_secs(5);
#[derive(Clone, Copy)]
enum Step {
    Render {
        id: u64,
        frames: usize,
        quantum: usize,
    },
}
struct Shared {
    steps: Mutex<VecDeque<Step>>,
    done: AtomicU64,
    admitted: AtomicUsize,
    forwarded: AtomicUsize,
    ready: AtomicBool,
    corruption: AtomicUsize,
    closed: AtomicUsize,
    quiescent: AtomicBool,
    dropped: AtomicBool,
    activation_scopes: Mutex<Vec<PlaybackScope>>,
    publication_scopes: Mutex<Vec<PlaybackScope>>,
    last_audio: Mutex<Vec<[f32; 2]>>,
    last_actual: Mutex<Option<PlaybackSnapshot>>,
}
impl Shared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            steps: Mutex::new(VecDeque::new()),
            done: AtomicU64::new(0),
            admitted: AtomicUsize::new(0),
            forwarded: AtomicUsize::new(0),
            ready: AtomicBool::new(true),
            corruption: AtomicUsize::new(0),
            closed: AtomicUsize::new(0),
            quiescent: AtomicBool::new(true),
            dropped: AtomicBool::new(false),
            activation_scopes: Mutex::new(Vec::new()),
            publication_scopes: Mutex::new(Vec::new()),
            last_audio: Mutex::new(Vec::new()),
            last_actual: Mutex::new(None),
        })
    }
}
#[derive(Clone, Copy)]
struct Request {
    id: u64,
    tag: AudioTag,
    request: PlaybackBatchRequest,
}
struct Driver {
    shared: Arc<Shared>,
    _owner_only: Rc<()>,
    engine: Option<AudioEngine>,
    controller: Option<EngineController>,
    requests: Vec<Request>,
    playback_acks: VecDeque<PlaybackDriverReceipt>,
    transport_acks: VecDeque<TransportAck>,
    snapshots: VecDeque<PlaybackSnapshot>,
    closed: bool,
}
impl Driver {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            _owner_only: Rc::new(()),
            engine: None,
            controller: None,
            requests: Vec::with_capacity(8),
            playback_acks: VecDeque::new(),
            transport_acks: VecDeque::new(),
            snapshots: VecDeque::new(),
            closed: false,
        }
    }
    fn collect_real_acks(&mut self) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        while let Some(receipt) = engine.try_playback_receipt() {
            let index = self
                .requests
                .iter()
                .position(|request| request.request.serial() == receipt.serial())
                .expect("engine ACK must have its actual request");
            let request = self.requests.swap_remove(index);
            self.playback_acks.push_back(PlaybackDriverReceipt {
                id: request.id,
                tag: request.tag,
                receipt,
            });
        }
    }
    fn snapshot(&mut self) {
        if let Some(engine) = &self.engine {
            let actual = engine.playback_snapshot();
            *self.shared.last_actual.lock().unwrap() = Some(actual);
            self.snapshots.clear();
            self.snapshots.push_back(actual);
        }
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.shared.dropped.store(true, Ordering::Release);
    }
}
impl ControlDriver for Driver {
    fn probe(&mut self) -> Result<(u32, u32), String> {
        Ok((48000, 256))
    }
    fn activate(&mut self, _: AudioTag, plan: RenderPlan, _: AudioGate) -> Result<(), String> {
        assert!(self.engine.is_none());
        self.shared
            .activation_scopes
            .lock()
            .unwrap()
            .push(plan.playback_scope());
        let (controller, engine) = engine_pair(plan);
        self.engine = Some(engine);
        self.controller = Some(controller);
        self.closed = false;
        self.snapshot();
        Ok(())
    }
    fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan> {
        self.shared
            .publication_scopes
            .lock()
            .unwrap()
            .push(plan.playback_scope());
        self.controller.as_mut().unwrap().publish(plan)
    }
    fn transport(
        &mut self,
        id: u64,
        tag: AudioTag,
        operation: TransportOperation,
    ) -> Result<(), String> {
        let engine = self.engine.as_mut().ok_or("fixture inactive")?;
        match operation {
            TransportOperation::Play(value) => engine.play(value),
            TransportOperation::StopAt(position) => {
                engine.play(false);
                engine.seek(TransportPosition(position));
            }
            TransportOperation::Stop => {
                engine.play(false);
                engine.seek(TransportPosition(0));
            }
            TransportOperation::Seek(position) => engine.seek(TransportPosition(position)),
            TransportOperation::Loop(range) => engine.set_loop(range),
            TransportOperation::Metronome(control) => {
                engine.set_metronome(control);
            }
            TransportOperation::CancelPlayback => {
                for request in self.requests.iter().filter(|request| request.id <= id) {
                    engine.cancel_playback_request(
                        request.request.serial(),
                        PlaybackRejection::Cancelled,
                    );
                }
            }
        }
        self.transport_acks.push_back(TransportAck {
            id,
            tag,
            operation,
            result: Ok(()),
        });
        self.collect_real_acks();
        self.snapshot();
        Ok(())
    }
    fn playback_batch(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: PlaybackBatchRequest,
    ) -> Result<(), String> {
        self.shared.admitted.fetch_add(1, Ordering::Release);
        match self
            .engine
            .as_mut()
            .ok_or("fixture inactive")?
            .request_playback_batch(request)
        {
            Ok(()) => self.requests.push(Request { id, tag, request }),
            Err(reason) => self.playback_acks.push_back(PlaybackDriverReceipt {
                id,
                tag,
                receipt: PlaybackReceipt::from_batch(PlaybackBatchAck {
                    serial: request.serial(),
                    revision: request.revision(),
                    epoch: request.epoch(),
                    generation: request.generation(),
                    result: Err(reason),
                }),
            }),
        }
        Ok(())
    }
    fn try_playback_receipt(&mut self) -> Option<PlaybackDriverReceipt> {
        if !self.closed && !self.shared.ready.load(Ordering::Acquire) {
            return None;
        }
        let mut value = self.playback_acks.pop_front()?;
        let original = value;
        let corruption = self.shared.corruption.swap(0, Ordering::AcqRel);
        let mut ack = value.receipt.as_batch().unwrap();
        match corruption {
            1 => ack.serial += 1,
            2 => ack.revision.0 += 1,
            3 => ack.epoch.0 += 1,
            4 => ack.generation += 1,
            5 => value.tag.generation += 1,
            14 => {
                value.id += 1000000;
                self.playback_acks.push_front(original);
            }
            15 => self.playback_acks.push_front(original),
            _ => {}
        }
        if let Ok(applied) = &mut ack.result {
            let count = applied
                .transitions
                .iter()
                .take_while(|t| t.is_some())
                .count();
            match corruption {
                6 => applied.offset = 4096,
                7 => applied.transitions[count - 1] = None,
                8 => applied.transitions[1] = None,
                9 => applied.transitions[count - 1] = applied.transitions[0],
                10 => {
                    applied.transitions[count - 1].as_mut().unwrap().after =
                        TrackPlaybackAuthority::Arrangement
                }
                11 => applied.transitions.swap(0, count - 1),
                12 => applied.transitions[count] = applied.transitions[0],
                _ => {}
            }
        }
        value.receipt = if corruption == 13 {
            let applied = ack.result.unwrap();
            let transition = applied.transitions[0].unwrap();
            PlaybackReceipt::from_single(PlaybackAck {
                serial: ack.serial,
                revision: ack.revision,
                epoch: ack.epoch,
                generation: ack.generation,
                track: transition.track,
                result: Ok(PlaybackApplied {
                    before: transition.before,
                    after: transition.after,
                    engine_frame: applied.engine_frame,
                    transport: applied.transport,
                    offset: applied.offset,
                }),
            })
        } else {
            PlaybackReceipt::from_batch(ack)
        };
        self.shared.forwarded.fetch_add(1, Ordering::Release);
        Some(value)
    }
    fn try_playback_snapshot(&mut self) -> Option<PlaybackSnapshot> {
        self.snapshots.pop_front()
    }
    fn try_ack(&mut self) -> Option<TransportAck> {
        self.transport_acks.pop_front()
    }
    fn status(&mut self) -> Option<AudioStatus> {
        let engine = self.engine.as_ref()?;
        Some(AudioStatus {
            position: engine.position().0,
            peak: self
                .shared
                .last_audio
                .lock()
                .unwrap()
                .iter()
                .flatten()
                .fold(0.0_f32, |peak, sample| peak.max(sample.abs())),
            xruns: 0,
            sequence_overflows: engine.metrics().sequence_overflows,
            effect_failures: engine.metrics().effect_failures,
            fault: false,
            shutdown: false,
            revision: engine.revision().0,
            sample_rate: engine.sample_rate(),
            quantum: 256,
            outputs: vec!["controlled:software".into()],
            recording_phase: None,
            playing: Some(engine.is_playing()),
        })
    }
    fn collect_retired(&mut self) {
        if let Some(controller) = &mut self.controller {
            controller.collect_retired();
        }
        let step = self.shared.steps.lock().unwrap().pop_front();
        if let Some(step) = step {
            match step {
                Step::Render {
                    id,
                    frames,
                    quantum,
                } => {
                    let engine = self.engine.as_mut().expect("active engine for render step");
                    let mut left = vec![0.; quantum];
                    let mut right = vec![0.; quantum];
                    let mut remaining = frames;
                    if frames == 0 {
                        engine.process(&mut [], &mut []);
                    } else {
                        while remaining != 0 {
                            let n = quantum.min(remaining);
                            engine.process(&mut left[..n], &mut right[..n]);
                            *self.shared.last_audio.lock().unwrap() = left[..n]
                                .iter()
                                .zip(&right[..n])
                                .map(|(&l, &r)| [l, r])
                                .collect();
                            remaining -= n;
                        }
                    }
                    self.collect_real_acks();
                    self.snapshot();
                    self.shared.done.store(id, Ordering::Release);
                }
            }
        }
    }
    fn close(&mut self) -> DriverClose {
        if !self.shared.quiescent.load(Ordering::Acquire) {
            self.closed = true;
            self.shared.closed.fetch_add(1, Ordering::Release);
            return DriverClose {
                quiescent: false,
                error: Some("controlled non-quiescent close".into()),
            };
        }
        self.collect_real_acks();
        if let Some(engine) = &mut self.engine {
            engine.cancel_playback_requests(PlaybackRejection::BackendStopped);
        }
        self.collect_real_acks();
        self.engine.take();
        self.controller.take();
        self.closed = true;
        self.shared.closed.fetch_add(1, Ordering::Release);
        DriverClose::complete()
    }
}
fn until(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < WAIT, "owner fixture deadline");
        thread::sleep(Duration::from_millis(1));
    }
}
fn tag(revision: u64) -> AudioTag {
    AudioTag {
        generation: 7,
        revision: ProjectRevision(revision),
        epoch: EngineEpoch(3),
        rate: 48000,
    }
}
fn clip(id: u64, track: u64, values: Vec<[f32; 2]>) -> PreparedClip {
    PreparedClip {
        id,
        track_id: track,
        start_frame: 0,
        source_offset: 0,
        length_frames: values.len() as u64,
        fade_in_frames: 0,
        fade_out_frames: 0,
        power_in: false,
        power_out: false,
        gain: 1.,
        pan: 0.,
        muted: false,
        reverse: false,
        samples: values.into(),
    }
}
fn plan(revision: u64, tempo: u32) -> RenderPlan {
    let arrangement = (1..=18)
        .map(|track| clip(track, track, vec![[track as f32 * 0.001; 2]; 128]))
        .collect();
    let launcher = (1..=18)
        .map(|track| PreparedLauncherSource {
            slot_id: 100 + track,
            content: PreparedLauncherContent::Audio(clip(
                200 + track,
                track,
                vec![
                    [track as f32 * 0.01; 2],
                    [track as f32 * 0.02; 2],
                    [track as f32 * 0.03; 2],
                ],
            )),
        })
        .collect();
    RenderPlan::new(
        ProjectRevision(revision),
        EngineEpoch(3),
        48000,
        arrangement,
    )
    .unwrap()
    .with_metronome_program(MetronomeProgram::new(tempo, 4, 4).unwrap())
    .unwrap()
    .with_launcher_sources(1, launcher)
    .unwrap()
}
struct Rig {
    owner: Option<AudioControl>,
    shared: Arc<Shared>,
    next_step: u64,
    inbox: Vec<AudioReply>,
}
impl Rig {
    fn new(tempo: u32) -> Self {
        let shared = Shared::new();
        let start = Instant::now();
        let owner = loop {
            let s = shared.clone();
            match AudioControl::spawn_with(move || Driver::new(s)) {
                Ok(owner) => break owner,
                Err(error) => {
                    assert!(start.elapsed() < WAIT, "{error}");
                    thread::sleep(Duration::from_millis(1));
                }
            }
        };
        let mut rig = Self {
            owner: Some(owner),
            shared,
            next_step: 1,
            inbox: Vec::new(),
        };
        rig.control().set_desired_tag(tag(1));
        let id = rig.control().try_activate(tag(1), plan(1, tempo)).unwrap();
        assert!(matches!(rig.reply(id).outcome, AudioOutcome::Started));
        rig
    }
    fn control(&mut self) -> &mut AudioControl {
        self.owner.as_mut().unwrap()
    }
    fn reply(&mut self, id: u64) -> AudioReply {
        if let Some(index) = self.inbox.iter().position(|reply| reply.id == id) {
            return self.inbox.swap_remove(index);
        }
        let mut result = None;
        until(|| {
            while let Some(reply) = self.control().try_recv() {
                if reply.id == id {
                    result = Some(reply);
                    return true;
                }
                self.inbox.push(reply);
            }
            false
        });
        result.unwrap()
    }
    fn transport(&mut self, operation: TransportOperation) {
        let id = self.control().try_transport(tag(1), operation).unwrap();
        assert!(
            matches!(self.reply(id).outcome,AudioOutcome::TransportApplied(actual)if actual==operation)
        );
    }
    fn scope(&self) -> PlaybackScope {
        self.shared.last_actual.lock().unwrap().unwrap().scope
    }
    fn scene(
        &mut self,
        serial: u64,
        actions: &[PlaybackAction],
        quantization: LaunchQuantization,
    ) -> u64 {
        let scope = self.scope();
        let request = PlaybackBatchRequest::new(serial, scope, actions, quantization).unwrap();
        self.control()
            .try_playback_batch(tag(scope.revision.0), request)
            .unwrap()
    }
    fn render(&mut self, frames: usize, quantum: usize) {
        let id = self.next_step;
        self.next_step += 1;
        self.shared.steps.lock().unwrap().push_back(Step::Render {
            id,
            frames,
            quantum,
        });
        until(|| self.shared.done.load(Ordering::Acquire) >= id);
    }
    fn actual(&self) -> PlaybackSnapshot {
        self.shared.last_actual.lock().unwrap().unwrap()
    }
}
impl Drop for Rig {
    fn drop(&mut self) {
        drop(self.owner.take());
        if self.shared.quiescent.load(Ordering::Acquire) {
            until(|| self.shared.dropped.load(Ordering::Acquire));
        }
    }
}
fn receipt(reply: AudioReply) -> PlaybackBatchAck {
    match reply.outcome {
        AudioOutcome::PlaybackBatchApplied(ack) => *ack,
        other => panic!("expected actual playback receipt, got{other:?}"),
    }
}

fn action(track: u64) -> PlaybackAction {
    PlaybackAction::Launch {
        track,
        slot: 100 + track,
        clip: 200 + track,
    }
}

#[test]
fn eight_paused_batches_keep_cancel_and_play_available_and_apply_only_at_the_real_boundary() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut rig = Rig::new(120000);
    rig.transport(TransportOperation::Seek(23995));
    let ids: Vec<_> = (1..=8)
        .map(|serial| {
            rig.scene(
                serial,
                &[action(serial * 2), action(serial * 2 - 1)],
                LaunchQuantization::Quarter,
            )
        })
        .collect();
    until(|| rig.shared.admitted.load(Ordering::Acquire) == 8);
    assert!(rig.control().try_recv().is_none());
    assert!(
        rig.actual()
            .tracks
            .iter()
            .flatten()
            .all(|t| t.authority == TrackPlaybackAuthority::Arrangement)
    );
    let ninth = PlaybackBatchRequest::new(
        99,
        rig.scope(),
        &[action(17)],
        LaunchQuantization::Immediate,
    )
    .unwrap();
    assert!(rig.control().try_playback_batch(tag(1), ninth).is_err());
    let before = rig.actual();
    rig.transport(TransportOperation::CancelPlayback);
    assert_eq!(rig.actual(), before);
    for id in ids {
        assert_eq!(
            receipt(rig.reply(id)).result,
            Err(PlaybackRejection::Cancelled)
        );
    }
    let ids: Vec<_> = (1..=8)
        .map(|serial| {
            rig.scene(
                10 + serial,
                &[action(serial * 2), action(serial * 2 - 1)],
                LaunchQuantization::Quarter,
            )
        })
        .collect();
    until(|| rig.shared.admitted.load(Ordering::Acquire) == 16);
    rig.transport(TransportOperation::Play(true));
    assert!(rig.control().try_recv().is_none());
    rig.render(13, 13);
    for (serial, id) in (1..=8).zip(ids) {
        let ack = receipt(rig.reply(id));
        assert_eq!(ack.serial, serial + 10);
        let applied = ack.result.unwrap();
        assert_eq!(applied.offset, 5);
        assert_eq!(applied.engine_frame, EngineFrame(5));
        assert_eq!(applied.transport, TransportPosition(24000));
        assert_eq!(applied.transitions[0].unwrap().track, serial * 2);
        assert_eq!(applied.transitions[1].unwrap().track, serial * 2 - 1);
        assert!(applied.transitions[2..].iter().all(Option::is_none));
    }
    let pcm = rig.shared.last_audio.lock().unwrap();
    assert_eq!(&pcm[..5], &[[0.; 2]; 5]);
    for (offset, sample) in pcm[5..].iter().enumerate() {
        let expected: f32 = (1..=16)
            .map(|track| track as f32 * [0.01, 0.02, 0.03][offset % 3])
            .sum();
        assert_eq!(*sample, [expected; 2]);
    }
}

#[test]
fn every_member_and_scope_of_a_real_batch_receipt_are_validated_before_owner_success() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for corruption in 1..=13 {
        let mut rig = Rig::new(120000);
        rig.transport(TransportOperation::Play(true));
        rig.shared.ready.store(false, Ordering::Release);
        let id = rig.scene(
            99,
            &[action(4), action(2), action(1), action(3)],
            LaunchQuantization::Immediate,
        );
        until(|| rig.shared.admitted.load(Ordering::Acquire) == 1);
        rig.render(7, 7);
        for t in rig.actual().tracks[..4].iter().flatten() {
            assert!(matches!(
                t.authority,
                TrackPlaybackAuthority::Launcher { .. }
            ));
        }
        assert!(rig.control().try_recv().is_none());
        rig.shared.corruption.store(corruption, Ordering::Release);
        rig.shared.ready.store(true, Ordering::Release);
        assert!(
            matches!(rig.reply(id).outcome, AudioOutcome::Failed(message) if message.contains("incohérent")),
            "corruption{corruption}"
        );
        assert!(rig.control().try_recv().is_none());
    }
    for corruption in [14, 15] {
        let mut rig = Rig::new(120000);
        rig.transport(TransportOperation::Play(true));
        rig.shared.ready.store(false, Ordering::Release);
        let id = rig.scene(99, &[action(2), action(1)], LaunchQuantization::Immediate);
        until(|| rig.shared.admitted.load(Ordering::Acquire) == 1);
        rig.render(7, 7);
        rig.shared.corruption.store(corruption, Ordering::Release);
        rig.shared.ready.store(true, Ordering::Release);
        let actual = receipt(rig.reply(id)).result.unwrap();
        assert_eq!(actual.engine_frame, EngineFrame(0));
        assert_eq!(actual.transport, TransportPosition(0));
        until(|| rig.shared.forwarded.load(Ordering::Acquire) == 2);
        rig.render(0, 1); // Owner-loop barrier after both receipts were considered.
        assert!(rig.control().try_recv().is_none());
        assert_eq!(rig.actual().engine_frame, EngineFrame(7));
    }
}

#[test]
fn last_batch_source_failure_never_applies_earlier_members_and_retry_uses_the_same_tracks() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut rig = Rig::new(120000);
    rig.transport(TransportOperation::Play(true));
    let absent = PlaybackAction::Launch {
        track: 2,
        slot: 999,
        clip: 202,
    };
    let id = rig.scene(1, &[action(1), absent], LaunchQuantization::Immediate);
    assert_eq!(
        receipt(rig.reply(id)).result,
        Err(PlaybackRejection::MissingSource)
    );
    assert_eq!(rig.shared.forwarded.load(Ordering::Acquire), 1);
    rig.render(7, 7);
    assert!(
        rig.actual()
            .tracks
            .iter()
            .flatten()
            .all(|t| t.authority == TrackPlaybackAuthority::Arrangement)
    );
    let id = rig.scene(2, &[action(1), action(2)], LaunchQuantization::Immediate);
    until(|| rig.shared.admitted.load(Ordering::Acquire) == 2);
    rig.render(7, 7);
    let applied = receipt(rig.reply(id)).result.unwrap();
    assert_eq!(applied.engine_frame, EngineFrame(7));
    assert_eq!(applied.transitions.iter().flatten().count(), 2);
    let mut wrong = rig.scope();
    wrong.generation += 1;
    let request =
        PlaybackBatchRequest::new(3, wrong, &[action(3)], LaunchQuantization::Immediate).unwrap();
    assert!(rig.control().try_playback_batch(tag(1), request).is_err());
    assert_eq!(rig.shared.admitted.load(Ordering::Acquire), 2);
}

#[test]
fn cancel_from_preparing_revision_finishes_old_pending_scope_without_changing_authority_or_position()
 {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut rig = Rig::new(120000);
    rig.transport(TransportOperation::Seek(1));
    let id = rig.scene(1, &[action(1), action(2)], LaunchQuantization::Bar);
    until(|| rig.shared.admitted.load(Ordering::Acquire) == 1);
    let before = rig.actual();
    rig.control().set_desired_tag(tag(2)); // Preparation has begun, engine still adopts1.
    let cancel = rig
        .control()
        .try_transport(tag(2), TransportOperation::CancelPlayback)
        .unwrap();
    assert!(matches!(
        rig.reply(cancel).outcome,
        AudioOutcome::TransportApplied(TransportOperation::CancelPlayback)
    ));
    let ack = receipt(rig.reply(id));
    assert_eq!(ack.revision, ProjectRevision(1));
    assert_eq!(ack.result, Err(PlaybackRejection::Cancelled));
    assert_eq!(rig.actual(), before);
    assert!(rig.shared.publication_scopes.lock().unwrap().is_empty());
    let mut stale = tag(2);
    stale.epoch = EngineEpoch(4);
    let id = rig
        .control()
        .try_transport(stale, TransportOperation::CancelPlayback)
        .unwrap();
    assert!(matches!(rig.reply(id).outcome, AudioOutcome::Superseded));
    assert_eq!(rig.actual(), before);
}

#[test]
fn quiescent_close_preserves_applied_batch_before_stopping_pending_after_a_later_edit() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut rig = Rig::new(120000);
    rig.transport(TransportOperation::Seek(1));
    rig.transport(TransportOperation::Play(true));
    rig.shared.ready.store(false, Ordering::Release);
    let applied = rig.scene(1, &[action(2), action(1)], LaunchQuantization::Immediate);
    let pending = rig.scene(2, &[action(3), action(4)], LaunchQuantization::Bar);
    until(|| rig.shared.admitted.load(Ordering::Acquire) == 2);
    rig.render(7, 7);
    rig.control().set_desired_tag(tag(2));
    rig.control().request_close();
    until(|| rig.shared.closed.load(Ordering::Acquire) == 1);
    let applied = receipt(rig.reply(applied));
    assert_eq!(applied.revision, ProjectRevision(1));
    let actual = applied.result.unwrap();
    assert_eq!(actual.engine_frame, EngineFrame(0));
    assert_eq!(actual.transport, TransportPosition(1));
    assert_eq!(actual.offset, 0);
    assert_eq!(actual.transitions.iter().flatten().count(), 2);
    assert_eq!(
        receipt(rig.reply(pending)).result,
        Err(PlaybackRejection::BackendStopped)
    );
    assert!(rig.control().cached_playback().is_none());
}

#[test]
fn nonquiescent_close_retains_engine_and_owner_lease_and_reports_unknown_batch_application() {
    const CHILD: &str = "STUDIO_SCENE_OWNER_QUARANTINE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let mut rig = Rig::new(120000);
        let pending = rig.scene(1, &[action(1), action(2)], LaunchQuantization::Bar);
        until(|| rig.shared.admitted.load(Ordering::Acquire) == 1);
        rig.shared.quiescent.store(false, Ordering::Release);
        rig.control().request_close();
        assert!(
            matches!(rig.reply(pending).outcome, AudioOutcome::Failed(message)
            if message.contains("application du lancement inconnue"))
        );
        assert_eq!(rig.shared.closed.load(Ordering::Acquire), 1);
        assert!(!rig.shared.dropped.load(Ordering::Acquire));
        assert!(rig.control().cached_playback().is_none());
        let shared = rig.shared.clone();
        assert!(
            AudioControl::spawn_with(move || Driver::new(shared)).is_err(),
            "quarantined owner must retain its lease"
        );
        // Rig drops AudioControl without waiting for the intentionally retained
        // driver. This child then exits; no live lease leaks into another test.
        drop(rig);
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap()).args([
        "--exact", "nonquiescent_close_retains_engine_and_owner_lease_and_reports_unknown_batch_application", "--nocapture",
    ]).env(CHILD, "1").spawn().unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > WAIT {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("quarantine child deadline");
        }
        thread::sleep(Duration::from_millis(5));
    }
}
