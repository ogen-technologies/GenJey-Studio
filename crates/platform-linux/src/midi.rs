//! Explicit ALSA input monitoring. Native state is created, called and dropped
//! on one persistent non-RT owner; GUI methods only admit bounded messages.
mod native;
pub(crate) mod output;

use crate::AudioTag;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{LiveInputSender, LiveSafety};
use studio_realtime_contracts::{
    LiveFault, LiveMessage, LiveNoteHandle, LivePacket, LiveRoute, LiveTarget, MAX_LIVE_HELD_NOTES,
};

pub const MIDI_CONTROL_CAPACITY: usize = 8;
pub const MIDI_CC_CAPACITY: usize = 1024;
pub const MIDI_MAX_PORTS: usize = 256;
pub const MIDI_OPERATION_DEADLINE: Duration = Duration::from_secs(5);
static OWNER_ALIVE: AtomicBool = AtomicBool::new(false);
static NEXT_STREAM: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiPortId {
    pub client: u16,
    pub port: u16,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiPort {
    pub id: MidiPortId,
    pub name: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiPhase {
    Disabled,
    Discovering,
    Subscribing,
    AwaitingAck,
    Active,
    Inhibited,
    Closing,
    Closed,
}
#[derive(Clone, Debug)]
pub struct MidiStatus {
    pub ports: Vec<MidiPort>,
    pub source: Option<MidiPortId>,
    /// Zero-based channel, or all channels when absent.
    pub channel: Option<u8>,
    pub controllers: u64,
    pub target: Option<LiveTarget>,
    pub tag: Option<AudioTag>,
    pub stream: u64,
    pub phase: MidiPhase,
    pub fault: LiveFault,
    pub ignored_controllers: u64,
    pub ignored_events: u64,
    pub received: u64,
    /// Last discovery request completed by the native owner (success or error).
    pub discovery_sequence: u64,
    pub detail: String,
    pub observed_at: Instant,
    pub call_started: Option<Instant>,
    cut_serial: u64,
}
impl Default for MidiStatus {
    fn default() -> Self {
        Self {
            ports: Vec::new(),
            source: None,
            channel: None,
            controllers: 0,
            target: None,
            tag: None,
            stream: 0,
            phase: MidiPhase::Disabled,
            fault: LiveFault::Disabled,
            ignored_controllers: 0,
            ignored_events: 0,
            received: 0,
            discovery_sequence: 0,
            detail: "MIDI désactivé ; choisir explicitement une source et une piste".into(),
            observed_at: Instant::now(),
            call_started: None,
            cut_serial: 1,
        }
    }
}
#[derive(Debug)]
pub struct MidiReply {
    pub stream: u64,
    pub result: Result<(), String>,
}

/// Plain values converted by the official-header C shim. No native pointer or
/// variable payload crosses this port. NoteOn velocity zero is a NoteOff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiEvent {
    NoteOn {
        source: MidiPortId,
        channel: u8,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        source: MidiPortId,
        channel: u8,
        key: u8,
    },
    ControlChange {
        source: MidiPortId,
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// A legacy driver reported an unrecognized or opaque controller.
    Controller,
    Ignored,
    SourceLost(MidiPortId),
    Malformed,
}
/// One observed 7-bit control change, time-stamped outside the audio thread.
/// The receipt is invalidated on a cut or route change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiCc {
    pub route: LiveRoute,
    pub source: MidiPortId,
    pub channel: u8,
    pub controller: u8,
    pub value: u8,
    pub observed_at: Instant,
}
#[derive(Debug)]
pub enum MidiReadError {
    InputLost(String),
    Failed(String),
}
/// All methods, including factory, close and Drop, execute on the MIDI owner.
/// D deliberately has no Send bound; subscribe never implies playback/arming.
pub trait MidiDriver: 'static {
    fn discover(&mut self) -> Result<Vec<MidiPort>, String>;
    fn subscribe(&mut self, source: MidiPortId) -> Result<(), String>;
    fn unsubscribe(&mut self) -> Result<(), String>;
    fn discard_input(&mut self) -> Result<(), String>;
    fn source_connected(&mut self, source: MidiPortId) -> Result<bool, String>;
    fn read(&mut self) -> Result<Option<MidiEvent>, MidiReadError>;
    /// Consumes native state even when the return code is an error.
    fn close(&mut self) -> Result<(), String>;
}

struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        OWNER_ALIVE.store(false, Ordering::Release)
    }
}
struct ActivationCredit(Arc<AtomicBool>);
impl Drop for ActivationCredit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release)
    }
}
struct Completion {
    reply: MidiReply,
    serial: u64,
    _credit: ActivationCredit,
}
enum Operation {
    Refresh(u64),
    ReplaceInput(PendingInput),
    ClearInput(u64),
    Activate {
        port: MidiPortId,
        channel: Option<u8>,
        route: LiveRoute,
        serial: u64,
        credit: ActivationCredit,
    },
}

