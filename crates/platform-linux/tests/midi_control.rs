#![cfg(feature = "midi-input")]
//! Controlled !Send native port, distinct from real ALSA hardware validation.
use std::{
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};
use studio_audio_engine::{LiveInputReceiver, LiveSafety, live_input_pair};
use studio_platform_linux::{
    AudioTag, MidiControl, MidiDriver, MidiEvent, MidiPhase, MidiPort, MidiPortId, MidiReadError,
};
use studio_realtime_contracts::{
    EngineEpoch, LiveFault, LiveMessage, LivePacket, LiveTarget, ProjectRevision,
};

static SERIAL: Mutex<()> = Mutex::new(());
const PORT: MidiPortId = MidiPortId {
    client: 24,
    port: 3,
};
const TARGET: LiveTarget = LiveTarget {
    track: 10,
    device: 11,
};
fn tag() -> AudioTag {
    AudioTag {
        generation: 9,
        revision: ProjectRevision(4),
        epoch: EngineEpoch(2),
        rate: 48_000,
    }
}
fn until(mut condition: impl FnMut() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "controlled MIDI condition timed out"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
struct Shared {
    blocked: [AtomicBool; 6],
    waiting: [AtomicBool; 6],
    entered: [AtomicUsize; 6],
    block_from: [AtomicUsize; 6],
    lock: Mutex<()>,
    wake: Condvar,
    owner: Mutex<Option<ThreadId>>,
    calls: Mutex<Vec<ThreadId>>,
    queue: Mutex<VecDeque<Result<Option<MidiEvent>, MidiReadError>>>,
    connected: AtomicBool,
    dropped: AtomicUsize,
    close_error: AtomicBool,
    discovery_error: AtomicBool,
    ports: Mutex<Vec<MidiPort>>,
}
impl Shared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            blocked: std::array::from_fn(|_| AtomicBool::new(false)),
            waiting: std::array::from_fn(|_| AtomicBool::new(false)),
            entered: std::array::from_fn(|_| AtomicUsize::new(0)),
            block_from: std::array::from_fn(|_| AtomicUsize::new(0)),
            lock: Mutex::new(()),
            wake: Condvar::new(),
            owner: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            queue: Mutex::new(VecDeque::new()),
            connected: AtomicBool::new(true),
            dropped: AtomicUsize::new(0),
            close_error: AtomicBool::new(false),
            discovery_error: AtomicBool::new(false),
            ports: Mutex::new(vec![MidiPort {
                id: PORT,
                name: "Controller local".into(),
            }]),
        })
    }
    fn call(&self, phase: usize) {
        self.calls.lock().unwrap().push(thread::current().id());
        let call = self.entered[phase].fetch_add(1, Ordering::AcqRel) + 1;
        let mut lock = self.lock.lock().unwrap();
        while self.blocked[phase].load(Ordering::Acquire)
            && call >= self.block_from[phase].load(Ordering::Acquire)
        {
            self.waiting[phase].store(true, Ordering::Release);
            lock = self.wake.wait(lock).unwrap()
        }
        self.waiting[phase].store(false, Ordering::Release);
    }
    fn release_phase(&self, phase: usize) {
        let _lock = self.lock.lock().unwrap();
        self.blocked[phase].store(false, Ordering::Release);
        self.wake.notify_all();
    }
    fn release_all(&self) {
        let _lock = self.lock.lock().unwrap();
        for blocked in &self.blocked {
            blocked.store(false, Ordering::Release)
        }
        self.wake.notify_all();
    }
    fn push(&self, event: MidiEvent) {
        self.queue.lock().unwrap().push_back(Ok(Some(event)))
    }
    fn owner_only(&self) {
        let owner = self.owner.lock().unwrap().unwrap();
        assert_ne!(owner, thread::current().id());
        assert!(self.calls.lock().unwrap().iter().all(|&id| id == owner));
    }
}
struct Fake {
    shared: Arc<Shared>,
    _not_send: Rc<()>,
}
impl Fake {
    fn new(shared: Arc<Shared>) -> Self {
        *shared.owner.lock().unwrap() = Some(thread::current().id());
        Self {
            shared,
            _not_send: Rc::new(()),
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
        self.shared.dropped.fetch_add(1, Ordering::Release);
    }
}
impl MidiDriver for Fake {
    fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
        self.shared.call(0);
        if self.shared.discovery_error.load(Ordering::Acquire) {
            return Err("controlled discovery failure".into());
        }
        Ok(self.shared.ports.lock().unwrap().clone())
    }
    fn subscribe(&mut self, port: MidiPortId) -> Result<(), String> {
        assert_eq!(port, PORT);
        self.shared.call(1);
        Ok(())
    }
    fn unsubscribe(&mut self) -> Result<(), String> {
        self.shared.call(4);
        Ok(())
    }
    fn discard_input(&mut self) -> Result<(), String> {
        self.shared.queue.lock().unwrap().clear();
        Ok(())
    }
    fn source_connected(&mut self, _: MidiPortId) -> Result<bool, String> {
        self.shared.call(3);
        Ok(self.shared.connected.load(Ordering::Acquire))
    }
    fn read(&mut self) -> Result<Option<MidiEvent>, MidiReadError> {
        self.shared.call(2);
        self.shared
            .queue
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(None))
    }
    fn close(&mut self) -> Result<(), String> {
        self.shared.call(5);
        if self.shared.close_error.load(Ordering::Acquire) {
            Err("close consumed with error".into())
        } else {
            Ok(())
        }
    }
}
struct Rig {
    midi: Option<MidiControl>,
    shared: Arc<Shared>,
    input: LiveInputReceiver,
    safety: LiveSafety,
}
impl Rig {
    fn new() -> Self {
        let shared = Shared::new();
        let mut service = None;
        until(|| {
            let shared = shared.clone();
            service = MidiControl::spawn_with(move || Fake::new(shared)).ok();
            service.is_some()
        });
        let midi = service.unwrap();
        let connector = midi.connector();
        let safety = connector.safety().clone();
        let (sender, input) =
            live_input_pair(safety.clone(), tag().generation, tag().epoch, tag().rate);
        connector
            .replace_input(tag(), sender)
            .map_err(|(_, error)| error)
            .unwrap();
        Self {
            midi: Some(midi),
            shared,
            input,
            safety,
        }
    }
    fn service(&mut self) -> &mut MidiControl {
        self.midi.as_mut().unwrap()
    }
    fn packet(&mut self) -> LivePacket {
        let mut packet = None;
        until(|| {
            packet = self.input.try_pop();
            packet.is_some()
        });
        packet.unwrap()
    }
    fn begin(&mut self) -> LivePacket {
        self.service().activate(PORT, TARGET, tag()).unwrap();
        let packet = self.packet();
        assert!(matches!(packet.message, LiveMessage::Activate));
        packet
    }
    fn activate(&mut self) -> u64 {
        let packet = self.begin();
        assert!(
            self.safety
                .acknowledge(packet.route.stream, packet.cut_serial)
        );
        let mut reply = None;
        until(|| {
            reply = self.service().poll();
            reply.is_some()
        });
        let reply = reply.unwrap();
        assert_eq!(reply.stream, packet.route.stream);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        reply.stream
    }
}
impl Drop for Rig {
    fn drop(&mut self) {
        self.shared.release_all();
        drop(self.midi.take());
        if !thread::panicking() {
            until(|| self.shared.dropped.load(Ordering::Acquire) == 1);
            self.shared.owner_only();
        }
    }
}
fn on(channel: u8, key: u8, velocity: u8) -> MidiEvent {
    MidiEvent::NoteOn {
        source: PORT,
        channel,
        key,
        velocity,
    }
}
fn off(channel: u8, key: u8) -> MidiEvent {
    MidiEvent::NoteOff {
        source: PORT,
        channel,
        key,
    }
}

