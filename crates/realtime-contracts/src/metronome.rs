//! Prepared musical clock for listening. One pulse is the meter denominator unit.
use crate::{BeatTime, TICKS_PER_BEAT, TransportPosition};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicalClockError {
    Tempo,
    Meter,
    Rate,
    Level,
    Unrepresentable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ClockFields")]
pub struct MetronomeProgram {
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
}
impl Default for MetronomeProgram {
    fn default() -> Self {
        Self {
            tempo_milli_bpm: 120000,
            numerator: 4,
            denominator: 4,
        }
    }
}
impl MetronomeProgram {
    pub fn new(
        tempo_milli_bpm: u32,
        numerator: u8,
        denominator: u8,
    ) -> Result<Self, MusicalClockError> {
        if !(20000..=300000).contains(&tempo_milli_bpm) {
            return Err(MusicalClockError::Tempo);
        }
        if !(1..=32).contains(&numerator) || ![1, 2, 4, 8, 16, 32].contains(&denominator) {
            return Err(MusicalClockError::Meter);
        }
        Ok(Self {
            tempo_milli_bpm,
            numerator,
            denominator,
        })
    }
    pub fn tempo_milli_bpm(self) -> u32 {
        self.tempo_milli_bpm
    }
    pub fn time_signature(self) -> (u8, u8) {
        (self.numerator, self.denominator)
    }
    pub fn pulse_ticks(self) -> i64 {
        4 * TICKS_PER_BEAT / i64::from(self.denominator)
    }
    pub fn accented(self, pulse: i64) -> bool {
        pulse.rem_euclid(i64::from(self.numerator)) == 0
    }
    /// Rounded independently from an integer pulse index; no accumulated seconds.
    pub fn pulse_frame(
        self,
        pulse: i64,
        rate: u32,
    ) -> Result<TransportPosition, MusicalClockError> {
        if !(8000..=384000).contains(&rate) {
            return Err(MusicalClockError::Rate);
        }
        let ticks = pulse
            .checked_mul(self.pulse_ticks())
            .ok_or(MusicalClockError::Unrepresentable)?;
        Ok(TransportPosition(
            BeatTime::from_ticks(ticks).to_frames(rate, self.tempo_milli_bpm),
        ))
    }
    /// At most one rounding correction: minimum admitted pulse spacing is200frames.
    pub fn pulse_at_or_before(
        self,
        frame: TransportPosition,
        rate: u32,
    ) -> Result<(i64, TransportPosition), MusicalClockError> {
        if !(8000..=384000).contains(&rate) {
            return Err(MusicalClockError::Rate);
        }
        let n =
            i128::from(frame.0) * i128::from(self.tempo_milli_bpm) * i128::from(self.denominator);
        let d = i128::from(rate) * 60000 * 4;
        let mut index =
            i64::try_from(n.div_euclid(d)).map_err(|_| MusicalClockError::Unrepresentable)?;
        let mut position = self.pulse_frame(index, rate)?;
        if let Some(next) = index.checked_add(1)
            && let Ok(next_position) = self.pulse_frame(next, rate)
            && next_position.0 <= frame.0
        {
            index = next;
            position = next_position;
        }
        Ok((index, position))
    }
}
/// Runtime listening state; no microphone or project edit is implied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetronomeControl {
    enabled: bool,
    level_milli: u16,
}
impl Default for MetronomeControl {
    fn default() -> Self {
        Self {
            enabled: false,
            level_milli: 200,
        }
    }
}
impl MetronomeControl {
    pub fn new(enabled: bool, level_milli: u16) -> Result<Self, MusicalClockError> {
        if level_milli > 1000 {
            return Err(MusicalClockError::Level);
        }
        Ok(Self {
            enabled,
            level_milli,
        })
    }
    pub fn enabled(self) -> bool {
        self.enabled
    }
    pub fn level_milli(self) -> u16 {
        self.level_milli
    }
    pub fn gain(self) -> f32 {
        f32::from(self.level_milli) / 1000.0
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClockFields {
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
}
impl TryFrom<ClockFields> for MetronomeProgram {
    type Error = &'static str;
    fn try_from(value: ClockFields) -> Result<Self, Self::Error> {
        Self::new(value.tempo_milli_bpm, value.numerator, value.denominator)
            .map_err(|_| "Invalid musical clock")
    }
}
