#![cfg(feature = "midi-input")]
use std::{
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{
    AudioEngine, PreparedController, PreparedInstrument, PreparedNote, ProgramKey, RenderPlan,
    SequenceMessage, engine_pair,
};
use studio_platform_linux::{
    MIDI_OUTPUT_CAPACITY, MidiOutputControl, MidiOutputDriver, MidiOutputMessage as Message,
    MidiOutputPhase, MidiPort, MidiPortId,
};
use studio_realtime_contracts::{
    AudioBlock, EngineEpoch, EventSlice, ProcessContext, ProcessStatus, ProjectRevision,
    RtNoteHandle, RtProcessor, TransportPosition,
};

const PORT: MidiPortId = MidiPortId {
    client: 48,
    port: 2,
};
const ON: Message = Message::On {
    key: 61,
    velocity: 111,
};
const OFF: Message = Message::Off { key: 61 };

#[derive(Default)]
struct State {
    writes: Mutex<Vec<(u8, Message)>>,
    connected: AtomicBool,
    block: AtomicBool,
    entered: AtomicBool,
    closed: AtomicBool,
    error: AtomicBool,
}
struct Device {
    state: Arc<State>,
    thread: thread::ThreadId,
    _not_send: Rc<()>,
}
impl Device {
    fn check(&self) {
        assert_eq!(self.thread, thread::current().id());
    }
}
impl MidiOutputDriver for Device {
    fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
        self.check();
        Ok(vec![MidiPort {
            id: PORT,
            name: "Test".into(),
        }])
    }
    fn subscribe(&mut self, port: MidiPortId) -> Result<(), String> {
        self.check();
        assert_eq!(port, PORT);
        assert!(!self.state.connected.swap(true, Ordering::AcqRel));
        Ok(())
    }
    fn connected(&mut self, port: MidiPortId) -> Result<bool, String> {
        self.check();
        assert_eq!(port, PORT);
        Ok(self.state.connected.load(Ordering::Acquire))
    }
    fn write(&mut self, channel: u8, message: Message) -> Result<(), String> {
        self.check();
        if self.state.block.load(Ordering::Acquire) {
            self.state.entered.store(true, Ordering::Release);
            while self.state.block.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        }
        self.state.writes.lock().unwrap().push((channel, message));
        if self.state.error.swap(false, Ordering::AcqRel) {
            Err("Échec du premier envoi".into())
        } else {
            Ok(())
        }
    }
    fn unsubscribe(&mut self) -> Result<(), String> {
        self.check();
        self.state.connected.store(false, Ordering::Release);
        Ok(())
    }
    fn close(&mut self) -> Result<(), String> {
        self.check();
        assert!(!self.state.connected.load(Ordering::Acquire));
        self.state.closed.store(true, Ordering::Release);
        Ok(())
    }
}
fn until(mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !f() {
        assert!(Instant::now() < deadline, "MIDI output timeout");
        thread::sleep(Duration::from_millis(1));
    }
}
fn discovered() -> (MidiOutputControl, Arc<State>) {
    let state = Arc::new(State::default());
    let owner = state.clone();
    let gui = thread::current().id();
    let mut control = MidiOutputControl::spawn_with(move || {
        assert_ne!(gui, thread::current().id());
        Device {
            state: owner,
            thread: thread::current().id(),
            _not_send: Rc::new(()),
        }
    })
    .unwrap();
    assert!(control.activate(PORT, 0).is_err());
    let sequence = control.refresh_ports_tagged().unwrap();
    until(|| {
        control
            .status()
            .is_some_and(|s| s.discovery_sequence == sequence)
    });
    assert!(!state.connected.load(Ordering::Acquire));
    assert!(control.send(ON).is_err());
    assert!(control.activate(PORT, 16).is_err());
    assert!(
        control
            .activate(
                MidiPortId {
                    client: 254,
                    port: 0
                },
                0
            )
            .is_err()
    );
    (control, state)
}
fn service() -> (MidiOutputControl, Arc<State>) {
    let (mut control, state) = discovered();
    control.activate(PORT, 15).unwrap();
    until(|| control.is_active());
    (control, state)
}
fn panic_bytes(channel: u8) -> [(u8, Message); 3] {
    [64, 123, 120].map(|controller| {
        (
            channel,
            Message::Controller {
                controller,
                value: 0,
            },
        )
    })
}

