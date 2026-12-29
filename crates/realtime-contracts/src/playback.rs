//! Copy-only playback control. Preparation and queue ownership stay outside RT.
use crate::{
    EngineEpoch, EngineFrame, MAX_BLOCK_FRAMES, MetronomeProgram, ProjectRevision,
    TransportPosition,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchQuantization {
    Immediate,
    Quarter,
    Bar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackPlaybackAuthority {
    #[default]
    Arrangement,
    Launcher {
        slot: u64,
        clip: u64,
    },
    LauncherSilent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackAction {
    Launch { track: u64, slot: u64, clip: u64 },
    StopClip { track: u64 },
    ResumeArrangement { track: u64 },
}
impl PlaybackAction {
    pub fn track(self) -> u64 {
        match self {
            Self::Launch { track, .. }
            | Self::StopClip { track }
            | Self::ResumeArrangement { track } => track,
        }
    }
    fn validate(self) -> bool {
        self.track() != 0
            && match self {
                Self::Launch { slot, clip, .. } => slot != 0 && clip != 0,
                _ => true,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackRejection {
    InvalidRequest,
    StaleRevision,
    StaleEpoch,
    StaleGeneration,
    ClockChanged,
    MissingTrack,
    MissingSource,
    Busy,
    NoLoopBoundary,
    EventDensity,
    Seek,
    LoopChanged,
    BackendStopped,
    Cancelled,
}

/// A request references an already prepared schedule. No pointer or owned
/// collection travels to the callback. The caller reserves a receipt credit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackRequest {
    serial: u64,
    scope: PlaybackScope,
    action: PlaybackAction,
    quantization: LaunchQuantization,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackScope {
    pub revision: ProjectRevision,
    pub epoch: EngineEpoch,
    pub generation: u64,
    pub rate: u32,
    pub clock: MetronomeProgram,
}
impl PlaybackRequest {
    pub fn new(
        serial: u64,
        scope: PlaybackScope,
        action: PlaybackAction,
        quantization: LaunchQuantization,
    ) -> Result<Self, PlaybackRejection> {
        if serial == 0
            || scope.generation == 0
            || !(8000..=384000).contains(&scope.rate)
            || !action.validate()
        {
            return Err(PlaybackRejection::InvalidRequest);
        }
        Ok(Self {
            serial,
            scope,
            action,
            quantization,
        })
    }
    pub fn serial(self) -> u64 {
        self.serial
    }
    pub fn scope(self) -> PlaybackScope {
        self.scope
    }
    pub fn revision(self) -> ProjectRevision {
        self.scope.revision
    }
    pub fn epoch(self) -> EngineEpoch {
        self.scope.epoch
    }
    pub fn generation(self) -> u64 {
        self.scope.generation
    }
    pub fn rate(self) -> u32 {
        self.scope.rate
    }
    pub fn clock(self) -> MetronomeProgram {
        self.scope.clock
    }
    pub fn action(self) -> PlaybackAction {
        self.action
    }
    pub fn quantization(self) -> LaunchQuantization {
        self.quantization
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackApplied {
    pub before: TrackPlaybackAuthority,
    pub after: TrackPlaybackAuthority,
    pub engine_frame: EngineFrame,
    pub transport: TransportPosition,
    /// Actual offset in the physical callback block, not a source-local offset.
    pub offset: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackAck {
    pub serial: u64,
    pub revision: ProjectRevision,
    pub epoch: EngineEpoch,
    pub generation: u64,
    pub track: u64,
    pub result: Result<PlaybackApplied, PlaybackRejection>,
}

/// One actual audio-owned track state, copied into telemetry outside the
/// editable document. Local phase counts played engine frames, never UI time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackPlaybackState {
    pub track: u64,
    pub authority: TrackPlaybackAuthority,
    pub local_phase_frames: u64,
    pub reason: Option<PlaybackRejection>,
}
/// Bounded telemetry value. A producer may drop an intermediate snapshot;
/// command acknowledgements use their separate reserved channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackSnapshot {
    pub scope: PlaybackScope,
    pub engine_frame: EngineFrame,
    pub transport: TransportPosition,
    pub tracks: [Option<TrackPlaybackState>; crate::MAX_TRACKS],
}

/// Sequence voices freeze before `start` and run on `[start, frames)`. Live
/// voices run throughout. Construction occurs on control/RT with bounded data;
/// no source event is legal in the held prefix. `paused` has an empty suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceRunWindow {
    frames: u32,
    start: u32,
}
impl SequenceRunWindow {
    pub fn new(frames: u32, start: u32) -> Result<Self, PlaybackRejection> {
        if frames as usize > MAX_BLOCK_FRAMES || start > frames {
            return Err(PlaybackRejection::InvalidRequest);
        }
        Ok(Self { frames, start })
    }
    pub fn frames(self) -> u32 {
        self.frames
    }
    pub fn start(self) -> u32 {
        self.start
    }
    pub fn runs_at(self, offset: u32) -> bool {
        offset >= self.start && offset < self.frames
    }
}

/// Find the next independently rounded grid boundary at or after the frame.
/// Negative pre-roll is supported. At admitted tempos/rates the shortest bar
/// interval is >=200 frames, so the pulse lookup's correction remains bounded.
pub fn launch_boundary(
    position: TransportPosition,
    rate: u32,
    clock: MetronomeProgram,
    quantization: LaunchQuantization,
) -> Result<TransportPosition, PlaybackRejection> {
    if !(8000..=384000).contains(&rate) {
        return Err(PlaybackRejection::InvalidRequest);
    }
    if quantization == LaunchQuantization::Immediate {
        return Ok(position);
    }
    let (numerator, denominator) = clock.time_signature();
    let grid = match quantization {
        LaunchQuantization::Quarter => MetronomeProgram::new(clock.tempo_milli_bpm(), 1, 4),
        LaunchQuantization::Bar => {
            MetronomeProgram::new(clock.tempo_milli_bpm(), numerator, denominator)
        }
        LaunchQuantization::Immediate => return Ok(position),
    }
    .map_err(|_| PlaybackRejection::InvalidRequest)?;
    let (pulse, _) = grid
        .pulse_at_or_before(position, rate)
        .map_err(|_| PlaybackRejection::InvalidRequest)?;
    let pulses_per_grid = if quantization == LaunchQuantization::Bar {
        i64::from(numerator)
    } else {
        1
    };
    let index = pulse.div_euclid(pulses_per_grid);
    let at = |index: i64| {
        let pulse = index
            .checked_mul(pulses_per_grid)
            .ok_or(PlaybackRejection::InvalidRequest)?;
        grid.pulse_frame(pulse, rate)
            .map_err(|_| PlaybackRejection::InvalidRequest)
    };
    let frame = at(index)?;
    if frame >= position {
        Ok(frame)
    } else {
        at(index
            .checked_add(1)
            .ok_or(PlaybackRejection::InvalidRequest)?)
    }
}

/// Resolve the first visitable boundary, wrapping only when necessary. No
/// EngineFrame deadline is guessed: the caller waits on the musical cursor.
pub fn launch_boundary_in_loop(
    position: TransportPosition,
    rate: u32,
    clock: MetronomeProgram,
    quantization: LaunchQuantization,
    range: Option<(TransportPosition, TransportPosition)>,
) -> Result<TransportPosition, PlaybackRejection> {
    let Some((start, end)) = range else {
        return launch_boundary(position, rate, clock, quantization);
    };
    if start.0 < 0 || end <= start || end.0.checked_sub(start.0).is_none() {
        return Err(PlaybackRejection::InvalidRequest);
    }
    let position = if position >= end {
        TransportPosition(start.0 + (position.0 - start.0).rem_euclid(end.0 - start.0))
    } else {
        position
    };
    let first = launch_boundary(position, rate, clock, quantization)?;
    if quantization == LaunchQuantization::Immediate || (first >= start && first < end) {
        return Ok(first);
    }
    let wrapped = launch_boundary(start, rate, clock, quantization)?;
    if wrapped < end {
        Ok(wrapped)
    } else {
        Err(PlaybackRejection::NoLoopBoundary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BeatTime, TICKS_PER_BEAT};

    #[test]
    fn fractional_tempo_grid_accepts_rounded_boundary_equality() {
        let clock = MetronomeProgram::new(137125, 7, 8).unwrap();
        assert_eq!(
            BeatTime::from_ticks(TICKS_PER_BEAT).to_frames(48000, 137125),
            21003
        );
        for (frame, expected) in [(21002, 21003), (21003, 21003), (21004, 42005)] {
            assert_eq!(
                launch_boundary(
                    TransportPosition(frame),
                    48000,
                    clock,
                    LaunchQuantization::Quarter
                )
                .unwrap()
                .0,
                expected
            );
        }
    }

    #[test]
    fn grid_boundaries_match_independent_oracle_in_negative_preroll_and_mixed_meters() {
        for rate in [8000, 44100, 48000, 192000, 384000] {
            for tempo in [20000, 137125, 300000] {
                for (n, d) in [(1, 32), (4, 4), (7, 8), (32, 1)] {
                    let clock = MetronomeProgram::new(tempo, n, d).unwrap();
                    for quantization in [LaunchQuantization::Quarter, LaunchQuantization::Bar] {
                        let ticks = if quantization == LaunchQuantization::Quarter {
                            TICKS_PER_BEAT
                        } else {
                            i64::from(n) * 4 * TICKS_PER_BEAT / i64::from(d)
                        };
                        for index in -8..8 {
                            let exact = BeatTime::from_ticks(index * ticks).to_frames(rate, tempo);
                            let next =
                                BeatTime::from_ticks((index + 1) * ticks).to_frames(rate, tempo);
                            for delta in [-1, 0, 1] {
                                let expected = if delta <= 0 { exact } else { next };
                                assert_eq!(
                                    launch_boundary(
                                        TransportPosition(exact + delta),
                                        rate,
                                        clock,
                                        quantization
                                    )
                                    .unwrap()
                                    .0,
                                    expected,
                                    "rate{rate} tempo{tempo} {n}/{d} index{index} delta{delta}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn exclusive_loop_end_wraps_and_absent_quantized_boundary_is_explicit() {
        let clock = MetronomeProgram::default();
        let range = Some((TransportPosition(12000), TransportPosition(48000)));
        assert_eq!(
            launch_boundary_in_loop(
                TransportPosition(24001),
                48000,
                clock,
                LaunchQuantization::Quarter,
                range
            )
            .unwrap()
            .0,
            24000
        );
        assert_eq!(
            launch_boundary_in_loop(
                TransportPosition(48000),
                48000,
                clock,
                LaunchQuantization::Quarter,
                range
            )
            .unwrap()
            .0,
            24000
        );
        let tiny = Some((TransportPosition(1), TransportPosition(2)));
        for q in [LaunchQuantization::Quarter, LaunchQuantization::Bar] {
            assert_eq!(
                launch_boundary_in_loop(TransportPosition(1), 48000, clock, q, tiny),
                Err(PlaybackRejection::NoLoopBoundary)
            );
        }
        assert_eq!(
            launch_boundary_in_loop(
                TransportPosition(1),
                48000,
                clock,
                LaunchQuantization::Immediate,
                tiny
            )
            .unwrap()
            .0,
            1
        );
    }
}
