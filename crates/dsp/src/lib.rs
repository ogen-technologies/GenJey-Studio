//! Small, measured DSP primitives shared by live playback and offline rendering.
//!
//! Coefficients are prepared on the control thread. The sample routines allocate
//! nothing and retain no shared mutable state.

mod effects;
pub use effects::{
    EqPreview, PreparedEffectProcessor, clear_eq_preview, prepare_effect, set_eq_preview,
};
pub mod metronome;
pub mod sampler;
mod sources;
pub mod synth;

use studio_realtime_contracts::{
    AudioBlock, EventSlice, MAX_BLOCK_FRAMES, ProcessContext, ProcessStatus, RtProcessor,
};

/// An invalid caller may supply arbitrarily long slices. Silence only the
/// contracted prefix so the error path never traverses its unbounded suffix.
fn silence_bounded(audio: &mut AudioBlock<'_>) {
    let left_end = audio.left.len().min(MAX_BLOCK_FRAMES);
    let right_end = audio.right.len().min(MAX_BLOCK_FRAMES);
    audio.left[..left_end].fill(0.0);
    audio.right[..right_end].fill(0.0);
}

/// Equal-power stereo balance, compensated so an unpanned stereo clip has unity
/// gain in both channels. A hard pan boosts the remaining channel by sqrt(2).
/// This is a balance control: it does not fold the opposite stereo channel into
/// the selected channel. Call only after validating `pan` in [-1, 1].
pub fn pan_coefficients(pan: f32) -> [f32; 2] {
    if pan == 0.0 {
        return [1.0, 1.0];
    }
    let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    [
        angle.cos().max(0.0) * std::f32::consts::SQRT_2,
        angle.sin().max(0.0) * std::f32::consts::SQRT_2,
    ]
}

/// Linear, instance-local fades, multiplied when their ranges overlap.
/// The first frame of a fade-in and final frame of a fade-out are zero. Lengths
/// are validated by the plan compiler; zero means no fade.
pub fn fade_gain(frame: u64, length: u64, fade_in: u64, fade_out: u64) -> f32 {
    if frame >= length {
        return 0.0;
    }
    let start = if fade_in > 0 && frame < fade_in {
        frame as f32 / fade_in as f32
    } else {
        1.0
    };
    let remaining = length - 1 - frame;
    let end = if fade_out > 0 && remaining < fade_out {
        remaining as f32 / fade_out as f32
    } else {
        1.0
    };
    start * end
}

/// Sine and cosine over the same N sample centres. For a one-sample
/// crossfade the midpoint is the only symmetric choice. The legacy linear
/// path retains its exact samples, including endpoint rounding.
#[inline]
pub fn shaped_fade_gain(
    frame: u64,
    length: u64,
    fade_in: u64,
    fade_out: u64,
    power_in: bool,
    power_out: bool,
) -> f32 {
    if frame >= length {
        return 0.;
    }
    if (!power_in && !power_out) || (frame >= fade_in && length - 1 - frame >= fade_out) {
        return fade_gain(frame, length, fade_in, fade_out);
    }
    let curve = |offset: u64, span: u64, power: bool| {
        if offset >= span {
            1.
        } else if !power {
            offset as f32 / span as f32
        } else if span == 1 {
            std::f32::consts::FRAC_1_SQRT_2
        } else {
            (std::f32::consts::FRAC_PI_2 * (offset as f32 / (span - 1) as f32)).sin()
        }
    };
    curve(frame, fade_in, power_in) * curve(length - 1 - frame, fade_out, power_out)
}

/// Example concrete processor: creation, coefficient changes and destruction
/// belong to a control thread; `process` belongs exclusively to an audio thread.
#[derive(Debug)]
pub struct GainProcessor {
    gain: f32,
}

impl GainProcessor {
    pub fn new(gain: f32) -> Result<Self, &'static str> {
        if !gain.is_finite() || !(0.0..=16.0).contains(&gain) {
            return Err("gain must be finite and between 0 and 16");
        }
        Ok(Self { gain })
    }
}

impl RtProcessor for GainProcessor {
    fn process(
        &mut self,
        _ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _events: EventSlice<'_>,
    ) -> ProcessStatus {
        if audio.left.len() != audio.right.len() || audio.left.len() > MAX_BLOCK_FRAMES {
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        for (left, right) in audio.left.iter_mut().zip(audio.right.iter_mut()) {
            *left *= self.gain;
            *right *= self.gain;
        }
        ProcessStatus::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{EngineFrame, TransportPosition};

    #[test]
    fn equal_power_pan_preserves_center_and_power() {
        assert_eq!(pan_coefficients(0.0), [1.0, 1.0]);
        for step in -100..=100 {
            let [left, right] = pan_coefficients(step as f32 / 100.0);
            assert!((left * left + right * right - 2.0).abs() < 0.000_001);
        }
        assert!(pan_coefficients(-1.0)[1].abs() < 0.000_001);
        assert!(pan_coefficients(1.0)[0].abs() < 0.000_001);
    }

    #[test]
    fn fades_reach_zero_and_overlap_by_multiplication() {
        let values: Vec<_> = (0..8).map(|n| fade_gain(n, 8, 2, 2)).collect();
        assert_eq!(values, [0.0, 0.5, 1.0, 1.0, 1.0, 1.0, 0.5, 0.0]);
        assert_eq!(fade_gain(2, 4, 4, 4), 0.125);
        assert_eq!(fade_gain(0, 0, 0, 0), 0.0);
    }

    #[test]
    fn gain_applies_to_signal_and_rejects_invalid_blocks() {
        let mut processor = GainProcessor::new(0.5).unwrap();
        let mut left = [1.0, -1.0, 0.0, 0.25];
        let mut right = [0.5, -0.5, 0.0, -0.25];
        let context = ProcessContext {
            engine_frame: EngineFrame(0),
            transport: TransportPosition(0),
            sample_rate: 48_000,
        };
        assert_eq!(
            processor.process(
                &context,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[],
            ),
            ProcessStatus::Ok
        );
        assert_eq!(left, [0.5, -0.5, 0.0, 0.125]);
        assert_eq!(right, [0.25, -0.25, 0.0, -0.125]);
        assert_eq!(
            processor.process(
                &context,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right[..2]
                },
                &[],
            ),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(left, [0.0; 4]);
        assert!(GainProcessor::new(f32::NAN).is_err());
    }
}

#[test]
fn matched_fades_keep_unit_power_and_legacy_linear_samples() {
    for n in [1, 2, 17, 4096, 24000] {
        for i in 0..n {
            let a = shaped_fade_gain(n + i, n * 2, 0, n, false, true);
            let b = shaped_fade_gain(i, n * 2, n, 0, true, false);
            assert!((a * a + b * b - 1.).abs() < 0.000001);
            assert_eq!(
                shaped_fade_gain(i, n * 2, n, 0, false, true),
                fade_gain(i, n * 2, n, 0)
            );
        }
    }
}