#[test]
fn discovery_receipt_waits_for_native_completion_including_errors_and_queued_requests() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.shared.blocked[0].store(true, Ordering::Release);
    let first = rig.service().refresh_ports_tagged().unwrap();
    until(|| rig.shared.waiting[0].load(Ordering::Acquire));
    let pending = rig.service().status().unwrap();
    assert_eq!(pending.discovery_sequence, 0);
    assert!(pending.call_started.is_some());
    let second = rig.service().refresh_ports_tagged().unwrap();
    assert!(second > first);
    assert_eq!(rig.service().status().unwrap().discovery_sequence, 0);
    rig.shared.release_phase(0);
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.discovery_sequence == second)
    });
    let completed = rig.service().status().unwrap();
    assert_eq!(completed.ports.len(), 1);
    assert!(completed.call_started.is_none());
    assert_eq!(rig.shared.entered[1].load(Ordering::Acquire), 0);
    assert_eq!(rig.shared.entered[2].load(Ordering::Acquire), 0);

    rig.shared.discovery_error.store(true, Ordering::Release);
    rig.shared.blocked[0].store(true, Ordering::Release);
    let third = rig.service().refresh_ports_tagged().unwrap();
    until(|| rig.shared.waiting[0].load(Ordering::Acquire));
    assert_eq!(rig.service().status().unwrap().discovery_sequence, second);
    rig.shared.release_phase(0);
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.discovery_sequence == third)
    });
    let failed = rig.service().status().unwrap();
    assert_eq!(failed.detail, "controlled discovery failure");
    assert!(failed.call_started.is_none());
    assert_eq!(rig.safety.active_stream(), 0);
}

