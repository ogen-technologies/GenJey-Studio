//! Allocation-free subdivision shared by playback, event admission and capture.
use crate::{CaptureLoop, TransportPosition};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportCursorError {
    InvalidLoop,
}
#[derive(Clone, Copy, Debug)]
pub struct TransportCursor {
    position: TransportPosition,
    loop_range: Option<CaptureLoop>,
}
#[derive(Clone, Copy, Debug)]
pub struct TransportSegment {
    start: TransportPosition,
    end: TransportPosition,
    frames: u32,
    wrapped_before: bool,
}
impl TransportCursor {
    pub fn new(
        position: TransportPosition,
        loop_range: Option<CaptureLoop>,
    ) -> Result<Self, TransportCursorError> {
        if loop_range.is_some_and(|r| !r.valid_bounds()) {
            return Err(TransportCursorError::InvalidLoop);
        }
        Ok(Self {
            position,
            loop_range,
        })
    }
    pub fn position(&self) -> TransportPosition {
        self.position
    }
    /// The end remains unnormalised so callers preserve existing boundary resets.
    pub fn next_segment(&mut self, max_frames: u32) -> Option<TransportSegment> {
        if max_frames == 0 {
            return None;
        }
        let mut wrapped_before = false;
        if let Some(r) = self.loop_range
            && self.position.0 >= r.end.0
        {
            self.position.0 = r.start.0 + (self.position.0 - r.start.0) % (r.end.0 - r.start.0);
            wrapped_before = true;
        }
        let mut count = i64::from(max_frames).min(i64::MAX.saturating_sub(self.position.0));
        if let Some(r) = self.loop_range {
            count = count.min(r.end.0.saturating_sub(self.position.0));
        }
        if count <= 0 {
            return None;
        }
        let start = self.position;
        self.position.0 += count;
        Some(TransportSegment {
            start,
            end: self.position,
            frames: count as u32,
            wrapped_before,
        })
    }
    pub fn normalize_exact_end(&mut self) -> bool {
        if let Some(r) = self.loop_range
            && self.position == r.end
        {
            self.position = r.start;
            true
        } else {
            false
        }
    }
}
impl TransportSegment {
    pub fn start(&self) -> TransportPosition {
        self.start
    }
    pub fn end(&self) -> TransportPosition {
        self.end
    }
    pub fn frames(&self) -> u32 {
        self.frames
    }
    pub fn wrapped_before(&self) -> bool {
        self.wrapped_before
    }
}
