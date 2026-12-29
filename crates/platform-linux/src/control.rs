//! Single non-RT native owner. Factory crosses threads; its !Send result does not.
use crate::{AudioStatus, JackBackend};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    mpsc::{self, Receiver, SyncSender, TrySendError},
};
use std::thread;
use std::time::{Duration, Instant};
use studio_audio_engine::{CaptureRt, MidiCaptureRt, RenderPlan};
use studio_realtime_contracts::InputMonitorRoute;
mod meters;
pub use meters::CachedMeters;
use meters::MeterCache;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSelection {
    pub left: String,
    pub right: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioInputPort {
    pub name: String,
}
use studio_realtime_contracts::{EngineEpoch, ProjectRevision};

pub const AUDIO_CONTROL_CAPACITY: usize = 8;
/// Musical requests may remain pending indefinitely while paused. Separate
/// credits ensure their saturation cannot prevent Play/Stop/Seek/close.
pub const PLAYBACK_CONTROL_CAPACITY: usize = 8;
const OWNER_CHANNEL_CAPACITY: usize = AUDIO_CONTROL_CAPACITY + PLAYBACK_CONTROL_CAPACITY;
pub const AUDIO_OPERATION_DEADLINE: Duration = Duration::from_secs(5);
static OWNER_ALIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioTag {
    pub generation: u64,
    pub revision: ProjectRevision,
    pub epoch: EngineEpoch,
    pub rate: u32,
}
impl AudioTag {
    fn lifecycle_matches(self, other: Self) -> bool {
        self.generation == other.generation && self.epoch == other.epoch && self.rate == other.rate
    }
    fn probe_matches(self, other: Self) -> bool {
        self.generation == other.generation && self.epoch == other.epoch
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportOperation {
    Play(bool),
    Stop,
    /// End active takes as a stop, then restore the launch frame in the same block.
    StopAt(i64),
    Seek(i64),
    Loop(Option<(i64, i64)>),
    Metronome(studio_realtime_contracts::MetronomeControl),
    /// Cancel the older pending launcher requests without changing transport.
    CancelPlayback,
}
#[derive(Debug)]
pub enum AudioOutcome {
    Probed {
        sample_rate: u32,
        quantum: u32,
    },
    Started,
    PublicationQueued,
    Inputs(Vec<AudioInputPort>),
    RecordingQueued,
    RecordingArmed(studio_realtime_contracts::CaptureId),
    MidiRecordingArmed {
        id: studio_realtime_contracts::MidiCaptureId,
        start: studio_realtime_contracts::MidiCaptureStart,
    },
    MonitorQueued,
    TransportApplied(TransportOperation),
    PlaybackApplied(studio_realtime_contracts::PlaybackAck),
    PlaybackBatchApplied(Box<studio_realtime_contracts::PlaybackBatchAck>),
    Superseded,
    Failed(String),
}
#[derive(Debug)]
pub struct AudioReply {
    pub id: u64,
    pub tag: AudioTag,
    pub outcome: AudioOutcome,
}
#[derive(Clone, Debug)]
pub struct CachedAudioStatus {
    pub tag: AudioTag,
    pub status: AudioStatus,
    pub observed_at: Instant,
}
#[derive(Clone, Copy, Debug)]
pub struct CachedPlaybackSnapshot {
    pub snapshot: studio_realtime_contracts::PlaybackSnapshot,
    pub observed_at: Instant,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportRejection {
    StaleTag,
    WrongRevision,
    InvalidLoop,
    MetronomeUnavailable,
}
#[derive(Clone, Copy, Debug)]
pub struct TransportAck {
    pub id: u64,
    pub tag: AudioTag,
    pub operation: TransportOperation,
    pub result: Result<(), TransportRejection>,
}
/// Driver correlation stays outside the format-independent engine ACK.
#[derive(Clone, Copy, Debug)]
pub struct PlaybackDriverAck {
    pub id: u64,
    pub tag: AudioTag,
    pub ack: studio_realtime_contracts::PlaybackAck,
}
#[derive(Clone, Copy, Debug)]
pub struct PlaybackDriverReceipt {
    pub id: u64,
    pub tag: AudioTag,
    pub receipt: studio_realtime_contracts::PlaybackReceipt,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureArmRejection {
    StaleTag,
    WrongRevision,
    Cancelled,
    InvalidProgram,
    Busy,
    Unavailable,
}
#[derive(Clone, Copy, Debug)]
pub struct CaptureArmAck {
    pub id: u64,
    pub tag: AudioTag,
    pub capture_id: studio_realtime_contracts::CaptureId,
    pub result: Result<(), CaptureArmRejection>,
}
#[derive(Clone, Copy, Debug)]
pub struct MidiCaptureArmAck {
    pub id: u64,
    pub tag: AudioTag,
    pub capture_id: studio_realtime_contracts::MidiCaptureId,
    pub start: Option<studio_realtime_contracts::MidiCaptureStart>,
    pub result: Result<(), studio_realtime_contracts::MidiCaptureArmRejection>,
}
/// A nonzero native return may still have consumed the client. Never retry the
/// pointer. false means retain the owner/resources/lease until process exit.
pub struct DriverClose {
    pub quiescent: bool,
    pub error: Option<String>,
}
impl DriverClose {
    pub fn complete() -> Self {
        Self {
            quiescent: true,
            error: None,
        }
    }
}

/// Every method is called exclusively by the native owner, never the GUI/RT
/// callback. activate gets a Rust-only gate; transport returns queue admission,
/// and try_ack returns actual callback application. publish keeps its payload on
/// backpressure. close consumes native clients, with explicit quiescence.
pub trait ControlDriver: 'static {
    #[allow(clippy::result_large_err)]
    fn arm_midi_capture(
        &mut self,
        _id: u64,
        _tag: AudioTag,
        endpoint: MidiCaptureRt,
    ) -> Result<(), (MidiCaptureRt, String)> {
        Err((
            endpoint,
            "Capture MIDI non disponible sur ce backend".into(),
        ))
    }
    fn try_midi_arm_ack(&mut self) -> Option<MidiCaptureArmAck> {
        None
    }
    #[allow(clippy::result_large_err)]
    fn arm_capture(
        &mut self,
        _id: u64,
        _tag: AudioTag,
        endpoint: CaptureRt,
        _selection: InputSelection,
        _program: studio_realtime_contracts::PreparedRecording,
    ) -> Result<(), (CaptureRt, String)> {
        Err((endpoint, "Armement programmé non disponible".into()))
    }
    fn try_arm_ack(&mut self) -> Option<CaptureArmAck> {
        None
    }
    fn discover_inputs(&mut self) -> Result<Vec<AudioInputPort>, String> {
        Err("Audio input discovery unsupported by this driver".into())
    }
    #[allow(
        clippy::result_large_err,
        reason = "capture endpoint ownership returns intact on admission error"
    )]
    fn begin_capture(
        &mut self,
        _tag: AudioTag,
        endpoint: CaptureRt,
        _selection: InputSelection,
    ) -> Result<(), (CaptureRt, String)> {
        Err((endpoint, "Audio capture unsupported by this driver".into()))
    }
    fn set_input_monitor(
        &mut self,
        _tag: AudioTag,
        _route: Option<InputMonitorRoute>,
        _selection: InputSelection,
    ) -> Result<(), String> {
        Err("Input monitoring unsupported by this driver".into())
    }
    fn probe(&mut self) -> Result<(u32, u32), String>;
    fn activate(&mut self, tag: AudioTag, plan: RenderPlan, gate: AudioGate) -> Result<(), String>;
    fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan>;
    fn transport(
        &mut self,
        id: u64,
        tag: AudioTag,
        operation: TransportOperation,
    ) -> Result<(), String>;
    /// Queue admission only. Musical requests may wait longer than a wall-clock
    /// device-operation deadline, especially while paused or before a bar.
    fn playback(
        &mut self,
        _id: u64,
        _tag: AudioTag,
        _request: studio_realtime_contracts::PlaybackRequest,
    ) -> Result<(), String> {
        Err("Lanceur indisponible sur ce backend".into())
    }
    fn try_playback_ack(&mut self) -> Option<PlaybackDriverAck> {
        None
    }
    fn playback_batch(
        &mut self,
        _id: u64,
        _tag: AudioTag,
        _request: studio_realtime_contracts::PlaybackBatchRequest,
    ) -> Result<(), String> {
        Err("Scènes atomiques indisponibles sur ce backend".into())
    }
    fn try_playback_receipt(&mut self) -> Option<PlaybackDriverReceipt> {
        self.try_playback_ack().map(|ack| PlaybackDriverReceipt {
            id: ack.id,
            tag: ack.tag,
            receipt: studio_realtime_contracts::PlaybackReceipt::from_single(ack.ack),
        })
    }
    fn try_playback_snapshot(&mut self) -> Option<studio_realtime_contracts::PlaybackSnapshot> {
        None
    }
    /// Optional nonblocking feed from the engine's dedicated peak queue.
    fn try_meters(&mut self) -> Option<studio_realtime_contracts::MeterSnapshot> {
        None
    }
    fn try_ack(&mut self) -> Option<TransportAck>;
    fn status(&mut self) -> Option<AudioStatus>;
    fn collect_retired(&mut self);
    fn close(&mut self) -> DriverClose;
}

struct Desired {
    sequence: AtomicU64,
    generation: AtomicU64,
    revision: AtomicU64,
    epoch: AtomicU64,
    rate: AtomicU32,
    enabled: AtomicBool,
    close_serial: AtomicU64,
    quit: AtomicBool,
}
impl Desired {
    fn new() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            revision: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            rate: AtomicU32::new(0),
            enabled: AtomicBool::new(false),
            close_serial: AtomicU64::new(0),
            quit: AtomicBool::new(false),
        }
    }
    // Unique GUI writer; SeqCst total ordering prevents mixed generations.
    fn write(&self, tag: AudioTag) {
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.generation.store(tag.generation, Ordering::SeqCst);
        self.revision.store(tag.revision.0, Ordering::SeqCst);
        self.epoch.store(tag.epoch.0, Ordering::SeqCst);
        self.rate.store(tag.rate, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.enabled.store(true, Ordering::SeqCst);
    }
    fn read(&self) -> Option<AudioTag> {
        for _ in 0..2 {
            let sequence = self.sequence.load(Ordering::SeqCst);
            if sequence & 1 != 0 {
                continue;
            }
            let tag = AudioTag {
                generation: self.generation.load(Ordering::SeqCst),
                revision: ProjectRevision(self.revision.load(Ordering::SeqCst)),
                epoch: EngineEpoch(self.epoch.load(Ordering::SeqCst)),
                rate: self.rate.load(Ordering::SeqCst),
            };
            if sequence == self.sequence.load(Ordering::SeqCst) {
                return Some(tag);
            }
        }
        None
    }
}
/// Clone on control threads only. RT reads atomics with two bounded attempts;
/// it neither clones nor drops this handle. Old contexts cannot resume after
/// close even when a future project publishes an identical tag.
#[derive(Clone)]
pub struct AudioGate {
    desired: Arc<Desired>,
    close_serial: u64,
    running: Arc<AtomicBool>,
}
impl AudioGate {
    pub fn desired_tag(&self) -> Option<AudioTag> {
        self.desired.read()
    }
    pub fn permits(&self, tag: AudioTag) -> bool {
        self.running.load(Ordering::SeqCst)
            && self.desired.enabled.load(Ordering::SeqCst)
            && self.close_serial == self.desired.close_serial.load(Ordering::SeqCst)
            && self
                .desired
                .read()
                .is_some_and(|desired| tag.lifecycle_matches(desired))
    }
    #[cfg(test)]
    pub(crate) fn fixture(tag: AudioTag) -> Self {
        let desired = Arc::new(Desired::new());
        desired.write(tag);
        Self {
            desired,
            close_serial: 0,
            running: Arc::new(AtomicBool::new(true)),
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture_desire(&self, tag: AudioTag) {
        self.desired.write(tag);
    }
    #[cfg(test)]
    pub(crate) fn fixture_close(&self) {
        self.desired.enabled.store(false, Ordering::SeqCst);
        self.desired.close_serial.fetch_add(1, Ordering::SeqCst);
    }
}
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        OWNER_ALIVE.store(false, Ordering::Release);
    }
}
struct Credit(Arc<AtomicUsize>);
impl Drop for Credit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
enum Operation {
    Probe,
    DiscoverInputs,
    // GUI/owner queue only. Box allocation and destruction stay off the callback.
    Capture(Box<CaptureRt>, InputSelection),
    Arm(
        Box<CaptureRt>,
        InputSelection,
        studio_realtime_contracts::PreparedRecording,
    ),
    MidiArm(Box<MidiCaptureRt>),
    Monitor(Option<InputMonitorRoute>, InputSelection),
    Activate(RenderPlan),
    Publish(RenderPlan),
    Transport(TransportOperation),
    Playback(studio_realtime_contracts::PlaybackRequest),
    PlaybackBatch(Box<studio_realtime_contracts::PlaybackBatchRequest>),
}
struct Request {
    id: u64,
    tag: AudioTag,
    serial: u64,
    operation: Operation,
    credit: Credit,
}
struct Completion {
    reply: AudioReply,
    _credit: Credit,
}
struct PendingArm {
    id: u64,
    tag: AudioTag,
    capture_id: studio_realtime_contracts::CaptureId,
    serial: u64,
    credit: Credit,
}
struct PendingMidiArm {
    id: u64,
    tag: AudioTag,
    capture_id: studio_realtime_contracts::MidiCaptureId,
    serial: u64,
    credit: Credit,
}
struct PendingTransport {
    id: u64,
    tag: AudioTag,
    operation: TransportOperation,
    serial: u64,
    credit: Credit,
}

struct PendingPlayback {
    id: u64,
    tag: AudioTag,
    request: studio_realtime_contracts::PlaybackBatchRequest,
    single: bool,
    credit: Credit,
}

pub struct AudioControl {
    requests: Option<SyncSender<Request>>,
    replies: Receiver<Completion>,
    credits: Arc<AtomicUsize>,
    playback_credits: Arc<AtomicUsize>,
    playback_cached: Arc<Mutex<Option<CachedPlaybackSnapshot>>>,
    meters: Arc<Mutex<MeterCache>>,
    desired: Arc<Desired>,
    cached: Arc<Mutex<Option<CachedAudioStatus>>>,
    next_id: u64,
    #[cfg(feature = "midi-input")]
    midi: Option<crate::MidiConnector>,
}
impl AudioControl {
    pub fn spawn() -> Result<Self, String> {
        Self::spawn_with(JackDriver::default)
    }
    #[cfg(feature = "midi-input")]
    pub fn spawn_with_midi(connector: crate::MidiConnector) -> Result<Self, String> {
        let owner_connector = connector.clone();
        let mut control = Self::spawn_with(move || JackDriver {
            midi: Some(owner_connector),
            ..JackDriver::default()
        })?;
        control.midi = Some(connector);
        Ok(control)
    }
    pub fn spawn_with<F, D>(factory: F) -> Result<Self, String>
    where
        F: FnOnce() -> D + Send + 'static,
        D: ControlDriver + 'static,
    {
        OWNER_ALIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire)
            .map_err(|_|"Service audio déjà propriétaire ; attendre sa terminaison, aucun nouveau thread créé".to_string())?;
        let lease = Lease;
        let (requests, receiver) = mpsc::sync_channel(OWNER_CHANNEL_CAPACITY);
        let (sender, replies) = mpsc::sync_channel(OWNER_CHANNEL_CAPACITY);
        let desired = Arc::new(Desired::new());
        let cached = Arc::new(Mutex::new(None));
        let owner_desired = Arc::clone(&desired);
        let owner_cached = Arc::clone(&cached);
        let playback_cached = Arc::new(Mutex::new(None));
        let owner_playback_cached = Arc::clone(&playback_cached);
        let meters = Arc::new(Mutex::new(MeterCache::default()));
        let owner_meters = Arc::clone(&meters);
        // Only factory, Rust channels, atomics and lease cross the boundary.
        // The !Send driver is constructed and dropped inside this closure.
        thread::Builder::new()
            .name("studio-audio-control".into())
            .spawn(move || {
                let _lease = lease;
                let mut driver = factory();
                run_owner(
                    &mut driver,
                    receiver,
                    sender,
                    owner_desired,
                    owner_cached,
                    owner_playback_cached,
                    owner_meters,
                );
            })
            .map_err(|e| format!("Création propriétaire audio : {e}"))?;
        Ok(Self {
            requests: Some(requests),
            replies,
            credits: Arc::new(AtomicUsize::new(0)),
            playback_credits: Arc::new(AtomicUsize::new(0)),
            playback_cached,
            meters,
            desired,
            cached,
            next_id: 1,
            #[cfg(feature = "midi-input")]
            midi: None,
        })
    }
    pub fn set_desired_tag(&mut self, tag: AudioTag) {
        #[cfg(feature = "midi-input")]
        if self
            .desired
            .read()
            .is_some_and(|old| !old.lifecycle_matches(tag))
            && let Some(midi) = &self.midi
        {
            midi.invalidate_audio()
        }
        self.desired.write(tag);
    }
    #[allow(
        clippy::result_large_err,
        reason = "return the admitted payload intact, matching the plan ownership contract"
    )]
    fn submit(&mut self, tag: AudioTag, operation: Operation) -> Result<u64, (Operation, String)> {
        if !self.desired.enabled.load(Ordering::SeqCst) {
            return Err((
                operation,
                "Audio fermé : publier le tag désiré avant la demande".into(),
            ));
        }
        let Some(next) = self.next_id.checked_add(1) else {
            return Err((operation, "Identifiants audio épuisés".into()));
        };
        let (credits, capacity) = if matches!(
            operation,
            Operation::Playback(_) | Operation::PlaybackBatch(_)
        ) {
            (&self.playback_credits, PLAYBACK_CONTROL_CAPACITY)
        } else {
            (&self.credits, AUDIO_CONTROL_CAPACITY)
        };
        if credits
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < capacity).then_some(n + 1)
            })
            .is_err()
        {
            return Err((
                operation,
                "File audio pleine : action refusée avant admission".into(),
            ));
        }
        let request = Request {
            id: self.next_id,
            tag,
            serial: self.desired.close_serial.load(Ordering::SeqCst),
            operation,
            credit: Credit(Arc::clone(credits)),
        };
        let Some(sender) = &self.requests else {
            return Err((request.operation, "Propriétaire audio arrêté".into()));
        };
        match sender.try_send(request) {
            Ok(()) => {
                let id = self.next_id;
                self.next_id = next;
                Ok(id)
            }
            Err(TrySendError::Full(request)) => Err((
                request.operation,
                "File audio pleine : action refusée avant admission".into(),
            )),
            Err(TrySendError::Disconnected(request)) => {
                Err((request.operation, "Propriétaire audio terminé".into()))
            }
        }
    }
    pub fn try_discover_inputs(&mut self, tag: AudioTag) -> Result<u64, String> {
        self.submit(tag, Operation::DiscoverInputs)
            .map_err(|(_, e)| e)
    }
    #[allow(
        clippy::result_large_err,
        reason = "capture ownership is returned intact on failed admission"
    )]
    pub fn try_begin_capture(
        &mut self,
        tag: AudioTag,
        endpoint: CaptureRt,
        selection: InputSelection,
    ) -> Result<u64, (CaptureRt, String)> {
        self.submit(tag, Operation::Capture(Box::new(endpoint), selection))
            .map_err(|(op, error)| match op {
                Operation::Capture(endpoint, _) => (*endpoint, error),
                _ => unreachable!("capture payload"),
            })
    }
    #[allow(clippy::result_large_err)]
    pub fn try_arm_capture(
        &mut self,
        tag: AudioTag,
        endpoint: CaptureRt,
        selection: InputSelection,
        program: studio_realtime_contracts::PreparedRecording,
    ) -> Result<u64, (CaptureRt, String)> {
        if program.validate().is_err()
            || program.spec() != endpoint.spec()
            || program.revision() != tag.revision
            || program.spec().epoch != tag.epoch
            || program.spec().sample_rate != tag.rate
        {
            return Err((
                endpoint,
                "Programme, prise et contexte audio incohérents".into(),
            ));
        }
        self.submit(tag, Operation::Arm(Box::new(endpoint), selection, program))
            .map_err(|(op, error)| match op {
                Operation::Arm(endpoint, _, _) => (*endpoint, error),
                _ => unreachable!("arm payload"),
            })
    }
    #[allow(clippy::result_large_err)]
    pub fn try_arm_midi_capture(
        &mut self,
        tag: AudioTag,
        endpoint: MidiCaptureRt,
    ) -> Result<u64, (MidiCaptureRt, String)> {
        let spec = endpoint.spec();
        if spec.validate().is_err()
            || spec.revision() != tag.revision
            || spec.route().session != tag.generation
            || spec.route().epoch != tag.epoch
            || spec.route().sample_rate != tag.rate
        {
            return Err((endpoint, "Prise MIDI et contexte audio incohérents".into()));
        }
        self.submit(tag, Operation::MidiArm(Box::new(endpoint)))
            .map_err(|(op, error)| match op {
                Operation::MidiArm(endpoint) => (*endpoint, error),
                _ => unreachable!("MIDI arm payload"),
            })
    }
    pub fn try_set_input_monitor(
        &mut self,
        tag: AudioTag,
        route: Option<InputMonitorRoute>,
        selection: InputSelection,
    ) -> Result<u64, String> {
        self.submit(tag, Operation::Monitor(route, selection))
            .map_err(|(_, e)| e)
    }
    pub fn try_probe(&mut self, tag: AudioTag) -> Result<u64, String> {
        self.submit(tag, Operation::Probe).map_err(|(_, e)| e)
    }
    #[allow(
        clippy::result_large_err,
        reason = "public contract returns the complete plan on backpressure"
    )]
    pub fn try_activate(
        &mut self,
        tag: AudioTag,
        plan: RenderPlan,
    ) -> Result<u64, (RenderPlan, String)> {
        self.submit(tag, Operation::Activate(plan))
            .map_err(|(op, e)| match op {
                Operation::Activate(plan) => (plan, e),
                _ => unreachable!("activation payload"),
            })
    }
    #[allow(
        clippy::result_large_err,
        reason = "public contract returns the complete plan on backpressure"
    )]
    pub fn try_publish(
        &mut self,
        tag: AudioTag,
        plan: RenderPlan,
    ) -> Result<u64, (RenderPlan, String)> {
        self.submit(tag, Operation::Publish(plan))
            .map_err(|(op, e)| match op {
                Operation::Publish(plan) => (plan, e),
                _ => unreachable!("publication payload"),
            })
    }
    pub fn try_transport(&mut self, tag: AudioTag, op: TransportOperation) -> Result<u64, String> {
        self.submit(tag, Operation::Transport(op))
            .map_err(|(_, e)| e)
    }
    pub fn try_playback(
        &mut self,
        tag: AudioTag,
        request: studio_realtime_contracts::PlaybackRequest,
    ) -> Result<u64, String> {
        if request.generation() != tag.generation
            || request.revision() != tag.revision
            || request.epoch() != tag.epoch
            || request.rate() != tag.rate
        {
            return Err("Demande de lecture et contexte audio incohérents".into());
        }
        self.submit(tag, Operation::Playback(request))
            .map_err(|(_, e)| e)
    }
    pub fn try_playback_batch(
        &mut self,
        tag: AudioTag,
        request: studio_realtime_contracts::PlaybackBatchRequest,
    ) -> Result<u64, String> {
        if request.generation() != tag.generation
            || request.revision() != tag.revision
            || request.epoch() != tag.epoch
            || request.rate() != tag.rate
        {
            return Err("Scène et contexte audio incohérents".into());
        }
        self.submit(tag, Operation::PlaybackBatch(Box::new(request)))
            .map_err(|(_, error)| error)
    }
    pub fn cached_playback(&self) -> Option<CachedPlaybackSnapshot> {
        *self.playback_cached.try_lock().ok()?
    }
    /// Consume all new peaks since the last successful read. None means no
    /// fresh matching data yet. A silent interval has an explicit zero peak.
    pub fn take_meters(&self) -> Option<CachedMeters> {
        self.meters.try_lock().ok()?.take()
    }
    pub fn try_recv(&mut self) -> Option<AudioReply> {
        self.replies
            .try_recv()
            .ok()
            .map(|completion| completion.reply)
    }
    pub fn cached_status(&self) -> Option<CachedAudioStatus> {
        self.cached.try_lock().ok()?.clone()
    }
    pub fn request_close(&self) {
        #[cfg(feature = "midi-input")]
        if let Some(midi) = &self.midi {
            midi.invalidate_audio()
        }
        self.desired.enabled.store(false, Ordering::SeqCst);
        self.desired.close_serial.fetch_add(1, Ordering::SeqCst);
    }
}
impl Drop for AudioControl {
    fn drop(&mut self) {
        self.request_close();
        self.desired.quit.store(true, Ordering::Release);
        self.requests.take();
    }
}