#[test]
fn explicit_discovery_bounded_status_no_native_on_gui_and_ack_before_input() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.shared.ports.lock().unwrap().resize(
        300,
        MidiPort {
            id: PORT,
            name: "é".repeat(300),
        },
    );
    rig.service().refresh_ports().unwrap();
    until(|| rig.service().status().is_some_and(|s| s.ports.len() == 256));
    assert!(
        rig.service()
            .status()
            .unwrap()
            .ports
            .iter()
            .all(|p| p.name.len() <= 256)
    );
    let packet = rig.begin();
    thread::sleep(Duration::from_millis(20));
    assert_eq!(
        rig.shared.entered[2].load(Ordering::Acquire),
        0,
        "read before actual audio ACK"
    );
    assert!(rig.service().activate(PORT, TARGET, tag()).is_err());
    rig.shared.push(on(0, 60, 100));
    assert!(
        rig.safety
            .acknowledge(packet.route.stream, packet.cut_serial)
    );
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.phase == MidiPhase::Active)
    });
    // One activation includes the unread receipt, rather than losing responses.
    assert!(rig.service().activate(PORT, TARGET, tag()).is_err());
    assert!(rig.service().poll().unwrap().result.is_ok());
    assert!(matches!(
        rig.packet().message,
        LiveMessage::NoteOn { key: 60, .. }
    ));
    rig.shared.owner_only();
}

#[test]
fn equal_offset_unisons_fifo_by_source_channel_key_and_velocity_zero_release() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    let stream = rig.activate();
    for event in [
        on(0, 60, 100),
        on(0, 60, 101),
        on(1, 60, 102),
        on(0, 60, 0),
        off(1, 60),
        off(0, 60),
    ] {
        rig.shared.push(event)
    }
    let packets: Vec<_> = (0..6).map(|_| rig.packet()).collect();
    let mut ids = Vec::new();
    for packet in &packets {
        assert_eq!(packet.route.stream, stream);
        match packet.message {
            LiveMessage::NoteOn { id, .. } | LiveMessage::NoteOff { id } => ids.push(id.occurrence),
            _ => panic!("unexpected activation"),
        }
    }
    assert_eq!(ids, [1, 2, 3, 1, 3, 2]);
    // Content revision is not part of the live route, including release.
    assert_eq!(packets[3].route, packets[0].route);
}

