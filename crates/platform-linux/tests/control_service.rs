use std::{
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};
use studio_audio_engine::{AudioEngine, PreparedClip, RenderPlan};
use studio_platform_linux::{
    AUDIO_CONTROL_CAPACITY, AudioControl, AudioGate, AudioOutcome, AudioReply, AudioStatus,
    AudioTag, ControlDriver, DriverClose, TransportAck, TransportOperation, TransportRejection,
};
use studio_realtime_contracts::{
    EngineEpoch, EngineFrame, MeterSnapshot, ProjectRevision, TrackMeter,
};
static SERIAL: Mutex<()> = Mutex::new(());
const WAIT: Duration = Duration::from_secs(4);
#[derive(Clone, Copy)]
enum Phase {
    Probe = 0,
    Activate = 1,
    Status = 2,
    Close = 3,
}
struct Shared {
    blocked: [AtomicBool; 4],
    entered: [AtomicUsize; 4],
    wake: Condvar,
    lock: Mutex<()>,
    owner: Mutex<Option<ThreadId>>,
    calls: Mutex<Vec<ThreadId>>,
    drops: AtomicUsize,
    gates: Mutex<Vec<AudioGate>>,
    active: AtomicUsize,
    max_active: AtomicUsize,
    publish_allowed: AtomicBool,
    publications: Mutex<Vec<u64>>,
    transports: AtomicUsize,
    ack_allowed: AtomicBool,
    reject_ack: Mutex<Option<TransportRejection>>,
    actual_revision: AtomicU64,
    outputs: Mutex<Vec<String>>,
    meters: Mutex<VecDeque<MeterSnapshot>>,
    uncertain: AtomicBool,
}
impl Shared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            blocked: std::array::from_fn(|_| AtomicBool::new(false)),
            entered: std::array::from_fn(|_| AtomicUsize::new(0)),
            wake: Condvar::new(),
            lock: Mutex::new(()),
            owner: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            drops: AtomicUsize::new(0),
            gates: Mutex::new(Vec::new()),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
            publish_allowed: AtomicBool::new(true),
            publications: Mutex::new(Vec::new()),
            transports: AtomicUsize::new(0),
            ack_allowed: AtomicBool::new(false),
            reject_ack: Mutex::new(None),
            actual_revision: AtomicU64::new(0),
            outputs: Mutex::new(vec!["system:playback_1".into(), "system:playback_2".into()]),
            meters: Mutex::new(VecDeque::new()),
            uncertain: AtomicBool::new(false),
        })
    }
    fn block(&self, p: Phase) {
        self.blocked[p as usize].store(true, Ordering::Release);
    }
    fn release(&self, p: Phase) {
        let _lock = self.lock.lock().unwrap();
        self.blocked[p as usize].store(false, Ordering::Release);
        self.wake.notify_all();
    }
    fn call(&self, p: Phase) {
        self.calls.lock().unwrap().push(thread::current().id());
        self.entered[p as usize].fetch_add(1, Ordering::Release);
        let mut lock = self.lock.lock().unwrap();
        while self.blocked[p as usize].load(Ordering::Acquire) {
            lock = self.wake.wait(lock).unwrap();
        }
    }
    fn wait_entered(&self, p: Phase, count: usize) {
        until(|| self.entered[p as usize].load(Ordering::Acquire) >= count);
    }
    fn assert_owner(&self) {
        let owner = self.owner.lock().unwrap().unwrap();
        assert_ne!(owner, thread::current().id());
        assert!(self.calls.lock().unwrap().iter().all(|&id| id == owner));
    }
}
struct Fake {
    shared: Arc<Shared>,
    _not_send: Rc<()>,
    plan: Option<RenderPlan>,
    acks: VecDeque<TransportAck>,
}
impl Fake {
    fn new(shared: Arc<Shared>) -> Self {
        *shared.owner.lock().unwrap() = Some(thread::current().id());
        Self {
            shared,
            _not_send: Rc::new(()),
            plan: None,
            acks: VecDeque::new(),
        }
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(thread::current().id());
        self.shared.drops.fetch_add(1, Ordering::Release);
    }
}
impl ControlDriver for Fake {
    fn probe(&mut self) -> Result<(u32, u32), String> {
        self.shared.call(Phase::Probe);
        Ok((48000, 64))
    }
    fn activate(&mut self, tag: AudioTag, plan: RenderPlan, gate: AudioGate) -> Result<(), String> {
        assert!(self.plan.is_none(), "second client without completed close");
        let active = self.shared.active.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.max_active.fetch_max(active, Ordering::AcqRel);
        self.shared.gates.lock().unwrap().push(gate);
        self.plan = Some(plan);
        self.shared
            .actual_revision
            .store(tag.revision.0, Ordering::Release);
        self.shared.call(Phase::Activate);
        Ok(())
    }
    fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan> {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(thread::current().id());
        if !self.shared.publish_allowed.load(Ordering::Acquire) {
            return Err(plan);
        }
        self.shared
            .publications
            .lock()
            .unwrap()
            .push(plan.revision().0);
        self.plan = Some(plan);
        Ok(())
    }
    fn transport(
        &mut self,
        id: u64,
        tag: AudioTag,
        operation: TransportOperation,
    ) -> Result<(), String> {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(thread::current().id());
        self.acks.push_back(TransportAck {
            id,
            tag,
            operation,
            result: self.shared.reject_ack.lock().unwrap().map_or(Ok(()), Err),
        });
        self.shared.transports.fetch_add(1, Ordering::Release);
        Ok(())
    }
    fn try_ack(&mut self) -> Option<TransportAck> {
        if self.shared.ack_allowed.load(Ordering::Acquire) {
            self.acks.pop_front()
        } else {
            None
        }
    }
    fn try_meters(&mut self) -> Option<MeterSnapshot> {
        self.shared.meters.lock().unwrap().pop_front()
    }
    fn status(&mut self) -> Option<AudioStatus> {
        self.shared.call(Phase::Status);
        Some(AudioStatus {
            recording_phase: None,
            playing: None,
            position: 32,
            peak: 0.25,
            xruns: 0,
            sequence_overflows: 0,
            effect_failures: 0,
            fault: false,
            shutdown: false,
            revision: self.shared.actual_revision.load(Ordering::Acquire),
            sample_rate: 48000,
            quantum: 64,
            outputs: self.shared.outputs.lock().unwrap().clone(),
        })
    }
    fn collect_retired(&mut self) {}
    fn close(&mut self) -> DriverClose {
        self.shared.call(Phase::Close);
        if self.shared.uncertain.load(Ordering::Acquire) {
            return DriverClose {
                quiescent: false,
                error: Some("unknown native cleanup".into()),
            };
        }
        if self.plan.take().is_some() {
            self.shared.active.fetch_sub(1, Ordering::AcqRel);
        }
        self.acks.clear();
        DriverClose::complete()
    }
}
fn tag(revision: u64) -> AudioTag {
    AudioTag {
        generation: 1,
        revision: ProjectRevision(revision),
        epoch: EngineEpoch(1),
        rate: 48000,
    }
}
fn plan(revision: u64) -> RenderPlan {
    RenderPlan::new(
        ProjectRevision(revision),
        EngineEpoch(1),
        48000,
        vec![PreparedClip {
            id: 91,
            track_id: 2,
            start_frame: 0,
            source_offset: 0,
            length_frames: 64,
            fade_in_frames: 0,
            fade_out_frames: 0,
            power_in: false,
            power_out: false,
            gain: 1.,
            pan: 0.,
            muted: false,
            reverse: false,
            samples: vec![[0.125, 0.25]; 64].into(),
        }],
    )
    .unwrap()
}
fn until(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < WAIT, "test dependency did not finish");
        thread::sleep(Duration::from_millis(1));
    }
}
fn spawn(shared: &Arc<Shared>) -> AudioControl {
    let start = Instant::now();
    loop {
        let shared = Arc::clone(shared);
        match AudioControl::spawn_with(move || Fake::new(shared)) {
            Ok(control) => return control,
            Err(_) => {
                assert!(start.elapsed() < WAIT, "previous owner lease not released");
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}
fn reply(control: &mut AudioControl) -> AudioReply {
    let mut found = None;
    until(|| {
        found = control.try_recv();
        found.is_some()
    });
    found.unwrap()
}
fn activate(control: &mut AudioControl, revision: u64) {
    control.set_desired_tag(tag(revision));
    let id = control.try_activate(tag(revision), plan(revision)).unwrap();
    let r = reply(control);
    assert_eq!(r.id, id);
    assert!(matches!(r.outcome, AudioOutcome::Started));
}
fn stop(control: AudioControl, shared: &Shared) {
    drop(control);
    until(|| shared.drops.load(Ordering::Acquire) == 1);
    shared.assert_owner();
}
fn rejected_second_owner(shared: &Arc<Shared>) {
    let clone = Arc::clone(shared);
    assert!(AudioControl::spawn_with(move || Fake::new(clone)).is_err());
}
#[test]
fn blocked_probe_preserves_eight_credits_and_same_tag_close_cancels_old_requests() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    shared.block(Phase::Probe);
    let mut control = spawn(&shared);
    control.set_desired_tag(tag(1));
    let first = control.try_probe(tag(1)).unwrap();
    shared.wait_entered(Phase::Probe, 1);
    let activation = control.try_activate(tag(1), plan(1)).unwrap();
    for _ in 0..6 {
        control
            .try_transport(tag(1), TransportOperation::Stop)
            .unwrap();
    }
    let start = Instant::now();
    let (returned, error) = control.try_activate(tag(1), plan(1)).unwrap_err();
    assert!(error.contains("pleine"));
    assert_eq!(returned.revision(), ProjectRevision(1));
    let mut engine = AudioEngine::new(returned);
    engine.play(true);
    let (mut l, mut r) = ([0.; 8], [0.; 8]);
    engine.process(&mut l, &mut r);
    assert_eq!(l, [0.125; 8]);
    assert_eq!(r, [0.25; 8]);
    assert!(control.cached_status().is_none());
    control.request_close();
    control.set_desired_tag(tag(1));
    rejected_second_owner(&shared);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "GUI waited for blocked probe"
    );
    shared.release(Phase::Probe);
    let mut ids = Vec::new();
    for _ in 0..8 {
        let r = reply(&mut control);
        ids.push(r.id);
        assert!(matches!(r.outcome, AudioOutcome::Superseded));
    }
    assert!(ids.contains(&first) && ids.contains(&activation));
    assert_eq!(
        shared.entered[Phase::Activate as usize].load(Ordering::Acquire),
        0
    );
    activate(&mut control, 1);
    assert_eq!(shared.max_active.load(Ordering::Acquire), 1);
    stop(control, &shared);
}
#[test]
fn stale_activation_is_gated_and_closed_before_next_revision_activates() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    shared.block(Phase::Activate);
    let mut control = spawn(&shared);
    control.set_desired_tag(tag(1));
    let old = control.try_activate(tag(1), plan(1)).unwrap();
    shared.wait_entered(Phase::Activate, 1);
    assert!(!shared.gates.lock().unwrap()[0].permits(tag(1)));
    control.set_desired_tag(tag(2));
    let new = control.try_activate(tag(2), plan(2)).unwrap();
    rejected_second_owner(&shared);
    shared.release(Phase::Activate);
    let r = reply(&mut control);
    assert_eq!(r.id, old);
    assert!(matches!(r.outcome, AudioOutcome::Superseded));
    let r = reply(&mut control);
    assert_eq!(r.id, new);
    assert!(matches!(r.outcome, AudioOutcome::Started));
    assert_eq!(shared.max_active.load(Ordering::Acquire), 1);
    assert!(shared.entered[Phase::Close as usize].load(Ordering::Acquire) >= 1);
    assert!(!shared.gates.lock().unwrap()[0].permits(tag(1)));
    assert!(shared.gates.lock().unwrap()[1].permits(tag(2)));
    stop(control, &shared);
}
#[test]
fn blocked_status_does_not_block_cache_close_drop_or_spawn_guard() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    shared.block(Phase::Status);
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    shared.wait_entered(Phase::Status, 1);
    let gate = shared.gates.lock().unwrap()[0].clone();
    assert!(gate.permits(tag(1)));
    let start = Instant::now();
    for _ in 0..100 {
        let _ = control.cached_status();
    }
    control
        .try_transport(tag(1), TransportOperation::Stop)
        .unwrap();
    control.request_close();
    assert!(!gate.permits(tag(1)));
    drop(control);
    rejected_second_owner(&shared);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "GUI waited for native status"
    );
    assert_eq!(shared.drops.load(Ordering::Acquire), 0);
    shared.release(Phase::Status);
    until(|| shared.drops.load(Ordering::Acquire) == 1);
    shared.assert_owner();
}
#[test]
fn blocked_close_is_single_use_and_service_reopens_only_after_quiescence() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    shared.block(Phase::Close);
    control.request_close();
    shared.wait_entered(Phase::Close, 1);
    control.set_desired_tag(tag(1));
    let id = control.try_activate(tag(1), plan(1)).unwrap();
    assert!(!shared.gates.lock().unwrap()[0].permits(tag(1)));
    let _ = control.cached_status();
    rejected_second_owner(&shared);
    assert_eq!(
        shared.entered[Phase::Activate as usize].load(Ordering::Acquire),
        1
    );
    shared.release(Phase::Close);
    let r = reply(&mut control);
    assert_eq!(r.id, id);
    assert!(matches!(r.outcome, AudioOutcome::Started));
    assert_eq!(shared.max_active.load(Ordering::Acquire), 1);
    stop(control, &shared);
}
#[test]
fn deferred_publication_replaces_only_pending_plan_and_cache_reports_adopted_revision() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    shared.publish_allowed.store(false, Ordering::Release);
    control.set_desired_tag(tag(3));
    let old = control.try_publish(tag(3), plan(3)).unwrap();
    thread::sleep(Duration::from_millis(25));
    control.set_desired_tag(tag(4));
    let new = control.try_publish(tag(4), plan(4)).unwrap();
    let stale = control.try_publish(tag(2), plan(2)).unwrap();
    let a = reply(&mut control);
    let b = reply(&mut control);
    assert!(matches!(a.outcome, AudioOutcome::Superseded));
    assert!(matches!(b.outcome, AudioOutcome::Superseded));
    assert!([a.id, b.id].contains(&old) && [a.id, b.id].contains(&stale));
    shared.publish_allowed.store(true, Ordering::Release);
    let r = reply(&mut control);
    assert_eq!(r.id, new);
    assert!(matches!(r.outcome, AudioOutcome::PublicationQueued));
    until(|| control.cached_status().is_some());
    let cached = control.cached_status().unwrap();
    assert_eq!(cached.status.revision, 1);
    assert_eq!(cached.tag.revision, ProjectRevision(1));
    shared.actual_revision.store(4, Ordering::Release);
    until(|| {
        control
            .cached_status()
            .is_some_and(|c| c.tag.revision == ProjectRevision(4))
    });
    assert_eq!(*shared.publications.lock().unwrap(), vec![4]);
    stop(control, &shared);
}
#[test]
fn transport_needs_actual_ack_and_waiting_ack_holds_all_eight_credits() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    let mut ids = Vec::new();
    for _ in 0..AUDIO_CONTROL_CAPACITY {
        ids.push(
            control
                .try_transport(tag(1), TransportOperation::Play(true))
                .unwrap(),
        );
    }
    until(|| shared.transports.load(Ordering::Acquire) == 8);
    assert!(control.try_recv().is_none());
    assert!(
        control
            .try_transport(tag(1), TransportOperation::Stop)
            .unwrap_err()
            .contains("pleine")
    );
    shared.ack_allowed.store(true, Ordering::Release);
    for _ in 0..8 {
        let r = reply(&mut control);
        assert!(ids.contains(&r.id));
        assert!(matches!(
            r.outcome,
            AudioOutcome::TransportApplied(TransportOperation::Play(true))
        ));
    }
    *shared.reject_ack.lock().unwrap() = Some(TransportRejection::WrongRevision);
    control
        .try_transport(tag(1), TransportOperation::Seek(128))
        .unwrap();
    assert!(matches!(
        reply(&mut control).outcome,
        AudioOutcome::Failed(_)
    ));
    shared.ack_allowed.store(false, Ordering::Release);
    control
        .try_transport(tag(1), TransportOperation::Stop)
        .unwrap();
    until(|| shared.transports.load(Ordering::Acquire) == 10);
    control.request_close();
    assert!(matches!(
        reply(&mut control).outcome,
        AudioOutcome::Superseded
    ));
    stop(control, &shared);
}
#[test]
fn an_applied_transport_receipt_survives_a_later_content_revision() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    let id = control
        .try_transport(tag(1), TransportOperation::Play(false))
        .unwrap();
    // The fake has produced a successful ACK but holds its delivery, reproducing
    // a GUI edit between actual application and collection by the native owner.
    until(|| shared.transports.load(Ordering::Acquire) == 1);
    control.set_desired_tag(tag(2));
    shared.ack_allowed.store(true, Ordering::Release);
    let receipt = reply(&mut control);
    assert_eq!(receipt.id, id);
    assert_eq!(receipt.tag, tag(1));
    assert!(matches!(
        receipt.outcome,
        AudioOutcome::TransportApplied(TransportOperation::Play(false))
    ));
    stop(control, &shared);
}
#[test]
fn rapid_close_and_reactivation_clean_up_before_requests_and_invalidate_previous_cache() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    until(|| control.cached_status().is_some());
    for revision in 2..34 {
        // Exercise close while the owner's receiver can already be waiting.
        std::thread::sleep(Duration::from_millis(1));
        control.request_close();
        control.set_desired_tag(tag(revision));
        let id = control.try_activate(tag(revision), plan(revision)).unwrap();
        let started = reply(&mut control);
        assert_eq!(started.id, id);
        assert!(
            matches!(started.outcome, AudioOutcome::Started),
            "{started:?}"
        );
        if let Some(cached) = control.cached_status() {
            assert_eq!(cached.tag.revision, ProjectRevision(revision));
            assert!(!cached.status.shutdown);
            assert!(!cached.status.fault);
        }
    }
    assert_eq!(shared.max_active.load(Ordering::Acquire), 1);
    stop(control, &shared);
}