/// Pending producer is owned by the non-RT audio owner until accepted. Its
/// connection nonce is independent of note cuts and survives Full retries.
pub(crate) struct PendingInput {
    generation: u64,
    tag: AudioTag,
    sender: LiveInputSender,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputHandoffError {
    Full,
    Disconnected,
    Superseded,
}
impl InputHandoffError {
    fn message(self) -> &'static str {
        match self {
            Self::Full => "File MIDI pleine : raccord différé ; l'audio continue",
            Self::Disconnected => "Service MIDI arrêté : raccord MIDI retiré ; l'audio continue",
            Self::Superseded => {
                "Raccord MIDI périmé : producer retiré sans toucher au nouveau raccord"
            }
        }
    }
}
/// Transferable control endpoint. The old producer is retired by the MIDI
/// owner; JACK's old consumer is dropped by the audio owner after quiescence.
#[derive(Clone)]
pub struct MidiConnector {
    requests: SyncSender<Operation>,
    safety: LiveSafety,
    generation: Arc<AtomicU64>,
    cached: Arc<Mutex<MidiStatus>>,
}
impl MidiConnector {
    pub fn safety(&self) -> &LiveSafety {
        &self.safety
    }
    fn reserve_generation(&self) -> Option<u64> {
        self.generation
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_add(1))
            .ok()
            .map(|n| n + 1)
    }
    pub(crate) fn prepare_input(
        &self,
        tag: AudioTag,
        sender: LiveInputSender,
    ) -> Result<PendingInput, (LiveInputSender, String)> {
        let Some(generation) = self.reserve_generation() else {
            self.safety.cut(LiveFault::InvalidRoute);
            self.diagnostic("Générations de raccord MIDI épuisées ; l'audio continue");
            return Err((sender, "Générations de raccord MIDI épuisées".into()));
        };
        self.safety.cut(LiveFault::InvalidRoute);
        Ok(PendingInput {
            generation,
            tag,
            sender,
        })
    }
    pub(crate) fn try_connect(
        &self,
        pending: PendingInput,
    ) -> Result<(), (PendingInput, InputHandoffError)> {
        if pending.generation != self.generation.load(Ordering::SeqCst) {
            return Err((pending, InputHandoffError::Superseded));
        }
        let result = match self.requests.try_send(Operation::ReplaceInput(pending)) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(Operation::ReplaceInput(pending))) => {
                Err((pending, InputHandoffError::Full))
            }
            Err(TrySendError::Disconnected(Operation::ReplaceInput(pending))) => {
                Err((pending, InputHandoffError::Disconnected))
            }
            _ => unreachable!("replace input returns its own message"),
        };
        if let Err((_, error)) = &result {
            self.diagnostic(error.message())
        }
        result
    }
    fn diagnostic(&self, detail: &str) {
        if let Ok(mut status) = self.cached.try_lock() {
            status.detail = detail.into();
        }
    }
    pub fn replace_input(
        &self,
        tag: AudioTag,
        sender: LiveInputSender,
    ) -> Result<(), (LiveInputSender, String)> {
        let pending = self.prepare_input(tag, sender)?;
        self.try_connect(pending)
            .map_err(|(pending, error)| (pending.sender, error.message().into()))
    }
    pub fn invalidate_audio(&self) {
        self.invalidate_audio_after_cut(|| {})
    }
    // Production supplies no-op; the private test seam pauses between cut and
    // enqueue to prove an older Clear cannot retire the new generation.
    fn invalidate_audio_after_cut(&self, after_cut: impl FnOnce()) {
        let generation = self.reserve_generation();
        self.safety.cut(LiveFault::InvalidRoute);
        after_cut();
        if let Some(generation) = generation {
            let _ = self.requests.try_send(Operation::ClearInput(generation));
        }
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use std::rc::Rc;
    use std::sync::Barrier;
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());
    static FAULT_CUT_HOOK: Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>> = Mutex::new(None);
    pub(crate) fn fault_cut_hook(reached: Arc<Barrier>, resume: Arc<Barrier>) {
        *FAULT_CUT_HOOK.lock().unwrap() = Some((reached, resume));
    }
    pub(crate) fn before_fault_cut() {
        let hook = FAULT_CUT_HOOK.lock().unwrap().take();
        if let Some((reached, resume)) = hook {
            reached.wait();
            resume.wait();
        }
    }
    #[derive(Default)]
    pub(crate) struct State {
        pub block_discovery: AtomicBool,
        pub entered: AtomicBool,
        pub dropped: AtomicBool,
    }
    pub(crate) struct Driver {
        pub state: Arc<State>,
        _not_send: Rc<()>,
    }
    impl Driver {
        pub fn new(state: Arc<State>) -> Self {
            Self {
                state,
                _not_send: Rc::new(()),
            }
        }
    }
    impl Drop for Driver {
        fn drop(&mut self) {
            self.state.dropped.store(true, Ordering::Release);
        }
    }
    impl MidiDriver for Driver {
        fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
            self.state.entered.store(true, Ordering::Release);
            while self.state.block_discovery.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
            Ok(Vec::new())
        }
        fn subscribe(&mut self, _: MidiPortId) -> Result<(), String> {
            Ok(())
        }
        fn unsubscribe(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn discard_input(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn source_connected(&mut self, _: MidiPortId) -> Result<bool, String> {
            Ok(true)
        }
        fn read(&mut self) -> Result<Option<MidiEvent>, MidiReadError> {
            Ok(None)
        }
        fn close(&mut self) -> Result<(), String> {
            Ok(())
        }
    }
    pub(crate) fn wait(mut condition: impl FnMut() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
    }
    pub(crate) fn wait_closed() {
        wait(|| !OWNER_ALIVE.load(Ordering::Acquire))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    #[test]
    fn retired_fault_cut_after_validation_cannot_expire_new_activation() {
        let _serial = fixtures::SERIAL.lock().unwrap();
        fixtures::wait_closed();
        let state = Arc::new(fixtures::State::default());
        let factory = state.clone();
        let mut midi = MidiControl::spawn_with(move || fixtures::Driver::new(factory)).unwrap();
        let connector = midi.connector();
        let tag = AudioTag {
            generation: 5,
            revision: studio_realtime_contracts::ProjectRevision(1),
            epoch: studio_realtime_contracts::EngineEpoch(2),
            rate: 48000,
        };
        let (sender, mut input) = studio_audio_engine::live_input_pair(
            connector.safety().clone(),
            tag.generation,
            tag.epoch,
            tag.rate,
        );
        connector
            .replace_input(tag, sender)
            .map_err(|(_, e)| e)
            .unwrap();
        fixtures::wait(|| midi.status().is_some_and(|s| s.tag == Some(tag)));
        let source = MidiPortId {
            client: 24,
            port: 3,
        };
        let target = LiveTarget {
            track: 1,
            device: 2,
        };
        let stream = midi.activate(source, target, tag).unwrap();
        let mut packet = None;
        fixtures::wait(|| {
            packet = input.try_pop();
            packet.is_some()
        });
        assert!(
            connector
                .safety()
                .acknowledge(stream, packet.unwrap().cut_serial)
        );
        let mut reply = None;
        fixtures::wait(|| {
            reply = midi.poll();
            reply.is_some()
        });
        assert!(reply.unwrap().result.is_ok());

        // Pause the native owner after it validated A, immediately before A's
        // fault cut. GUI/audio control can publish B during this short window.
        let reached = Arc::new(Barrier::new(2));
        let resume = Arc::new(Barrier::new(2));
        fixtures::fault_cut_hook(reached.clone(), resume.clone());
        drop(input);
        reached.wait();
        let next_tag = AudioTag {
            generation: 6,
            ..tag
        };
        let (sender, mut next_input) = studio_audio_engine::live_input_pair(
            connector.safety().clone(),
            next_tag.generation,
            next_tag.epoch,
            next_tag.rate,
        );
        let replacement = connector
            .replace_input(next_tag, sender)
            .map_err(|(_, e)| e);
        let activation = midi.activate(source, target, next_tag);
        let expected_serial = connector.safety().serial();
        resume.wait();
        replacement.unwrap();
        let next_stream = activation.unwrap();
        let mut next_packet = None;
        let mut early_reply = None;
        fixtures::wait(|| {
            next_packet = next_input.try_pop();
            early_reply = midi.poll();
            next_packet.is_some() || early_reply.is_some()
        });
        let serial_unchanged = connector.safety().serial() == expected_serial;
        let acknowledged = next_packet.is_some_and(|packet| {
            packet.route.stream == next_stream
                && packet.cut_serial == expected_serial
                && connector.safety().acknowledge(next_stream, expected_serial)
        });
        let mut completed = None;
        if acknowledged {
            fixtures::wait(|| {
                completed = midi.poll();
                completed.is_some()
            });
        }
        drop(midi);
        fixtures::wait_closed();
        assert!(
            serial_unchanged,
            "retired A's fault cut must not change B's serial"
        );
        assert!(
            early_reply.is_none(),
            "activation B failed early: {early_reply:?}"
        );
        assert!(acknowledged, "activation B needs no second user activation");
        assert!(completed.unwrap().result.is_ok());
    }
    #[test]
    fn delayed_old_clear_cannot_retire_new_input_between_cut_and_enqueue() {
        let _serial = fixtures::SERIAL.lock().unwrap();
        fixtures::wait_closed();
        let state = Arc::new(fixtures::State::default());
        let factory = state.clone();
        let mut midi = MidiControl::spawn_with(move || fixtures::Driver::new(factory)).unwrap();
        let connector = midi.connector();
        let at_cut = Arc::new(Barrier::new(2));
        let resume = Arc::new(Barrier::new(2));
        let old = connector.clone();
        let cut = at_cut.clone();
        let resumed = resume.clone();
        let stale_clear = thread::spawn(move || {
            old.invalidate_audio_after_cut(|| {
                cut.wait();
                resumed.wait();
            })
        });
        at_cut.wait();
        let tag = AudioTag {
            generation: 5,
            revision: studio_realtime_contracts::ProjectRevision(1),
            epoch: studio_realtime_contracts::EngineEpoch(2),
            rate: 48000,
        };
        let (sender, mut input) = studio_audio_engine::live_input_pair(
            connector.safety().clone(),
            tag.generation,
            tag.epoch,
            tag.rate,
        );
        connector
            .replace_input(tag, sender)
            .map_err(|(_, error)| error)
            .unwrap();
        fixtures::wait(|| midi.status().is_some_and(|s| s.tag == Some(tag)));
        resume.wait();
        stale_clear.join().unwrap();
        let stream = midi
            .activate(
                MidiPortId {
                    client: 24,
                    port: 3,
                },
                LiveTarget {
                    track: 1,
                    device: 2,
                },
                tag,
            )
            .unwrap();
        let mut packet = None;
        fixtures::wait(|| {
            packet = input.try_pop();
            packet.is_some()
        });
        let packet = packet.unwrap();
        assert_eq!(packet.route.stream, stream);
        assert!(matches!(packet.message, LiveMessage::Activate));
        assert!(connector.safety().acknowledge(stream, packet.cut_serial));
        let mut reply = None;
        fixtures::wait(|| {
            reply = midi.poll();
            reply.is_some()
        });
        assert!(reply.unwrap().result.is_ok());
        drop(midi);
        fixtures::wait_closed();
        assert!(state.dropped.load(Ordering::Acquire));
    }
}

pub struct MidiControl {
    connector: MidiConnector,
    replies: Receiver<Completion>,
    controllers: Receiver<MidiCc>,
    activation_pending: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    cached: Arc<Mutex<MidiStatus>>,
    next_discovery: u64,
}
impl MidiControl {
    pub fn spawn() -> Result<Self, String> {
        Self::spawn_with(native::NativeMidiDriver::default)
    }
    pub fn spawn_with<F, D>(factory: F) -> Result<Self, String>
    where
        F: FnOnce() -> D + Send + 'static,
        D: MidiDriver,
    {
        OWNER_ALIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "Service MIDI déjà propriétaire ; aucun second thread créé".to_string())?;
        let lease = Lease;
        let safety = LiveSafety::default();
        let quit = Arc::new(AtomicBool::new(false));
        let cached = Arc::new(Mutex::new(MidiStatus::default()));
        let (requests, receiver) = mpsc::sync_channel(MIDI_CONTROL_CAPACITY);
        let (completions, replies) = mpsc::sync_channel(MIDI_CONTROL_CAPACITY);
        let (cc_tx, controllers) = mpsc::sync_channel(MIDI_CC_CAPACITY);
        let owner_safety = safety.clone();
        let owner_quit = quit.clone();
        let owner_cached = cached.clone();
        let generation = Arc::new(AtomicU64::new(0));
        let owner_generation = generation.clone();
        thread::Builder::new()
            .name("studio-midi-control".into())
            .spawn(move || {
                let _lease = lease;
                let mut driver = factory();
                run_owner(
                    &mut driver,
                    receiver,
                    (completions, cc_tx),
                    owner_safety,
                    owner_quit,
                    owner_cached,
                    owner_generation,
                );
            })
            .map_err(|e| format!("Création propriétaire MIDI : {e}"))?;
        Ok(Self {
            next_discovery: 1,
            connector: MidiConnector {
                requests,
                safety,
                generation,
                cached: cached.clone(),
            },
            replies,
            controllers,
            activation_pending: Arc::new(AtomicBool::new(false)),
            quit,
            cached,
        })
    }
    pub fn connector(&self) -> MidiConnector {
        self.connector.clone()
    }
    pub fn refresh_ports(&mut self) -> Result<(), String> {
        self.refresh_ports_tagged().map(|_| ())
    }
    /// Admission receipt only. `status().discovery_sequence` confirms completion;
    /// an initial cache or an in-progress FFI call is never its result.
    pub fn refresh_ports_tagged(&mut self) -> Result<u64, String> {
        let sequence = self.next_discovery;
        let next = sequence
            .checked_add(1)
            .ok_or("Identifiants de découverte MIDI épuisés")?;
        self.connector
            .requests
            .try_send(Operation::Refresh(sequence))
            .map_err(|e| match e {
                TrySendError::Full(_) => {
                    "File MIDI pleine : découverte différée explicitement".to_string()
                }
                TrySendError::Disconnected(_) => "Propriétaire MIDI arrêté".to_string(),
            })?;
        self.next_discovery = next;
        Ok(sequence)
    }
    pub fn activate(
        &mut self,
        port: MidiPortId,
        target: LiveTarget,
        tag: AudioTag,
    ) -> Result<u64, String> {
        self.activate_channel(port, target, tag, None)
    }
    pub fn activate_channel(
        &mut self,
        port: MidiPortId,
        target: LiveTarget,
        tag: AudioTag,
        channel: Option<u8>,
    ) -> Result<u64, String> {
        if channel.is_some_and(|c| c > 15)
            || port.client > 255
            || port.port > 255
            || target.track == 0
            || target.device == 0
            || tag.generation == 0
            || tag.epoch.0 == 0
            || !(8_000..=192_000).contains(&tag.rate)
        {
            return Err("Port/cible/époque/fréquence MIDI invalide".into());
        }
        self.activation_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                "Une activation MIDI attend encore son acquittement ; lire poll()".to_string()
            })?;
        let credit = ActivationCredit(self.activation_pending.clone());
        let stream = NEXT_STREAM
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .map_err(|_| "Identifiants de flux MIDI épuisés".to_string())?;
        let serial = self.connector.safety.cut(LiveFault::Disabled);
        // Receipts from the previous route cannot occupy all credits of the next one.
        for _ in 0..MIDI_CC_CAPACITY {
            if self.controllers.try_recv().is_err() {
                break;
            }
        }
        let route = LiveRoute {
            session: tag.generation,
            stream,
            epoch: tag.epoch,
            sample_rate: tag.rate,
            target,
        };
        self.connector
            .requests
            .try_send(Operation::Activate {
                port,
                channel,
                route,
                serial,
                credit,
            })
            .map_err(|e| match e {
                TrySendError::Full(_) => {
                    "File MIDI pleine : activation refusée avant admission".to_string()
                }
                TrySendError::Disconnected(_) => "Propriétaire MIDI arrêté".to_string(),
            })?;
        Ok(stream)
    }
    pub fn disable(&self) {
        self.connector.safety.cut(LiveFault::Disabled);
    }
    pub fn panic(&self) {
        self.connector.safety.cut(LiveFault::Panic);
    }
    pub fn poll(&mut self) -> Option<MidiReply> {
        let completion = self.replies.try_recv().ok()?;
        let mut reply = completion.reply;
        if reply.result.is_ok()
            && (completion.serial != self.connector.safety.serial()
                || reply.stream != self.connector.safety.active_stream()
                || completion.serial != self.connector.safety.serial())
        {
            reply.result = Err("Activation MIDI périmée après coupure/changement audio ; aucun monitoring actif acquitté".into());
        }
        Some(reply)
    }
    pub fn take_cc(&mut self) -> Option<MidiCc> {
        for _ in 0..MIDI_CC_CAPACITY {
            let cc = self.controllers.try_recv().ok()?;
            if self.connector.safety.active_stream() == cc.route.stream {
                return Some(cc);
            }
        }
        None
    }
    pub fn status(&self) -> Option<MidiStatus> {
        let mut status = self.cached.try_lock().ok()?.clone();
        status.fault = self.connector.safety.fault();
        let mut cut_detail = None;
        if matches!(
            status.phase,
            MidiPhase::Active
                | MidiPhase::AwaitingAck
                | MidiPhase::Subscribing
                | MidiPhase::Discovering
        ) && status.cut_serial != self.connector.safety.serial()
        {
            status.phase = if status.fault == LiveFault::Disabled {
                MidiPhase::Disabled
            } else {
                MidiPhase::Inhibited
            };
            cut_detail = Some(if status.fault == LiveFault::Disabled {
                "Entrée MIDI désactivée ; voix live coupées".to_string()
            } else {
                format!(
                    "Flux MIDI inhibé ({:?}) ; voix live coupées, réactivation explicite requise",
                    status.fault
                )
            });
        }
        if status
            .call_started
            .is_some_and(|started| started.elapsed() >= MIDI_OPERATION_DEADLINE)
        {
            status.detail = "Appel natif MIDI toujours en cours après5s ; coupure disponible, arrêt non confirmé".into();
            if let Some(cut) = cut_detail {
                status.detail = format!("{cut} · {}", status.detail);
            }
        } else if let Some(cut) = cut_detail {
            status.detail = cut;
        }
        Some(status)
    }
}
impl Drop for MidiControl {
    fn drop(&mut self) {
        self.disable();
        self.quit.store(true, Ordering::Release);
        // Never join or close native state from GUI; a blocked owner keeps lease.
    }
}