#[test]
fn blocked_native_read_panic_disable_status_and_drop_return_without_second_owner() {
    let _serial = SERIAL.lock().unwrap();
    for blocked_call in [2, 0] {
        let mut rig = Rig::new();
        rig.activate();
        rig.shared.blocked[blocked_call].store(true, Ordering::Release);
        if blocked_call == 0 {
            rig.service().refresh_ports().unwrap();
        }
        until(|| rig.shared.waiting[blocked_call].load(Ordering::Acquire));
        let started = Instant::now();
        rig.service().panic();
        assert!(started.elapsed() < Duration::from_millis(100));
        assert_eq!(rig.safety.active_stream(), 0);
        let status = rig.service().status().unwrap();
        assert_eq!(status.fault, LiveFault::Panic);
        assert_eq!(status.phase, MidiPhase::Inhibited);
        assert!(status.detail.contains("Panic"));
        assert!(status.detail.contains("voix live coupées"));
        assert!(!status.detail.contains("Monitoring MIDI actif"));
        rig.service().disable();
        let status = rig.service().status().unwrap();
        assert_eq!(status.fault, LiveFault::Disabled);
        assert_eq!(status.phase, MidiPhase::Disabled);
        assert!(status.detail.contains("désactivée"));
        assert!(!status.detail.contains("Monitoring MIDI actif"));
        assert!(MidiControl::spawn().is_err());
        let started = Instant::now();
        drop(rig.midi.take());
        assert!(started.elapsed() < Duration::from_millis(100));
        assert!(
            MidiControl::spawn().is_err(),
            "old native call is still blocked"
        );
        rig.shared.release_all();
        until(|| rig.shared.dropped.load(Ordering::Acquire) == 1);
        rig.shared.owner_only();
    }
}

#[test]
fn completed_activation_receipt_is_superseded_after_panic_or_audio_replacement() {
    let _serial = SERIAL.lock().unwrap();
    for replacement in [false, true] {
        let mut rig = Rig::new();
        let packet = rig.begin();
        assert!(
            rig.safety
                .acknowledge(packet.route.stream, packet.cut_serial)
        );
        until(|| {
            rig.service()
                .status()
                .is_some_and(|s| s.phase == MidiPhase::Active)
        });
        if replacement {
            let connector = rig.service().connector();
            let new_tag = AudioTag {
                generation: 10,
                ..tag()
            };
            let (sender, input) =
                live_input_pair(connector.safety().clone(), 10, tag().epoch, tag().rate);
            connector
                .replace_input(new_tag, sender)
                .map_err(|(_, error)| error)
                .unwrap();
            rig.input = input;
        } else {
            rig.service().panic()
        }
        let reply = rig.service().poll().unwrap();
        assert_eq!(reply.stream, packet.route.stream);
        assert!(reply.result.is_err());
        assert_eq!(rig.safety.active_stream(), 0);
    }
}

#[test]
fn input_loss_eagain_disconnect_and_old_native_backlog_require_explicit_activation() {
    let _serial = SERIAL.lock().unwrap();
    for kind in 0..3 {
        let mut rig = Rig::new();
        rig.activate();
        thread::sleep(Duration::from_millis(30));
        assert_ne!(rig.safety.active_stream(), 0, "EAGAIN is not a loss");
        match kind {
            0 => rig
                .shared
                .queue
                .lock()
                .unwrap()
                .push_back(Err(MidiReadError::InputLost("ENOSPC FIFO lost".into()))),
            1 => rig.shared.connected.store(false, Ordering::Release),
            _ => rig.shared.push(MidiEvent::SourceLost(PORT)),
        }
        until(|| rig.safety.fault() == LiveFault::InputLost && rig.safety.active_stream() == 0);
        until(|| {
            rig.service()
                .status()
                .is_some_and(|s| s.phase == MidiPhase::Inhibited && s.call_started.is_none())
        });
        rig.shared.push(on(0, 72, 100)); // accumulated while inhibited, must not retrigger
        rig.shared.connected.store(true, Ordering::Release);
        let stream = rig.activate();
        thread::sleep(Duration::from_millis(20));
        assert!(rig.input.try_pop().is_none());
        rig.shared.push(on(0, 60, 100));
        assert_eq!(rig.packet().route.stream, stream);
    }
}

