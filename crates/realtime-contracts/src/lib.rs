//! Minimal independent types shared by the controller and audio engine.
pub mod capture;
pub use capture::*;
mod midi_recording;
pub use midi_recording::*;
mod recording_program;
pub use recording_program::{
    BlockClock, PreparedRecording, PunchMask, RecordingLeadIn, RecordingPhase,
    RecordingProgramError,
};
mod meters;
mod metronome;
pub use meters::{CompressorMeter, MeterSnapshot, TrackMeter};
mod playback;
mod playback_batch;
pub use metronome::{MetronomeControl, MetronomeProgram, MusicalClockError};
pub use playback::{
    LaunchQuantization, PlaybackAck, PlaybackAction, PlaybackApplied, PlaybackRejection,
    PlaybackRequest, PlaybackScope, PlaybackSnapshot, SequenceRunWindow, TrackPlaybackAuthority,
    TrackPlaybackState, launch_boundary, launch_boundary_in_loop,
};
pub use playback_batch::{
    MAX_PLAYBACK_WORK_BYTES, PlaybackBatchAck, PlaybackBatchApplied, PlaybackBatchRequest,
    PlaybackReceipt, PlaybackTransition,
};
mod transport;
use serde::{Deserialize, Serialize};
pub use transport::{TransportCursor, TransportCursorError, TransportSegment};
mod effects;
pub use effects::{
    EQ_BANDS, EffectProgram, EqBand, EqShape, MAX_EFFECT_MEMORY_BYTES, MAX_RELEASE_SECONDS,
    MAX_TRACK_EFFECTS, ReverbSettings,
};
pub const TICKS_PER_BEAT: i64 = 960_000;
pub const MAX_TRACKS: usize = 128;
pub const MAX_CLIPS: usize = 2_000;
pub const MAX_BLOCK_FRAMES: usize = 4_096;
pub const MAX_PROJECT_SECONDS: u64 = 3_600;
pub const MAX_INSTRUMENT_VOICES: usize = 16;
pub const MAX_INSTRUMENT_EVENTS_PER_BLOCK: usize = 512;
pub const MAX_SCHEDULED_EVENTS_PER_BLOCK: usize = 480;
pub const MAX_LIVE_EVENTS_PER_BLOCK: usize = 64;
pub const MAX_TOTAL_INSTRUMENT_EVENTS_PER_BLOCK: usize = 576;
pub const LIVE_INPUT_CAPACITY: usize = 256;
pub const LIVE_RESERVED_NOTE_ENDS: usize = 64;
pub const MAX_LIVE_HELD_NOTES: usize = 64;
pub const MAX_PATTERN_NOTES: usize = 4096;
pub const MAX_PROJECT_NOTES: usize = 100_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct BeatTime(i64);
impl BeatTime {
    pub const ZERO: Self = Self(0);
    pub const fn from_ticks(ticks: i64) -> Self {
        Self(ticks)
    }
    pub const fn ticks(self) -> i64 {
        self.0
    }
    /// Rounded once, symmetrically about zero. Tempo in milli beats/minute.
    pub fn to_frames(self, rate: u32, tempo: u32) -> i64 {
        if tempo == 0 {
            return 0;
        }
        let n = i128::from(self.0) * i128::from(rate) * 60_000;
        let d = i128::from(tempo) * i128::from(TICKS_PER_BEAT);
        let rounded = (n.abs() + d / 2) / d * n.signum();
        rounded.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }
    pub fn from_frames(frames: i64, rate: u32, tempo: u32) -> Self {
        if rate == 0 {
            return Self::ZERO;
        }
        let n = i128::from(frames) * i128::from(tempo) * i128::from(TICKS_PER_BEAT);
        let d = i128::from(rate) * 60_000;
        Self(
            ((n.abs() + d / 2) / d * n.signum()).clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                as i64,
        )
    }
}
macro_rules! unit {
    ($name:ident, $primitive:ty) => {
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default,
        )]
        pub struct $name(pub $primitive);
    };
}
unit!(EngineFrame, u64);
unit!(TransportPosition, i64);
unit!(SourceFrame, u64);
unit!(DeviceTimestamp, u64);
unit!(ProjectRevision, u64);
unit!(EngineEpoch, u64);
#[derive(Clone, Copy, Debug)]
pub struct ProcessSpec {
    pub sample_rate: u32,
    pub max_block_frames: usize,
    pub epoch: EngineEpoch,
}
#[derive(Clone, Copy, Debug)]
pub struct ProcessContext {
    pub engine_frame: EngineFrame,
    pub transport: TransportPosition,
    pub sample_rate: u32,
}
pub struct AudioBlock<'a> {
    pub left: &'a mut [f32],
    pub right: &'a mut [f32],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RtNoteHandle {
    pub clip: u64,
    pub note: u64,
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    NoteOff {
        offset: u32,
        id: RtNoteHandle,
    },
    NoteOn {
        offset: u32,
        id: RtNoteHandle,
        key: u8,
        velocity: u8,
        gain: f32,
    },
    AllNotesOff {
        offset: u32,
    },
}
pub type EventSlice<'a> = &'a [Event];
/// Runtime destination: stable domain identities converted at assembly, never indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTarget {
    pub track: u64,
    pub device: u64,
}
/// A live occurrence has no persistent NoteId or ClipId.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveNoteHandle {
    pub stream: u64,
    pub occurrence: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveRoute {
    pub session: u64,
    pub stream: u64,
    pub epoch: EngineEpoch,
    pub sample_rate: u32,
    pub target: LiveTarget,
}
/// Kept in arrival order at equal offsets. On -> Off must not be reordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LiveEvent {
    NoteOn {
        offset: u32,
        id: LiveNoteHandle,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        offset: u32,
        id: LiveNoteHandle,
    },
}
impl LiveEvent {
    pub fn offset(self) -> u32 {
        match self {
            Self::NoteOn { offset, .. } | Self::NoteOff { offset, .. } => offset,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum LiveMessage {
    Activate,
    NoteOn {
        id: LiveNoteHandle,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        id: LiveNoteHandle,
    },
}
#[derive(Clone, Copy, Debug)]
pub struct LivePacket {
    pub route: LiveRoute,
    pub cut_serial: u64,
    pub message: LiveMessage,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum LiveFault {
    None = 0,
    Disabled = 1,
    Panic = 2,
    Saturated = 3,
    InputLost = 4,
    InvalidRoute = 5,
    InvalidEvent = 6,
    ProgramChanged = 7,
    UnknownCause = 8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessStatus {
    Ok,
    InvalidBlock,
}
/// Called only by audio thread; creation and destruction are control-thread work.
#[derive(Clone, Copy, Debug)]
pub struct SidechainBlock<'a> {
    pub left: &'a [f32],
    pub right: &'a [f32],
}
pub trait RtProcessor: Send + std::any::Any {
    /// On a program change, an insert may move compatible delay history
    /// into its newly prepared coefficients. RT only, constant work without
    /// heap traffic. False leaves both processors unchanged.
    fn take_tail(&mut self, _previous: &mut dyn RtProcessor) -> bool {
        false
    }

    /// Last successfully processed block, linear [peak envelope, minimum gain].
    /// Only linked compressors publish this pair, without any RT allocation.
    fn compressor_levels(&self) -> Option<[f32; 2]> {
        None
    }

    /// Control-time admission only. Classic processors retain the original
    /// eight-second insert and ten-second mix limits.
    fn extended_release(&self) -> bool {
        false
    }

    /// Audio-thread identity transfer for an otherwise identical sequenced note.
    /// Preserve oscillator/sample position, envelopes and release state. Never
    /// touch live voices. Return true only when exactly one old voice was renamed
    /// and no new identity collision exists; false leaves all state unchanged.
    /// Implementations inspect at most their prepared voice capacity, without
    /// allocation, destruction, locks or callbacks. The default supports no remap.
    fn remap_sequence_note(&mut self, _old: RtNoteHandle, _new: RtNoteHandle) -> bool {
        false
    }
    /// Detector signal at the input time of this insert. None selects the
    /// compressor's own input; Some(silence) is an external silent detector.
    /// Default ignores detectors, so instruments/ordinary inserts stay simple.
    fn process_with_sidechain(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        _sidechain: Option<SidechainBlock<'_>>,
    ) -> ProcessStatus {
        self.process(ctx, audio, events)
    }
    /// One validated physical-unit coefficient per stereo frame. The single
    /// control is selected by the prepared insert. Empty means the base program.
    fn process_automated(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        sidechain: Option<SidechainBlock<'_>>,
        values: &[f32],
    ) -> ProcessStatus {
        if values.is_empty() {
            self.process_with_sidechain(ctx, audio, &[], sidechain)
        } else {
            ProcessStatus::InvalidBlock
        }
    }
    /// Bounded immediate reset on seek/stop/loop. No allocation or destruction.
    fn reset(&mut self) {}
    /// Internal instruments override these to preserve the other source.
    fn reset_sequence(&mut self) {
        self.reset();
    }
    fn reset_live(&mut self) {
        self.reset();
    }
    /// Sequenced events retain Off-before-On order; live events retain FIFO.
    /// One exclusively owned processor and one common voice pool. Pause freezes
    /// sequenced voices only. Preparation/destruction remain outside RT.
    fn process_sources(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        sequencer_running: bool,
    ) -> ProcessStatus {
        if !live.is_empty() || !sequencer_running {
            let left = audio.left.len().min(MAX_BLOCK_FRAMES);
            let right = audio.right.len().min(MAX_BLOCK_FRAMES);
            audio.left[..left].fill(0.0);
            audio.right[..right].fill(0.0);
            return ProcessStatus::InvalidBlock;
        }
        self.process(ctx, audio, events)
    }
    /// One call per physical block. Sequenced voices freeze before the suffix;
    /// live voices run throughout. Events must not precede window.start().
    /// Implementations supporting held prefixes override this method; the
    /// compatible default admits only wholly running or wholly paused blocks.
    fn process_sources_window(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        window: SequenceRunWindow,
    ) -> ProcessStatus {
        if audio.left.len() != window.frames() as usize
            || audio.right.len() != window.frames() as usize
            || (window.start() != 0 && window.start() != window.frames())
        {
            let left = audio.left.len().min(MAX_BLOCK_FRAMES);
            let right = audio.right.len().min(MAX_BLOCK_FRAMES);
            audio.left[..left].fill(0.0);
            audio.right[..right].fill(0.0);
            return ProcessStatus::InvalidBlock;
        }
        self.process_sources(ctx, audio, events, live, window.start() == 0)
    }
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clocks_round_trip_and_negative_preroll() {
        for rate in [44_100, 48_000, 96_000] {
            for tempo in [60_000, 120_000, 137_125, 300_000] {
                for frame in [-48_000, -1, 0, 1, 137, 10_000_000] {
                    let beat = BeatTime::from_frames(frame, rate, tempo);
                    assert!((beat.to_frames(rate, tempo) - frame).abs() <= 1);
                }
            }
        }
        assert_eq!(
            BeatTime::from_ticks(TICKS_PER_BEAT).to_frames(48_000, 120_000),
            24_000
        );
    }
}

mod automation;
pub use automation::{AutomationInterpolation, EffectControlParameter, TrackControlParameter};
