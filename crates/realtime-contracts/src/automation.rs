//! Closed parameter and interpolation vocabulary. No project, GUI or storage types.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackControlParameter {
    Gain,
    Pan,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutomationInterpolation {
    Step,
    Linear,
}

/// Only controls that can change without altering latency or buffer dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectControlParameter {
    CutoffHz,
    EqGainDb,
    ThresholdDb,
    Mix,
}

impl EffectControlParameter {
    pub const fn range(self) -> (f32, f32) {
        match self {
            Self::CutoffHz => (20.0, 20_000.0),
            Self::EqGainDb => (-24.0, 24.0),
            Self::ThresholdDb => (-60.0, 0.0),
            Self::Mix => (0.0, 1.0),
        }
    }

    pub fn valid_value(self, value: f32) -> bool {
        let (min, max) = self.range();
        value.is_finite() && (min..=max).contains(&value)
    }
}

impl crate::EffectProgram {
    pub const fn automation_parameter(&self) -> EffectControlParameter {
        match self {
            Self::LowPass { .. } => EffectControlParameter::CutoffHz,
            Self::ParametricEq { .. } | Self::MultiEq { .. } => EffectControlParameter::EqGainDb,
            Self::Compressor { .. } => EffectControlParameter::ThresholdDb,
            Self::Reverb2(_)
            | Self::Drive { .. }
            | Self::Delay { .. }
            | Self::Reverb { .. }
            | Self::Chorus { .. }
            | Self::Phaser { .. }
            | Self::PingPong { .. }
            | Self::Space { .. } => EffectControlParameter::Mix,
        }
    }

    pub const fn automation_value(&self) -> f32 {
        match *self {
            Self::LowPass { cutoff_hz } => cutoff_hz,
            Self::ParametricEq { gain_db, .. } => gain_db,
            Self::MultiEq { bands } => match bands[0] {
                Some(band) => band.gain_db,
                None => 0.,
            },
            Self::Compressor { threshold_db, .. } => threshold_db,
            Self::Reverb2(p) => p.mix,
            Self::Drive { mix, .. }
            | Self::Delay { mix, .. }
            | Self::Reverb { mix, .. }
            | Self::Chorus { mix, .. }
            | Self::Phaser { mix, .. }
            | Self::PingPong { mix, .. }
            | Self::Space { mix, .. } => mix,
        }
    }
}