#[test]
fn malformed_notes_physical_capacity_and_queue_saturation_cut_before_lost_ends() {
    let _serial = SERIAL.lock().unwrap();
    for event in [
        on(16, 60, 100),
        on(0, 128, 100),
        on(0, 60, 128),
        MidiEvent::Malformed,
    ] {
        let mut rig = Rig::new();
        rig.activate();
        rig.shared.push(event);
        until(|| rig.safety.fault() == LiveFault::InvalidEvent && rig.safety.active_stream() == 0);
    }
    {
        let mut rig = Rig::new();
        rig.activate();
        for _ in 0..65 {
            rig.shared.push(on(0, 60, 100))
        }
        until(|| rig.safety.fault() == LiveFault::Saturated);
        assert_eq!(rig.safety.active_stream(), 0);
    }
    {
        let mut rig = Rig::new();
        rig.activate();
        for _ in 0..110 {
            rig.shared.push(on(0, 60, 100));
            rig.shared.push(off(0, 60))
        }
        until(|| rig.safety.fault() == LiveFault::Saturated);
        assert_eq!(rig.safety.active_stream(), 0);
    }
}

#[test]
fn controllers_unsupported_payloads_are_counted_and_stale_lifecycle_rejected() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.activate();
    for event in [
        MidiEvent::Controller,
        MidiEvent::Controller,
        MidiEvent::Ignored,
        off(0, 60),
    ] {
        rig.shared.push(event)
    }
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.ignored_controllers == 2 && s.ignored_events == 2)
    });
    assert!(rig.input.try_pop().is_none());
    let stale = AudioTag {
        generation: 99,
        ..tag()
    };
    rig.service().activate(PORT, TARGET, stale).unwrap();
    let mut reply = None;
    until(|| {
        reply = rig.service().poll();
        reply.is_some()
    });
    assert!(reply.unwrap().result.is_err());
    assert_eq!(rig.safety.active_stream(), 0);
}

#[test]
fn close_error_consumed_once_on_same_owner_and_blocked_discovery_admissions_bounded() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.shared.close_error.store(true, Ordering::Release);
    rig.shared.blocked[0].store(true, Ordering::Release);
    rig.service().refresh_ports().unwrap();
    until(|| rig.shared.entered[0].load(Ordering::Acquire) > 0);
    let admitted = (0..20)
        .filter(|_| rig.service().refresh_ports().is_ok())
        .count();
    assert!(admitted <= 8);
    assert!(
        rig.service()
            .status()
            .is_some_and(|s| s.phase == MidiPhase::Discovering)
    );
    assert!(MidiControl::spawn().is_err());
    rig.shared.release_all();
    drop(rig.midi.take());
    until(|| rig.shared.dropped.load(Ordering::Acquire) == 1);
    assert_eq!(rig.shared.entered[5].load(Ordering::Acquire), 1);
    rig.shared.owner_only();
}

#[test]
fn activation_ack_deadline_is_explicit_and_never_reads_native_notes() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.begin();
    let started = Instant::now();
    let mut reply = None;
    while reply.is_none() {
        reply = rig.service().poll();
        assert!(started.elapsed() < Duration::from_secs(7));
        thread::sleep(Duration::from_millis(2));
    }
    assert!(reply.unwrap().result.unwrap_err().contains("5s"));
    assert_eq!(rig.shared.entered[2].load(Ordering::Acquire), 0);
    assert_eq!(rig.safety.active_stream(), 0);
}

