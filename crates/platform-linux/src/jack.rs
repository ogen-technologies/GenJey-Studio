mod midi_capture;
mod playback;
use super::AudioBackend;
use libloading::Library;
use midi_capture::{MidiCapturePorts, MidiCaptureRuntime};
use playback::{PlaybackPorts, PlaybackRuntime};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    cell::UnsafeCell,
    ffi::{CStr, c_char, c_int, c_void},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering},
    },
};
use studio_audio_engine::{
    AudioEngine, CaptureRt, EngineController, LiveInputReceiver, RenderPlan, engine_pair,
};
use studio_realtime_contracts::{
    AudioInput, BlockClock, CaptureEndReason, EngineFrame, InputMonitorRoute, MAX_BLOCK_FRAMES,
    PreparedRecording, RecordingLeadIn, RecordingPhase, RecordingProgramError, TransportPosition,
};

type Client = c_void;
type Port = c_void;
type Open = unsafe extern "C" fn(*const c_char, u32, *mut u32, ...) -> *mut Client;
type Close = unsafe extern "C" fn(*mut Client) -> c_int;
type Activate = unsafe extern "C" fn(*mut Client) -> c_int;
type SetProcess = unsafe extern "C" fn(
    *mut Client,
    extern "C" fn(u32, *mut c_void) -> c_int,
    *mut c_void,
) -> c_int;
type SetChange = unsafe extern "C" fn(
    *mut Client,
    extern "C" fn(u32, *mut c_void) -> c_int,
    *mut c_void,
) -> c_int;
type SetXrun =
    unsafe extern "C" fn(*mut Client, extern "C" fn(*mut c_void) -> c_int, *mut c_void) -> c_int;
type OnShutdown = unsafe extern "C" fn(*mut Client, extern "C" fn(*mut c_void), *mut c_void);
type Register =
    unsafe extern "C" fn(*mut Client, *const c_char, *const c_char, u64, u64) -> *mut Port;
type Buffer = unsafe extern "C" fn(*mut Port, u32) -> *mut c_void;
type Rate = unsafe extern "C" fn(*mut Client) -> u32;
type Ports =
    unsafe extern "C" fn(*mut Client, *const c_char, *const c_char, u64) -> *mut *const c_char;
