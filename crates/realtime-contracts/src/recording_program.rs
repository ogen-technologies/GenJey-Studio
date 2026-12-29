//! Control-prepared recording intent and a physical block clock. No owned heap.
use crate::{
    CaptureLoop, CaptureSpec, EngineFrame, MAX_BLOCK_FRAMES, MetronomeProgram, ProcessSpec,
    ProjectRevision, SourceFrame, TransportPosition,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum RecordingLeadIn {
    None,
    CountIn { bars: u8 },
    PreRoll { start: TransportPosition },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingProgramError {
    InvalidSpec,
    InvalidClock,
    InvalidPosition,
    InvalidLeadIn,
    LeadInTooLong,
    Mismatch,
    Unavailable,
    Busy,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedRecording {
    spec: CaptureSpec,
    revision: ProjectRevision,
    clock: MetronomeProgram,
    record_at: TransportPosition,
    stop_at: Option<TransportPosition>,
    lead_in: RecordingLeadIn,
}
impl PreparedRecording {
    pub fn new(
        spec: CaptureSpec,
        revision: ProjectRevision,
        clock: MetronomeProgram,
        record_at: TransportPosition,
        stop_at: Option<TransportPosition>,
        lead_in: RecordingLeadIn,
    ) -> Result<Self, RecordingProgramError> {
        spec.validate()
            .map_err(|_| RecordingProgramError::InvalidSpec)?;
        let (n, d) = clock.time_signature();
        MetronomeProgram::new(clock.tempo_milli_bpm(), n, d)
            .map_err(|_| RecordingProgramError::InvalidClock)?;
        let maximum = i64::from(spec.sample_rate) * 3600;
        if record_at.0 < 0
            || record_at.0 > maximum
            || stop_at.is_some_and(|p| p.0 <= record_at.0 || p.0 > maximum)
            || spec
                .loop_range
                .is_some_and(|p| p.start != record_at || stop_at.is_some())
        {
            return Err(RecordingProgramError::InvalidPosition);
        }
        let p = Self {
            spec,
            revision,
            clock,
            record_at,
            stop_at,
            lead_in,
        };
        let frames = p.lead_frames()?;
        if frames > u64::from(spec.sample_rate) * 60 {
            return Err(RecordingProgramError::LeadInTooLong);
        }
        record_at
            .0
            .checked_sub(frames as i64)
            .ok_or(RecordingProgramError::InvalidPosition)?;
        Ok(p)
    }
    /// Revalidate untrusted deserialized bytes before use.
    pub fn validate(self) -> Result<(), RecordingProgramError> {
        Self::new(
            self.spec,
            self.revision,
            self.clock,
            self.record_at,
            self.stop_at,
            self.lead_in,
        )
        .map(|_| ())
    }
    pub fn spec(self) -> CaptureSpec {
        self.spec
    }
    pub fn revision(self) -> ProjectRevision {
        self.revision
    }
    pub fn clock(self) -> MetronomeProgram {
        self.clock
    }
    pub fn record_at(self) -> TransportPosition {
        self.record_at
    }
    pub fn stop_at(self) -> Option<TransportPosition> {
        self.stop_at
    }
    pub fn lead_in(self) -> RecordingLeadIn {
        self.lead_in
    }
    pub fn lead_frames(self) -> Result<u64, RecordingProgramError> {
        match self.lead_in {
            RecordingLeadIn::None => Ok(0),
            RecordingLeadIn::CountIn { bars } => {
                if !(1..=4).contains(&bars) {
                    return Err(RecordingProgramError::InvalidLeadIn);
                }
                let pulses = -i64::from(bars) * i64::from(self.clock.time_signature().0);
                let frame = self
                    .clock
                    .pulse_frame(pulses, self.spec.sample_rate)
                    .map_err(|_| RecordingProgramError::InvalidClock)?
                    .0;
                frame
                    .checked_neg()
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or(RecordingProgramError::InvalidPosition)
            }
            RecordingLeadIn::PreRoll { start } => self
                .record_at
                .0
                .checked_sub(start.0)
                .and_then(|n| u64::try_from(n).ok())
                .ok_or(RecordingProgramError::InvalidLeadIn),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PunchMask {
    start: SourceFrame,
    end: SourceFrame,
}
impl PunchMask {
    pub fn new(
        start: SourceFrame,
        end: SourceFrame,
        loop_length: SourceFrame,
    ) -> Result<Self, RecordingProgramError> {
        if start.0 >= end.0 || end.0 > loop_length.0 {
            return Err(RecordingProgramError::InvalidPosition);
        }
        Ok(Self { start, end })
    }
    pub fn start(self) -> SourceFrame {
        self.start
    }
    pub fn end(self) -> SourceFrame {
        self.end
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingPhase {
    Waiting,
    Counting,
    Capturing,
    Finishing,
}
/// Pure preview, consumed by capture and by one whole physical engine callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockClock {
    epoch: crate::EngineEpoch,
    rate: u32,
    engine_start: EngineFrame,
    frames: u32,
    transport_start: TransportPosition,
    playing: bool,
    loop_range: Option<CaptureLoop>,
    held: u32,
    virtual_start: TransportPosition,
}
impl BlockClock {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        spec: ProcessSpec,
        engine_start: EngineFrame,
        frames: u32,
        transport_start: TransportPosition,
        playing: bool,
        loop_range: Option<CaptureLoop>,
        held: u32,
        virtual_start: TransportPosition,
    ) -> Result<Self, RecordingProgramError> {
        if spec.epoch.0 == 0
            || !(8000..=384000).contains(&spec.sample_rate)
            || frames as usize > spec.max_block_frames
            || frames as usize > MAX_BLOCK_FRAMES
            || held > frames
            || (!playing && held != 0)
            || loop_range.is_some_and(|p| !p.valid_bounds())
            || engine_start.0.checked_add(u64::from(frames)).is_none()
            || virtual_start.0.checked_add(i64::from(held)).is_none()
        {
            return Err(RecordingProgramError::InvalidSpec);
        }
        Ok(Self {
            epoch: spec.epoch,
            rate: spec.sample_rate,
            engine_start,
            frames,
            transport_start,
            playing,
            loop_range,
            held,
            virtual_start,
        })
    }
    pub fn epoch(self) -> crate::EngineEpoch {
        self.epoch
    }
    pub fn sample_rate(self) -> u32 {
        self.rate
    }
    pub fn engine_start(self) -> EngineFrame {
        self.engine_start
    }
    pub fn frames(self) -> u32 {
        self.frames
    }
    pub fn transport_start(self) -> TransportPosition {
        self.transport_start
    }
    pub fn playing(self) -> bool {
        self.playing
    }
    pub fn loop_range(self) -> Option<CaptureLoop> {
        self.loop_range
    }
    pub fn held_frames(self) -> u32 {
        self.held
    }
    pub fn virtual_start(self) -> TransportPosition {
        self.virtual_start
    }
    pub fn sequence_frames(self) -> u32 {
        self.frames - self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CaptureChannels, CaptureId, EngineEpoch};
    fn spec() -> CaptureSpec {
        CaptureSpec {
            id: CaptureId(1),
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            track: 1,
            channels: CaptureChannels::Stereo,
            loop_range: None,
        }
    }
    #[test]
    fn measures_and_negative_preroll_are_bounded_independently_rounded() {
        let clock = MetronomeProgram::new(123456, 7, 8).unwrap();
        let p = PreparedRecording::new(
            spec(),
            ProjectRevision(4),
            clock,
            TransportPosition(1000),
            None,
            RecordingLeadIn::CountIn { bars: 3 },
        )
        .unwrap();
        assert_eq!(
            p.lead_frames().unwrap(),
            (-clock.pulse_frame(-21, 48000).unwrap().0) as u64
        );
        assert!(
            PreparedRecording::new(
                spec(),
                ProjectRevision(4),
                clock,
                TransportPosition(0),
                None,
                RecordingLeadIn::CountIn { bars: 5 }
            )
            .is_err()
        );
        let slow = MetronomeProgram::new(20000, 32, 1).unwrap();
        assert_eq!(
            PreparedRecording::new(
                spec(),
                ProjectRevision(4),
                slow,
                TransportPosition(0),
                None,
                RecordingLeadIn::CountIn { bars: 1 }
            ),
            Err(RecordingProgramError::LeadInTooLong)
        );
        let p = PreparedRecording::new(
            spec(),
            ProjectRevision(4),
            clock,
            TransportPosition(1000),
            Some(TransportPosition(1017)),
            RecordingLeadIn::PreRoll {
                start: TransportPosition(-200),
            },
        )
        .unwrap();
        assert_eq!(p.lead_frames().unwrap(), 1200);
    }
    #[test]
    fn loop_punch_is_independent_of_raw_capture_end() {
        let mut s = spec();
        s.loop_range = Some(CaptureLoop {
            start: TransportPosition(1000),
            end: TransportPosition(1100),
        });
        assert!(
            PreparedRecording::new(
                s,
                ProjectRevision(4),
                MetronomeProgram::default(),
                TransportPosition(1001),
                None,
                RecordingLeadIn::None
            )
            .is_err()
        );
        assert!(
            PreparedRecording::new(
                s,
                ProjectRevision(4),
                MetronomeProgram::default(),
                TransportPosition(1000),
                Some(TransportPosition(1017)),
                RecordingLeadIn::None
            )
            .is_err()
        );
        assert!(PunchMask::new(SourceFrame(9), SourceFrame(17), SourceFrame(100)).is_ok());
        assert!(PunchMask::new(SourceFrame(9), SourceFrame(101), SourceFrame(100)).is_err());
    }
    #[test]
    fn physical_clock_keeps_live_window_when_musical_position_saturates() {
        let spec = ProcessSpec {
            sample_rate: 384000,
            epoch: crate::EngineEpoch(1),
            max_block_frames: 4096,
        };
        let c = BlockClock::new(
            spec,
            EngineFrame(0),
            128,
            TransportPosition(i64::MAX),
            true,
            None,
            0,
            TransportPosition(i64::MAX),
        )
        .unwrap();
        assert_eq!(c.sequence_frames(), 128);
    }
    #[test]
    fn block_clock_checks_physical_bounds_and_keeps_prefix() {
        let spec = ProcessSpec {
            sample_rate: 48000,
            epoch: EngineEpoch(1),
            max_block_frames: 4096,
        };
        let c = BlockClock::new(
            spec,
            EngineFrame(9000),
            128,
            TransportPosition(1000),
            true,
            None,
            56,
            TransportPosition(944),
        )
        .unwrap();
        assert_eq!(c.sequence_frames(), 72);
        assert_eq!(c.engine_start(), EngineFrame(9000));
        assert!(
            BlockClock::new(
                spec,
                EngineFrame(u64::MAX),
                128,
                TransportPosition(0),
                true,
                None,
                0,
                TransportPosition(0)
            )
            .is_err()
        );
        assert!(
            BlockClock::new(
                spec,
                EngineFrame(0),
                128,
                TransportPosition(0),
                false,
                None,
                1,
                TransportPosition(0)
            )
            .is_err()
        );
    }
}