#[test]
fn retired_input_after_blocked_read_preserves_new_route_activation_and_ack() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    let old_stream = rig.activate();
    rig.shared.push(on(0, 60, 100));
    assert!(matches!(rig.packet().message, LiveMessage::NoteOn { .. }));
    rig.shared.blocked[2].store(true, Ordering::Release);
    until(|| rig.shared.waiting[2].load(Ordering::Acquire));
    // This old read result must not become an Off in B after the FFI returns.
    rig.shared.push(off(0, 60));
    let next_tag = AudioTag {
        generation: tag().generation + 1,
        epoch: EngineEpoch(tag().epoch.0 + 1),
        ..tag()
    };
    let connector = rig.service().connector();
    connector.invalidate_audio();
    let (sender, receiver) = live_input_pair(
        connector.safety().clone(),
        next_tag.generation,
        next_tag.epoch,
        next_tag.rate,
    );
    connector
        .replace_input(next_tag, sender)
        .map_err(|(_, e)| e)
        .unwrap();
    drop(std::mem::replace(&mut rig.input, receiver));
    let new_stream = rig.service().activate(PORT, TARGET, next_tag).unwrap();
    assert_ne!(new_stream, old_stream);
    let serial = rig.safety.serial();
    rig.shared.release_all();
    let mut packet = None;
    let mut premature_reply = None;
    until(|| {
        packet = rig.input.try_pop();
        premature_reply = rig.service().poll();
        packet.is_some() || premature_reply.is_some()
    });
    assert!(
        premature_reply.is_none(),
        "new route was rejected by old ingress cleanup: {premature_reply:?}"
    );
    let packet = packet.unwrap();
    assert!(matches!(packet.message, LiveMessage::Activate));
    assert_eq!(packet.route.stream, new_stream);
    assert_eq!(packet.route.session, next_tag.generation);
    assert_eq!(packet.cut_serial, serial);
    assert_eq!(
        rig.safety.serial(),
        serial,
        "retired A cannot cut B's serial"
    );
    assert!(rig.safety.acknowledge(new_stream, serial));
    let mut reply = None;
    until(|| {
        reply = rig.service().poll();
        reply.is_some()
    });
    let reply = reply.unwrap();
    assert_eq!(reply.stream, new_stream);
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    rig.shared.push(on(0, 60, 101));
    assert!(
        matches!(rig.packet().message, LiveMessage::NoteOn { id, .. } if id.stream == new_stream)
    );
    rig.shared.push(off(0, 60));
    assert!(matches!(rig.packet().message, LiveMessage::NoteOff { id } if id.stream == new_stream));
    assert_eq!(rig.safety.active_stream(), new_stream);
    rig.shared.owner_only();
}

#[test]
fn abandoned_current_input_still_cuts_and_inhibits_without_a_replacement() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.activate();
    rig.shared.blocked[2].store(true, Ordering::Release);
    until(|| rig.shared.waiting[2].load(Ordering::Acquire));
    let serial = rig.safety.serial();
    let (_unrelated_sender, unrelated_receiver) = live_input_pair(
        LiveSafety::default(),
        tag().generation,
        tag().epoch,
        tag().rate,
    );
    drop(std::mem::replace(&mut rig.input, unrelated_receiver));
    rig.shared.release_all();
    until(|| rig.safety.serial() > serial && rig.safety.active_stream() == 0);
    assert_eq!(rig.safety.fault(), LiveFault::InvalidRoute);
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.phase == MidiPhase::Inhibited)
    });
    rig.shared.owner_only();
}

