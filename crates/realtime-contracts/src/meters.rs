//! Linear stereo sample peaks. No audio buffers or heap ownership cross the queue.
use crate::{EngineFrame, MAX_TRACK_EFFECTS, MAX_TRACKS, PlaybackScope};

/// Max detector envelope and min wet gain, in linear amplitude, measured
/// before output gain and parallel mix. Device 0 means no active compressor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorMeter {
    pub device: u64,
    pub detector: f32,
    pub gain: f32,
}

impl CompressorMeter {
    pub const EMPTY: Self = Self {
        device: 0,
        detector: 0.,
        gain: 1.,
    };
    pub fn merge(&mut self, next: Self) {
        if self.device != next.device {
            *self = next;
        } else {
            self.detector = self.detector.max(next.detector);
            self.gain = self.gain.min(next.gain);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackMeter {
    pub track: u64,
    /// Contribution of the effective main route, including its alignment delay.
    pub peak: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeterSnapshot {
    pub scope: PlaybackScope,
    /// Exclusive end of the accumulation window, independent of transport seeks.
    pub engine_frame: EngineFrame,
    /// Musical mix before adding count-in or metronome.
    pub master: [f32; 2],
    /// Ordered by stable track ID, including groups and buses. Silence is Some
    /// with a zero peak. Unused slots carry no track identity.
    pub tracks: [Option<TrackMeter>; MAX_TRACKS],
    pub compressors: [[CompressorMeter; MAX_TRACK_EFFECTS]; MAX_TRACKS],
}

impl MeterSnapshot {
    pub fn empty(scope: PlaybackScope) -> Self {
        Self {
            scope,
            engine_frame: EngineFrame(0),
            master: [0.0; 2],
            tracks: [None; MAX_TRACKS],
            compressors: [[CompressorMeter::EMPTY; MAX_TRACK_EFFECTS]; MAX_TRACKS],
        }
    }
}