struct Pending {
    port: MidiPortId,
    route: LiveRoute,
    serial: u64,
    started: Instant,
    credit: ActivationCredit,
}
#[derive(Clone, Copy)]
struct Held {
    source: MidiPortId,
    channel: u8,
    key: u8,
    id: LiveNoteHandle,
    deferred: bool,
}
struct Owner {
    input: Option<(AudioTag, LiveInputSender)>,
    // Native-owner installation generation, distinct from note cut serials.
    input_generation: u64,
    pending: Option<Pending>,
    active: Option<(MidiPortId, LiveRoute, u64)>,
    held: [Option<Held>; MAX_LIVE_HELD_NOTES],
    sustain: [bool; 16],
    controllers: SyncSender<MidiCc>,
    occurrence: u64,
    serial: u64,
    status: MidiStatus,
}
impl Owner {
    fn cache(&mut self, cached: &Mutex<MidiStatus>) {
        self.status.observed_at = Instant::now();
        if let Ok(mut slot) = cached.lock() {
            *slot = self.status.clone()
        }
    }
    fn call(&mut self, cached: &Mutex<MidiStatus>, detail: &str) {
        self.status.detail = detail.into();
        self.status.call_started = Some(Instant::now());
        if let Ok(mut slot) = cached.lock() {
            slot.detail.clone_from(&self.status.detail);
            slot.phase = self.status.phase;
            slot.source = self.status.source;
            slot.target = self.status.target;
            slot.tag = self.status.tag;
            slot.stream = self.status.stream;
            slot.fault = self.status.fault;
            slot.call_started = self.status.call_started;
            slot.cut_serial = self.status.cut_serial;
            slot.observed_at = Instant::now();
        }
    }
    fn finish_call(&mut self, cached: &Mutex<MidiStatus>) {
        self.status.call_started = None;
        if let Ok(mut slot) = cached.lock() {
            slot.call_started = None
        }
    }
    fn respond(&mut self, tx: &SyncSender<Completion>, result: Result<(), String>) {
        if let Some(pending) = self.pending.take() {
            let _ = tx.send(Completion {
                reply: MidiReply {
                    stream: pending.route.stream,
                    result,
                },
                serial: pending.serial,
                _credit: pending.credit,
            });
        }
    }
    fn inhibit<D: MidiDriver>(
        &mut self,
        driver: &mut D,
        safety: &LiveSafety,
        tx: &SyncSender<Completion>,
        cached: &Mutex<MidiStatus>,
        reason: (LiveFault, String),
        cut: bool,
    ) {
        // This is the serial of the operation/stream that observed the fault,
        // not a fresh safety load after native FFI or GUI replacement. A late
        // failure retires only its local owner state when a newer route exists.
        let observed_serial = self
            .pending
            .as_ref()
            .map(|pending| pending.serial)
            .or_else(|| self.active.map(|(_, _, serial)| serial))
            .unwrap_or(self.serial);
        let (fault, mut detail) = reason;
        truncate(&mut detail, 512);
        if cut {
            #[cfg(test)]
            fixtures::before_fault_cut();
            safety.cut_if_serial(observed_serial, fault);
        }
        self.serial = safety.serial();
        self.status.cut_serial = self.serial;
        self.active = None;
        self.held.fill(None);
        self.sustain.fill(false);
        self.respond(tx, Err(detail.clone()));
        self.status.phase = if fault == LiveFault::Disabled {
            MidiPhase::Disabled
        } else {
            MidiPhase::Inhibited
        };
        self.status.fault = fault;
        self.call(
            cached,
            "Coupure MIDI : désinscription native et abandon des entrées anciennes",
        );
        let unsubscribed = driver.unsubscribe();
        let discarded = driver.discard_input();
        self.finish_call(cached);
        self.status.detail = match unsubscribed.and(discarded) {
            Ok(()) => detail,
            Err(error) => format!("{detail} ; nettoyage natif : {error}"),
        };
        truncate(&mut self.status.detail, 512);
        self.cache(cached);
    }
    fn ingest(&mut self, event: MidiEvent, safety: &LiveSafety) -> Result<(), (LiveFault, String)> {
        let Some((source, route, serial)) = self.active else {
            return Ok(());
        };
        if serial != safety.serial() || safety.active_stream() != route.stream {
            return Err((
                safety.fault(),
                "Flux MIDI coupé : réactivation explicite requise".into(),
            ));
        }
        self.status.received = self.status.received.saturating_add(1);
        let (event_source, channel, key, velocity) = match event {
            MidiEvent::NoteOn {
                source,
                channel,
                key,
                velocity,
            } => (source, channel, key, Some(velocity)),
            MidiEvent::NoteOff {
                source,
                channel,
                key,
            } => (source, channel, key, None),
            MidiEvent::ControlChange {
                source: event_source,
                channel,
                controller,
                value,
            } => {
                if channel > 15 || controller > 127 || value > 127 {
                    return Err((
                        LiveFault::InvalidEvent,
                        "Canal ou contrôleur MIDI hors bornes".into(),
                    ));
                }
                if event_source != source
                    || self.status.channel.is_some_and(|filter| channel != filter)
                {
                    self.status.ignored_events = self.status.ignored_events.saturating_add(1);
                    return Ok(());
                }
                self.controllers
                    .try_send(MidiCc {
                        source,
                        route,
                        channel,
                        controller,
                        value,
                        observed_at: Instant::now(),
                    })
                    .map_err(|_| {
                        (
                            LiveFault::Saturated,
                            "File de contrôleurs MIDI saturée, flux coupé".to_owned(),
                        )
                    })?;
                self.status.controllers = self.status.controllers.saturating_add(1);
                match controller {
                    64 if value >= 64 => self.sustain[channel as usize] = true,
                    64 | 121 => {
                        self.sustain[channel as usize] = false;
                        self.release_channel(channel, true, route, serial)?;
                    }
                    120 | 123 => {
                        self.sustain[channel as usize] = false;
                        self.release_channel(channel, false, route, serial)?;
                    }
                    _ => {}
                }
                return Ok(());
            }
            MidiEvent::Controller => {
                self.status.ignored_controllers = self.status.ignored_controllers.saturating_add(1);
                return Ok(());
            }
            MidiEvent::Ignored => {
                self.status.ignored_events = self.status.ignored_events.saturating_add(1);
                return Ok(());
            }
            MidiEvent::SourceLost(id) => {
                if id == source {
                    return Err((LiveFault::InputLost, "Source MIDI déconnectée".into()));
                }
                return Ok(());
            }
            MidiEvent::Malformed => {
                return Err((
                    LiveFault::InvalidEvent,
                    "Événement MIDI malformé : flux inhibé".into(),
                ));
            }
        };
        if channel > 15 || key > 127 || velocity.is_some_and(|v| v > 127) {
            return Err((
                LiveFault::InvalidEvent,
                "Canal/note/vélocité MIDI hors bornes".into(),
            ));
        }
        if event_source != source || self.status.channel.is_some_and(|filter| channel != filter) {
            self.status.ignored_events = self.status.ignored_events.saturating_add(1);
            return Ok(());
        }
        let message = if let Some(velocity) = velocity.filter(|&v| v != 0) {
            let Some(slot) = self.held.iter().position(Option::is_none) else {
                return Err((
                    LiveFault::Saturated,
                    "Plus de64notes physiques : flux inhibé".into(),
                ));
            };
            let Some(next) = self.occurrence.checked_add(1) else {
                return Err((LiveFault::InvalidEvent, "Occurrences MIDI épuisées".into()));
            };
            let id = LiveNoteHandle {
                stream: route.stream,
                occurrence: self.occurrence,
            };
            self.occurrence = next;
            self.held[slot] = Some(Held {
                source,
                channel,
                key,
                id,
                deferred: false,
            });
            LiveMessage::NoteOn { id, key, velocity }
        } else {
            let oldest = self
                .held
                .iter()
                .enumerate()
                .filter_map(|(index, held)| {
                    held.as_ref()
                        .filter(|h| {
                            !h.deferred
                                && h.source == source
                                && h.channel == channel
                                && h.key == key
                        })
                        .map(|h| (index, h.id))
                })
                .min_by_key(|(_, id)| id.occurrence);
            let Some((slot, id)) = oldest else {
                // A release of a key already held before activation cannot have
                // an occurrence in the new stream. Do not invent/retrigger one.
                self.status.ignored_events = self.status.ignored_events.saturating_add(1);
                return Ok(());
            };
            if self.sustain[channel as usize] {
                if let Some(held) = self.held[slot].as_mut() {
                    held.deferred = true;
                }
                return Ok(());
            }
            self.held[slot] = None;
            LiveMessage::NoteOff { id }
        };
        self.deliver(route, serial, message)
    }
    fn release_channel(
        &mut self,
        channel: u8,
        deferred_only: bool,
        route: LiveRoute,
        serial: u64,
    ) -> Result<(), (LiveFault, String)> {
        for slot in 0..self.held.len() {
            if let Some(held) = self.held[slot]
                && held.channel == channel
                && (!deferred_only || held.deferred)
            {
                self.held[slot] = None;
                self.deliver(route, serial, LiveMessage::NoteOff { id: held.id })?;
            }
        }
        Ok(())
    }
    fn deliver(
        &mut self,
        route: LiveRoute,
        serial: u64,
        message: LiveMessage,
    ) -> Result<(), (LiveFault, String)> {
        let Some((_, input)) = self.input.as_mut() else {
            return Err((LiveFault::InvalidRoute, "Aucun raccord audio MIDI".into()));
        };
        input
            .try_push(LivePacket {
                route,
                cut_serial: serial,
                message,
            })
            .map_err(|_| {
                (
                    LiveFault::Saturated,
                    "File MIDI saturée : coupure hors file".into(),
                )
            })
    }
}
fn truncate(text: &mut String, max: usize) {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1
    }
    text.truncate(end);
}
fn run_owner<D: MidiDriver>(
    driver: &mut D,
    rx: Receiver<Operation>,
    (tx, controllers): (SyncSender<Completion>, SyncSender<MidiCc>),
    safety: LiveSafety,
    quit: Arc<AtomicBool>,
    cached: Arc<Mutex<MidiStatus>>,
    generation: Arc<AtomicU64>,
) {
    // Control can cut while the factory/thread is starting. The initial
    // presentation and owner must use the same snapshot, not Default's serial1.
    let initial_serial = safety.serial();
    let initial_status = MidiStatus {
        cut_serial: initial_serial,
        ..MidiStatus::default()
    };
    let mut owner = Owner {
        input: None,
        input_generation: 0,
        pending: None,
        active: None,
        held: [None; MAX_LIVE_HELD_NOTES],
        sustain: [false; 16],
        controllers,
        occurrence: 1,
        serial: initial_serial,
        status: initial_status,
    };
    let mut last_connection_check = Instant::now();
    let mut last_cache = Instant::now();
    loop {
        if quit.load(Ordering::Acquire) {
            owner.inhibit(
                driver,
                &safety,
                &tx,
                &cached,
                (LiveFault::Disabled, "Fermeture MIDI demandée".into()),
                false,
            );
            owner.status.phase = MidiPhase::Closing;
            owner.call(&cached, "Fermeture du handle MIDI sur son propriétaire");
            let result = driver.close();
            owner.finish_call(&cached);
            owner.input.take();
            owner.status.phase = MidiPhase::Closed;
            owner.status.detail = result.err().unwrap_or_else(|| "MIDI fermé".into());
            owner.cache(&cached);
            break;
        }
        // A queued replacement may be newer while the previous native read or
        // cleanup was blocked. Retire that old producer on this owner without
        // cutting the serial reserved for the new activation.
        if owner.input.is_some() && owner.input_generation != generation.load(Ordering::SeqCst) {
            owner.input.take();
            owner.input_generation = 0;
            owner.inhibit(
                driver,
                &safety,
                &tx,
                &cached,
                (
                    LiveFault::InvalidRoute,
                    "Ancien raccord audio retiré ; remplacement MIDI en attente".into(),
                ),
                false,
            );
        }
        if safety.serial() != owner.serial {
            owner.inhibit(
                driver,
                &safety,
                &tx,
                &cached,
                (
                    safety.fault(),
                    "Flux MIDI coupé ; réactivation explicite requise".into(),
                ),
                false,
            );
        }
        if owner
            .input
            .as_ref()
            .is_some_and(|(_, input)| input.is_abandoned())
        {
            // Only loss of the currently installed generation is a fresh
            // fault. A retired endpoint cannot invalidate its successor.
            let current = owner.input_generation == generation.load(Ordering::SeqCst);
            owner.input.take();
            owner.input_generation = 0;
            owner.inhibit(
                driver,
                &safety,
                &tx,
                &cached,
                (LiveFault::InvalidRoute, "Consommateur audio retiré".into()),
                current,
            );
        }
        match rx.recv_timeout(Duration::from_millis(1)) {
            Ok(Operation::Refresh(sequence)) => {
                let previous_phase = owner.status.phase;
                owner.status.phase = MidiPhase::Discovering;
                owner.call(&cached, "Découverte des sources ALSA MIDI");
                let result = driver.discover();
                owner.finish_call(&cached);
                owner.status.phase = previous_phase;
                match result {
                    Ok(mut ports) => {
                        let clipped = ports.len() > MIDI_MAX_PORTS;
                        ports.truncate(MIDI_MAX_PORTS);
                        for port in &mut ports {
                            truncate(&mut port.name, 256)
                        }
                        owner.status.ports = ports;
                        owner.status.detail = if clipped {
                            "Sources MIDI : liste limitée à256ports, affiner la configuration ALSA"
                                .into()
                        } else {
                            "Sources MIDI découvertes ; souscription explicite requise".into()
                        };
                    }
                    Err(error) => {
                        owner.status.detail = error;
                        truncate(&mut owner.status.detail, 512);
                    }
                }
                owner.status.discovery_sequence = sequence;
                owner.cache(&cached);
            }
            Ok(Operation::ReplaceInput(pending)) => {
                if pending.generation != generation.load(Ordering::SeqCst) {
                    continue;
                }
                owner.inhibit(
                    driver,
                    &safety,
                    &tx,
                    &cached,
                    (
                        LiveFault::InvalidRoute,
                        "Raccord MIDI prêt ; choisir/activer la source explicitement".into(),
                    ),
                    false,
                );
                // Cleanup can block in native unsubscribe/discard. Its
                // admission check must still hold after that call returns.
                if pending.generation != generation.load(Ordering::SeqCst) {
                    continue;
                }
                owner.status.tag = Some(pending.tag);
                owner.input_generation = pending.generation;
                owner.input = Some((pending.tag, pending.sender));
                owner.cache(&cached);
            }
            Ok(Operation::ClearInput(nonce)) => {
                if nonce != generation.load(Ordering::SeqCst) {
                    continue;
                }
                owner.input.take();
                owner.input_generation = 0;
                owner.inhibit(
                    driver,
                    &safety,
                    &tx,
                    &cached,
                    (LiveFault::InvalidRoute, "Audio retiré : MIDI inhibé".into()),
                    false,
                );
            }
            Ok(Operation::Activate {
                port,
                channel,
                route,
                serial,
                credit,
            }) => {
                owner.active = None;
                owner.held.fill(None);
                owner.sustain.fill(false);
                owner.status.channel = channel;
                owner.occurrence = 1;
                owner.pending = Some(Pending {
                    port,
                    route,
                    serial,
                    started: Instant::now(),
                    credit,
                });
                owner.status.source = Some(port);
                owner.status.target = Some(route.target);
                owner.status.stream = route.stream;
                owner.status.cut_serial = serial;
                owner.status.tag = owner.input.as_ref().map(|(tag, _)| *tag);
                let compatible = serial == safety.serial()
                    && owner.input.as_ref().is_some_and(|(tag, input)| {
                        !input.is_abandoned()
                            && tag.generation == route.session
                            && tag.epoch == route.epoch
                            && tag.rate == route.sample_rate
                    });
                if !compatible {
                    owner.inhibit(
                        driver,
                        &safety,
                        &tx,
                        &cached,
                        (
                            LiveFault::InvalidRoute,
                            "Raccord audio absent/périmé ; réactivation après démarrage JACK"
                                .into(),
                        ),
                        true,
                    );
                    continue;
                }
                owner.status.phase = MidiPhase::Subscribing;
                owner.call(
                    &cached,
                    "Souscription explicite et purge des anciens événements MIDI",
                );
                let prepared = driver
                    .unsubscribe()
                    .and_then(|_| driver.discard_input())
                    .and_then(|_| driver.subscribe(port))
                    .and_then(|_| driver.discard_input());
                owner.finish_call(&cached);
                if let Err(error) = prepared {
                    owner.inhibit(
                        driver,
                        &safety,
                        &tx,
                        &cached,
                        (LiveFault::InputLost, error),
                        true,
                    );
                    continue;
                }
                if serial != safety.serial() {
                    owner.inhibit(
                        driver,
                        &safety,
                        &tx,
                        &cached,
                        (
                            safety.fault(),
                            "Activation MIDI annulée pendant l'appel natif".into(),
                        ),
                        false,
                    );
                    continue;
                }
                let packet = LivePacket {
                    route,
                    cut_serial: serial,
                    message: LiveMessage::Activate,
                };
                if owner
                    .input
                    .as_mut()
                    .is_none_or(|(_, input)| input.try_push(packet).is_err())
                {
                    owner.inhibit(
                        driver,
                        &safety,
                        &tx,
                        &cached,
                        (
                            LiveFault::Saturated,
                            "Activation MIDI refusée par la file audio".into(),
                        ),
                        false,
                    );
                    continue;
                }
                owner.status.phase = MidiPhase::AwaitingAck;
                owner.status.detail =
                    "Attente de l'acquittement de route audio ; aucune note native lue".into();
                owner.serial = serial;
                owner.cache(&cached);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                quit.store(true, Ordering::Release);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Some(pending) = &owner.pending {
            if pending.serial != safety.serial() {
                owner.inhibit(
                    driver,
                    &safety,
                    &tx,
                    &cached,
                    (safety.fault(), "Activation coupée avant ACK".into()),
                    false,
                );
            } else if safety.active_stream() == pending.route.stream {
                owner.active = Some((pending.port, pending.route, pending.serial));
                owner.status.phase = MidiPhase::Active;
                owner.status.fault = LiveFault::None;
                owner.status.detail =
                    "Monitoring MIDI actif, contrôleurs 7 bits et pédale de sustain par canal"
                        .into();
                owner.respond(&tx, Ok(()));
                last_connection_check = Instant::now() - Duration::from_secs(1);
                owner.cache(&cached);
            } else if pending.started.elapsed() >= MIDI_OPERATION_DEADLINE {
                owner.inhibit(
                    driver,
                    &safety,
                    &tx,
                    &cached,
                    (
                        LiveFault::InvalidRoute,
                        "Aucun ACK audio après5s : flux MIDI inhibé".into(),
                    ),
                    true,
                );
            }
        }
        if let Some((source, _, _)) = owner.active {
            if last_connection_check.elapsed() >= Duration::from_millis(100) {
                owner.call(
                    &cached,
                    "Vérification de la source et de sa souscription MIDI",
                );
                let connected = driver.source_connected(source);
                owner.finish_call(&cached);
                last_connection_check = Instant::now();
                if !matches!(connected, Ok(true)) {
                    let error = connected
                        .err()
                        .unwrap_or_else(|| "Port/source MIDI retiré ou désabonné".into());
                    owner.inhibit(
                        driver,
                        &safety,
                        &tx,
                        &cached,
                        (LiveFault::InputLost, error),
                        true,
                    );
                    continue;
                }
            }
            for _ in 0..64 {
                owner.call(&cached, "Lecture MIDI native non bloquante");
                let event = driver.read();
                owner.finish_call(&cached);
                if safety.serial() != owner.serial {
                    owner.inhibit(
                        driver,
                        &safety,
                        &tx,
                        &cached,
                        (
                            safety.fault(),
                            "Coupure pendant la lecture native MIDI".into(),
                        ),
                        false,
                    );
                    break;
                }
                let result = match event {
                    Ok(Some(event)) => owner.ingest(event, &safety),
                    Ok(None) => break,
                    Err(MidiReadError::InputLost(error)) => Err((LiveFault::InputLost, error)),
                    Err(MidiReadError::Failed(error)) => Err((LiveFault::InvalidEvent, error)),
                };
                if let Err((fault, error)) = result {
                    owner.inhibit(driver, &safety, &tx, &cached, (fault, error), true);
                    break;
                }
            }
            if last_cache.elapsed() >= Duration::from_millis(33) {
                owner.cache(&cached);
                last_cache = Instant::now();
            }
        }
    }
}