#[test]
fn explicit_destination_only_ordered_data_transport_cut_and_shutdown_release() {
    let (mut control, state) = service();
    assert!(
        control
            .send(Message::On {
                key: 128,
                velocity: 1
            })
            .is_err()
    );
    assert!(
        control
            .send(Message::On {
                key: 60,
                velocity: 0
            })
            .is_err()
    );
    assert!(
        control
            .send(Message::Controller {
                controller: 64,
                value: 128
            })
            .is_err()
    );
    let sustain = Message::Controller {
        controller: 64,
        value: 127,
    };
    for message in [ON, sustain, OFF, Message::Panic, ON] {
        control.send(message).unwrap();
    }
    until(|| control.status().is_some_and(|s| s.sent == 5));
    assert!(control.is_active());
    drop(control);
    until(|| state.closed.load(Ordering::Acquire));
    let mut expected = vec![(15, ON), (15, sustain), (15, OFF)];
    expected.extend(panic_bytes(15));
    expected.push((15, ON));
    expected.extend(panic_bytes(15));
    assert_eq!(*state.writes.lock().unwrap(), expected);
}
#[test]
fn reconnect_discards_old_notes_and_releases_old_channel_before_switching() {
    let (mut control, state) = service();
    state.block.store(true, Ordering::Release);
    control.send(ON).unwrap();
    until(|| state.entered.load(Ordering::Acquire));
    control.send(ON).unwrap();
    control.activate(PORT, 4).unwrap();
    assert!(!control.is_active());
    state.block.store(false, Ordering::Release);
    until(|| control.is_active());
    control.send(ON).unwrap();
    until(|| state.writes.lock().unwrap().len() == 5);
    control.disable();
    until(|| !state.connected.load(Ordering::Acquire));
    let mut expected = vec![(15, ON)];
    expected.extend(panic_bytes(15));
    expected.push((4, ON));
    expected.extend(panic_bytes(4));
    assert_eq!(*state.writes.lock().unwrap(), expected);
}
#[test]
fn release_credits_and_out_of_band_cut_survive_backpressure_without_gui_wait() {
    let (mut control, state) = service();
    state.block.store(true, Ordering::Release);
    control.send(ON).unwrap();
    until(|| state.entered.load(Ordering::Acquire));
    for _ in 0..MIDI_OUTPUT_CAPACITY - 64 {
        control.send(ON).unwrap();
    }
    for _ in 0..64 {
        control.send(OFF).unwrap();
    }
    assert!(control.send(OFF).is_err());
    assert!(!control.is_active());
    state.block.store(false, Ordering::Release);
    until(|| {
        control.status().is_some_and(|s| {
            s.phase == MidiOutputPhase::Inhibited && s.detail.contains("Saturation")
        })
    });
    let mut expected = vec![(15, ON)];
    expected.extend(panic_bytes(15));
    assert_eq!(*state.writes.lock().unwrap(), expected);
}
#[test]
fn lost_device_and_send_error_disarm_without_auto_reconnect() {
    for hardware_error in [true, false] {
        let (mut control, state) = service();
        if hardware_error {
            state.error.store(true, Ordering::Release);
            control.send(ON).unwrap();
        } else {
            state.connected.store(false, Ordering::Release);
        }
        until(|| {
            control
                .status()
                .is_some_and(|s| s.phase == MidiOutputPhase::Inhibited)
        });
        assert!(control.send(ON).is_err());
        let writes = state.writes.lock().unwrap();
        assert_eq!(&writes[writes.len() - 3..], &panic_bytes(15));
        assert!(!state.connected.load(Ordering::Acquire));
    }
}

