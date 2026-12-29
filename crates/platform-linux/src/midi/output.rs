//! An output is a single explicit destination on an independent non-RT
//! owner. There is deliberately no connection from the live input queue.
use super::{
    MIDI_MAX_PORTS, MIDI_OPERATION_DEADLINE, MidiPort, MidiPortId, native::NativeOutput, truncate,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

pub const MIDI_OUTPUT_CAPACITY: usize = 1024;
const RELEASE_RESERVE: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MidiOutputMessage {
    On {
        key: u8,
        velocity: u8,
    },
    Off {
        key: u8,
    },
    Controller {
        controller: u8,
        value: u8,
    },
    /// An ordered transport cut that keeps the explicit connection.
    Panic,
}
impl MidiOutputMessage {
    fn valid(self) -> bool {
        match self {
            Self::On { key, velocity } => key < 128 && (1..=127).contains(&velocity),
            Self::Off { key } => key < 128,
            Self::Controller { controller, value } => controller < 128 && value < 128,
            Self::Panic => true,
        }
    }
    fn release(self) -> bool {
        matches!(
            self,
            Self::Off { .. }
                | Self::Panic
                | Self::Controller {
                    controller: 64,
                    value: 0..=63
                }
                | Self::Controller {
                    controller: 120 | 123,
                    ..
                }
        )
    }
}

/// A factory creates this non-Send driver on the owner thread. The channel
/// is zero based and panic is expanded into wire control changes by the owner.
pub trait MidiOutputDriver: 'static {
    fn discover(&mut self) -> Result<Vec<MidiPort>, String>;
    fn subscribe(&mut self, port: MidiPortId) -> Result<(), String>;
    fn connected(&mut self, port: MidiPortId) -> Result<bool, String>;
    fn write(&mut self, channel: u8, message: MidiOutputMessage) -> Result<(), String>;
    fn unsubscribe(&mut self) -> Result<(), String>;
    fn close(&mut self) -> Result<(), String>;
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum MidiOutputPhase {
    #[default]
    Disabled,
    Connecting,
    Active,
    Inhibited,
    Closed,
}
#[derive(Debug, Clone, Default)]
pub struct MidiOutputStatus {
    pub phase: MidiOutputPhase,
    pub detail: String,
    pub ports: Vec<MidiPort>,
    pub discovery_sequence: u64,
    pub destination: Option<MidiPortId>,
    /// Zero-based wire channel.
    pub channel: Option<u8>,
    pub sent: u64,
    pub call_started: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Link {
    track: u64,
    generation: u64,
    port: MidiPortId,
    channel: u8,
}

enum Request {
    Stream(u64, Box<studio_audio_engine::MidiSequencePort>),
    Discover(u64),
    Connect(Link),
    Send(u64, MidiOutputMessage),
}

#[derive(Default)]
struct Shared {
    desired: AtomicU64,
    active: AtomicU64,
    active_track: AtomicU64,
    queued: AtomicUsize,
    overflow: AtomicBool,
    quit: AtomicBool,
    status: Mutex<MidiOutputStatus>,
}
impl Shared {
    fn update(&self, func: impl FnOnce(&mut MidiOutputStatus)) {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        func(&mut status);
        truncate(&mut status.detail, 512);
    }
    /// Never hold the projection mutex across a call to a native library.
    fn call<T>(&self, work: impl FnOnce() -> T) -> T {
        self.update(|s| s.call_started = Some(Instant::now()));
        let result = work();
        self.update(|s| s.call_started = None);
        result
    }
    fn wanted(&self, generation: u64) -> bool {
        self.desired.load(Ordering::Acquire) == generation && !self.quit.load(Ordering::Acquire)
    }
}

/// Nonblocking frontend. All requests are tagged so a queued note cannot be
/// redirected to the next device, even when a native call was delayed.
pub struct MidiOutputControl {
    shared: Arc<Shared>,
    requests: SyncSender<Request>,
    sequence: u64,
}
impl MidiOutputControl {
    pub fn spawn() -> Result<Self, String> {
        Self::spawn_with(NativeOutput::default)
    }
    pub fn spawn_with<D: MidiOutputDriver>(
        factory: impl FnOnce() -> D + Send + 'static,
    ) -> Result<Self, String> {
        let shared = Arc::new(Shared::default());
        let owner = shared.clone();
        let (requests, receiver) = mpsc::sync_channel(MIDI_OUTPUT_CAPACITY);
        thread::Builder::new()
            .name("studio-midi-output".into())
            .spawn(move || {
                run(&mut factory(), receiver, &owner);
            })
            .map_err(|error| format!("Création de la sortie MIDI impossible ({error})"))?;
        Ok(Self {
            shared,
            requests,
            sequence: 0,
        })
    }
    fn next_id(&mut self) -> Result<u64, String> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("Identifiants de sortie MIDI épuisés")?;
        Ok(self.sequence)
    }
    fn enqueue(&self, request: Request) -> Result<(), String> {
        let release = matches!(request,Request::Send(_,m) if m.release());
        let limit = if release {
            MIDI_OUTPUT_CAPACITY
        } else {
            MIDI_OUTPUT_CAPACITY - RELEASE_RESERVE
        };
        if self.shared.queued.fetch_add(1, Ordering::AcqRel) >= limit {
            self.shared.queued.fetch_sub(1, Ordering::AcqRel);
            return Err("File de sortie MIDI saturée".into());
        }
        self.requests.try_send(request).map_err(|error| {
            self.shared.queued.fetch_sub(1, Ordering::AcqRel);
            format!("Envoi vers le service de sortie MIDI impossible ({error})")
        })
    }
    pub fn refresh_ports_tagged(&mut self) -> Result<u64, String> {
        let sequence = self.next_id()?;
        self.enqueue(Request::Discover(sequence))?;
        Ok(sequence)
    }
    /// Connect only to a port from the last successful discovery.
    pub fn activate(&mut self, port: MidiPortId, channel: u8) -> Result<(), String> {
        self.activate_track(port, channel, 0)
    }
    pub fn attach_stream(
        &self,
        mut port: studio_audio_engine::MidiSequencePort,
    ) -> Result<(), String> {
        // Arm before the next plan can reach the audio thread. The owner
        // checks the generation again before reading its first block.
        let generation = self.shared.active.load(Ordering::Acquire);
        if generation != 0 && self.shared.wanted(generation) {
            port.select(self.shared.active_track.load(Ordering::Acquire));
        }
        self.enqueue(Request::Stream(generation, Box::new(port)))
            .inspect_err(|_| self.disable())
    }
    pub fn activate_track(
        &mut self,
        port: MidiPortId,
        channel: u8,
        track: u64,
    ) -> Result<(), String> {
        if channel > 15 || port.client >= 253 || port.port > 255 {
            return Err("Adresse ou canal de sortie MIDI invalide".into());
        }
        if !self
            .shared
            .status
            .try_lock()
            .map_err(|_| "État de la sortie MIDI en cours de publication")?
            .ports
            .iter()
            .any(|item| item.id == port)
        {
            return Err(
                "Pour connecter une sortie, sélectionner une destination MIDI découverte".into(),
            );
        }
        let generation = self.next_id()?;
        self.shared.desired.store(generation, Ordering::Release);
        self.enqueue(Request::Connect(Link {
            track,
            generation,
            port,
            channel,
        }))
        .inspect_err(|_| self.disable())
    }
    pub fn is_active(&self) -> bool {
        let active = self.shared.active.load(Ordering::Acquire);
        active != 0 && self.shared.wanted(active)
    }
    pub fn send(&mut self, message: MidiOutputMessage) -> Result<(), String> {
        if !message.valid() {
            return Err("Note, vélocité ou contrôleur MIDI hors plage".into());
        }
        let generation = self.shared.active.load(Ordering::Acquire);
        if generation == 0 || !self.shared.wanted(generation) {
            return Err("Aucune sortie MIDI confirmée".into());
        }
        self.enqueue(Request::Send(generation, message))
            .inspect_err(|_| {
                self.shared.overflow.store(true, Ordering::Release);
                self.disable();
            })
    }
    /// Independent of queue credits. Pending packets are discarded and the
    /// owner releases pedal + voices before disconnecting.
    pub fn disable(&self) {
        self.shared.desired.store(0, Ordering::Release);
    }
    pub fn status(&self) -> Option<MidiOutputStatus> {
        let mut status = self.shared.status.try_lock().ok()?.clone();
        if status
            .call_started
            .is_some_and(|start| start.elapsed() >= MIDI_OPERATION_DEADLINE)
        {
            status.detail = "La sortie MIDI attend le pilote depuis 5 s, envoi non confirmé".into();
        } else if status.phase == MidiOutputPhase::Active && !self.is_active() {
            status.phase = MidiOutputPhase::Disabled;
            status.detail =
                "Arrêt de la sortie MIDI demandé, libération des notes en attente".into();
        }
        Some(status)
    }
}
impl Drop for MidiOutputControl {
    fn drop(&mut self) {
        self.disable();
        self.shared.quit.store(true, Ordering::Release);
    }
}

// Attempt all three even if a driver rejects one of them.
fn release(driver: &mut impl MidiOutputDriver, channel: u8) -> Result<(), String> {
    let mut result = Ok(());
    for controller in [64, 123, 120] {
        let sent = driver.write(
            channel,
            MidiOutputMessage::Controller {
                controller,
                value: 0,
            },
        );
        result = result.and(sent);
    }
    result
}
fn disconnect(
    driver: &mut impl MidiOutputDriver,
    shared: &Shared,
    link: Link,
    reason: Option<String>,
) {
    shared.active.store(0, Ordering::Release);
    let _ =
        shared
            .desired
            .compare_exchange(link.generation, 0, Ordering::AcqRel, Ordering::Acquire);
    let cleanup = shared.call(|| {
        let released = release(driver, link.channel);
        let unsubscribed = driver.unsubscribe();
        if unsubscribed.is_err() {
            let _ = driver.close();
        }
        released.and(unsubscribed)
    });
    let overflow = shared.overflow.swap(false, Ordering::AcqRel);
    shared.update(|s| {
        s.channel = None;
        s.destination = None;
        s.phase = MidiOutputPhase::Inhibited;
        s.detail = if let Err(error) = cleanup {
            format!("Libération des notes MIDI non confirmée ({error})")
        } else if let Some(error) = reason {
            error
        } else if overflow {
            "Saturation de la sortie MIDI, coupure des notes et déconnexion".into()
        } else {
            s.phase = MidiOutputPhase::Disabled;
            "Sortie MIDI désactivée".into()
        };
    });
}

fn run(driver: &mut impl MidiOutputDriver, rx: Receiver<Request>, shared: &Shared) {
    let mut active: Option<Link> = None;
    let mut stream: Option<Box<studio_audio_engine::MidiSequencePort>> = None;
    let mut last_check = Instant::now();
    loop {
        if let Some(link) = active {
            let mut lost = None;
            if shared.wanted(link.generation) && last_check.elapsed() >= Duration::from_millis(100)
            {
                last_check = Instant::now();
                match shared.call(|| driver.connected(link.port)) {
                    Ok(true) => {}
                    Ok(false) => {
                        lost = Some(
                            "Destination MIDI déconnectée, libération des notes non confirmée"
                                .into(),
                        )
                    }
                    Err(error) => lost = Some(error),
                }
            }
            if lost.is_some() || !shared.wanted(link.generation) {
                disconnect(driver, shared, link, lost);
                active = None;
            }
        }
        if shared.quit.load(Ordering::Acquire) {
            break;
        }
        // Requests can retire a plan or cut notes. Recheck between native
        // calls, in particular after a delayed write. Never sleep in a batch.
        let mut wait = Duration::from_millis(if active.is_some() { 1 } else { 4 });
        if let (Some(link), Some(port)) = (active, stream.as_mut())
            && shared.wanted(link.generation)
            && shared.queued.load(Ordering::Acquire) == 0
        {
            if port.overflow() || port.closed() {
                disconnect(
                    driver,
                    shared,
                    link,
                    Some("Flux MIDI interrompu ou saturé".into()),
                );
                active = None;
                if port.closed() {
                    stream = None;
                }
                continue;
            }
            for _ in 0..256 {
                if !shared.wanted(link.generation)
                    || shared.queued.load(Ordering::Acquire) != 0
                    || port.overflow()
                    || port.closed()
                {
                    break;
                }
                let packet = match port.take_due(Instant::now()) {
                    Ok(Some(packet)) => packet,
                    Ok(None) => break,
                    Err(remaining) => {
                        wait = wait.min(remaining);
                        break;
                    }
                };
                if packet.track != link.track {
                    continue;
                }
                use studio_audio_engine::SequenceMessage as M;
                let result = shared.call(|| match packet.message {
                    M::On { key, velocity } => {
                        driver.write(link.channel, MidiOutputMessage::On { key, velocity })
                    }
                    M::Off { key } => driver.write(link.channel, MidiOutputMessage::Off { key }),
                    M::Controller { controller, value } => driver.write(
                        link.channel,
                        MidiOutputMessage::Controller { controller, value },
                    ),
                    M::Panic => release(driver, link.channel),
                });
                if let Err(e) = result {
                    disconnect(driver, shared, link, Some(e));
                    active = None;
                    break;
                }
                shared.update(|s| s.sent = s.sent.saturating_add(1));
            }
        }
        let request = match rx.recv_timeout(wait) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        shared.queued.fetch_sub(1, Ordering::AcqRel);
        match request {
            Request::Stream(generation, mut port) => {
                if let Some(link) = active {
                    if let Err(e) = shared.call(|| release(driver, link.channel)) {
                        disconnect(driver, shared, link, Some(e));
                        active = None;
                    } else if generation != link.generation {
                        port.select(link.track);
                    }
                }
                stream = Some(port);
            }
            Request::Discover(sequence) => {
                let result = shared.call(|| driver.discover());
                shared.update(|s| {
                    s.discovery_sequence = sequence;
                    match result {
                        Ok(mut ports) => {
                            let clipped = ports.len() > MIDI_MAX_PORTS;
                            ports.truncate(MIDI_MAX_PORTS);
                            for port in &mut ports {
                                truncate(&mut port.name, 256);
                            }
                            s.ports = ports;
                            s.detail = if clipped {
                                "Liste limitée à 256 sorties MIDI".into()
                            } else if active.is_some() {
                                "Sortie MIDI active, liste actualisée".into()
                            } else {
                                "Sélectionner une piste, une destination et un canal de sortie MIDI"
                                    .into()
                            };
                        }
                        Err(error) => {
                            s.ports.clear();
                            s.detail = error;
                        }
                    }
                });
            }
            Request::Connect(link) if shared.wanted(link.generation) => {
                if let Some(previous) = active.take() {
                    disconnect(driver, shared, previous, None);
                }
                shared.update(|s| {
                    s.phase = MidiOutputPhase::Connecting;
                    s.destination = Some(link.port);
                    s.channel = Some(link.channel);
                    s.detail = "Connexion de la sortie MIDI en cours".into();
                });
                match shared.call(|| driver.subscribe(link.port)) {
                    Ok(()) => {
                        if let Some(port) = &mut stream {
                            port.select(link.track);
                        }
                        active = Some(link);
                        last_check = Instant::now();
                        if shared.wanted(link.generation) {
                            shared.active_track.store(link.track, Ordering::Release);
                            shared.active.store(link.generation, Ordering::Release);
                            shared.update(|s| {
                                s.phase = MidiOutputPhase::Active;
                                s.detail = format!(
                                    "Sortie MIDI active sur {}:{}, canal {}",
                                    link.port.client,
                                    link.port.port,
                                    link.channel + 1
                                );
                            });
                        }
                    }
                    Err(error) => {
                        let _ = shared.desired.compare_exchange(
                            link.generation,
                            0,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        );
                        shared.update(|s| {
                            s.phase = MidiOutputPhase::Inhibited;
                            s.detail = error;
                            s.channel = None;
                            s.destination = None;
                        });
                    }
                }
            }
            Request::Send(generation, message) if shared.wanted(generation) => {
                if let Some(link) = active.filter(|link| link.generation == generation) {
                    let result = shared.call(|| match message {
                        MidiOutputMessage::Panic => {
                            if let Some(port) = stream.as_mut() {
                                port.select(link.track);
                            }
                            release(driver, link.channel)
                        }
                        _ => driver.write(link.channel, message),
                    });
                    if let Err(error) = result {
                        disconnect(driver, shared, link, Some(error));
                        active = None;
                    } else {
                        shared.update(|s| s.sent = s.sent.saturating_add(1));
                    }
                }
            }
            _ => {} // Superseded while queued.
        }
    }
    if let Some(link) = active {
        disconnect(driver, shared, link, None);
    }
    let closed = shared.call(|| driver.close());
    shared.update(|s| {
        s.phase = MidiOutputPhase::Closed;
        if let Err(error) = closed {
            s.detail = error;
        }
    });
}
