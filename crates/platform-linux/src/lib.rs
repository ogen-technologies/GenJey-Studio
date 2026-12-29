//! Linux JACK adapter. AudioControl keeps native handles on its exclusive owner.
mod control;
mod identity;
mod jack;
#[cfg(feature = "midi-input")]
mod midi;
pub use control::{
    AUDIO_CONTROL_CAPACITY, AUDIO_OPERATION_DEADLINE, AudioControl, AudioGate, AudioInputPort,
    AudioOutcome, AudioReply, AudioTag, CachedAudioStatus, CachedMeters, CachedPlaybackSnapshot,
    CaptureArmAck, CaptureArmRejection, ControlDriver, DriverClose, InputSelection,
    MidiCaptureArmAck, PLAYBACK_CONTROL_CAPACITY, PlaybackDriverAck, PlaybackDriverReceipt,
    TransportAck, TransportOperation, TransportRejection,
};
pub use identity::LinuxProjectIdentity;
pub use jack::{AudioStatus, JackBackend};
#[cfg(feature = "midi-input")]
pub use midi::output::{
    MIDI_OUTPUT_CAPACITY, MidiOutputControl, MidiOutputDriver, MidiOutputMessage, MidiOutputPhase,
    MidiOutputStatus,
};
#[cfg(feature = "midi-input")]
pub use midi::{
    MIDI_CC_CAPACITY, MIDI_CONTROL_CAPACITY, MIDI_MAX_PORTS, MIDI_OPERATION_DEADLINE, MidiCc,
    MidiConnector, MidiControl, MidiDriver, MidiEvent, MidiPhase, MidiPort, MidiPortId,
    MidiReadError, MidiReply, MidiStatus,
};
use studio_audio_engine::{EngineController, RenderPlan};
pub trait AudioBackend {
    fn status(&self) -> AudioStatus;
    fn play(&mut self, playing: bool) -> Result<(), String>;
    fn seek(&mut self, frame: i64) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
    fn set_loop(&mut self, range: Option<(i64, i64)>) -> Result<(), String>;
    fn set_metronome(
        &mut self,
        _control: studio_realtime_contracts::MetronomeControl,
    ) -> Result<(), String> {
        Err("Métronome indisponible sur ce backend".into())
    }
    fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan>;
    fn collect_retired(&mut self) -> usize;
}
// The non-RT controller lives next to the backend; it never enters a QObject callback.
pub type PlanController = EngineController;