fn respond(
    sender: &SyncSender<Completion>,
    id: u64,
    tag: AudioTag,
    credit: Credit,
    outcome: AudioOutcome,
) {
    // Two pools of eight credits include queued results; the shared channel
    // reserves their sum. Receiver disappearance drops completions on this owner.
    let _ = sender.send(Completion {
        reply: AudioReply { id, tag, outcome },
        _credit: credit,
    });
}
fn valid_plan(tag: AudioTag, plan: &RenderPlan) -> bool {
    tag.revision == plan.revision() && tag.epoch == plan.epoch() && tag.rate == plan.sample_rate()
}
fn expected_authority(
    action: studio_realtime_contracts::PlaybackAction,
) -> studio_realtime_contracts::TrackPlaybackAuthority {
    use studio_realtime_contracts::{PlaybackAction, TrackPlaybackAuthority};
    match action {
        PlaybackAction::Launch { slot, clip, .. } => {
            TrackPlaybackAuthority::Launcher { slot, clip }
        }
        PlaybackAction::StopClip { .. } => TrackPlaybackAuthority::LauncherSilent,
        PlaybackAction::ResumeArrangement { .. } => TrackPlaybackAuthority::Arrangement,
    }
}
fn collect_playback<D: ControlDriver>(
    driver: &mut D,
    sender: &SyncSender<Completion>,
    pending: &mut Vec<PendingPlayback>,
) {
    for _ in 0..PLAYBACK_CONTROL_CAPACITY {
        let Some(receipt) = driver.try_playback_receipt() else {
            break;
        };
        let Some(index) = pending.iter().position(|r| r.id == receipt.id) else {
            continue;
        };
        let request = pending.swap_remove(index);
        let tag_ok = receipt.tag == request.tag;
        let outcome = if let Some(ack) = receipt.receipt.as_single() {
            let action = request.request.actions()[0];
            let coherent = request.single
                && tag_ok
                && ack.serial == request.request.serial()
                && ack.revision == request.tag.revision
                && ack.epoch == request.tag.epoch
                && ack.generation == request.tag.generation
                && ack.track == action.track()
                && ack.result.map_or(true, |a| {
                    a.after == expected_authority(action)
                        && a.offset < studio_realtime_contracts::MAX_BLOCK_FRAMES as u32
                });
            if coherent {
                AudioOutcome::PlaybackApplied(ack)
            } else {
                AudioOutcome::Failed("ACK de lecture incohérent".into())
            }
        } else if let Some(ack) = receipt.receipt.as_batch() {
            let coherent = !request.single
                && tag_ok
                && ack.serial == request.request.serial()
                && ack.revision == request.tag.revision
                && ack.epoch == request.tag.epoch
                && ack.generation == request.tag.generation
                && ack.result.map_or(true, |applied| {
                    applied.offset < studio_realtime_contracts::MAX_BLOCK_FRAMES as u32
                        && applied
                            .transitions
                            .iter()
                            .enumerate()
                            .all(|(i, transition)| {
                                match (request.request.actions().get(i), transition) {
                                    (Some(action), Some(t)) => {
                                        t.track == action.track()
                                            && t.after == expected_authority(*action)
                                    }
                                    (None, None) => true,
                                    _ => false,
                                }
                            })
                });
            if coherent {
                AudioOutcome::PlaybackBatchApplied(Box::new(ack))
            } else {
                AudioOutcome::Failed("ACK de scène atomique incohérent".into())
            }
        } else {
            AudioOutcome::Failed("Reçu de lecture vide".into())
        };
        respond(sender, request.id, request.tag, request.credit, outcome);
    }
}
fn finish_playback(
    sender: &SyncSender<Completion>,
    pending: &mut Vec<PendingPlayback>,
    quiescent: bool,
) {
    use studio_realtime_contracts::{PlaybackAck, PlaybackBatchAck, PlaybackRejection};
    for request in pending.drain(..) {
        let outcome = if !quiescent {
            AudioOutcome::Failed(
                "Arrêt natif non confirmé ; application du lancement inconnue".into(),
            )
        } else if request.single {
            AudioOutcome::PlaybackApplied(PlaybackAck {
                serial: request.request.serial(),
                revision: request.tag.revision,
                epoch: request.tag.epoch,
                generation: request.tag.generation,
                track: request.request.actions()[0].track(),
                result: Err(PlaybackRejection::BackendStopped),
            })
        } else {
            AudioOutcome::PlaybackBatchApplied(Box::new(PlaybackBatchAck {
                serial: request.request.serial(),
                revision: request.tag.revision,
                epoch: request.tag.epoch,
                generation: request.tag.generation,
                result: Err(PlaybackRejection::BackendStopped),
            }))
        };
        respond(sender, request.id, request.tag, request.credit, outcome);
    }
}
fn current(desired: &Desired, tag: AudioTag, probe: bool, serial: u64) -> bool {
    // Each read is bounded. Incomplete publication is deferred on this
    // non-RT owner, rather than being misclassified as a stale request.
    loop {
        if !desired.enabled.load(Ordering::SeqCst)
            || desired.quit.load(Ordering::Acquire)
            || serial != desired.close_serial.load(Ordering::SeqCst)
        {
            return false;
        }
        if let Some(wanted) = desired.read() {
            return if probe {
                tag.probe_matches(wanted)
            } else {
                tag == wanted
            };
        }
        thread::sleep(Duration::from_millis(1));
    }
}
// An ACK is a receipt for an operation already checked and applied by the
// callback. A subsequent content edit cannot erase that fact. Lifecycle/close
// changes still invalidate it; admission and callback checks remain full-tag.
fn applied_lifecycle_current(desired: &Desired, tag: AudioTag, serial: u64) -> bool {
    loop {
        if !desired.enabled.load(Ordering::SeqCst)
            || desired.quit.load(Ordering::Acquire)
            || serial != desired.close_serial.load(Ordering::SeqCst)
        {
            return false;
        }
        if let Some(wanted) = desired.read() {
            return tag.lifecycle_matches(wanted);
        }
        thread::sleep(Duration::from_millis(1));
    }
}
fn cache(cached: &Mutex<Option<CachedAudioStatus>>, tag: AudioTag, mut status: AudioStatus) {
    let truncated = status.outputs.len() > 64 || status.outputs.iter().any(|name| name.len() > 256);
    status.outputs.truncate(if truncated { 63 } else { 64 });
    for name in &mut status.outputs {
        if name.len() > 256 {
            let mut end = 256;
            while !name.is_char_boundary(end) {
                end -= 1;
            }
            name.truncate(end);
        }
    }
    if truncated {
        status.outputs.push("[connexions/noms tronqués]".into());
    }
    if let Ok(mut slot) = cached.try_lock() {
        *slot = Some(CachedAudioStatus {
            tag,
            status,
            observed_at: Instant::now(),
        });
    }
}
fn close_owner<D: ControlDriver>(
    driver: &mut D,
    cached: &Mutex<Option<CachedAudioStatus>>,
    active: &mut Option<AudioTag>,
    active_gate: &mut Option<AudioGate>,
) -> bool {
    if let Some(gate) = active_gate.take() {
        gate.running.store(false, Ordering::SeqCst);
    }
    let close = driver.close();
    if let Some(tag) = active.take() {
        cache(
            cached,
            tag,
            AudioStatus {
                recording_phase: None,
                playing: None,
                position: 0,
                peak: 0.0,
                xruns: 0,
                sequence_overflows: 0,
                effect_failures: 0,
                fault: close.error.is_some(),
                shutdown: close.quiescent,
                revision: tag.revision.0,
                sample_rate: tag.rate,
                quantum: 0,
                outputs: if close.quiescent {
                    vec![]
                } else {
                    vec!["[arrêt/routage non confirmés]".into()]
                },
            },
        );
    }
    close.quiescent
}
fn run_owner<D: ControlDriver>(
    driver: &mut D,
    receiver: Receiver<Request>,
    sender: SyncSender<Completion>,
    desired: Arc<Desired>,
    cached: Arc<Mutex<Option<CachedAudioStatus>>>,
    playback_cached: Arc<Mutex<Option<CachedPlaybackSnapshot>>>,
    meters: Arc<Mutex<MeterCache>>,
) {
    let mut active: Option<AudioTag> = None;
    let mut active_gate: Option<AudioGate> = None;
    let mut pending: Option<Request> = None;
    let mut waiting: Vec<PendingTransport> = Vec::with_capacity(AUDIO_CONTROL_CAPACITY);
    let mut arms: Vec<PendingArm> = Vec::with_capacity(AUDIO_CONTROL_CAPACITY);
    let mut midi_arms: Vec<PendingMidiArm> = Vec::with_capacity(AUDIO_CONTROL_CAPACITY);
    let mut playback: Vec<PendingPlayback> = Vec::with_capacity(PLAYBACK_CONTROL_CAPACITY);
    let mut seen_close = 0;
    let mut quarantined = false;
    let mut last_status = Instant::now();
    let mut received: Option<Request> = None;
    loop {
        let close_serial = desired.close_serial.load(Ordering::SeqCst);
        let lifecycle_changed = active.is_some_and(|tag| {
            desired
                .read()
                .is_some_and(|new| !tag.lifecycle_matches(new))
        });
        let quit = desired.quit.load(Ordering::Acquire);
        if close_serial != seen_close || lifecycle_changed || quit {
            seen_close = close_serial;
            if let Some(request) = pending.take() {
                respond(
                    &sender,
                    request.id,
                    request.tag,
                    request.credit,
                    AudioOutcome::Superseded,
                );
            }
            for request in arms.drain(..) {
                respond(
                    &sender,
                    request.id,
                    request.tag,
                    request.credit,
                    AudioOutcome::Superseded,
                );
            }
            for request in midi_arms.drain(..) {
                respond(
                    &sender,
                    request.id,
                    request.tag,
                    request.credit,
                    AudioOutcome::Superseded,
                );
            }
            for request in waiting.drain(..) {
                respond(
                    &sender,
                    request.id,
                    request.tag,
                    request.credit,
                    AudioOutcome::Superseded,
                );
            }
            if !quarantined {
                quarantined = !close_owner(driver, &cached, &mut active, &mut active_gate);
            }
            if !quarantined {
                collect_playback(driver, &sender, &mut playback);
            }
            finish_playback(&sender, &mut playback, !quarantined);
            if let Ok(mut slot) = playback_cached.lock() {
                *slot = None;
            }
            if quit {
                if quarantined {
                    // No native quiescence: keep driver/library/context/lease
                    // alive on this single owner until the process terminates.
                    loop {
                        thread::park();
                    }
                }
                break;
            }
        }
        if !quarantined {
            driver.collect_retired();
            collect_playback(driver, &sender, &mut playback);
            // Reserve the cache before popping. A concurrent UI reader leaves
            // windows in the bounded engine queue until the next owner pass.
            if let Some(gate) = &active_gate
                && let Ok(mut cache) = meters.try_lock()
            {
                cache.collect(driver, gate);
            }
            for _ in 0..PLAYBACK_CONTROL_CAPACITY {
                let Some(snapshot) = driver.try_playback_snapshot() else {
                    break;
                };
                if active.is_some_and(|tag| {
                    snapshot.scope.generation == tag.generation
                        && snapshot.scope.epoch == tag.epoch
                        && snapshot.scope.rate == tag.rate
                }) && let Ok(mut slot) = playback_cached.try_lock()
                {
                    *slot = Some(CachedPlaybackSnapshot {
                        snapshot,
                        observed_at: Instant::now(),
                    });
                }
            }
            for _ in 0..64 {
                let Some(ack) = driver.try_ack() else {
                    break;
                };
                if let Some(index) = waiting.iter().position(|r| r.id == ack.id) {
                    let request = waiting.swap_remove(index);
                    let outcome = if ack.tag != request.tag || ack.operation != request.operation {
                        AudioOutcome::Failed("ACK transport incohérent".into())
                    } else if !applied_lifecycle_current(&desired, request.tag, request.serial) {
                        AudioOutcome::Superseded
                    } else {
                        match ack.result {
                            Ok(()) => AudioOutcome::TransportApplied(ack.operation),
                            Err(reason) => AudioOutcome::Failed(format!(
                                "Transport rejeté au callback : {reason:?}"
                            )),
                        }
                    };
                    respond(&sender, request.id, request.tag, request.credit, outcome);
                }
            }
            for _ in 0..64 {
                let Some(ack) = driver.try_arm_ack() else {
                    break;
                };
                if let Some(index) = arms.iter().position(|r| r.id == ack.id) {
                    let request = arms.swap_remove(index);
                    let outcome = if ack.tag != request.tag || ack.capture_id != request.capture_id
                    {
                        AudioOutcome::Failed("ACK armement incohérent".into())
                    } else if !applied_lifecycle_current(&desired, request.tag, request.serial) {
                        AudioOutcome::Superseded
                    } else {
                        match ack.result {
                            Ok(()) => AudioOutcome::RecordingArmed(ack.capture_id),
                            Err(reason) => AudioOutcome::Failed(format!(
                                "Armement rejeté au callback : {reason:?}"
                            )),
                        }
                    };
                    respond(&sender, request.id, request.tag, request.credit, outcome);
                }
            }
            for _ in 0..AUDIO_CONTROL_CAPACITY {
                let Some(ack) = driver.try_midi_arm_ack() else {
                    break;
                };
                if let Some(index) = midi_arms.iter().position(|r| r.id == ack.id) {
                    let request = midi_arms.swap_remove(index);
                    let outcome = if ack.tag != request.tag || ack.capture_id != request.capture_id
                    {
                        AudioOutcome::Failed("ACK de prise MIDI incohérent".into())
                    } else if !applied_lifecycle_current(&desired, request.tag, request.serial) {
                        AudioOutcome::Superseded
                    } else {
                        match (ack.result, ack.start) {
                            (Ok(()), Some(start)) => AudioOutcome::MidiRecordingArmed {
                                id: ack.capture_id,
                                start,
                            },
                            (Ok(()), None) => {
                                AudioOutcome::Failed("ACK MIDI sans origine temporelle".into())
                            }
                            (Err(reason), _) => AudioOutcome::Failed(format!(
                                "Prise MIDI refusée au bloc : {reason:?}"
                            )),
                        }
                    };
                    respond(&sender, request.id, request.tag, request.credit, outcome);
                }
            }
            if let Some(request) = pending.take() {
                if !current(&desired, request.tag, false, request.serial) {
                    respond(
                        &sender,
                        request.id,
                        request.tag,
                        request.credit,
                        AudioOutcome::Superseded,
                    );
                } else if let Operation::Publish(plan) = request.operation {
                    match driver.publish(plan) {
                        Ok(()) => respond(
                            &sender,
                            request.id,
                            request.tag,
                            request.credit,
                            AudioOutcome::PublicationQueued,
                        ),
                        Err(plan) => {
                            pending = Some(Request {
                                operation: Operation::Publish(plan),
                                ..request
                            })
                        }
                    }
                }
            }
            if active.is_some() && last_status.elapsed() >= Duration::from_millis(33) {
                if let Some(status) = driver.status() {
                    let failed = status.fault || status.shutdown;
                    if let Some(tag) = active {
                        let tag = AudioTag {
                            revision: ProjectRevision(status.revision),
                            ..tag
                        };
                        cache(&cached, tag, status);
                    }
                    if failed {
                        for request in midi_arms.drain(..) {
                            respond(
                                &sender,
                                request.id,
                                request.tag,
                                request.credit,
                                AudioOutcome::Failed(
                                    "Moteur arrêté avant ACK de prise MIDI".into(),
                                ),
                            );
                        }
                        for request in arms.drain(..) {
                            respond(
                                &sender,
                                request.id,
                                request.tag,
                                request.credit,
                                AudioOutcome::Failed("Moteur arrêté avant ACK armement".into()),
                            );
                        }
                        for request in waiting.drain(..) {
                            respond(
                                &sender,
                                request.id,
                                request.tag,
                                request.credit,
                                AudioOutcome::Failed("Moteur arrêté avant ACK transport".into()),
                            );
                        }
                        if let Some(request) = pending.take() {
                            respond(
                                &sender,
                                request.id,
                                request.tag,
                                request.credit,
                                AudioOutcome::Failed("Moteur arrêté avant publication".into()),
                            );
                        }
                        quarantined = !close_owner(driver, &cached, &mut active, &mut active_gate);
                        if !quarantined {
                            collect_playback(driver, &sender, &mut playback);
                        }
                        finish_playback(&sender, &mut playback, !quarantined);
                        if let Ok(mut slot) = playback_cached.lock() {
                            *slot = None;
                        }
                    }
                }
                last_status = Instant::now();
            }
        }
        let request = if let Some(request) = received.take() {
            request
        } else {
            match receiver.recv_timeout(Duration::from_millis(10)) {
                Ok(request) => request,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    desired.quit.store(true, Ordering::Release);
                    continue;
                }
            }
        };
        // A close/tag change can occur while recv_timeout waits. Preserve this
        // admitted request and run lifecycle cleanup before interpreting it.
        let wanted = desired.read();
        if desired.close_serial.load(Ordering::SeqCst) != seen_close
            || desired.quit.load(Ordering::Acquire)
            || wanted.is_none()
            || active.is_some_and(|tag| wanted.is_some_and(|new| !tag.lifecycle_matches(new)))
        {
            received = Some(request);
            continue;
        }
        let Request {
            id,
            tag,
            serial,
            operation,
            credit,
        } = request;
        if quarantined {
            respond(&sender,id,tag,credit,AudioOutcome::Failed("Nettoyage natif non confirmé ; redémarrer l’application, aucun second propriétaire".into()));
            continue;
        }
        if !current(&desired, tag, matches!(operation, Operation::Probe), serial) {
            respond(&sender, id, tag, credit, AudioOutcome::Superseded);
            continue;
        }
        match operation {
            Operation::MidiArm(endpoint) => {
                let capture_id = endpoint.spec().id();
                if active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    match driver.arm_midi_capture(id, tag, *endpoint) {
                        Ok(()) => midi_arms.push(PendingMidiArm {
                            id,
                            tag,
                            capture_id,
                            serial,
                            credit,
                        }),
                        Err((endpoint, error)) => {
                            drop(endpoint);
                            respond(&sender, id, tag, credit, AudioOutcome::Failed(error));
                        }
                    }
                } else {
                    drop(endpoint);
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed("Aucun moteur compatible pour la prise MIDI".into()),
                    );
                }
            }
            Operation::DiscoverInputs => {
                let outcome = match driver.discover_inputs() {
                    Ok(ports) if current(&desired, tag, false, serial) => {
                        AudioOutcome::Inputs(ports)
                    }
                    Ok(_) => AudioOutcome::Superseded,
                    Err(e) => AudioOutcome::Failed(e),
                };
                respond(&sender, id, tag, credit, outcome);
            }
            Operation::Arm(endpoint, selection, program) => {
                let capture_id = endpoint.spec().id;
                if active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    match driver.arm_capture(id, tag, *endpoint, selection, program) {
                        Ok(()) => arms.push(PendingArm {
                            id,
                            tag,
                            capture_id,
                            serial,
                            credit,
                        }),
                        Err((endpoint, error)) => {
                            drop(endpoint);
                            respond(&sender, id, tag, credit, AudioOutcome::Failed(error));
                        }
                    }
                } else {
                    drop(endpoint);
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed("Aucun moteur compatible pour l’armement".into()),
                    );
                }
            }
            Operation::Capture(endpoint, selection) => {
                let outcome = if active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    match driver.begin_capture(tag, *endpoint, selection) {
                        Ok(()) => AudioOutcome::RecordingQueued,
                        Err((endpoint, error)) => {
                            drop(endpoint);
                            AudioOutcome::Failed(error)
                        }
                    }
                } else {
                    drop(endpoint);
                    AudioOutcome::Failed("Aucun moteur compatible pour la capture".into())
                };
                respond(&sender, id, tag, credit, outcome);
            }
            Operation::Monitor(route, selection) => {
                let outcome = if active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    match driver.set_input_monitor(tag, route, selection) {
                        Ok(()) => AudioOutcome::MonitorQueued,
                        Err(e) => AudioOutcome::Failed(e),
                    }
                } else {
                    AudioOutcome::Failed("Aucun moteur compatible pour le monitoring".into())
                };
                respond(&sender, id, tag, credit, outcome);
            }
            Operation::Probe => {
                let result = driver.probe();
                let outcome = if !current(&desired, tag, true, serial) {
                    AudioOutcome::Superseded
                } else {
                    match result {
                        Ok((sample_rate, quantum)) => AudioOutcome::Probed {
                            sample_rate,
                            quantum,
                        },
                        Err(e) => {
                            if active.is_none() {
                                quarantined =
                                    !close_owner(driver, &cached, &mut active, &mut active_gate);
                            }
                            AudioOutcome::Failed(e)
                        }
                    }
                };
                respond(&sender, id, tag, credit, outcome);
            }
            Operation::Activate(plan) => {
                if active.is_some() || !valid_plan(tag, &plan) {
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed(
                            "Activation incompatible avec état/tag du plan".into(),
                        ),
                    );
                    continue;
                }
                let gate = AudioGate {
                    desired: Arc::clone(&desired),
                    close_serial: serial,
                    running: Arc::new(AtomicBool::new(false)),
                };
                let plan = match plan.with_playback_generation(tag.generation) {
                    Ok(plan) => plan,
                    Err(error) => {
                        respond(&sender, id, tag, credit, AudioOutcome::Failed(error));
                        continue;
                    }
                };
                let result = driver.activate(tag, plan, gate.clone());
                if result.is_ok() {
                    // A new activation must never publish Started alongside
                    // shutdown/fault/cache values from the previous client.
                    // Only the native owner may wait on this tiny cache lock;
                    // every GUI read uses try_lock and bounded string copies.
                    if let Ok(mut slot) = cached.lock() {
                        *slot = None;
                    }
                    if let Ok(mut slot) = playback_cached.lock() {
                        *slot = None;
                    }
                    active = Some(tag);
                    active_gate = Some(gate.clone());
                }
                let outcome = if !current(&desired, tag, false, serial) {
                    // An edit during native open may make the complete tag stale.
                    // This context has never been permitted to output audio.
                    // Close it before accepting another activation, even when
                    // its generation/rate are otherwise unchanged.
                    quarantined = !close_owner(driver, &cached, &mut active, &mut active_gate);
                    AudioOutcome::Superseded
                } else {
                    match result {
                        Ok(()) => {
                            gate.running.store(true, Ordering::SeqCst);
                            AudioOutcome::Started
                        }
                        Err(e) => {
                            quarantined =
                                !close_owner(driver, &cached, &mut active, &mut active_gate);
                            AudioOutcome::Failed(e)
                        }
                    }
                };
                respond(&sender, id, tag, credit, outcome);
            }
            Operation::Publish(plan) => {
                if !valid_plan(tag, &plan) || !active.is_some_and(|old| tag.lifecycle_matches(old))
                {
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed("Publication incompatible avec moteur/tag".into()),
                    );
                    continue;
                }
                if let Some(old) = pending.take() {
                    respond(
                        &sender,
                        old.id,
                        old.tag,
                        old.credit,
                        AudioOutcome::Superseded,
                    );
                }
                let plan = match plan.with_playback_generation(tag.generation) {
                    Ok(plan) => plan,
                    Err(error) => {
                        respond(&sender, id, tag, credit, AudioOutcome::Failed(error));
                        continue;
                    }
                };
                match driver.publish(plan) {
                    Ok(()) => respond(&sender, id, tag, credit, AudioOutcome::PublicationQueued),
                    Err(plan) => {
                        pending = Some(Request {
                            id,
                            tag,
                            serial,
                            operation: Operation::Publish(plan),
                            credit,
                        })
                    }
                }
            }
            Operation::Playback(request) => {
                if !active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed("Aucun moteur compatible pour le lanceur".into()),
                    );
                    continue;
                }
                let batch = match studio_realtime_contracts::PlaybackBatchRequest::new(
                    request.serial(),
                    request.scope(),
                    &[request.action()],
                    request.quantization(),
                ) {
                    Ok(batch) => batch,
                    Err(error) => {
                        respond(
                            &sender,
                            id,
                            tag,
                            credit,
                            AudioOutcome::Failed(format!("Lecture invalide : {error:?}")),
                        );
                        continue;
                    }
                };
                match driver.playback(id, tag, request) {
                    Ok(()) => playback.push(PendingPlayback {
                        id,
                        tag,
                        request: batch,
                        single: true,
                        credit,
                    }),
                    Err(error) => respond(&sender, id, tag, credit, AudioOutcome::Failed(error)),
                }
            }
            Operation::PlaybackBatch(request) => {
                if !active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed("Aucun moteur compatible pour la scène".into()),
                    );
                    continue;
                }
                match driver.playback_batch(id, tag, *request) {
                    Ok(()) => playback.push(PendingPlayback {
                        id,
                        tag,
                        request: *request,
                        single: false,
                        credit,
                    }),
                    Err(error) => respond(&sender, id, tag, credit, AudioOutcome::Failed(error)),
                }
            }
            Operation::Transport(operation) => {
                if !active.is_some_and(|old| tag.lifecycle_matches(old)) {
                    respond(
                        &sender,
                        id,
                        tag,
                        credit,
                        AudioOutcome::Failed("Aucun moteur compatible pour le transport".into()),
                    );
                    continue;
                }
                match driver.transport(id, tag, operation) {
                    Ok(()) => waiting.push(PendingTransport {
                        id,
                        tag,
                        operation,
                        serial,
                        credit,
                    }),
                    Err(e) => respond(&sender, id, tag, credit, AudioOutcome::Failed(e)),
                }
            }
        }
    }
}