#[test]
fn meters_merge_between_reads_and_reject_stale_revisions_epochs_and_close_cycles() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    assert!(control.take_meters().is_none());
    activate(&mut control, 1);
    assert!(control.take_meters().is_none());
    let window = |revision, frame, peak| {
        let mut snapshot = MeterSnapshot::empty(plan(revision).playback_scope());
        snapshot.engine_frame = EngineFrame(frame);
        snapshot.master = peak;
        snapshot.tracks[0] = Some(TrackMeter {
            track: u64::MAX,
            peak: [peak[1], peak[0]],
        });
        snapshot
    };
    let read = |control: &AudioControl| {
        let mut reading = None;
        until(|| {
            reading = control.take_meters();
            reading.is_some()
        });
        reading.unwrap().snapshot
    };
    let send = |windows: &[MeterSnapshot]| {
        shared.meters.lock().unwrap().extend(windows);
        until(|| shared.meters.lock().unwrap().is_empty());
    };

    // Hold off consuming long enough for more than one owner pass.
    send(&[window(1, 64, [2.0, 0.1]), window(1, 1664, [0.2, 0.8])]);
    send(&[window(1, 3264, [0.0; 2])]);
    let merged = read(&control);
    assert_eq!(merged.engine_frame, EngineFrame(3264));
    assert_eq!(merged.master, [2.0, 0.8]);
    assert_eq!(merged.tracks[0].unwrap().peak, [0.8, 2.0]);
    assert!(control.take_meters().is_none());
    send(&[window(1, 3264, [4.0; 2]), window(1, 4864, [0.0; 2])]);
    assert_eq!(read(&control).master, [0.0; 2]);

    send(&[window(1, 6464, [3.0; 2])]);
    control.set_desired_tag(tag(2));
    assert!(control.take_meters().is_none());
    control.try_publish(tag(2), plan(2)).unwrap();
    assert!(matches!(
        reply(&mut control).outcome,
        AudioOutcome::PublicationQueued
    ));
    let mut old_epoch = window(2, 8064, [7.0; 2]);
    old_epoch.scope.epoch = EngineEpoch(9);
    send(&[
        old_epoch,
        window(1, 9664, [6.0; 2]),
        window(2, 11264, [f32::NAN; 2]),
        window(2, 12864, [0.25, 0.125]),
    ]);
    assert_eq!(read(&control).master, [0.25, 0.125]);

    send(&[window(2, 14464, [4.0; 2])]);
    control.request_close();
    assert!(control.take_meters().is_none());
    activate(&mut control, 2);
    assert!(control.take_meters().is_none());
    send(&[window(2, 32, [0.5; 2])]);
    assert_eq!(read(&control).master, [0.5; 2]);
    stop(control, &shared);
}
#[test]
fn unconsumed_replies_hold_credits_and_probe_revision_is_independent() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    control.set_desired_tag(tag(7));
    for _ in 0..8 {
        control.try_probe(tag(1)).unwrap();
    }
    shared.wait_entered(Phase::Probe, 8);
    assert!(control.try_probe(tag(7)).unwrap_err().contains("pleine"));
    assert!(matches!(
        reply(&mut control).outcome,
        AudioOutcome::Probed {
            sample_rate: 48000,
            quantum: 64
        }
    ));
    control.try_probe(tag(7)).unwrap();
    for _ in 0..8 {
        assert!(matches!(
            reply(&mut control).outcome,
            AudioOutcome::Probed { .. }
        ));
    }
    stop(control, &shared);
}
#[test]
fn status_cache_clones_are_bounded_and_have_real_observation_time() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    *shared.outputs.lock().unwrap() = vec!["é".repeat(512); 100];
    let mut control = spawn(&shared);
    activate(&mut control, 1);
    until(|| control.cached_status().is_some());
    let cached = control.cached_status().unwrap();
    assert_eq!(cached.status.outputs.len(), 64);
    assert!(cached.status.outputs.iter().all(|s| s.len() <= 256));
    assert!(cached.status.outputs[63].contains("tronqués"));
    assert!(cached.observed_at.elapsed() < WAIT);
    stop(control, &shared);
}
#[test]
fn uncertain_cleanup_retains_owner_lease_until_process_exit() {
    const CHILD: &str = "STUDIO_CONTROL_UNCERTAIN_FIXTURE";
    if std::env::var_os(CHILD).is_some() {
        let shared = Shared::new();
        let mut control = spawn(&shared);
        activate(&mut control, 1);
        shared.uncertain.store(true, Ordering::Release);
        control.request_close();
        shared.wait_entered(Phase::Close, 1);
        rejected_second_owner(&shared);
        control.set_desired_tag(tag(2));
        control.try_activate(tag(2), plan(2)).unwrap();
        assert!(matches!(
            reply(&mut control).outcome,
            AudioOutcome::Failed(_)
        ));
        drop(control);
        thread::sleep(Duration::from_millis(25));
        assert_eq!(shared.drops.load(Ordering::Acquire), 0);
        rejected_second_owner(&shared);
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "uncertain_cleanup_retains_owner_lease_until_process_exit",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > WAIT {
            child.kill().unwrap();
            let _ = child.wait();
            panic!("child process could not exit with detached quarantined owner");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn capture_admission_preserves_endpoint_and_unsupported_driver_terminates_writer() {
    use studio_audio_engine::capture_pair;
    use studio_platform_linux::InputSelection;
    use studio_realtime_contracts::{CaptureChannels, CaptureEndReason, CaptureId, CaptureSpec};
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let mut control = spawn(&shared);
    let spec = CaptureSpec {
        loop_range: None,
        id: CaptureId(1),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
        track: 2,
        channels: CaptureChannels::Stereo,
    };
    let selection = InputSelection {
        left: "fixture:capture_L".into(),
        right: Some("fixture:capture_R".into()),
    };
    let (endpoint, mut reader, capture) = capture_pair(spec, 2).unwrap();
    let (endpoint, _) = control
        .try_begin_capture(tag(1), endpoint, selection.clone())
        .err()
        .unwrap();
    assert!(!capture.ended());
    assert!(reader.try_terminal().is_none());
    control.set_desired_tag(tag(1));
    control.try_activate(tag(1), plan(1)).unwrap();
    assert!(matches!(reply(&mut control).outcome, AudioOutcome::Started));
    control.try_discover_inputs(tag(1)).unwrap();
    assert!(matches!(
        reply(&mut control).outcome,
        AudioOutcome::Failed(_)
    ));
    assert!(
        control
            .try_begin_capture(tag(1), endpoint, selection)
            .is_ok()
    );
    assert!(matches!(
        reply(&mut control).outcome,
        AudioOutcome::Failed(_)
    ));
    until(|| capture.ended());
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::BackendLost
    );
    drop(control);
    until(|| shared.drops.load(Ordering::Acquire) == 1);
}