// Only the sound generator and the native driver are inert. Scheduling,
// transport, publication and the actual non-RT output owner run normally.
struct Silent;
impl RtProcessor for Silent {
    fn process(
        &mut self,
        _: &ProcessContext,
        _: &mut AudioBlock<'_>,
        _: EventSlice<'_>,
    ) -> ProcessStatus {
        ProcessStatus::Ok
    }
}
const TRACK: u64 = 2;
fn cc(time: i64, value: u8) -> PreparedController {
    PreparedController {
        track: TRACK,
        source: 0,
        time,
        controller: 11,
        value,
    }
}
fn expression(value: u8) -> Message {
    Message::Controller {
        controller: 11,
        value,
    }
}
fn prepared(revision: u64, controls: Vec<PreparedController>) -> RenderPlan {
    let instrument = |track, key| PreparedInstrument {
        track_id: track,
        device_id: track + 10,
        program_key: ProgramKey::synth([1; 8]),
        gain: 1.0,
        pan: 0.0,
        muted: false,
        notes: vec![PreparedNote {
            id: RtNoteHandle {
                clip: track + 100,
                note: 1,
            },
            key,
            velocity: 111,
            gain: 1.0,
            start: 0,
            end: 480,
        }],
        processor: Box::new(Silent),
        end_frame: 4096,
    };
    RenderPlan::with_instruments(
        ProjectRevision(revision),
        EngineEpoch(1),
        48_000,
        vec![],
        vec![instrument(TRACK, 61), instrument(3, 73)],
    )
    .unwrap()
    .with_controllers(controls)
    .unwrap()
}
fn route(plan: &mut RenderPlan) -> (MidiOutputControl, Arc<State>) {
    let (mut control, state) = discovered();
    control.attach_stream(plan.sequence_port()).unwrap();
    control.activate_track(PORT, 7, TRACK).unwrap();
    until(|| control.is_active());
    (control, state)
}
fn render<const N: usize>(engine: &mut AudioEngine) {
    engine.process(&mut [0.; N], &mut [0.; N]);
    assert_eq!(engine.metrics().invalid_blocks, 0);
}

#[test]
fn sequencer_routes_one_track_and_channel_preserving_control_ties_and_releases() {
    let mut plan = prepared(
        1,
        vec![
            cc(480, 92),
            cc(0, 7),
            cc(0, 8),
            PreparedController {
                track: 3,
                ..cc(0, 99)
            },
        ],
    );
    let (mut control, state) = route(&mut plan);
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    render::<512>(&mut engine);
    until(|| control.status().is_some_and(|s| s.sent == 5));
    let mut expected = vec![
        (7, expression(7)),
        (7, expression(8)),
        (7, ON),
        (7, expression(92)),
        (7, OFF),
    ];
    assert_eq!(*state.writes.lock().unwrap(), expected);

    control.activate_track(PORT, 4, 3).unwrap();
    until(|| control.is_active());
    expected.extend(panic_bytes(7));
    engine.seek(TransportPosition(0));
    render::<512>(&mut engine);
    until(|| control.status().is_some_and(|s| s.sent == 8));
    expected.extend([
        (4, expression(99)),
        (
            4,
            Message::On {
                key: 73,
                velocity: 111,
            },
        ),
        (4, Message::Off { key: 73 }),
    ]);
    control.disable();
    until(|| !state.connected.load(Ordering::Acquire));
    expected.extend(panic_bytes(4));
    assert_eq!(*state.writes.lock().unwrap(), expected);
}

#[test]
fn intra_block_offsets_share_one_deadline_and_stop_invalidates_the_waiting_packet() {
    let mut plan = prepared(1, vec![cc(120, 55)]);
    let mut port = plan.sequence_port();
    port.select(TRACK);
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    render::<512>(&mut engine);
    let now = Instant::now();
    assert!(matches!(
        port.take_due(now).unwrap().unwrap().message,
        SequenceMessage::On { .. }
    ));
    assert_eq!(port.take_due(now), Err(Duration::from_micros(2500)));
    let later = now + Duration::from_millis(3);
    assert_eq!(port.take_due(later).unwrap().unwrap().frame, 120);
    assert_eq!(port.take_due(later), Err(Duration::from_millis(7)));
    engine.play(false);
    assert_eq!(
        port.take_due(later).unwrap().unwrap().message,
        SequenceMessage::Panic
    );
    assert_eq!(port.take_due(later), Ok(None));
}