#[derive(Default)]
struct JackDriver {
    backend: Option<JackBackend>,
    quarantined: bool,
    final_playback_receipts: Box<[Option<PlaybackDriverReceipt>; PLAYBACK_CONTROL_CAPACITY]>,
    #[cfg(feature = "midi-input")]
    midi: Option<crate::MidiConnector>,
}
impl ControlDriver for JackDriver {
    fn playback_batch(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: studio_realtime_contracts::PlaybackBatchRequest,
    ) -> Result<(), String> {
        self.backend
            .as_mut()
            .ok_or("JACK inactif")?
            .request_playback_batch(id, tag, request)
    }
    fn try_playback_receipt(&mut self) -> Option<PlaybackDriverReceipt> {
        if let Some(index) = self
            .final_playback_receipts
            .iter()
            .position(Option::is_some)
        {
            return self.final_playback_receipts[index].take();
        }
        self.backend
            .as_mut()
            .and_then(JackBackend::try_playback_receipt)
    }
    fn playback(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: studio_realtime_contracts::PlaybackRequest,
    ) -> Result<(), String> {
        self.backend
            .as_mut()
            .ok_or("JACK inactif")?
            .request_playback(id, tag, request)
    }
    fn try_playback_ack(&mut self) -> Option<PlaybackDriverAck> {
        if let Some(index) = self.final_playback_receipts.iter().position(|receipt| {
            receipt.is_some_and(|receipt| receipt.receipt.as_single().is_some())
        }) {
            let receipt = self.final_playback_receipts[index].take()?;
            return Some(PlaybackDriverAck {
                id: receipt.id,
                tag: receipt.tag,
                ack: receipt.receipt.as_single()?,
            });
        }
        self.backend
            .as_mut()
            .and_then(JackBackend::try_playback_ack)
    }
    fn try_playback_snapshot(&mut self) -> Option<studio_realtime_contracts::PlaybackSnapshot> {
        self.backend
            .as_mut()
            .and_then(JackBackend::try_playback_snapshot)
    }
    fn try_meters(&mut self) -> Option<studio_realtime_contracts::MeterSnapshot> {
        self.backend.as_mut().and_then(JackBackend::try_meters)
    }
    #[allow(clippy::result_large_err)]
    fn arm_midi_capture(
        &mut self,
        id: u64,
        tag: AudioTag,
        endpoint: MidiCaptureRt,
    ) -> Result<(), (MidiCaptureRt, String)> {
        let Some(backend) = self.backend.as_mut() else {
            return Err((endpoint, "JACK inactif".into()));
        };
        backend.arm_midi_capture(id, tag, endpoint)
    }
    fn try_midi_arm_ack(&mut self) -> Option<MidiCaptureArmAck> {
        self.backend
            .as_mut()
            .and_then(JackBackend::try_midi_arm_ack)
    }
    #[allow(clippy::result_large_err)]
    fn arm_capture(
        &mut self,
        id: u64,
        tag: AudioTag,
        endpoint: CaptureRt,
        selection: InputSelection,
        program: studio_realtime_contracts::PreparedRecording,
    ) -> Result<(), (CaptureRt, String)> {
        let Some(backend) = self.backend.as_mut() else {
            return Err((endpoint, "JACK inactif".into()));
        };
        backend.arm_capture(id, tag, endpoint, selection, program)
    }
    fn try_arm_ack(&mut self) -> Option<CaptureArmAck> {
        self.backend.as_mut().and_then(JackBackend::try_arm_ack)
    }
    fn discover_inputs(&mut self) -> Result<Vec<AudioInputPort>, String> {
        self.backend
            .as_mut()
            .ok_or("JACK inactif : activer le moteur avant découverte des entrées")?
            .discover_inputs()
    }
    #[allow(
        clippy::result_large_err,
        reason = "capture endpoint ownership returns intact on admission error"
    )]
    fn begin_capture(
        &mut self,
        tag: AudioTag,
        endpoint: CaptureRt,
        selection: InputSelection,
    ) -> Result<(), (CaptureRt, String)> {
        match self.backend.as_mut() {
            Some(b) => b.begin_capture(tag, endpoint, selection),
            None => Err((endpoint, "JACK inactif".into())),
        }
    }
    fn set_input_monitor(
        &mut self,
        tag: AudioTag,
        route: Option<InputMonitorRoute>,
        selection: InputSelection,
    ) -> Result<(), String> {
        self.backend
            .as_mut()
            .ok_or("JACK inactif")?
            .set_input_monitor(tag, route, selection)
    }
    fn probe(&mut self) -> Result<(u32, u32), String> {
        if self.quarantined {
            return Err("Découverte précédente non nettoyée".into());
        }
        if let Some(backend) = &self.backend {
            let status = crate::AudioBackend::status(backend);
            return Ok((status.sample_rate, status.quantum));
        }
        JackBackend::probe_for_control().map_err(|(e, quiescent)| {
            self.quarantined = !quiescent;
            e
        })
    }
    fn activate(&mut self, tag: AudioTag, plan: RenderPlan, gate: AudioGate) -> Result<(), String> {
        if self.quarantined {
            return Err("Backend natif en quarantaine".into());
        }
        #[cfg(feature = "midi-input")]
        let result = match &self.midi {
            Some(midi) => JackBackend::open_control_with_midi(tag, plan, gate, midi),
            None => JackBackend::open_control(tag, plan, gate),
        };
        #[cfg(not(feature = "midi-input"))]
        let result = JackBackend::open_control(tag, plan, gate);
        self.backend = Some(result.map_err(|(error, quiescent)| {
            self.quarantined = !quiescent;
            error
        })?);
        Ok(())
    }
    fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan> {
        match self.backend.as_mut() {
            Some(b) => crate::AudioBackend::publish(b, plan),
            None => Err(plan),
        }
    }
    fn transport(
        &mut self,
        id: u64,
        tag: AudioTag,
        operation: TransportOperation,
    ) -> Result<(), String> {
        self.backend
            .as_mut()
            .ok_or("JACK inactif")?
            .send_tagged(id, tag, operation)
    }
    fn try_ack(&mut self) -> Option<TransportAck> {
        self.backend.as_mut()?.try_transport_ack()
    }
    fn status(&mut self) -> Option<AudioStatus> {
        Some(crate::AudioBackend::status(self.backend.as_ref()?))
    }
    fn collect_retired(&mut self) {
        if let Some(b) = self.backend.as_mut() {
            crate::AudioBackend::collect_retired(b);
        }
    }
    fn close(&mut self) -> DriverClose {
        #[cfg(feature = "midi-input")]
        if let Some(midi) = &self.midi {
            midi.invalidate_audio()
        }
        if self.quarantined {
            return DriverClose {
                quiescent: false,
                error: Some("Quarantaine native".into()),
            };
        }
        let result = self
            .backend
            .as_mut()
            .map(JackBackend::close_control)
            .unwrap_or_else(DriverClose::complete);
        if result.quiescent {
            if let Some(backend) = self.backend.as_mut() {
                for slot in &mut self.final_playback_receipts {
                    if slot.is_none() {
                        *slot = backend.try_playback_receipt();
                    }
                }
            }
            self.backend.take();
        } else {
            self.quarantined = true;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tag(n: u64) -> AudioTag {
        AudioTag {
            generation: n,
            revision: ProjectRevision(n + 1),
            epoch: EngineEpoch(n + 2),
            rate: (n % 192000) as u32,
        }
    }
    #[test]
    fn incomplete_publication_is_deferred_and_coherent_reads_never_mix_fields() {
        let desired = Arc::new(Desired::new());
        desired.write(tag(1));
        desired.sequence.fetch_add(1, Ordering::SeqCst);
        assert!(desired.read().is_none());
        desired.sequence.fetch_add(1, Ordering::SeqCst);
        let writer = Arc::clone(&desired);
        let join = thread::spawn(move || {
            for n in 2..100_000 {
                writer.write(tag(n));
            }
        });
        for _ in 0..100_000 {
            if let Some(actual) = desired.read() {
                assert_eq!(actual, tag(actual.generation));
            }
        }
        join.join().unwrap();
        assert_eq!(desired.read(), Some(tag(99999)));
    }
    #[test]
    fn cached_copy_has_bounded_names_connections_and_adopted_tag() {
        let cache_slot = Mutex::new(None);
        cache(
            &cache_slot,
            tag(1),
            AudioStatus {
                recording_phase: None,
                playing: None,
                position: 0,
                peak: 0.,
                xruns: 0,
                sequence_overflows: 0,
                effect_failures: 0,
                fault: false,
                shutdown: false,
                revision: 2,
                sample_rate: 48000,
                quantum: 256,
                outputs: vec!["é".repeat(512); 100],
            },
        );
        let cached = cache_slot.lock().unwrap();
        let outputs = &cached.as_ref().unwrap().status.outputs;
        assert_eq!(outputs.len(), 64);
        assert!(outputs.iter().all(|s| s.len() <= 256));
        assert!(outputs[63].contains("tronqués"));
    }
}
