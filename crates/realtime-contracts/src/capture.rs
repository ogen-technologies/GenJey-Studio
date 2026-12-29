//! One runtime recording session. No filenames, native handles or project objects.
use crate::{EngineEpoch, EngineFrame, SourceFrame, TransportPosition};
use serde::{Deserialize, Serialize};
pub const MAX_CAPTURE_POOL_BLOCKS: usize = 64;
pub const MAX_CAPTURE_SPANS: usize = 64;
pub const MAX_CAPTURE_PASSES: u8 = 64;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureLoop {
    pub start: TransportPosition,
    pub end: TransportPosition,
}
impl CaptureLoop {
    pub fn valid_bounds(self) -> bool {
        self.start.0 >= 0
            && self.end.0 > self.start.0
            && self.end.0.checked_sub(self.start.0).is_some()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureChannels {
    MonoLeft,
    MonoRight,
    Stereo,
}
impl CaptureChannels {
    pub fn count(self) -> u16 {
        if self == Self::Stereo { 2 } else { 1 }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSpec {
    pub id: CaptureId,
    pub epoch: EngineEpoch,
    pub sample_rate: u32,
    pub track: u64,
    pub channels: CaptureChannels,
    pub loop_range: Option<CaptureLoop>,
}
impl CaptureSpec {
    pub fn validate(self) -> Result<(), &'static str> {
        if self.id.0 == 0
            || self.epoch.0 == 0
            || self.track == 0
            || !(8000..=192000).contains(&self.sample_rate)
            || self.loop_range.is_some_and(|r| {
                !r.valid_bounds() || r.end.0 - r.start.0 > i64::from(self.sample_rate) * 3600
            })
        {
            Err("Capture identity/rate/track invalid")
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureStamp {
    pub spec: CaptureSpec,
    pub sequence: u64,
    pub engine_start: EngineFrame,
    pub source_start: SourceFrame,
    pub transport_start: TransportPosition,
    pub device_frame32: Option<u32>,
    pub frames: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureEndReason {
    UserStop,
    Cancelled,
    Seek,
    TransportStopped,
    InvalidEpoch,
    InputLost,
    InvalidInput,
    PoolExhausted,
    WriterLost,
    WriterIo,
    BackendLost,
    ControlBackpressure,
    DeviceDiscontinuity,
    DurationLimit,
    LoopUnsupported,
    PassLimit,
    LoopChanged,
    InvalidTimeline,
    PunchOut,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureTerminal {
    pub spec: CaptureSpec,
    pub last_sequence: u64,
    pub frames_captured: SourceFrame,
    pub engine_end: EngineFrame,
    pub transport_end: TransportPosition,
    pub reason: CaptureEndReason,
    pub first_missing: Option<EngineFrame>,
    pub lost_frames: Option<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputMonitorRoute {
    pub track: u64,
    pub channels: CaptureChannels,
}
/// Stereo borrow valid only for this call; no ownership or heap travels in samples.
#[derive(Clone, Copy, Debug)]
pub struct AudioInput<'a> {
    pub left: &'a [f32],
    pub right: &'a [f32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTimelineError {
    InvalidLoop,
    InvalidFrames,
    InvalidPass,
    BeforeLoopStart,
    TransportOverflow,
    InvalidSpans,
    NotPlaying,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureSpan {
    offset: u32,
    frames: u32,
    transport_start: TransportPosition,
    pass: u8,
}
impl CaptureSpan {
    const EMPTY: Self = Self {
        offset: 0,
        frames: 0,
        transport_start: TransportPosition(0),
        pass: 0,
    };
    pub fn new(
        offset: u32,
        frames: u32,
        transport_start: TransportPosition,
        pass: u8,
    ) -> Result<Self, CaptureTimelineError> {
        if frames == 0
            || offset
                .checked_add(frames)
                .is_none_or(|n| n > crate::MAX_BLOCK_FRAMES as u32)
            || transport_start.0.checked_add(i64::from(frames)).is_none()
        {
            return Err(CaptureTimelineError::InvalidFrames);
        }
        if pass >= MAX_CAPTURE_PASSES {
            return Err(CaptureTimelineError::InvalidPass);
        }
        Ok(Self {
            offset,
            frames,
            transport_start,
            pass,
        })
    }
    pub fn offset(&self) -> u32 {
        self.offset
    }
    pub fn frames(&self) -> u32 {
        self.frames
    }
    pub fn transport_start(&self) -> TransportPosition {
        self.transport_start
    }
    pub fn pass(&self) -> u8 {
        self.pass
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureTimeline {
    spans: [CaptureSpan; MAX_CAPTURE_SPANS],
    span_count: u8,
    loop_range: Option<CaptureLoop>,
    start: TransportPosition,
    first_pass: u8,
    frames: u32,
    next_transport: TransportPosition,
    next_pass: u8,
    pass_limit: bool,
}
impl CaptureTimeline {
    pub fn linear(start: TransportPosition, frames: u32) -> Result<Self, CaptureTimelineError> {
        Self::for_block(start, None, frames, 0)
    }
    /// Computes only the representable prefix. PassLimit never marks lost audio.
    pub fn for_block(
        start: TransportPosition,
        loop_range: Option<CaptureLoop>,
        requested_frames: u32,
        pass_start: u8,
    ) -> Result<Self, CaptureTimelineError> {
        if requested_frames > crate::MAX_BLOCK_FRAMES as u32 {
            return Err(CaptureTimelineError::InvalidFrames);
        }
        if pass_start >= MAX_CAPTURE_PASSES || (loop_range.is_none() && pass_start != 0) {
            return Err(CaptureTimelineError::InvalidPass);
        }
        let mut cursor = crate::TransportCursor::new(start, loop_range)
            .map_err(|_| CaptureTimelineError::InvalidLoop)?;
        if loop_range.is_some_and(|r| start.0 < r.start.0) {
            return Err(CaptureTimelineError::BeforeLoopStart);
        }
        let mut result = Self {
            spans: [CaptureSpan::EMPTY; MAX_CAPTURE_SPANS],
            span_count: 0,
            loop_range,
            start,
            first_pass: pass_start,
            frames: 0,
            next_transport: start,
            next_pass: pass_start,
            pass_limit: false,
        };
        while result.frames < requested_frames {
            let segment = cursor
                .next_segment(requested_frames - result.frames)
                .ok_or(CaptureTimelineError::TransportOverflow)?;
            if result.span_count == 0 {
                result.start = segment.start();
            }
            if usize::from(result.span_count) >= MAX_CAPTURE_SPANS {
                return Err(CaptureTimelineError::InvalidSpans);
            }
            result.spans[usize::from(result.span_count)] = CaptureSpan::new(
                result.frames,
                segment.frames(),
                segment.start(),
                result.next_pass,
            )?;
            result.span_count += 1;
            result.frames += segment.frames();
            if cursor.normalize_exact_end() {
                result.next_pass += 1;
                if result.next_pass == MAX_CAPTURE_PASSES {
                    result.pass_limit = true;
                    break;
                }
            }
        }
        result.next_transport = cursor.position();
        Ok(result)
    }
    /// Decoded primitives must describe precisely the same canonical subdivision.
    pub fn try_from_spans(
        start: TransportPosition,
        loop_range: Option<CaptureLoop>,
        frames: u32,
        pass_start: u8,
        spans: &[CaptureSpan],
    ) -> Result<Self, CaptureTimelineError> {
        if spans.len() > MAX_CAPTURE_SPANS {
            return Err(CaptureTimelineError::InvalidSpans);
        }
        let expected = Self::for_block(start, loop_range, frames, pass_start)?;
        if expected.frames != frames || expected.spans() != spans {
            return Err(CaptureTimelineError::InvalidSpans);
        }
        Ok(expected)
    }
    pub fn validate(
        &self,
        start: TransportPosition,
        loop_range: Option<CaptureLoop>,
        requested_frames: u32,
        pass_start: u8,
    ) -> Result<(), CaptureTimelineError> {
        if *self != Self::for_block(start, loop_range, requested_frames, pass_start)? {
            return Err(CaptureTimelineError::InvalidSpans);
        }
        Ok(())
    }
    pub fn spans(&self) -> &[CaptureSpan] {
        &self.spans[..usize::from(self.span_count)]
    }
    pub fn loop_range(&self) -> Option<CaptureLoop> {
        self.loop_range
    }
    pub fn start(&self) -> TransportPosition {
        self.start
    }
    pub fn first_pass(&self) -> u8 {
        self.first_pass
    }
    pub fn frames(&self) -> u32 {
        self.frames
    }
    pub fn next_transport(&self) -> TransportPosition {
        self.next_transport
    }
    pub fn next_pass(&self) -> u8 {
        self.next_pass
    }
    pub fn reached_pass_limit(&self) -> bool {
        self.pass_limit
    }
}