#[test]
fn stop_while_driver_is_blocked_cuts_the_old_block_and_stays_connected() {
    let mut plan = prepared(1, vec![cc(5, 91)]);
    let (control, state) = route(&mut plan);
    let mut engine = AudioEngine::new(plan);
    state.block.store(true, Ordering::Release);
    engine.play(true);
    render::<512>(&mut engine);
    until(|| state.entered.load(Ordering::Acquire));
    engine.play(false);
    state.block.store(false, Ordering::Release);
    until(|| control.status().is_some_and(|s| s.sent >= 2));
    let mut expected = vec![(7, ON)];
    expected.extend(panic_bytes(7));
    assert_eq!(*state.writes.lock().unwrap(), expected);
    assert!(control.is_active());
    engine.seek(TransportPosition(0));
    engine.play(true);
    render::<1>(&mut engine);
    until(|| control.status().is_some_and(|s| s.sent == 3));
    expected.push((7, ON));
    assert_eq!(*state.writes.lock().unwrap(), expected);
}

#[test]
fn pending_revision_replaces_backlog_without_losing_the_first_block_or_held_note() {
    let mut first = prepared(1, vec![cc(5, 91)]);
    let (control, state) = route(&mut first);
    let (mut publisher, mut engine) = engine_pair(first);
    state.block.store(true, Ordering::Release);
    engine.play(true);
    render::<128>(&mut engine);
    until(|| state.entered.load(Ordering::Acquire));
    let mut second = prepared(2, vec![cc(128, 64)]);
    control.attach_stream(second.sequence_port()).unwrap();
    publisher.publish(second).unwrap();
    render::<128>(&mut engine);
    assert_eq!(engine.revision(), ProjectRevision(2));
    assert_eq!(publisher.collect_retired(), 1);
    state.block.store(false, Ordering::Release);
    until(|| state.writes.lock().unwrap().len() >= 6);
    let mut expected = vec![(7, ON)];
    expected.extend(panic_bytes(7));
    expected.extend([(7, expression(64)), (7, ON)]);
    assert_eq!(*state.writes.lock().unwrap(), expected);
    assert!(control.is_active());
}

#[test]
fn compatible_revision_restores_a_voice_due_to_finish_inside_its_first_block() {
    let (mut publisher, mut engine) = engine_pair(prepared(1, vec![]));
    engine.play(true);
    render::<384>(&mut engine);
    let mut second = prepared(2, vec![]);
    let mut port = second.sequence_port();
    port.select(TRACK);
    publisher.publish(second).unwrap();
    render::<128>(&mut engine);
    assert_eq!(engine.revision(), ProjectRevision(2));
    let events = std::iter::from_fn(|| port.take())
        .map(|packet| (packet.frame, packet.message))
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            (
                384,
                SequenceMessage::On {
                    key: 61,
                    velocity: 111
                }
            ),
            (480, SequenceMessage::Off { key: 61 }),
        ]
    );
}

#[test]
fn saturated_sequence_releases_and_can_be_explicitly_rearmed_without_a_new_plan() {
    let mut plan = prepared(1, (1..=1280).map(|i| cc(i, 11)).collect());
    let (mut control, state) = route(&mut plan);
    let mut engine = AudioEngine::new(plan);
    state.block.store(true, Ordering::Release);
    engine.play(true);
    render::<1>(&mut engine);
    until(|| state.entered.load(Ordering::Acquire));
    for _ in 0..5 {
        render::<256>(&mut engine);
    }
    state.block.store(false, Ordering::Release);
    until(|| {
        control
            .status()
            .is_some_and(|s| s.phase == MidiOutputPhase::Inhibited && s.detail.contains("saturé"))
    });
    assert!(!control.is_active());
    let mut expected = vec![(7, ON)];
    expected.extend(panic_bytes(7));
    assert_eq!(*state.writes.lock().unwrap(), expected);

    control.activate_track(PORT, 6, TRACK).unwrap();
    until(|| control.is_active());
    engine.seek(TransportPosition(0));
    render::<1>(&mut engine);
    until(|| state.writes.lock().unwrap().len() == 5);
    expected.push((6, ON));
    assert_eq!(*state.writes.lock().unwrap(), expected);
}