#[test]
fn replacement_superseded_during_native_cleanup_never_cuts_latest_activation() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.activate();
    rig.shared.blocked[2].store(true, Ordering::Release);
    until(|| rig.shared.waiting[2].load(Ordering::Acquire));
    let baseline = rig.shared.entered[4].load(Ordering::Acquire);
    // Resume only the old read: its serial cleanup and A retirement run first.
    // The third unsubscribe is inside ReplaceB after its admission check.
    rig.shared.block_from[4].store(baseline + 3, Ordering::Release);
    rig.shared.blocked[4].store(true, Ordering::Release);
    let connector = rig.service().connector();
    let b = AudioTag {
        generation: 10,
        ..tag()
    };
    let (sender_b, receiver_b) = live_input_pair(rig.safety.clone(), b.generation, b.epoch, b.rate);
    connector
        .replace_input(b, sender_b)
        .map_err(|(_, e)| e)
        .unwrap();
    rig.shared.release_phase(2);
    until(|| rig.shared.waiting[4].load(Ordering::Acquire));
    let c = AudioTag {
        generation: 11,
        ..tag()
    };
    let (sender_c, receiver_c) = live_input_pair(rig.safety.clone(), c.generation, c.epoch, c.rate);
    connector
        .replace_input(c, sender_c)
        .map_err(|(_, e)| e)
        .unwrap();
    drop(std::mem::replace(&mut rig.input, receiver_c));
    let stream = rig.service().activate(PORT, TARGET, c).unwrap();
    let serial = rig.safety.serial();
    rig.shared.release_all();
    let mut packet = None;
    let mut error = None;
    until(|| {
        packet = rig.input.try_pop();
        error = rig.service().poll();
        packet.is_some() || error.is_some()
    });
    assert!(
        error.is_none(),
        "latest C rejected after obsolete B cleanup: {error:?}"
    );
    let packet = packet.unwrap();
    assert_eq!(packet.route.session, c.generation);
    assert_eq!(packet.route.stream, stream);
    assert_eq!(packet.cut_serial, serial);
    assert_eq!(rig.safety.serial(), serial);
    until(|| receiver_b.is_abandoned());
    assert!(rig.safety.acknowledge(stream, serial));
    let mut reply = None;
    until(|| {
        reply = rig.service().poll();
        reply.is_some()
    });
    assert!(reply.unwrap().result.is_ok());
    rig.shared.push(on(0, 60, 100));
    assert!(matches!(rig.packet().message, LiveMessage::NoteOn { id, .. } if id.stream == stream));
}

#[test]
fn initial_discovery_after_an_earlier_cut_uses_current_serial_and_panic_stays_immediate() {
    let _serial = SERIAL.lock().unwrap();
    let shared = Shared::new();
    let (entered, entered_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));
    let mut service = None;
    until(|| {
        let state = shared.clone();
        let entered = entered.clone();
        let release_rx = release_rx.clone();
        service = MidiControl::spawn_with(move || {
            let driver = Fake::new(state);
            entered.send(()).unwrap();
            release_rx.lock().unwrap().take().unwrap().recv().unwrap();
            driver
        })
        .ok();
        service.is_some()
    });
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let midi = service.unwrap();
    let safety = midi.connector().safety().clone();
    let (_unused_sender, input) = live_input_pair(
        LiveSafety::default(),
        tag().generation,
        tag().epoch,
        tag().rate,
    );
    let mut rig = Rig {
        midi: Some(midi),
        shared,
        input,
        safety,
    };
    // No audio endpoint is attached: metadata discovery remains opt-in and
    // independent of an earlier cut, even if startup was delayed.
    rig.service().disable();
    rig.shared.blocked[0].store(true, Ordering::Release);
    rig.service().refresh_ports().unwrap();
    release.send(()).unwrap();
    until(|| rig.shared.waiting[0].load(Ordering::Acquire));
    let status = rig.service().status().unwrap();
    assert_eq!(status.phase, MidiPhase::Discovering);
    assert!(status.call_started.is_some());
    assert_eq!(status.source, None);
    assert_eq!(status.target, None);
    rig.service().panic();
    let status = rig.service().status().unwrap();
    assert_eq!(status.phase, MidiPhase::Inhibited);
    assert_eq!(status.fault, LiveFault::Panic);
    assert!(
        status.call_started.is_some(),
        "panic must not claim discovery FFI completed"
    );
    assert_eq!(rig.safety.active_stream(), 0);
    rig.shared.release_all();
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.call_started.is_none())
    });
    assert_eq!(
        rig.shared.entered[1].load(Ordering::Acquire),
        0,
        "discovery never subscribes"
    );
}