type PortName = unsafe extern "C" fn(*const Port) -> *const c_char;
type Connect = unsafe extern "C" fn(*mut Client, *const c_char, *const c_char) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);
type Connections = unsafe extern "C" fn(*mut Client, *const Port) -> *mut *const c_char;
#[derive(Clone, Copy)]
struct Api {
    open: Open,
    close: Close,
    activate: Activate,
    deactivate: Activate,
    process: SetProcess,
    buffer_size: SetChange,
    sample_rate: SetChange,
    xrun: SetXrun,
    shutdown: OnShutdown,
    register: Register,
    buffer: Buffer,
    rate: Rate,
    quantum: Rate,
    ports: Ports,
    port_name: PortName,
    connect: Connect,
    free: Free,
    connections: Connections,
    disconnect: Connect,
    last_frame_time: Option<Rate>,
}
impl Api {
    unsafe fn load(lib: &Library) -> Result<Self, String> {
        macro_rules! sym {
            ($s:literal) => {
                unsafe {
                    *lib.get(concat!($s, "\0").as_bytes())
                        .map_err(|e| e.to_string())?
                }
            };
        }
        Ok(Self {
            open: sym!("jack_client_open"),
            close: sym!("jack_client_close"),
            activate: sym!("jack_activate"),
            deactivate: sym!("jack_deactivate"),
            process: sym!("jack_set_process_callback"),
            buffer_size: sym!("jack_set_buffer_size_callback"),
            sample_rate: sym!("jack_set_sample_rate_callback"),
            xrun: sym!("jack_set_xrun_callback"),
            shutdown: sym!("jack_on_shutdown"),
            register: sym!("jack_port_register"),
            buffer: sym!("jack_port_get_buffer"),
            rate: sym!("jack_get_sample_rate"),
            quantum: sym!("jack_get_buffer_size"),
            ports: sym!("jack_get_ports"),
            port_name: sym!("jack_port_name"),
            connect: sym!("jack_connect"),
            free: sym!("jack_free"),
            connections: sym!("jack_port_get_all_connections"),
            disconnect: sym!("jack_disconnect"),
            last_frame_time: unsafe { lib.get::<Rate>(b"jack_last_frame_time\0").ok().map(|f| *f) },
        })
    }
}
// Native client/library/context never leave their construction thread.
use crate::control::{
    AudioGate, AudioInputPort, AudioTag, DriverClose, InputSelection, TransportAck,
    TransportOperation, TransportRejection,
};
const TRANSPORT_CAPACITY: usize = 64;
// Native names are copied outside RT, but neither their length nor the number
// of connections may make a GUI cache clone unbounded.
unsafe fn bounded_port_name(name: *const c_char) -> (String, bool) {
    let mut bytes = Vec::with_capacity(257);
    for i in 0..257 {
        // SAFETY: JACK returns a valid terminated C string; stop at its NUL.
        let byte = unsafe { *name.add(i) } as u8;
        if byte == 0 {
            break;
        }
        bytes.push(byte);
    }
    let mut result = String::from_utf8_lossy(&bytes).into_owned();
    let truncated = bytes.len() > 256 || result.len() > 256;
    if result.len() > 256 {
        let mut end = 256;
        while !result.is_char_boundary(end) {
            end -= 1;
        }
        result.truncate(end);
    }
    (result, truncated)
}
#[derive(Clone, Copy)]
struct TransportPacket {
    id: u64,
    tag: Option<AudioTag>,
    operation: TransportOperation,
}
fn phase_code(phase: Option<RecordingPhase>) -> u32 {
    match phase {
        None => 0,
        Some(RecordingPhase::Waiting) => 1,
        Some(RecordingPhase::Counting) => 2,
        Some(RecordingPhase::Capturing) => 3,
        Some(RecordingPhase::Finishing) => 4,
    }
}
fn phase_from(code: u32) -> Option<RecordingPhase> {
    match code {
        1 => Some(RecordingPhase::Waiting),
        2 => Some(RecordingPhase::Counting),
        3 => Some(RecordingPhase::Capturing),
        4 => Some(RecordingPhase::Finishing),
        _ => None,
    }
}
#[derive(Default)]
struct Metrics {
    position: AtomicI64,
    peak: AtomicU32,
    xruns: AtomicU64,
    sequence_overflows: AtomicU64,
    effect_failures: AtomicU64,
    fault: AtomicBool,
    capture_fault: AtomicU32,
    shutdown: AtomicBool,
    revision: AtomicU64,
    quantum: AtomicU32,
    recording_phase: AtomicU32,
    playing: AtomicBool,
}
const INPUT_CAPACITY: usize = 8;
#[allow(
    clippy::large_enum_variant,
    reason = "bounded prepared SPSC slots move ownership without allocation or RT Drop"
)]
enum InputPacket {
    Capture(AudioTag, CaptureRt),
    Arm {
        id: u64,
        tag: AudioTag,
        session: CaptureSession,
    },
    Monitor(AudioTag, Option<InputMonitorRoute>, u64),
}
struct CaptureSession {
    endpoint: CaptureRt,
    program: Option<PreparedRecording>,
}
struct CaptureRuntime {
    incoming: Consumer<InputPacket>,
    retired: Producer<CaptureSession>,
    pending: Option<CaptureSession>,
    active: Option<CaptureSession>,
    arm_acks: Producer<crate::control::CaptureArmAck>,
    pending_arm_ack: Option<crate::control::CaptureArmAck>,
    cancel_serial: u64,
    last_reposition_id: u64,
}
impl CaptureRuntime {
    fn finish(&mut self, reason: CaptureEndReason, engine: &mut AudioEngine, missing: bool) {
        if let Some(active) = &mut self.active {
            active.endpoint.finish(
                reason,
                engine.engine_frame(),
                engine.position(),
                missing.then_some(engine.engine_frame()),
                None,
            );
            if active.program.is_some() {
                engine.cancel_recording_program();
            }
        }
    }
    fn retire(&mut self, session: CaptureSession) {
        if let Err(rtrb::PushError::Full(session)) = self.retired.push(session) {
            self.pending = Some(session);
        }
    }
    fn adopt(
        &mut self,
        engine: &mut AudioEngine,
        gate: &Option<(AudioTag, AudioGate)>,
        input_error: Option<CaptureEndReason>,
        midi_capture_active: bool,
    ) -> Option<u64> {
        let mut completed = None;
        if let Some(ack) = self.pending_arm_ack.take()
            && let Err(rtrb::PushError::Full(ack)) = self.arm_acks.push(ack)
        {
            self.pending_arm_ack = Some(ack);
            return None;
        }
        // A pending stop must be served even while no raw samples are admitted.
        if let Some(active) = &mut self.active
            && active
                .endpoint
                .service_requested_stop(engine.engine_frame(), engine.position())
            && active.program.is_some()
        {
            engine.cancel_recording_program();
        }
        if let Some(session) = self.pending.take()
            && let Err(rtrb::PushError::Full(session)) = self.retired.push(session)
        {
            self.pending = Some(session);
            return None;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|s| s.endpoint.control_ended())
        {
            if self.retired.is_full() {
                return None;
            }
            if let Some(session) = self.active.take() {
                if session.program.is_some() {
                    engine.cancel_recording_program();
                }
                self.retire(session);
            }
        }
        for _ in 0..INPUT_CAPACITY {
            // Both return paths are reserved before consuming/mutating an Arm.
            if self.retired.is_full() || self.arm_acks.is_full() {
                break;
            }
            let Ok(packet) = self.incoming.pop() else {
                break;
            };
            match packet {
                InputPacket::Capture(tag, mut endpoint) => {
                    let reason = if endpoint
                        .service_requested_stop(engine.engine_frame(), engine.position())
                    {
                        None
                    } else if tag.epoch != engine.epoch()
                        || tag.rate != engine.sample_rate()
                        || endpoint.spec().epoch != engine.epoch()
                        || endpoint.spec().sample_rate != engine.sample_rate()
                        || gate.as_ref().is_some_and(|(_, gate)| !gate.permits(tag))
                    {
                        Some(CaptureEndReason::InvalidEpoch)
                    } else if tag.revision != engine.revision()
                        || gate
                            .as_ref()
                            .is_some_and(|(_, gate)| gate.desired_tag() != Some(tag))
                        || !engine.accepts_audio_input(endpoint.spec().track)
                    {
                        Some(CaptureEndReason::InvalidInput)
                    } else if endpoint.spec().loop_range != engine.loop_range() {
                        Some(CaptureEndReason::LoopChanged)
                    } else if !engine.is_playing() {
                        Some(CaptureEndReason::TransportStopped)
                    } else if engine.capture_timeline(1, 0).is_err() {
                        Some(CaptureEndReason::InvalidTimeline)
                    } else if self.active.is_some() || engine.recording_phase().is_some() {
                        Some(CaptureEndReason::ControlBackpressure)
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        endpoint.finish(
                            reason,
                            engine.engine_frame(),
                            engine.position(),
                            None,
                            None,
                        );
                    }
                    let session = CaptureSession {
                        endpoint,
                        program: None,
                    };
                    if session.endpoint.control_ended() {
                        self.retire(session);
                    } else {
                        self.active = Some(session);
                    }
                }
                InputPacket::Arm {
                    id,
                    tag,
                    mut session,
                } => {
                    use crate::control::CaptureArmRejection as Rejection;
                    let program = session.program;
                    let rejection = if session
                        .endpoint
                        .service_requested_stop(engine.engine_frame(), engine.position())
                        || id == 0
                        || id <= self.cancel_serial
                    {
                        Some(Rejection::Cancelled)
                    } else if tag.epoch != engine.epoch()
                        || tag.rate != engine.sample_rate()
                        || gate.as_ref().is_some_and(|(_, gate)| {
                            !gate.permits(tag) || gate.desired_tag() != Some(tag)
                        })
                    {
                        Some(Rejection::StaleTag)
                    } else if tag.revision != engine.revision() {
                        Some(Rejection::WrongRevision)
                    } else if self.active.is_some() || midi_capture_active {
                        Some(Rejection::Busy)
                    } else if program.is_none_or(|p| {
                        p.spec() != session.endpoint.spec() || p.revision() != tag.revision
                    }) {
                        Some(Rejection::InvalidProgram)
                    } else if let Some(error) = input_error {
                        Some(if error == CaptureEndReason::InputLost {
                            Rejection::Unavailable
                        } else {
                            Rejection::InvalidProgram
                        })
                    } else {
                        // All checks are pure until this single atomic admission.
                        program
                            .and_then(|p| engine.arm_recording(p).err())
                            .map(|e| match e {
                                RecordingProgramError::Busy => Rejection::Busy,
                                RecordingProgramError::Unavailable => Rejection::Unavailable,
                                _ => Rejection::InvalidProgram,
                            })
                    };
                    let ack = crate::control::CaptureArmAck {
                        id,
                        tag,
                        capture_id: session.endpoint.spec().id,
                        result: rejection.map_or(Ok(()), Err),
                    };
                    if let Some(rejection) = rejection {
                        let reason = match rejection {
                            Rejection::Cancelled => CaptureEndReason::Cancelled,
                            Rejection::StaleTag => CaptureEndReason::InvalidEpoch,
                            Rejection::Busy => CaptureEndReason::ControlBackpressure,
                            Rejection::Unavailable => {
                                input_error.unwrap_or(CaptureEndReason::InvalidInput)
                            }
                            _ => CaptureEndReason::InvalidInput,
                        };
                        session.endpoint.finish(
                            reason,
                            engine.engine_frame(),
                            engine.position(),
                            None,
                            None,
                        );
                        self.retire(session);
                    } else {
                        self.last_reposition_id = self.last_reposition_id.max(id);
                        self.active = Some(session);
                    }
                    if let Err(rtrb::PushError::Full(ack)) = self.arm_acks.push(ack) {
                        self.pending_arm_ack = Some(ack);
                        break;
                    }
                }
                InputPacket::Monitor(tag, route, serial) => {
                    completed = Some(serial);
                    if tag.epoch == engine.epoch()
                        && tag.rate == engine.sample_rate()
                        && tag.revision == engine.revision()
                        && gate.as_ref().is_none_or(|(_, gate)| {
                            gate.permits(tag) && gate.desired_tag() == Some(tag)
                        })
                    {
                        let _ = engine.set_input_monitor(route);
                    }
                }
            }
        }
        completed
    }
    fn capture_block(&mut self, clock: BlockClock, input: AudioInput<'_>, device: Option<u32>) {
        let Some(active) = &mut self.active else {
            return;
        };
        if active.endpoint.control_ended() || clock.frames() == 0 {
            return;
        }
        let frames = clock.frames() as usize;
        let held = clock.held_frames() as usize;
        let (offset, end, start, punch_out) = if let Some(program) = active.program {
            let wait = if matches!(program.lead_in(), RecordingLeadIn::PreRoll { .. }) {
                program
                    .record_at()
                    .0
                    .saturating_sub(clock.transport_start().0)
                    .max(0) as u64
            } else {
                0
            };
            let offset = held + wait.min((frames - held) as u64) as usize;
            if offset == frames {
                return;
            }
            let start = TransportPosition(clock.transport_start().0 + (offset - held) as i64);
            let available = program.stop_at().map_or((frames - offset) as u64, |end| {
                end.0.saturating_sub(start.0).max(0) as u64
            });
            let count = available.min((frames - offset) as u64) as usize;
            (
                offset,
                offset + count,
                start,
                program
                    .stop_at()
                    .is_some_and(|end| start.0 + count as i64 == end.0),
            )
        } else {
            (0, frames, clock.transport_start(), false)
        };
        let engine = EngineFrame(clock.engine_start().0 + offset as u64);
        match studio_realtime_contracts::CaptureTimeline::for_block(
            start,
            clock.loop_range(),
            (end - offset) as u32,
            active.endpoint.next_pass(),
        ) {
            Ok(timeline) => active.endpoint.process_timeline(
                AudioInput {
                    left: &input.left[offset..end],
                    right: &input.right[offset..end],
                },
                engine,
                device.map(|n| n.wrapping_add(offset as u32)),
                timeline,
            ),
            Err(_) => active.endpoint.finish(
                CaptureEndReason::InvalidTimeline,
                engine,
                start,
                Some(engine),
                None,
            ),
        }
        if punch_out {
            active.endpoint.finish(
                CaptureEndReason::PunchOut,
                EngineFrame(clock.engine_start().0 + end as u64),
                TransportPosition(start.0 + (end - offset) as i64),
                None,
                None,
            );
        }
    }
}
struct Context {
    engine: UnsafeCell<AudioEngine>,
    commands: UnsafeCell<Consumer<TransportPacket>>,
    acks: UnsafeCell<Producer<TransportAck>>,
    pending_ack: UnsafeCell<Option<TransportAck>>,
    gate: Option<(AudioTag, AudioGate)>,
    metrics: Arc<Metrics>,
    ports: [*mut Port; 2],
    buffer: Buffer,
    rate: u32,
    inputs: [*mut Port; 2],
    input_ready: AtomicBool,
    monitor_active: AtomicBool,
    monitor_completed: AtomicU64,
    input_scratch: UnsafeCell<([f32; MAX_BLOCK_FRAMES], [f32; MAX_BLOCK_FRAMES])>,
    capture: UnsafeCell<CaptureRuntime>,
    midi_recording: UnsafeCell<MidiCaptureRuntime>,
    playback: UnsafeCell<PlaybackRuntime>,
    client: *mut Client,
    last_frame_time: Option<Rate>,
}
#[derive(Clone, Debug)]
pub struct AudioStatus {
    pub position: i64,
    pub peak: f32,
    pub xruns: u64,
    pub sequence_overflows: u64,
    pub effect_failures: u64,
    pub fault: bool,
    pub shutdown: bool,
    pub revision: u64,
    pub sample_rate: u32,
    pub quantum: u32,
    pub outputs: Vec<String>,
    pub recording_phase: Option<RecordingPhase>,
    pub playing: Option<bool>,
}
struct NativeOwner {
    library: Option<Library>,
    api: Api,
    client: *mut Client,
    context: Option<Box<Context>>,
    audited_pipewire: bool,
    quarantined: bool,
}
impl NativeOwner {
    fn open(name: &CStr) -> Result<Self, String> {
        let path = std::env::var("STUDIO_JACK_LIBRARY").unwrap_or_else(|_| "libjack.so.0".into());
        // SAFETY: configured trusted platform library, never a project path.
        let library =
            unsafe { Library::new(path) }.map_err(|e| format!("JACK indisponible : {e}"))?;
        let api = unsafe { Api::load(&library) }?;
        // Exact runtime whose close implementation was audited in CONTROL-03.
        let audited_pipewire = unsafe {
            library.get::<unsafe extern "C" fn() -> *const c_char>(b"pw_get_library_version\0")
        }
        .ok()
        .is_some_and(|version| {
            let p = unsafe { version() };
            !p.is_null() && unsafe { CStr::from_ptr(p) }.to_bytes() == b"1.6.2"
        });
        let mut status = 0;
        let client = unsafe { (api.open)(name.as_ptr(), 1, &mut status) };
        if client.is_null() {
            return Err(format!(
                "Connexion JACK refusée (statut {status}), aucun serveur créé"
            ));
        }
        Ok(Self {
            library: Some(library),
            api,
            client,
            context: None,
            audited_pipewire,
            quarantined: false,
        })
    }
    fn close(&mut self) -> DriverClose {
        if self.client.is_null() {
            return DriverClose {
                quiescent: !self.quarantined,
                error: self
                    .quarantined
                    .then(|| "Nettoyage JACK non confirmé".into()),
            };
        }
        // Consume before the call: a nonzero close may have freed the client.
        let client = std::mem::replace(&mut self.client, ptr::null_mut());
        let deactivate = unsafe { (self.api.deactivate)(client) };
        let close = unsafe { (self.api.close)(client) };
        let quiescent = close == 0 || self.audited_pipewire;
        self.quarantined = !quiescent;
        if quiescent {
            // Both native calls returned; callbacks/loops have quiesced. Drop
            // engine/context first, unload the library only after that.
            if let Some(context) = &mut self.context {
                context
                    .midi_recording
                    .get_mut()
                    .close(context.engine.get_mut());
                context.playback.get_mut().cancel(
                    context.engine.get_mut(),
                    if context.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                        studio_realtime_contracts::PlaybackRejection::StaleEpoch
                    } else {
                        studio_realtime_contracts::PlaybackRejection::BackendStopped
                    },
                );
                context
                    .playback
                    .get_mut()
                    .publish_snapshot(context.engine.get_mut(), true);
            }
            drop(self.context.take());
            drop(self.library.take());
        }
        DriverClose{quiescent,error:(deactivate!=0 || close!=0).then(||format!("Fermeture JACK : deactivate={deactivate}, close={close}, arrêt confirmé={quiescent}"))}
    }
}
impl Drop for NativeOwner {
    fn drop(&mut self) {
        let close = self.close();
        if !close.quiescent {
            // Unknown native API: retain callback referents rather than free
            // memory/code that may still be used. Never reuse the client.
            if let Some(context) = self.context.take() {
                std::mem::forget(context);
            }
            if let Some(library) = self.library.take() {
                std::mem::forget(library);
            }
        }
    }
}
/// No unsafe Send/Sync: construction, all native control calls and destruction
/// are exclusive owner-thread work. Callback accesses only stable Context.
pub struct JackBackend {
    owner: NativeOwner,
    controller: EngineController,
    commands: Producer<TransportPacket>,
    acks: Consumer<TransportAck>,
    outstanding_acks: usize,
    inputs: Producer<InputPacket>,
    retired_captures: Consumer<CaptureSession>,
    midi_recording: MidiCapturePorts,
    playback: PlaybackPorts,
    arm_acks: Consumer<crate::control::CaptureArmAck>,
    outstanding_arm_acks: usize,
    outstanding_captures: usize,
    selection: Option<InputSelection>,
    audio_input_tracks: Vec<u64>,
    monitor_requested: bool,
    monitor_serial: u64,
    metrics: Arc<Metrics>,
    rate: u32,
    #[cfg(feature = "midi-input")]
    midi: Option<MidiAttachment>,
}
#[cfg(feature = "midi-input")]
struct MidiAttachment {
    connector: crate::MidiConnector,
    pending: Option<crate::midi::PendingInput>,
}
#[cfg(feature = "midi-input")]
impl MidiAttachment {
    fn new(
        connector: crate::MidiConnector,
        tag: AudioTag,
        sender: studio_audio_engine::LiveInputSender,
    ) -> Self {
        let pending = connector.prepare_input(tag, sender).ok();
        Self { connector, pending }
    }
    // Exactly one nonblocking attempt on the audio owner. Backpressure never
    // closes JACK or delays sequenced/WAV playback; no native MIDI call here.
    fn retry(&mut self) {
        if let Some(pending) = self.pending.take()
            && let Err((pending, error)) = self.connector.try_connect(pending)
            && error == crate::midi::InputHandoffError::Full
        {
            self.pending = Some(pending);
        }
    }
}
fn publish_transport(c: &Context, engine: &AudioEngine) {
    c.metrics
        .recording_phase
        .store(phase_code(engine.recording_phase()), Ordering::Release);
    c.metrics
        .playing
        .store(engine.is_playing(), Ordering::Release);
    c.metrics
        .position
        .store(engine.position().0, Ordering::Relaxed);
    c.metrics
        .revision
        .store(engine.revision().0, Ordering::Relaxed);
}
extern "C" fn process(frames: u32, arg: *mut c_void) -> c_int {
    process_block(frames, arg, || {})
}
// Production always supplies a zero-sized no-op. The private seam lets tests
// inject a prepared queue publication at the exact boundary without RT waits.
fn process_block(frames: u32, arg: *mut c_void, after_transport: impl FnOnce()) -> c_int {
    // SAFETY: stable Context lives until native close confirms quiescence. JACK
    // serializes process calls; other callbacks use only immutable fields/atomics.
    let c = unsafe { &*arg.cast::<Context>() };
    let engine = unsafe { &mut *c.engine.get() };
    let capture = unsafe { &mut *c.capture.get() };
    let midi_recording = unsafe { &mut *c.midi_recording.get() };
    let playback = unsafe { &mut *c.playback.get() };
    if frames as usize > MAX_BLOCK_FRAMES {
        capture.finish(CaptureEndReason::InvalidInput, engine, true);
        midi_recording.finish(
            studio_realtime_contracts::MidiCaptureEndReason::InvalidInput,
            engine,
            Some(frames),
        );
        c.metrics.fault.store(true, Ordering::Relaxed);
        c.metrics.peak.store(0, Ordering::Relaxed);
        playback.cancel(
            engine,
            if c.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                studio_realtime_contracts::PlaybackRejection::StaleEpoch
            } else {
                studio_realtime_contracts::PlaybackRejection::BackendStopped
            },
        );
        publish_transport(c, engine);
        return 1;
    }
    let l = unsafe { (c.buffer)(c.ports[0], frames) }.cast::<f32>();
    let r = unsafe { (c.buffer)(c.ports[1], frames) }.cast::<f32>();
    if l.is_null() || r.is_null() || l == r {
        capture.finish(CaptureEndReason::BackendLost, engine, true);
        midi_recording.finish(
            studio_realtime_contracts::MidiCaptureEndReason::BackendLost,
            engine,
            Some(frames),
        );
        c.metrics.fault.store(true, Ordering::Relaxed);
        c.metrics.peak.store(0, Ordering::Relaxed);
        if !l.is_null() {
            unsafe { std::slice::from_raw_parts_mut(l, frames as usize) }.fill(0.0);
        }
        if !r.is_null() && r != l {
            unsafe { std::slice::from_raw_parts_mut(r, frames as usize) }.fill(0.0);
        }
        playback.cancel(
            engine,
            if c.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                studio_realtime_contracts::PlaybackRejection::StaleEpoch
            } else {
                studio_realtime_contracts::PlaybackRejection::BackendStopped
            },
        );
        publish_transport(c, engine);
        return 1;
    }
    // Native input may alias output memory; copy both readonly inputs before
    // constructing any mutable output slice. Scratch is owned by this callback.
    let scratch = unsafe { &mut *c.input_scratch.get() };
    let ready = c.input_ready.load(Ordering::Acquire);
    let input = if ready {
        let il = unsafe { (c.buffer)(c.inputs[0], frames) }.cast::<f32>();
        let ir = unsafe { (c.buffer)(c.inputs[1], frames) }.cast::<f32>();
        if il.is_null() || ir.is_null() {
            None
        } else {
            scratch.0[..frames as usize]
                .copy_from_slice(unsafe { std::slice::from_raw_parts(il, frames as usize) });
            scratch.1[..frames as usize]
                .copy_from_slice(unsafe { std::slice::from_raw_parts(ir, frames as usize) });
            Some(AudioInput {
                left: &scratch.0[..frames as usize],
                right: &scratch.1[..frames as usize],
            })
        }
    } else {
        None
    };
    let left = unsafe { std::slice::from_raw_parts_mut(l, frames as usize) };
    let right = unsafe { std::slice::from_raw_parts_mut(r, frames as usize) };
    if c.metrics.fault.load(Ordering::Relaxed) || c.metrics.shutdown.load(Ordering::Relaxed) {
        capture.finish(
            if c.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                CaptureEndReason::InvalidEpoch
            } else {
                CaptureEndReason::BackendLost
            },
            engine,
            true,
        );
        midi_recording.finish(
            if c.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                studio_realtime_contracts::MidiCaptureEndReason::InvalidEpoch
            } else {
                studio_realtime_contracts::MidiCaptureEndReason::BackendLost
            },
            engine,
            Some(frames),
        );
        left.fill(0.0);
        right.fill(0.0);
        c.metrics.peak.store(0, Ordering::Relaxed);
        playback.cancel(
            engine,
            if c.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                studio_realtime_contracts::PlaybackRejection::StaleEpoch
            } else {
                studio_realtime_contracts::PlaybackRejection::BackendStopped
            },
        );
        publish_transport(c, engine);
        return 1;
    }
    if let Some((tag, gate)) = &c.gate
        && !gate.permits(*tag)
    {
        capture.finish(CaptureEndReason::BackendLost, engine, true);
        midi_recording.finish(
            studio_realtime_contracts::MidiCaptureEndReason::BackendLost,
            engine,
            Some(frames),
        );
        left.fill(0.0);
        right.fill(0.0);
        c.metrics.peak.store(0, Ordering::Relaxed);
        playback.cancel(
            engine,
            if c.metrics.capture_fault.load(Ordering::Acquire) == 1 {
                studio_realtime_contracts::PlaybackRejection::StaleEpoch
            } else {
                studio_realtime_contracts::PlaybackRejection::BackendStopped
            },
        );
        publish_transport(c, engine);
        return 0;
    }
    let commands = unsafe { &mut *c.commands.get() };
    let acks = unsafe { &mut *c.acks.get() };
    let pending = unsafe { &mut *c.pending_ack.get() };
    // Plan adoption precedes tagged transport validation, with no time advance.
    engine.process(&mut [], &mut []);
    if let Some(ack) = pending.take()
        && let Err(rtrb::PushError::Full(ack)) = acks.push(ack)
    {
        *pending = Some(ack);
        playback.collect(engine);
        playback.publish_snapshot(engine, false);
        capture.finish(CaptureEndReason::ControlBackpressure, engine, true);
        midi_recording.finish(
            studio_realtime_contracts::MidiCaptureEndReason::ControlBackpressure,
            engine,
            Some(frames),
        );
        left.fill(0.0);
        right.fill(0.0);
        c.metrics.peak.store(0, Ordering::Relaxed);
        publish_transport(c, engine);
        return 0;
    }
    for _ in 0..TRANSPORT_CAPACITY {
        if acks.is_full() {
            break;
        } // reserve the ACK slot before consuming command
        let Ok(packet) = commands.pop() else {
            break;
        };
        let rejection=packet.tag.and_then(|tag|{
            if c.gate.as_ref().is_some_and(|(_,gate)|gate.desired_tag()!=Some(tag) || !gate.permits(tag)) || tag.epoch!=engine.epoch() || tag.rate!=c.rate {Some(TransportRejection::StaleTag)}
            else if tag.revision!=engine.revision() && !matches!(packet.operation, TransportOperation::Stop | TransportOperation::StopAt(_) | TransportOperation::Play(false) | TransportOperation::CancelPlayback) && !matches!(packet.operation, TransportOperation::Metronome(control) if !control.enabled()){Some(TransportRejection::WrongRevision)}
            else if matches!(packet.operation,TransportOperation::Loop(Some((start,end))) if start<0 || end<=start || end.checked_sub(start).is_none()){Some(TransportRejection::InvalidLoop)}else{None}
        }).or_else(|| {
            if matches!(packet.operation, TransportOperation::Metronome(control) if control.enabled())
                && !engine.metronome_available() {
                Some(TransportRejection::MetronomeUnavailable)
            } else { None }
        });
        if rejection.is_none() {
            let cancels = matches!(
                packet.operation,
                TransportOperation::Stop
                    | TransportOperation::StopAt(_)
                    | TransportOperation::Play(false)
                    | TransportOperation::Seek(_)
            ) || matches!(packet.operation, TransportOperation::Loop(next) if next.filter(|&(start,end)| start>=0 && end>start && end.checked_sub(start).is_some()) != engine.loop_range().map(|p| (p.start.0, p.end.0)));
            if cancels {
                capture.cancel_serial = capture.cancel_serial.max(packet.id);
                midi_recording.cancel(packet.id);
            }
            match packet.operation {
                TransportOperation::Seek(_)
                | TransportOperation::Stop
                | TransportOperation::StopAt(_) => playback.cancel_prefix(
                    packet.id,
                    studio_realtime_contracts::PlaybackRejection::Seek,
                ),
                TransportOperation::Loop(next)
                    if next
                        != engine
                            .loop_range()
                            .map(|range| (range.start.0, range.end.0)) =>
                {
                    playback.cancel_prefix(
                        packet.id,
                        studio_realtime_contracts::PlaybackRejection::LoopChanged,
                    )
                }
                _ => {}
            }
            match packet.operation {
                TransportOperation::Stop | TransportOperation::StopAt(_) => {
                    capture.finish(CaptureEndReason::TransportStopped, engine, false);
                    midi_recording.finish(
                        studio_realtime_contracts::MidiCaptureEndReason::TransportStopped,
                        engine,
                        None,
                    );
                    engine.play(false);
                    let position = match packet.operation {
                        TransportOperation::StopAt(frame) => frame,
                        _ => 0,
                    };
                    engine.seek(TransportPosition(position));
                }
                TransportOperation::Play(v) => {
                    if !v {
                        capture.finish(CaptureEndReason::TransportStopped, engine, false);
                        midi_recording.finish(
                            studio_realtime_contracts::MidiCaptureEndReason::TransportStopped,
                            engine,
                            None,
                        );
                    }
                    engine.play(v)
                }
                TransportOperation::Seek(v) => {
                    capture.finish(CaptureEndReason::Seek, engine, false);
                    midi_recording.finish(
                        studio_realtime_contracts::MidiCaptureEndReason::Seek,
                        engine,
                        None,
                    );
                    engine.seek(TransportPosition(v));
                }
                TransportOperation::Loop(v) => {
                    let next = v
                        .filter(|&(start, end)| {
                            start >= 0 && end > start && end.checked_sub(start).is_some()
                        })
                        .map(|(start, end)| studio_realtime_contracts::CaptureLoop {
                            start: TransportPosition(start),
                            end: TransportPosition(end),
                        });
                    if next != engine.loop_range() {
                        capture.finish(CaptureEndReason::LoopChanged, engine, false);
                        midi_recording.finish(
                            studio_realtime_contracts::MidiCaptureEndReason::LoopChanged,
                            engine,
                            None,
                        );
                    }
                    engine.set_loop(v);
                }
                TransportOperation::Metronome(control) => {
                    // Availability was checked before adoption. This is a Copy
                    // update and never changes capture or musical processor state.
                    engine.set_metronome(control);
                }
                TransportOperation::CancelPlayback => playback.cancel_owner_prefix(
                    engine,
                    packet.id,
                    studio_realtime_contracts::PlaybackRejection::Cancelled,
                ),
            }
        }
        if let Some(tag) = packet.tag {
            let ack = TransportAck {
                id: packet.id,
                tag,
                operation: packet.operation,
                result: rejection.map_or(Ok(()), Err),
            };
            if let Err(rtrb::PushError::Full(ack)) = acks.push(ack) {
                *pending = Some(ack);
                break;
            }
        }
    }
    after_transport();
    let input_error = match input {
        None => Some(CaptureEndReason::InputLost),
        Some(input) if input.left.iter().chain(input.right).any(|v| !v.is_finite()) => {
            Some(CaptureEndReason::InvalidInput)
        }
        Some(_) => None,
    };
    let midi_capture_active = midi_recording
        .active
        .as_ref()
        .is_some_and(|endpoint| !endpoint.control_ended());
    let monitor_completed = capture.adopt(engine, &c.gate, input_error, midi_capture_active);
    midi_recording.adopt(engine, &c.gate, frames != 0);
    if capture.last_reposition_id != 0 {
        playback.cancel_prefix(
            capture.last_reposition_id,
            studio_realtime_contracts::PlaybackRejection::Seek,
        );
    }
    playback.adopt(engine, &c.gate);
    c.monitor_active
        .store(engine.input_monitor().is_some(), Ordering::Release);
    if let Some(serial) = monitor_completed {
        c.monitor_completed.store(serial, Ordering::Release);
    }
    if let Some(active) = &capture.active
        && !active.endpoint.control_ended()
    {
        let reason = if !engine.accepts_audio_input(active.endpoint.spec().track) {
            Some(CaptureEndReason::InvalidInput)
        } else {
            input_error
        };
        if let Some(reason) = reason {
            capture.finish(reason, engine, true);
        }
    }
    let clock = match engine.preview_block(frames) {
        Ok(clock) => Some(clock),
        Err(_) => {
            capture.finish(CaptureEndReason::InvalidTimeline, engine, true);
            midi_recording.finish(
                studio_realtime_contracts::MidiCaptureEndReason::InvalidInput,
                engine,
                Some(frames),
            );
            engine.preview_block(frames).ok()
        }
    };
    if clock.is_some()
        && capture.active.is_none()
        && midi_recording.active.is_none()
        && engine.recording_phase().is_none()
    {
        // Plain listening may prime a cold seek without consuming its first
        // musical block. Recording and count-in keep the agreed clock below.
        engine.process_input_current(left, right, input);
    } else if let Some(clock) = clock {
        if let Some(input) = input {
            let device = c.last_frame_time.map(|last| unsafe { last(c.client) });
            capture.capture_block(clock, input, device);
        }
        engine.process_clocked_input_current_with_midi_capture(
            left,
            right,
            input,
            clock,
            midi_recording.active.as_mut(),
        );
        if capture
            .active
            .as_ref()
            .is_some_and(|s| s.program.is_some() && s.endpoint.control_ended())
        {
            // Keep natural PunchOut phase until retirement; errors/cancellation
            // release any held CountIn immediately after the agreed block.
            if engine.recording_phase() != Some(RecordingPhase::Finishing) {
                engine.cancel_recording_program();
            }
        }
    } else {
        left.fill(0.0);
        right.fill(0.0);
    }
    playback.collect(engine);
    playback.publish_snapshot(engine, false);
    publish_transport(c, engine);
    c.metrics
        .sequence_overflows
        .store(engine.metrics().sequence_overflows, Ordering::Relaxed);
    c.metrics
        .effect_failures
        .store(engine.metrics().effect_failures, Ordering::Relaxed);
    let mut peak = 0.0_f32;
    for i in 0..left.len() {
        peak = peak.max(left[i].abs()).max(right[i].abs());
    }
    c.metrics.peak.store(peak.to_bits(), Ordering::Relaxed);
    0
}
extern "C" fn change_size(size: u32, arg: *mut c_void) -> c_int {
    let c = unsafe { &*arg.cast::<Context>() };
    c.metrics.quantum.store(size, Ordering::Relaxed);
    if size as usize > MAX_BLOCK_FRAMES {
        c.metrics.fault.store(true, Ordering::Relaxed);
    }
    0
}
extern "C" fn change_rate(rate: u32, arg: *mut c_void) -> c_int {
    let c = unsafe { &*arg.cast::<Context>() };
    if rate != c.rate {
        c.metrics.capture_fault.store(1, Ordering::Release);
        c.metrics.fault.store(true, Ordering::Relaxed);
    }
    0
}
extern "C" fn xrun(arg: *mut c_void) -> c_int {
    let c = unsafe { &*arg.cast::<Context>() };
    c.metrics.xruns.fetch_add(1, Ordering::Relaxed);
    0
}
extern "C" fn shutdown(arg: *mut c_void) {
    let c = unsafe { &*arg.cast::<Context>() };
    c.metrics.peak.store(0, Ordering::Relaxed);
    c.metrics.shutdown.store(true, Ordering::Relaxed);
}
impl JackBackend {
    pub(crate) fn request_playback(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: studio_realtime_contracts::PlaybackRequest,
    ) -> Result<(), String> {
        if self.owner.client.is_null()
            || self.metrics.shutdown.load(Ordering::Acquire)
            || self.metrics.fault.load(Ordering::Acquire)
        {
            return Err("Moteur JACK arrêté ou en défaut".into());
        }
        self.playback.send(id, tag, request)
    }
    pub(crate) fn try_playback_ack(&mut self) -> Option<crate::control::PlaybackDriverAck> {
        self.playback.try_ack()
    }
    pub(crate) fn request_playback_batch(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: studio_realtime_contracts::PlaybackBatchRequest,
    ) -> Result<(), String> {
        if self.owner.client.is_null()
            || self.metrics.shutdown.load(Ordering::Acquire)
            || self.metrics.fault.load(Ordering::Acquire)
        {
            return Err("Moteur JACK arrêté ou en défaut".into());
        }
        self.playback.send_batch(id, tag, request)
    }
    pub(crate) fn try_playback_receipt(&mut self) -> Option<crate::control::PlaybackDriverReceipt> {
        self.playback.try_receipt()
    }
    pub(crate) fn try_playback_snapshot(
        &mut self,
    ) -> Option<studio_realtime_contracts::PlaybackSnapshot> {
        self.playback.try_snapshot()
    }
    pub(crate) fn try_meters(&mut self) -> Option<studio_realtime_contracts::MeterSnapshot> {
        if self.metrics.shutdown.load(Ordering::Acquire)
            || self.metrics.fault.load(Ordering::Acquire)
        {
            return None;
        }
        self.controller.try_meters()
    }
    pub fn probe() -> Result<(u32, u32), String> {
        Self::probe_for_control().map_err(|(error, _)| error)
    }
    pub(crate) fn probe_for_control() -> Result<(u32, u32), (String, bool)> {
        let mut owner = NativeOwner::open(c"Studio-probe").map_err(|e| (e, true))?;
        let rate = unsafe { (owner.api.rate)(owner.client) };
        let quantum = unsafe { (owner.api.quantum)(owner.client) };
        let close = owner.close();
        if let Some(error) = close.error {
            return Err((error, close.quiescent));
        }
        if !(8000..=192000).contains(&rate) || quantum == 0 || quantum as usize > MAX_BLOCK_FRAMES {
            return Err(("Fréquence/quantum JACK hors capacités".into(), true));
        }
        Ok((rate, quantum))
    }
    pub fn open(prepare: impl FnOnce(u32) -> Result<RenderPlan, String>) -> Result<Self, String> {
        Self::open_internal(prepare, None, None).map_err(|(error, _)| error)
    }
    pub(crate) fn open_control(
        tag: AudioTag,
        plan: RenderPlan,
        gate: AudioGate,
    ) -> Result<Self, (String, bool)> {
        Self::open_internal(
            |actual| {
                if actual == tag.rate {
                    Ok(plan)
                } else {
                    Err("Fréquence JACK modifiée : reprendre la préparation".into())
                }
            },
            Some((tag, gate)),
            None,
        )
    }
    #[cfg(feature = "midi-input")]
    pub(crate) fn open_control_with_midi(
        tag: AudioTag,
        plan: RenderPlan,
        gate: AudioGate,
        midi: &crate::MidiConnector,
    ) -> Result<Self, (String, bool)> {
        let (sender, input) = studio_audio_engine::live_input_pair(
            midi.safety().clone(),
            tag.generation,
            tag.epoch,
            tag.rate,
        );
        let mut backend = Self::open_internal(
            |actual| {
                if actual == tag.rate {
                    Ok(plan)
                } else {
                    Err("Fréquence JACK modifiée : reprendre la préparation".into())
                }
            },
            Some((tag, gate)),
            Some(input),
        )?;
        backend.midi = Some(MidiAttachment::new(midi.clone(), tag, sender));
        backend.midi.as_mut().unwrap().retry();
        Ok(backend)
    }
    fn open_internal(
        prepare: impl FnOnce(u32) -> Result<RenderPlan, String>,
        gate: Option<(AudioTag, AudioGate)>,
        live_input: Option<LiveInputReceiver>,
    ) -> Result<Self, (String, bool)> {
        let mut owner = NativeOwner::open(c"Studio").map_err(|e| (e, true))?;
        let api = owner.api;
        let client = owner.client;
        let result = (|| {
            let rate = unsafe { (api.rate)(client) };
            let quantum = unsafe { (api.quantum)(client) };
            if !(8000..=192000).contains(&rate)
                || quantum == 0
                || quantum as usize > MAX_BLOCK_FRAMES
            {
                return Err("Fréquence/quantum JACK hors capacités".into());
            }
            let plan = prepare(rate)?;
            let plan = if let Some((tag, _)) = &gate {
                plan.with_playback_generation(tag.generation)?
            } else {
                plan
            };
            if plan.sample_rate() != rate
                || unsafe { (api.rate)(client) } != rate
                || unsafe { (api.quantum)(client) } as usize > MAX_BLOCK_FRAMES
            {
                return Err("Fréquence/quantum modifié pendant préparation".into());
            }
            let initial_revision = plan.revision().0;
            let audio_input_tracks = plan.audio_input_tracks().collect::<Vec<_>>();
            let (controller, mut engine) = engine_pair(plan);
            if let Some(input) = live_input {
                engine
                    .attach_live_input(input)
                    .map_err(|_| "Entrée live déjà attachée".to_string())?
            }
            let (commands, consumer) = RingBuffer::new(TRANSPORT_CAPACITY);
            let (ack_sender, acks) = RingBuffer::new(TRANSPORT_CAPACITY);
            let (inputs, input_receiver) = RingBuffer::new(INPUT_CAPACITY);
            let (retired_sender, retired_captures) = RingBuffer::new(INPUT_CAPACITY);
            let (arm_ack_sender, arm_acks) = RingBuffer::new(INPUT_CAPACITY);
            let (midi_runtime, midi_recording) = MidiCaptureRuntime::pair();
            let (playback_runtime, playback) = PlaybackRuntime::pair();
            let metrics = Arc::new(Metrics::default());
            metrics.revision.store(initial_revision, Ordering::Relaxed);
            metrics.quantum.store(quantum, Ordering::Relaxed);
            owner.context = Some(Box::new(Context {
                engine: UnsafeCell::new(engine),
                commands: UnsafeCell::new(consumer),
                acks: UnsafeCell::new(ack_sender),
                pending_ack: UnsafeCell::new(None),
                gate,
                metrics: Arc::clone(&metrics),
                ports: [ptr::null_mut(); 2],
                buffer: api.buffer,
                rate,
                inputs: [ptr::null_mut(); 2],
                input_ready: AtomicBool::new(false),
                monitor_active: AtomicBool::new(false),
                monitor_completed: AtomicU64::new(0),
                input_scratch: UnsafeCell::new(([0.; MAX_BLOCK_FRAMES], [0.; MAX_BLOCK_FRAMES])),
                capture: UnsafeCell::new(CaptureRuntime {
                    incoming: input_receiver,
                    retired: retired_sender,
                    pending: None,
                    active: None,
                    arm_acks: arm_ack_sender,
                    pending_arm_ack: None,
                    cancel_serial: 0,
                    last_reposition_id: 0,
                }),
                midi_recording: UnsafeCell::new(midi_runtime),
                playback: UnsafeCell::new(playback_runtime),
                client,
                last_frame_time: api.last_frame_time,
            }));
            let context = owner.context.as_mut().ok_or("Contexte absent")?;
            for (i, name) in [c"out_L", c"out_R"].iter().enumerate() {
                context.ports[i] = unsafe {
                    (api.register)(
                        client,
                        name.as_ptr(),
                        c"32 bit float mono audio".as_ptr(),
                        2,
                        0,
                    )
                };
                if context.ports[i].is_null() {
                    return Err("Création ports audio impossible".into());
                }
            }
            for (i, name) in [c"in_L", c"in_R"].iter().enumerate() {
                context.inputs[i] = unsafe {
                    (api.register)(
                        client,
                        name.as_ptr(),
                        c"32 bit float mono audio".as_ptr(),
                        1,
                        0,
                    )
                };
                if context.inputs[i].is_null() {
                    return Err("Création ports d'entrée audio impossible".into());
                }
            }
            let arg = (&mut **context as *mut Context).cast();
            if unsafe { (api.process)(client, process, arg) } != 0
                || unsafe { (api.buffer_size)(client, change_size, arg) } != 0
                || unsafe { (api.sample_rate)(client, change_rate, arg) } != 0
                || unsafe { (api.xrun)(client, xrun, arg) } != 0
            {
                return Err("Enregistrement callbacks JACK impossible".into());
            }
            unsafe { (api.shutdown)(client, shutdown, arg) };
            if unsafe { (api.activate)(client) } != 0 {
                return Err("Activation JACK impossible".into());
            }
            let list = unsafe {
                (api.ports)(
                    client,
                    ptr::null(),
                    c"32 bit float mono audio".as_ptr(),
                    1 | 4,
                )
            };
            if !list.is_null() {
                for i in 0..2 {
                    let dest = unsafe { *list.add(i) };
                    if dest.is_null() {
                        break;
                    }
                    let from = unsafe { (api.port_name)(context.ports[i]) };
                    if !from.is_null() {
                        unsafe { (api.connect)(client, from, dest) };
                    }
                }
                unsafe { (api.free)(list.cast()) };
            }
            Ok((
                controller,
                commands,
                acks,
                metrics,
                rate,
                inputs,
                retired_captures,
                arm_acks,
                audio_input_tracks,
                midi_recording,
                playback,
            ))
        })();
        match result {
            Ok((
                controller,
                commands,
                acks,
                metrics,
                rate,
                inputs,
                retired_captures,
                arm_acks,
                audio_input_tracks,
                midi_recording,
                playback,
            )) => Ok(Self {
                owner,
                controller,
                commands,
                acks,
                outstanding_acks: 0,
                inputs,
                retired_captures,
                outstanding_captures: 0,
                midi_recording,
                playback,
                arm_acks,
                outstanding_arm_acks: 0,
                selection: None,
                audio_input_tracks,
                monitor_requested: false,
                monitor_serial: 0,
                metrics,
                rate,
                #[cfg(feature = "midi-input")]
                midi: None,
            }),
            Err(error) => {
                let close = owner.close();
                Err((
                    if let Some(cleanup) = close.error {
                        format!("{error} ; {cleanup}")
                    } else {
                        error
                    },
                    close.quiescent,
                ))
            }
        }
    }
    /// Native owner only; no connection is created by discovery.
    pub fn discover_inputs(&mut self) -> Result<Vec<AudioInputPort>, String> {
        if self.owner.client.is_null() {
            return Err("JACK fermé".into());
        }
        // JACK may rename our client (e.g. Studio-01). Identify our own ports
        // from their actual handles, never a requested client-name prefix.
        let context = self.owner.context.as_ref().ok_or("JACK sans contexte")?;
        let mut own_outputs = Vec::with_capacity(2);
        for port in context.ports {
            let pointer = unsafe { (self.owner.api.port_name)(port) };
            if pointer.is_null() {
                return Err("Nom de sortie JACK absent".into());
            }
            let (name, truncated) = unsafe { bounded_port_name(pointer) };
            if truncated || name.is_empty() {
                return Err("Nom de sortie JACK invalide".into());
            }
            own_outputs.push(name);
        }
        let list = unsafe {
            (self.owner.api.ports)(
                self.owner.client,
                ptr::null(),
                c"32 bit float mono audio".as_ptr(),
                2,
            )
        };
        let mut ports = Vec::with_capacity(64);
        if !list.is_null() {
            for index in 0..64 {
                let name = unsafe { *list.add(index) };
                if name.is_null() {
                    break;
                }
                let (name, truncated) = unsafe { bounded_port_name(name) };
                if !truncated
                    && !name.is_empty()
                    && !name.contains('\u{fffd}')
                    && !own_outputs.contains(&name)
                {
                    ports.push(AudioInputPort { name });
                }
            }
            unsafe { (self.owner.api.free)(list.cast()) };
        }
        Ok(ports)
    }
    fn select_inputs(&mut self, selection: &InputSelection) -> Result<(), String> {
        if self.selection.as_ref() == Some(selection) {
            return Ok(());
        }
        if self.outstanding_captures != 0
            || (self.monitor_requested
                && self.owner.context.as_ref().is_some_and(|context| {
                    context.monitor_completed.load(Ordering::Acquire) < self.monitor_serial
                }))
            || self
                .owner
                .context
                .as_ref()
                .is_some_and(|context| context.monitor_active.load(Ordering::Acquire))
        {
            return Err("Entrées réservées par une prise/monitoring en cours de drainage".into());
        }
        let catalog = self.discover_inputs()?;
        for name in std::iter::once(&selection.left).chain(selection.right.iter()) {
            if name.is_empty()
                || name.len() > 256
                || name.as_bytes().contains(&0)
                || !catalog.iter().any(|port| port.name == *name)
            {
                return Err("Port d'entrée absent du catalogue JACK actuel".into());
            }
        }
        let context = self.owner.context.as_ref().ok_or("JACK sans contexte")?;
        context.input_ready.store(false, Ordering::Release);
        if let Some(previous) = &self.selection {
            for (index, name) in [
                &previous.left,
                previous.right.as_ref().unwrap_or(&previous.left),
            ]
            .iter()
            .enumerate()
            {
                let from =
                    std::ffi::CString::new(name.as_str()).map_err(|_| "Nom de port invalide")?;
                let to = unsafe { (self.owner.api.port_name)(context.inputs[index]) };
                if !to.is_null() {
                    unsafe { (self.owner.api.disconnect)(self.owner.client, from.as_ptr(), to) };
                }
            }
        }
        let mut failure = None;
        for (index, name) in [
            &selection.left,
            selection.right.as_ref().unwrap_or(&selection.left),
        ]
        .iter()
        .enumerate()
        {
            let from = std::ffi::CString::new(name.as_str()).map_err(|_| "Nom de port invalide")?;
            let to = unsafe { (self.owner.api.port_name)(context.inputs[index]) };
            if to.is_null() {
                failure = Some("Nom du port d'entrée JACK absent".to_string());
                break;
            }
            let result = unsafe { (self.owner.api.connect)(self.owner.client, from.as_ptr(), to) };
            if result != 0 && result != 17 {
                failure = Some(format!("Connexion entrée JACK refusée ({result})"));
                break;
            }
        }
        if let Some(error) = failure {
            // A partial connection must not survive a failed explicit action.
            for (index, name) in [
                &selection.left,
                selection.right.as_ref().unwrap_or(&selection.left),
            ]
            .iter()
            .enumerate()
            {
                let from =
                    std::ffi::CString::new(name.as_str()).map_err(|_| "Nom de port invalide")?;
                let to = unsafe { (self.owner.api.port_name)(context.inputs[index]) };
                if !to.is_null() {
                    unsafe { (self.owner.api.disconnect)(self.owner.client, from.as_ptr(), to) };
                }
            }
            if let Some(previous) = &self.selection {
                for (index, name) in [
                    &previous.left,
                    previous.right.as_ref().unwrap_or(&previous.left),
                ]
                .iter()
                .enumerate()
                {
                    let from = std::ffi::CString::new(name.as_str())
                        .map_err(|_| "Nom de port invalide")?;
                    let to = unsafe { (self.owner.api.port_name)(context.inputs[index]) };
                    if !to.is_null() {
                        unsafe { (self.owner.api.connect)(self.owner.client, from.as_ptr(), to) };
                    }
                }
            }
            self.poll_inputs();
            return Err(error);
        }
        self.selection = Some(selection.clone());
        context.input_ready.store(true, Ordering::Release);
        Ok(())
    }
    #[allow(
        clippy::result_large_err,
        reason = "capture endpoint is returned intact before admission"
    )]
    pub fn arm_capture(
        &mut self,
        id: u64,
        tag: crate::control::AudioTag,
        endpoint: studio_audio_engine::CaptureRt,
        selection: crate::control::InputSelection,
        program: studio_realtime_contracts::PreparedRecording,
    ) -> Result<(), (studio_audio_engine::CaptureRt, String)> {
        if id == 0
            || program.validate().is_err()
            || program.spec() != endpoint.spec()
            || program.revision() != tag.revision
            || endpoint.spec().epoch != tag.epoch
            || endpoint.spec().sample_rate != tag.rate
            || !self.audio_input_tracks.contains(&endpoint.spec().track)
            || endpoint.spec().channels == studio_realtime_contracts::CaptureChannels::Stereo
                && selection.right.is_none()
        {
            return Err((
                endpoint,
                "Armement incompatible avec programme/époque/piste/entrées".into(),
            ));
        }
        if self.outstanding_captures == INPUT_CAPACITY
            || self.outstanding_arm_acks == INPUT_CAPACITY
            || self.inputs.is_full()
            || self.inputs.is_abandoned()
            || self.arm_acks.is_abandoned()
        {
            return Err((
                endpoint,
                "Capacité d’armement/retours pleine ou moteur arrêté".into(),
            ));
        }
        if let Err(error) = self.select_inputs(&selection) {
            return Err((endpoint, error));
        }
        let packet = InputPacket::Arm {
            id,
            tag,
            session: CaptureSession {
                endpoint,
                program: Some(program),
            },
        };
        match self.inputs.push(packet) {
            Ok(()) => {
                self.outstanding_captures += 1;
                self.outstanding_arm_acks += 1;
                Ok(())
            }
            Err(rtrb::PushError::Full(InputPacket::Arm { session, .. })) => {
                Err((session.endpoint, "File d’armement pleine".into()))
            }
            Err(_) => unreachable!("same owned Arm packet returned by SPSC"),
        }
    }
    pub fn try_arm_ack(&mut self) -> Option<crate::control::CaptureArmAck> {
        let ack = self.arm_acks.pop().ok()?;
        self.outstanding_arm_acks = self.outstanding_arm_acks.saturating_sub(1);
        Some(ack)
    }
    #[allow(
        clippy::result_large_err,
        reason = "prepared endpoint returned intact before admission"
    )]
    pub fn begin_capture(
        &mut self,
        tag: AudioTag,
        endpoint: CaptureRt,
        selection: InputSelection,
    ) -> Result<(), (CaptureRt, String)> {
        if endpoint.spec().epoch != tag.epoch
            || endpoint.spec().sample_rate != tag.rate
            || !self.audio_input_tracks.contains(&endpoint.spec().track)
            || endpoint.spec().channels == studio_realtime_contracts::CaptureChannels::Stereo
                && selection.right.is_none()
        {
            return Err((
                endpoint,
                "Capture incompatible avec époque/fréquence/piste/entrées".into(),
            ));
        }
        if self.outstanding_captures == INPUT_CAPACITY
            || self.inputs.is_full()
            || self.inputs.is_abandoned()
        {
            return Err((
                endpoint,
                "File d'entrées/retours pleine ou moteur arrêté".into(),
            ));
        }
        if let Err(error) = self.select_inputs(&selection) {
            return Err((endpoint, error));
        }
        match self.inputs.push(InputPacket::Capture(tag, endpoint)) {
            Ok(()) => {
                self.outstanding_captures += 1;
                Ok(())
            }
            Err(rtrb::PushError::Full(InputPacket::Capture(_, endpoint))) => {
                Err((endpoint, "File de capture pleine".into()))
            }
            Err(rtrb::PushError::Full(InputPacket::Monitor(_, _, _) | InputPacket::Arm { .. })) => {
                unreachable!("capture packet returned intact")
            }
        }
    }
    pub fn set_input_monitor(
        &mut self,
        tag: AudioTag,
        route: Option<InputMonitorRoute>,
        selection: InputSelection,
    ) -> Result<(), String> {
        if route.is_some_and(|route| {
            !self.audio_input_tracks.contains(&route.track)
                || route.channels == studio_realtime_contracts::CaptureChannels::Stereo
                    && selection.right.is_none()
        }) {
            return Err("Monitoring incompatible avec piste audio/entrées".into());
        }
        if self.inputs.is_full() || self.inputs.is_abandoned() {
            return Err("File de monitoring pleine ou moteur arrêté".into());
        }
        let serial = self
            .monitor_serial
            .checked_add(1)
            .ok_or("Identifiants de monitoring épuisés")?;
        if route.is_some() {
            self.select_inputs(&selection)?;
        }
        self.inputs
            .push(InputPacket::Monitor(tag, route, serial))
            .map_err(|_| "File de monitoring pleine".to_string())?;
        self.monitor_requested = route.is_some();
        self.monitor_serial = serial;
        Ok(())
    }
    fn collect_captures(&mut self) -> usize {
        let mut count = 0;
        while let Ok(endpoint) = self.retired_captures.pop() {
            drop(endpoint);
            count += 1;
        }
        self.outstanding_captures = self.outstanding_captures.saturating_sub(count);
        count
    }
    // Polling notices a disconnected selected source, not silence. The loss
    // timestamp is the next observed callback; unavailable sample count stays None.
    fn poll_inputs(&self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let Some(context) = &self.owner.context else {
            return;
        };
        if self.owner.client.is_null() || self.metrics.shutdown.load(Ordering::Relaxed) {
            return;
        }
        let mut connected = true;
        for (index, expected) in [
            &selection.left,
            selection.right.as_ref().unwrap_or(&selection.left),
        ]
        .iter()
        .enumerate()
        {
            let list =
                unsafe { (self.owner.api.connections)(self.owner.client, context.inputs[index]) };
            let mut found = false;
            if !list.is_null() {
                for n in 0..64 {
                    let name = unsafe { *list.add(n) };
                    if name.is_null() {
                        break;
                    }
                    let (name, truncated) = unsafe { bounded_port_name(name) };
                    if !truncated && name == **expected {
                        found = true;
                    }
                }
                unsafe { (self.owner.api.free)(list.cast()) };
            }
            connected &= found;
        }
        context.input_ready.store(connected, Ordering::Release);
    }
    fn send(&mut self, operation: TransportOperation) -> Result<(), String> {
        self.commands
            .push(TransportPacket {
                id: 0,
                tag: None,
                operation,
            })
            .map_err(|_| "File de transport pleine ; action refusée".into())
    }
    pub(crate) fn send_tagged(
        &mut self,
        id: u64,
        tag: AudioTag,
        operation: TransportOperation,
    ) -> Result<(), String> {
        if self.outstanding_acks == TRANSPORT_CAPACITY {
            return Err("Capacité ACK transport pleine".into());
        }
        self.commands
            .push(TransportPacket {
                id,
                tag: Some(tag),
                operation,
            })
            .map_err(|_| "File transport pleine".to_string())?;
        self.outstanding_acks += 1;
        Ok(())
    }
    pub(crate) fn try_transport_ack(&mut self) -> Option<TransportAck> {
        let ack = self.acks.pop().ok()?;
        self.outstanding_acks = self.outstanding_acks.saturating_sub(1);
        Some(ack)
    }
    pub(crate) fn close_control(&mut self) -> DriverClose {
        self.controller.collect_retired();
        let close = self.owner.close();
        #[cfg(feature = "midi-input")]
        if close.quiescent {
            self.midi.take();
        }
        close
    }
}
impl AudioBackend for JackBackend {
    fn stop(&mut self) -> Result<(), String> {
        self.send(TransportOperation::Stop)
    }
    fn play(&mut self, v: bool) -> Result<(), String> {
        self.send(TransportOperation::Play(v))
    }
    fn seek(&mut self, v: i64) -> Result<(), String> {
        self.send(TransportOperation::Seek(v))
    }
    fn set_loop(&mut self, v: Option<(i64, i64)>) -> Result<(), String> {
        self.send(TransportOperation::Loop(v))
    }
    fn set_metronome(
        &mut self,
        control: studio_realtime_contracts::MetronomeControl,
    ) -> Result<(), String> {
        self.send(TransportOperation::Metronome(control))
    }
    fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan> {
        let tracks = plan.audio_input_tracks().collect();
        self.controller.publish(plan)?;
        self.audio_input_tracks = tracks;
        Ok(())
    }
    fn collect_retired(&mut self) -> usize {
        #[cfg(feature = "midi-input")]
        if let Some(midi) = &mut self.midi {
            midi.retry();
        }
        self.controller.collect_retired() + self.collect_captures() + self.collect_midi_captures()
    }
    fn status(&self) -> AudioStatus {
        self.poll_inputs();
        let shutdown = self.metrics.shutdown.load(Ordering::Relaxed);
        let mut outputs = Vec::new();
        let mut truncated = false;
        if !shutdown
            && !self.owner.client.is_null()
            && let Some(context) = &self.owner.context
        {
            for port in context.ports {
                let list = unsafe { (self.owner.api.connections)(self.owner.client, port) };
                if !list.is_null() {
                    for i in 0..65 {
                        let name = unsafe { *list.add(i) };
                        if name.is_null() {
                            break;
                        }
                        let (name, name_truncated) = unsafe { bounded_port_name(name) };
                        truncated |= name_truncated;
                        outputs.push(name);
                        if outputs.len() == 65 {
                            break;
                        }
                    }
                    unsafe { (self.owner.api.free)(list.cast()) };
                }
                if outputs.len() > 64 {
                    break;
                }
            }
        }
        truncated |= outputs.len() > 64;
        if truncated {
            outputs.truncate(63);
            outputs.push("[connexions/noms tronqués]".into());
        }
        AudioStatus {
            position: self.metrics.position.load(Ordering::Relaxed),
            peak: f32::from_bits(self.metrics.peak.load(Ordering::Relaxed)),
            xruns: self.metrics.xruns.load(Ordering::Relaxed),
            sequence_overflows: self.metrics.sequence_overflows.load(Ordering::Relaxed),
            effect_failures: self.metrics.effect_failures.load(Ordering::Relaxed),
            fault: self.metrics.fault.load(Ordering::Relaxed),
            shutdown,
            revision: self.metrics.revision.load(Ordering::Relaxed),
            sample_rate: self.rate,
            quantum: self.metrics.quantum.load(Ordering::Relaxed),
            outputs,
            recording_phase: phase_from(self.metrics.recording_phase.load(Ordering::Acquire)),
            playing: Some(self.metrics.playing.load(Ordering::Acquire)),
        }
    }
}
impl Drop for JackBackend {
    fn drop(&mut self) {
        self.controller.collect_retired();
        let _ = self.owner.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
    };
    use studio_audio_engine::PreparedClip;
    use studio_realtime_contracts::{EngineEpoch, ProjectRevision};
    thread_local! {
        static IN_RT: Cell<bool> = const { Cell::new(false) };
        static ALLOC: Cell<usize> = const { Cell::new(0) };
        static FREE: Cell<usize> = const { Cell::new(0) };
        static BUFFER_CALLS: Cell<usize> = const { Cell::new(0) };
    }
    struct Observed;
    // SAFETY: delegates every allocation to System, observing only this thread.
    unsafe impl GlobalAlloc for Observed {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            IN_RT.with(|rt| {
                if rt.get() {
                    ALLOC.with(|n| n.set(n.get() + 1));
                }
            });
            unsafe { System.alloc(l) }
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            IN_RT.with(|rt| {
                if rt.get() {
                    ALLOC.with(|n| n.set(n.get() + 1));
                }
            });
            unsafe { System.alloc_zeroed(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            IN_RT.with(|rt| {
                if rt.get() {
                    FREE.with(|n| n.set(n.get() + 1));
                }
            });
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            IN_RT.with(|rt| {
                if rt.get() {
                    ALLOC.with(|n| n.set(n.get() + 1));
                    FREE.with(|n| n.set(n.get() + 1));
                }
            });
            unsafe { System.realloc(p, l, n) }
        }
    }
    #[global_allocator]
    static OBSERVED: Observed = Observed;
    #[test]
    fn allocator_observer_detects_real_allocations_and_deallocations() {
        ALLOC.with(|n| n.set(0));
        FREE.with(|n| n.set(0));
        IN_RT.with(|rt| rt.set(true));
        let value = std::hint::black_box(Box::new(37_u64));
        drop(std::hint::black_box(value));
        IN_RT.with(|rt| rt.set(false));
        assert!(ALLOC.with(Cell::get) > 0);
        assert!(FREE.with(Cell::get) > 0);
    }
    fn rt<T>(action: impl FnOnce() -> T) -> T {
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                IN_RT.with(|rt| rt.set(false));
            }
        }
        ALLOC.with(|n| n.set(0));
        FREE.with(|n| n.set(0));
        IN_RT.with(|rt| rt.set(true));
        let guard = Guard;
        let output = action();
        drop(guard);
        assert_eq!(
            (ALLOC.with(Cell::get), FREE.with(Cell::get)),
            (0, 0),
            "RT allocated/freed Rust heap"
        );
        output
    }
    unsafe extern "C" fn fixture_buffer(port: *mut Port, _: u32) -> *mut c_void {
        BUFFER_CALLS.with(|n| n.set(n.get() + 1));
        port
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
                id: 1,
                track_id: 1,
                start_frame: 0,
                source_offset: 0,
                length_frames: 512,
                fade_in_frames: 0,
                fade_out_frames: 0,
                power_in: false,
                power_out: false,
                gain: 1.0,
                pan: 0.0,
                muted: false,
                reverse: false,
                samples: vec![[0.25, 0.5]; 512].into(),
            }],
        )
        .unwrap()
    }
    struct Fixture {
        context: Box<Context>,
        controller: EngineController,
        commands: Producer<TransportPacket>,
        acks: Consumer<TransportAck>,
        inputs: Producer<InputPacket>,
        retired: Consumer<CaptureSession>,
        arm_acks: Consumer<crate::control::CaptureArmAck>,
        midi_recording: MidiCapturePorts,
        playback: PlaybackPorts,
        input_left: Vec<f32>,
        input_right: Vec<f32>,
        left: Vec<f32>,
        right: Vec<f32>,
    }
    impl Fixture {
        fn new() -> Self {
            Self::with_plan(plan(1))
        }
        fn with_plan(plan: RenderPlan) -> Self {
            let (controller, engine) = engine_pair(plan);
            let (commands, consumer) = RingBuffer::new(64);
            let (sender, acks) = RingBuffer::new(64);
            let (input_sender, input_receiver) = RingBuffer::new(INPUT_CAPACITY);
            let (retired_sender, retired_receiver) = RingBuffer::new(INPUT_CAPACITY);
            let (arm_ack_sender, arm_acks) = RingBuffer::new(INPUT_CAPACITY);
            let (midi_runtime, midi_recording) = MidiCaptureRuntime::pair();
            let (playback_runtime, playback) = PlaybackRuntime::pair();
            let mut left = vec![1.; 4096];
            let mut right = vec![1.; 4096];
            let mut input_left = vec![0.25; 4096];
            let mut input_right = vec![-0.5; 4096];
            let context = Box::new(Context {
                engine: UnsafeCell::new(engine),
                commands: UnsafeCell::new(consumer),
                acks: UnsafeCell::new(sender),
                pending_ack: UnsafeCell::new(None),
                gate: Some((tag(1), AudioGate::fixture(tag(1)))),
                metrics: Arc::new(Metrics::default()),
                ports: [left.as_mut_ptr().cast(), right.as_mut_ptr().cast()],
                buffer: fixture_buffer,
                rate: 48000,
                inputs: [
                    input_left.as_mut_ptr().cast(),
                    input_right.as_mut_ptr().cast(),
                ],
                input_ready: AtomicBool::new(false),
                monitor_active: AtomicBool::new(false),
                monitor_completed: AtomicU64::new(0),
                input_scratch: UnsafeCell::new(([0.; MAX_BLOCK_FRAMES], [0.; MAX_BLOCK_FRAMES])),
                capture: UnsafeCell::new(CaptureRuntime {
                    incoming: input_receiver,
                    retired: retired_sender,
                    pending: None,
                    active: None,
                    arm_acks: arm_ack_sender,
                    pending_arm_ack: None,
                    cancel_serial: 0,
                    last_reposition_id: 0,
                }),
                midi_recording: UnsafeCell::new(midi_runtime),
                playback: UnsafeCell::new(playback_runtime),
                client: ptr::null_mut(),
                last_frame_time: None,
            });
            Self {
                context,
                controller,
                commands,
                acks,
                inputs: input_sender,
                retired: retired_receiver,
                arm_acks,
                midi_recording,
                playback,
                input_left,
                input_right,
                left,
                right,
            }
        }
        fn arg(&mut self) -> *mut c_void {
            (&mut *self.context as *mut Context).cast()
        }
        fn process(&mut self, n: u32) -> c_int {
            let arg = self.arg();
            rt(|| process(n, arg))
        }
        fn enqueue(&mut self, id: u64, tag: AudioTag, operation: TransportOperation) {
            assert!(
                self.commands
                    .push(TransportPacket {
                        id,
                        tag: Some(tag),
                        operation
                    })
                    .is_ok()
            );
        }
    }
    #[test]
    fn callback_publishes_stereo_musical_peaks_separately_from_the_monitor_click() {
        let mut fixture = Fixture::new();
        fixture.enqueue(
            1,
            tag(1),
            TransportOperation::Metronome(
                studio_realtime_contracts::MetronomeControl::new(true, 1000).unwrap(),
            ),
        );
        fixture.enqueue(2, tag(1), TransportOperation::Play(true));
        assert!(fixture.controller.try_meters().is_none());
        assert_eq!(fixture.process(128), 0);
        let reading = fixture.controller.try_meters().unwrap();
        assert_eq!(reading.master, [0.25, 0.5]);
        assert_eq!(reading.scope.revision, tag(1).revision);
        let output = f32::from_bits(fixture.context.metrics.peak.load(Ordering::Relaxed));
        assert!(output > 1.0);
        assert!(fixture.controller.try_meters().is_none());
    }

    // Existing backend error tests retained, now also observed for alloc/free.
    #[test]
    fn actual_callback_reports_sequence_overflow_before_any_partial_notes() {
        use studio_audio_engine::{PreparedInstrument, PreparedNote, ProgramKey};
        use studio_realtime_contracts::{
            AudioBlock, EventSlice, LiveEvent, ProcessContext, ProcessStatus, RtNoteHandle,
            RtProcessor,
        };
        struct Probe(Arc<AtomicU64>);
        impl RtProcessor for Probe {
            fn process(
                &mut self,
                _: &ProcessContext,
                audio: &mut AudioBlock<'_>,
                events: EventSlice<'_>,
            ) -> ProcessStatus {
                self.0.fetch_add(events.len() as u64, Ordering::Relaxed);
                audio.left.fill(0.0);
                audio.right.fill(0.0);
                ProcessStatus::Ok
            }
            fn process_sources(
                &mut self,
                ctx: &ProcessContext,
                audio: &mut AudioBlock<'_>,
                events: EventSlice<'_>,
                _: &[LiveEvent],
                _: bool,
            ) -> ProcessStatus {
                self.process(ctx, audio, events)
            }
        }
        let observed = Arc::new(AtomicU64::new(0));
        let prepared = RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48000,
            vec![PreparedClip {
                id: 1,
                track_id: 1,
                start_frame: 0,
                source_offset: 0,
                length_frames: 512,
                fade_in_frames: 0,
                fade_out_frames: 0,
                power_in: false,
                power_out: false,
                gain: 1.0,
                pan: 0.0,
                muted: false,
                reverse: false,
                samples: vec![[0.25, 0.5]; 512].into(),
            }],
            vec![PreparedInstrument {
                track_id: 2,
                device_id: 200,
                program_key: ProgramKey::synth([1; 8]),
                gain: 1.0,
                pan: 0.0,
                muted: false,
                notes: vec![PreparedNote {
                    id: RtNoteHandle { clip: 20, note: 1 },
                    key: 60,
                    velocity: 100,
                    gain: 1.0,
                    start: 0,
                    end: 1,
                }],
                processor: Box::new(Probe(observed.clone())),
                end_frame: 1,
            }],
        )
        .unwrap();
        let mut f = Fixture::with_plan(prepared);
        f.enqueue(1, tag(1), TransportOperation::Loop(Some((0, 1))));
        f.enqueue(2, tag(1), TransportOperation::Play(true));
        assert_eq!(f.process(4096), 0);
        assert_eq!(observed.load(Ordering::Relaxed), 0);
        assert_eq!(
            f.context.metrics.sequence_overflows.load(Ordering::Relaxed),
            1
        );
        assert!(!f.context.metrics.fault.load(Ordering::Relaxed));
        assert!(f.left.iter().all(|&v| v == 0.25));
        assert!(f.right.iter().all(|&v| v == 0.5));
        assert_eq!(f.process(16), 0);
        assert_eq!(
            f.context.metrics.sequence_overflows.load(Ordering::Relaxed),
            1
        );
        assert!(observed.load(Ordering::Relaxed) > 0);
    }
    #[test]
    fn null_port_silences_other_port_and_stops_client() {
        let mut f = Fixture::new();
        f.context.ports[1] = ptr::null_mut();
        f.context
            .metrics
            .peak
            .store(0.7_f32.to_bits(), Ordering::Relaxed);
        assert_eq!(f.process(8), 1);
        assert_eq!(&f.left[..8], &[0.; 8]);
        assert_eq!(f.context.metrics.peak.load(Ordering::Relaxed), 0);
        assert!(f.context.metrics.fault.load(Ordering::Relaxed));
    }
    #[test]
    fn excess_quantum_stops_before_touching_unnegotiated_buffers() {
        let mut f = Fixture::new();
        BUFFER_CALLS.with(|n| n.set(0));
        assert_eq!(f.process(4097), 1);
        assert_eq!(BUFFER_CALLS.with(Cell::get), 0);
        assert_eq!(f.left, vec![1.; 4096]);
        assert_eq!(f.right, vec![1.; 4096]);
        assert!(f.context.metrics.fault.load(Ordering::Relaxed));
    }
    #[test]
    fn configuration_and_shutdown_are_atomic_status_events() {
        let mut f = Fixture::new();
        let arg = f.arg();
        rt(|| {
            change_size(128, arg);
            change_rate(44100, arg);
            xrun(arg);
            shutdown(arg);
        });
        assert_eq!(f.context.metrics.quantum.load(Ordering::Relaxed), 128);
        assert!(f.context.metrics.fault.load(Ordering::Relaxed));
        assert_eq!(f.context.metrics.xruns.load(Ordering::Relaxed), 1);
        assert!(f.context.metrics.shutdown.load(Ordering::Relaxed));
        assert_eq!(f.process(16), 1);
        assert_eq!(&f.left[..16], &[0.; 16]);
    }
    #[test]
    fn actual_audio_transport_acks_and_plan_adoption_are_heap_free() {
        let mut f = Fixture::new();
        f.controller.publish(plan(2)).unwrap();
        let gate = &f.context.gate.as_ref().unwrap().1;
        gate.fixture_desire(tag(2));
        f.enqueue(1, tag(2), TransportOperation::Play(true));
        assert!(f.acks.pop().is_err());
        assert_eq!(f.process(31), 0);
        let ack = f.acks.pop().unwrap();
        assert_eq!(ack.id, 1);
        assert_eq!(ack.result, Ok(()));
        assert_eq!(f.context.metrics.revision.load(Ordering::Relaxed), 2);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 31);
        assert!(f.left[..31].iter().all(|&v| v == 0.25));
        assert!(f.right[..31].iter().all(|&v| v == 0.5));
        assert_eq!(f.controller.collect_retired(), 1);
        f.enqueue(2, tag(2), TransportOperation::Seek(5));
        f.enqueue(3, tag(2), TransportOperation::Loop(Some((5, 9))));
        assert_eq!(f.process(8), 0);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 5);
        for id in 2..=3 {
            let ack = f.acks.pop().unwrap();
            assert_eq!(ack.id, id);
            assert_eq!(ack.result, Ok(()));
        }
        f.enqueue(4, tag(2), TransportOperation::StopAt(7));
        assert_eq!(f.process(8), 0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(&f.left[..8], &[0.; 8]);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 7);
        assert_eq!(f.process(8), 0);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 7);
        f.enqueue(5, tag(2), TransportOperation::Stop);
        assert_eq!(f.process(8), 0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(&f.left[..8], &[0.; 8]);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn actual_metronome_ack_keeps_pause_and_rejects_stale_enable_but_accepts_safety_disable() {
        use studio_realtime_contracts::MetronomeControl;
        let mut f = Fixture::new();
        let on = MetronomeControl::new(true, 300).unwrap();
        f.enqueue(1, tag(1), TransportOperation::Metronome(on));
        assert_eq!(f.process(64), 0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 0);
        assert_eq!(&f.left[..64], &[0.0; 64]);
        f.enqueue(2, tag(1), TransportOperation::Play(true));
        assert_eq!(f.process(64), 0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert!(f.left[..64].iter().any(|&v| (v - 0.25).abs() > 0.2));
        f.context.gate.as_ref().unwrap().1.fixture_desire(tag(2));
        f.enqueue(3, tag(2), TransportOperation::Metronome(on));
        assert_eq!(f.process(64), 0);
        assert_eq!(
            f.acks.pop().unwrap().result,
            Err(TransportRejection::WrongRevision)
        );
        let off = MetronomeControl::new(false, 300).unwrap();
        f.enqueue(4, tag(2), TransportOperation::Metronome(off));
        assert_eq!(f.process(64), 0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(&f.left[..64], &[0.25; 64]);
        f.enqueue(5, tag(1), TransportOperation::Metronome(on));
        assert_eq!(f.process(64), 0);
        assert_eq!(
            f.acks.pop().unwrap().result,
            Err(TransportRejection::StaleTag)
        );
    }
    #[test]
    fn actual_duplex_callback_clock_never_changes_raw_loop_capture_or_its_spans() {
        use studio_audio_engine::{PreparedTrack, capture_pair};
        use studio_realtime_contracts::{
            CaptureChannels, CaptureId, CaptureSpec, MetronomeControl,
        };
        let run = |enabled| {
            let prepared = plan(1)
                .with_tracks(vec![PreparedTrack {
                    track_id: 1,
                    accepts_audio_input: true,
                    gain: 1.0,
                    pan: 0.0,
                    muted: false,
                    effects: vec![],
                }])
                .unwrap();
            let mut f = Fixture::with_plan(prepared);
            let input_l = [0.15_f32; 256];
            let input_r = [-0.17_f32; 256];
            f.context.inputs = [
                input_l.as_ptr().cast_mut().cast(),
                input_r.as_ptr().cast_mut().cast(),
            ];
            f.context.input_ready.store(true, Ordering::Release);
            // SAFETY: fixture owns this callback exclusively and it is quiescent.
            let engine = unsafe { &mut *f.context.engine.get() };
            engine.set_loop(Some((0, 137)));
            engine.play(true);
            let (endpoint, mut reader, control) = capture_pair(
                CaptureSpec {
                    loop_range: engine.loop_range(),
                    id: CaptureId(1),
                    epoch: EngineEpoch(1),
                    sample_rate: 48000,
                    track: 1,
                    channels: CaptureChannels::Stereo,
                },
                2,
            )
            .unwrap();
            // SAFETY: fixture exclusively owns the quiescent callback state.
            unsafe { &mut *f.context.capture.get() }.active = Some(CaptureSession {
                endpoint,
                program: None,
            });
            f.enqueue(
                1,
                tag(1),
                TransportOperation::Metronome(MetronomeControl::new(enabled, 350).unwrap()),
            );
            assert_eq!(f.process(256), 0);
            assert_eq!(f.acks.pop().unwrap().result, Ok(()));
            assert_eq!(control.captured_frames(), 256);
            let block = reader.try_block().unwrap();
            assert_eq!(block.samples(), &[[0.15, -0.17]; 256]);
            assert_eq!(block.spans().len(), 2);
            (f.left[..256].to_vec(), block.spans().to_vec())
        };
        let (silent_bus, spans) = run(false);
        let (click_bus, clicked_spans) = run(true);
        assert_eq!(spans, clicked_spans);
        assert_ne!(silent_bus, click_bus);
        assert!(
            silent_bus
                .iter()
                .zip(click_bus)
                .any(|(&a, b)| (a - b).abs() > 0.3)
        );
    }
    #[cfg(feature = "midi-input")]
    #[test]
    fn actual_callback_attached_live_ingress_zero_frames_cut_and_retirement_are_heap_free() {
        use studio_realtime_contracts::{
            LiveFault, LiveMessage, LiveNoteHandle, LivePacket, LiveRoute, LiveTarget,
        };
        let mut f = Fixture::new();
        let safety = studio_audio_engine::LiveSafety::default();
        let (mut sender, input) =
            studio_audio_engine::live_input_pair(safety.clone(), 1, EngineEpoch(1), 48000);
        assert!(f.context.engine.get_mut().attach_live_input(input).is_ok());
        let route = LiveRoute {
            session: 1,
            stream: 77,
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            target: LiveTarget {
                track: 1,
                device: 2,
            },
        };
        sender
            .try_push(LivePacket {
                route,
                cut_serial: safety.serial(),
                message: LiveMessage::Activate,
            })
            .unwrap();
        // Empty hardware blocks must not ACK/consume live input. No native ALSA
        // function can be called from this actual JACK process callback.
        assert_eq!(f.process(0), 0);
        assert_eq!(safety.active_stream(), 0);
        let serial = safety.cut(LiveFault::Panic);
        sender
            .try_push(LivePacket {
                route,
                cut_serial: serial - 1,
                message: LiveMessage::NoteOn {
                    id: LiveNoteHandle {
                        stream: 77,
                        occurrence: 1,
                    },
                    key: 60,
                    velocity: 100,
                },
            })
            .unwrap();
        assert_eq!(f.process(16), 0);
        assert_eq!(safety.active_stream(), 0);
        f.controller.publish(plan(2)).unwrap();
        f.context.gate.as_ref().unwrap().1.fixture_desire(tag(2));
        assert_eq!(f.process(16), 0);
        assert_eq!(f.controller.collect_retired(), 1);
        // Endpoint destruction takes place here, outside rt(), with the owner.
        drop(sender);
        assert_eq!(f.process(16), 0);
    }
    #[cfg(feature = "midi-input")]
    #[test]
    fn blocked_midi_full_handoff_keeps_actual_audio_playing_and_retries_on_owner() {
        use crate::midi::fixtures;
        let _serial = fixtures::SERIAL.lock().unwrap();
        fixtures::wait_closed();
        let state = Arc::new(fixtures::State::default());
        state.block_discovery.store(true, Ordering::Release);
        let factory = state.clone();
        let mut midi =
            crate::MidiControl::spawn_with(move || fixtures::Driver::new(factory)).unwrap();
        midi.refresh_ports().unwrap();
        fixtures::wait(|| state.entered.load(Ordering::Acquire));
        for _ in 0..crate::MIDI_CONTROL_CAPACITY {
            midi.refresh_ports().unwrap()
        }
        assert!(midi.refresh_ports().is_err());
        let connector = midi.connector();
        let (sender, input) = studio_audio_engine::live_input_pair(
            connector.safety().clone(),
            1,
            EngineEpoch(1),
            48000,
        );
        let mut f = Fixture::new();
        assert!(f.context.engine.get_mut().attach_live_input(input).is_ok());
        let mut attachment = MidiAttachment::new(connector, tag(1), sender);
        attachment.retry();
        assert!(attachment.pending.is_some());
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        assert_eq!(f.process(16), 0);
        assert_eq!(&f.left[..16], &[0.25; 16]);
        assert_eq!(&f.right[..16], &[0.5; 16]);
        // Panic cuts notes, not the pending connection generation or WAV DSP.
        midi.panic();
        attachment.retry();
        assert!(attachment.pending.is_some());
        assert_eq!(f.process(16), 0);
        assert_eq!(&f.left[..16], &[0.25; 16]);
        state.block_discovery.store(false, Ordering::Release);
        fixtures::wait(|| {
            attachment.retry();
            attachment.pending.is_none()
        });
        fixtures::wait(|| midi.status().is_some_and(|s| s.tag == Some(tag(1))));
        assert_eq!(f.process(16), 0);
        assert_eq!(&f.left[..16], &[0.25; 16]);
        drop(midi);
        fixtures::wait_closed();
        assert!(state.dropped.load(Ordering::Acquire));
        // Disconnected MIDI retires its producer outside RT, preserving audio.
        let (sender, _input) = studio_audio_engine::live_input_pair(
            attachment.connector.safety().clone(),
            1,
            EngineEpoch(1),
            48000,
        );
        let mut stopped = MidiAttachment::new(attachment.connector.clone(), tag(1), sender);
        stopped.retry();
        assert!(stopped.pending.is_none());
        assert_eq!(f.process(16), 0);
        assert_eq!(&f.left[..16], &[0.25; 16]);
    }
    #[test]
    fn publication_arriving_after_transport_validation_waits_for_next_callback() {
        let mut f = Fixture::new();
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        let next = RenderPlan::new(
            ProjectRevision(2),
            EngineEpoch(1),
            48000,
            vec![PreparedClip {
                id: 1,
                track_id: 1,
                start_frame: 0,
                source_offset: 0,
                length_frames: 512,
                fade_in_frames: 0,
                fade_out_frames: 0,
                power_in: false,
                power_out: false,
                gain: 1.,
                pan: 0.,
                muted: false,
                reverse: false,
                samples: vec![[0.75, 0.625]; 512].into(),
            }],
        )
        .unwrap();
        let arg = f.arg();
        let controller = &mut f.controller;
        // Model an already prepared control-thread publication becoming visible
        // between command validation and rendering. Queue push itself neither
        // allocates nor waits; the full payload is retired outside the scope.
        assert_eq!(
            rt(|| process_block(16, arg, || {
                assert!(controller.publish(next).is_ok());
            })),
            0
        );
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(f.context.metrics.revision.load(Ordering::Relaxed), 1);
        assert_eq!(&f.left[..16], &[0.25; 16]);
        f.context.gate.as_ref().unwrap().1.fixture_desire(tag(2));
        f.process(16);
        assert_eq!(&f.left[..16], &[0.75; 16]);
        assert_eq!(f.context.metrics.revision.load(Ordering::Relaxed), 2);
        assert_eq!(f.controller.collect_retired(), 1);
    }
    #[test]
    fn wrong_revision_stale_epoch_and_bad_loop_have_explicit_acks() {
        let mut f = Fixture::new();
        let gate = f.context.gate.as_ref().unwrap().1.clone();
        gate.fixture_desire(tag(2));
        f.enqueue(1, tag(2), TransportOperation::Play(true));
        f.enqueue(
            2,
            AudioTag {
                epoch: EngineEpoch(2),
                ..tag(2)
            },
            TransportOperation::Play(true),
        );
        assert_eq!(f.process(16), 0);
        assert_eq!(
            f.acks.pop().unwrap().result,
            Err(TransportRejection::WrongRevision)
        );
        assert_eq!(
            f.acks.pop().unwrap().result,
            Err(TransportRejection::StaleTag)
        );
        gate.fixture_desire(tag(1));
        f.enqueue(3, tag(1), TransportOperation::Loop(Some((9, 9))));
        f.process(0);
        assert_eq!(
            f.acks.pop().unwrap().result,
            Err(TransportRejection::InvalidLoop)
        );
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 0);
        assert_eq!(&f.left[..16], &[0.; 16]);
    }
    #[test]
    fn pause_and_stop_remain_available_during_new_revision_preparation() {
        let mut f = Fixture::new();
        let gate = f.context.gate.as_ref().unwrap().1.clone();
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        f.process(16);
        f.acks.pop().unwrap();
        gate.fixture_desire(tag(2));
        f.enqueue(2, tag(2), TransportOperation::Play(false));
        f.process(16);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(&f.left[..16], &[0.; 16]);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 16);
        f.enqueue(3, tag(2), TransportOperation::Seek(128));
        f.process(0);
        assert_eq!(
            f.acks.pop().unwrap().result,
            Err(TransportRejection::WrongRevision)
        );
        for invalid in [
            AudioTag {
                generation: 2,
                ..tag(2)
            },
            AudioTag {
                epoch: EngineEpoch(2),
                ..tag(2)
            },
            AudioTag {
                rate: 44100,
                ..tag(2)
            },
        ] {
            f.enqueue(4, invalid, TransportOperation::Stop);
            f.process(0);
            assert_eq!(
                f.acks.pop().unwrap().result,
                Err(TransportRejection::StaleTag)
            );
        }
        f.enqueue(5, tag(2), TransportOperation::Stop);
        f.process(0);
        assert_eq!(f.acks.pop().unwrap().result, Ok(()));
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 0);
        gate.fixture_close();
        gate.fixture_desire(tag(2));
        f.enqueue(6, tag(2), TransportOperation::Stop);
        f.process(0);
        assert!(f.acks.pop().is_err());
        assert_eq!(f.commands.slots(), 63);
    }
    #[test]
    fn ack_capacity_reserves_before_command_consumption() {
        let mut f = Fixture::new();
        let sender = unsafe { &mut *f.context.acks.get() };
        for id in 0..64 {
            sender
                .push(TransportAck {
                    id,
                    tag: tag(1),
                    operation: TransportOperation::Stop,
                    result: Ok(()),
                })
                .unwrap();
        }
        f.enqueue(99, tag(1), TransportOperation::Play(true));
        f.process(8);
        assert_eq!(f.commands.slots(), 63);
        assert_eq!(&f.left[..8], &[0.; 8]);
        f.acks.pop().unwrap();
        f.process(8);
        assert_eq!(f.commands.slots(), 64);
        assert!(f.left[..8].iter().all(|&v| v == 0.25));
        for _ in 0..63 {
            f.acks.pop().unwrap();
        }
        assert_eq!(f.acks.pop().unwrap().id, 99);
    }
    #[test]
    fn pending_ack_full_defers_without_heap_or_transport_advance() {
        let mut f = Fixture::new();
        let ack = TransportAck {
            id: 5,
            tag: tag(1),
            operation: TransportOperation::Stop,
            result: Ok(()),
        };
        let sender = unsafe { &mut *f.context.acks.get() };
        for _ in 0..64 {
            sender.push(ack).unwrap();
        }
        unsafe {
            *f.context.pending_ack.get() = Some(ack);
        }
        assert_eq!(f.process(31), 0);
        assert_eq!(&f.left[..31], &[0.; 31]);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 0);
        f.acks.pop().unwrap();
        f.process(0);
        assert!(unsafe { &*f.context.pending_ack.get() }.is_none());
    }
    #[test]
    fn close_gate_cuts_real_audio_and_never_resurrects_identical_tag() {
        let mut f = Fixture::new();
        let gate = f.context.gate.as_ref().unwrap().1.clone();
        f.enqueue(1, tag(1), TransportOperation::Play(true));
        f.process(16);
        assert!(f.left[..16].iter().all(|&v| v == 0.25));
        f.acks.pop().unwrap();
        gate.fixture_close();
        f.process(16);
        assert_eq!(&f.left[..16], &[0.; 16]);
        gate.fixture_desire(tag(1));
        f.process(16);
        assert_eq!(&f.right[..16], &[0.; 16]);
        assert_eq!(f.context.metrics.position.load(Ordering::Relaxed), 16);
    }
    #[test]
    fn bounded_native_name_copy_preserves_utf8_and_reports_truncation() {
        let name = std::ffi::CString::new("é".repeat(1000)).unwrap();
        let (name, truncated) = unsafe { bounded_port_name(name.as_ptr()) };
        assert!(truncated);
        assert!(name.len() <= 256);
        assert_eq!(name, "é".repeat(128));
        let short = c"system:playback_1";
        assert_eq!(
            unsafe { bounded_port_name(short.as_ptr()) },
            ("system:playback_1".into(), false)
        );
    }
    #[test]
    fn active_capture_terminates_before_nonrendered_ack_gate_null_shutdown_and_rate_callbacks() {
        use studio_audio_engine::{PreparedTrack, capture_pair};
        use studio_realtime_contracts::{CaptureChannels, CaptureId, CaptureSpec};
        for scenario in 0..10 {
            let looped = scenario >= 5;
            let case = scenario % 5;
            let p = plan(1)
                .with_tracks(vec![PreparedTrack {
                    track_id: 1,
                    accepts_audio_input: true,
                    gain: 1.,
                    pan: 0.,
                    muted: false,
                    effects: vec![],
                }])
                .unwrap();
            let mut f = Fixture::with_plan(p);
            if looped {
                let engine = unsafe { &mut *f.context.engine.get() };
                engine.set_loop(Some((0, 137)));
                engine.play(true);
            }
            let (endpoint, mut reader, control) = capture_pair(
                CaptureSpec {
                    loop_range: unsafe { &*f.context.engine.get() }.loop_range(),
                    id: CaptureId(1),
                    epoch: EngineEpoch(1),
                    sample_rate: 48000,
                    track: 1,
                    channels: CaptureChannels::Stereo,
                },
                2,
            )
            .unwrap();
            unsafe { &mut *f.context.capture.get() }.active = Some(CaptureSession {
                endpoint,
                program: None,
            });
            let expected = match case {
                0 => {
                    for id in 0..64 {
                        unsafe { &mut *f.context.acks.get() }
                            .push(TransportAck {
                                id,
                                tag: tag(1),
                                operation: TransportOperation::Play(true),
                                result: Ok(()),
                            })
                            .unwrap();
                    }
                    unsafe {
                        *f.context.pending_ack.get() = Some(TransportAck {
                            id: 65,
                            tag: tag(1),
                            operation: TransportOperation::Play(true),
                            result: Ok(()),
                        });
                    }
                    CaptureEndReason::ControlBackpressure
                }
                1 => {
                    f.context.gate.as_ref().unwrap().1.fixture_close();
                    CaptureEndReason::BackendLost
                }
                2 => {
                    f.context.ports[0] = ptr::null_mut();
                    CaptureEndReason::BackendLost
                }
                3 => {
                    let arg = f.arg();
                    rt(|| shutdown(arg));
                    CaptureEndReason::BackendLost
                }
                _ => {
                    let arg = f.arg();
                    rt(|| change_rate(44100, arg));
                    CaptureEndReason::InvalidEpoch
                }
            };
            f.process(16);
            let terminal = reader.try_terminal().unwrap();
            assert_eq!(terminal.reason, expected);
            assert_eq!(terminal.frames_captured.0, 0);
            assert!(control.ended());
            assert_eq!(unsafe { &*f.context.engine.get() }.engine_frame().0, 0);
        }
    }
    include!("jack/playback_tests.rs");
    include!("jack/countin.rs");
    include!("jack/midi_capture_tests.rs");
}