fn cc(channel: u8, controller: u8, value: u8) -> MidiEvent {
    MidiEvent::ControlChange {
        source: PORT,
        channel,
        controller,
        value,
    }
}

#[test]
fn sustain_keeps_unisons_until_this_channels_pedal_is_released_and_publishes_all_cc() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    let stream = rig.activate();
    let start = Instant::now();
    for event in [
        cc(2, 64, 64),
        on(2, 60, 101),
        off(2, 60),
        on(2, 60, 70),
        on(3, 60, 127),
        cc(3, 64, 0),
        off(3, 60),
        cc(2, 74, 98),
        cc(2, 64, 63),
        off(2, 60),
    ] {
        rig.shared.push(event);
    }
    let ids = (0..6)
        .map(|_| match rig.packet().message {
            LiveMessage::NoteOn { id, .. } => (id.occurrence, true),
            LiveMessage::NoteOff { id } => (id.occurrence, false),
            _ => panic!("duplicate activation"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            (1, true),
            (2, true),
            (3, true),
            (3, false),
            (1, false),
            (2, false)
        ]
    );
    for expected in [(2, 64, 64), (3, 64, 0), (2, 74, 98), (2, 64, 63)] {
        let receipt = rig.service().take_cc().unwrap();
        assert_eq!(receipt.route.stream, stream);
        assert_eq!(receipt.route.target, TARGET);
        assert_eq!(receipt.source, PORT);
        assert!(receipt.observed_at >= start);
        assert_eq!(
            (receipt.channel, receipt.controller, receipt.value),
            expected
        );
    }
    assert!(rig.service().take_cc().is_none());
}

#[test]
fn selected_channel_filters_cc_and_notes_and_cuts_invalidate_old_cc_and_pedal() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    assert!(
        rig.service()
            .activate_channel(PORT, TARGET, tag(), Some(16))
            .is_err()
    );
    rig.service()
        .activate_channel(PORT, TARGET, tag(), Some(2))
        .unwrap();
    let packet = rig.packet();
    assert!(
        rig.safety
            .acknowledge(packet.route.stream, packet.cut_serial)
    );
    until(|| rig.service().poll().is_some_and(|p| p.result.is_ok()));
    for event in [
        cc(1, 74, 127),
        on(1, 60, 120),
        cc(2, 64, 100),
        on(2, 62, 90),
        off(2, 62),
    ] {
        rig.shared.push(event);
    }
    assert!(matches!(
        rig.packet().message,
        LiveMessage::NoteOn { key: 62, .. }
    ));
    until(|| {
        rig.service()
            .status()
            .is_some_and(|s| s.channel == Some(2) && s.controllers == 1 && s.ignored_events == 2)
    });
    assert!(rig.input.try_pop().is_none());
    rig.service().panic();
    assert!(rig.service().take_cc().is_none());
    rig.activate();
    rig.shared.push(on(2, 62, 90));
    rig.shared.push(off(2, 62));
    assert!(matches!(rig.packet().message, LiveMessage::NoteOn { .. }));
    assert!(matches!(rig.packet().message, LiveMessage::NoteOff { .. }));
}

#[test]
fn malformed_controller_or_full_receipts_cut_the_stream_before_losing_recorded_data() {
    let _serial = SERIAL.lock().unwrap();
    let mut rig = Rig::new();
    rig.activate();
    rig.shared.push(cc(1, 128, 127));
    until(|| rig.safety.fault() == LiveFault::InvalidEvent);
    rig.activate();
    for _ in 0..=studio_platform_linux::MIDI_CC_CAPACITY {
        rig.shared.push(cc(1, 7, 90));
    }
    until(|| rig.safety.fault() == LiveFault::Saturated);
    assert_eq!(rig.safety.active_stream(), 0);
    assert!(rig.service().take_cc().is_none());
}
