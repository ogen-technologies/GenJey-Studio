//! Prepared track envelopes, evaluated against the exact block clock.
use crate::routing::StereoDelay;
use studio_realtime_contracts::{
    AutomationInterpolation, BlockClock, MAX_BLOCK_FRAMES, TrackControlParameter,
};

#[derive(Clone, Copy, Debug)]
pub struct PreparedAutomationPoint {
    pub frame: i64,
    pub value: f32,
}
#[derive(Debug)]
pub struct PreparedAutomationLane {
    pub track: u64,
    pub parameter: TrackControlParameter,
    pub interpolation: AutomationInterpolation,
    pub points: Vec<PreparedAutomationPoint>,
}
#[derive(Debug)]
pub(crate) struct Curve {
    interpolation: AutomationInterpolation,
    points: Vec<PreparedAutomationPoint>,
}
impl Curve {
    pub(crate) fn checked(
        interpolation: AutomationInterpolation,
        points: Vec<PreparedAutomationPoint>,
        valid: impl Fn(f32) -> bool,
    ) -> Result<Self, String> {
        if points.is_empty()
            || points.len() > 4098
            || points.windows(2).any(|p| p[0].frame > p[1].frame)
            || points
                .iter()
                .any(|p| p.frame.unsigned_abs() > 192000 * 3600 * 2 || !valid(p.value))
        {
            return Err("Courbe de contrôle invalide".into());
        }
        Ok(Self {
            interpolation,
            points,
        })
    }
    pub(crate) fn value(&self, frame: i64) -> f32 {
        let next = self.points.partition_point(|p| p.frame <= frame);
        if next == 0 {
            return self.points[0].value;
        }
        let a = self.points[next - 1];
        if next == self.points.len() || self.interpolation == AutomationInterpolation::Step {
            return a.value;
        }
        let b = self.points[next];
        let phase = (frame - a.frame) as f64 / (b.frame - a.frame) as f64;
        (f64::from(a.value) + (f64::from(b.value) - f64::from(a.value)) * phase) as f32
    }
    pub(crate) fn bytes(&self) -> usize {
        self.points.capacity() * std::mem::size_of::<PreparedAutomationPoint>()
    }
}

/// Only mix previews use this linear interpolation in physical units. A new
/// motion (including release) starts at the last value rendered, even when
/// the three milliseconds cross several blocks or a plan adoption.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewRamp {
    pub base: f32,
    current: f64,
    step: f64,
    target: f32,
    frames: u32,
    remaining: u32,
}
impl PreviewRamp {
    pub fn new(base: f32, rate: u32) -> Self {
        Self {
            base,
            current: f64::from(base),
            step: 0.,
            target: base,
            frames: (rate * 3 + 500) / 1000,
            remaining: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.remaining != 0 || self.target != self.base
    }

    pub fn set(&mut self, value: Option<f32>) {
        let target = value.unwrap_or(self.base);
        if target != self.target {
            self.target = target;
            self.remaining = self.frames;
            self.step = (f64::from(target) - self.current) / f64::from(self.frames);
        }
    }

    pub fn sample(&mut self) -> f32 {
        if self.remaining != 0 {
            self.remaining -= 1;
            self.current = if self.remaining == 0 {
                f64::from(self.target)
            } else {
                self.current + self.step
            };
        }
        self.current as f32
    }

    /// Seed a quick commit if publication overtakes every queued motion.
    pub fn start_from(&mut self, value: f32) {
        self.current = f64::from(value);
        self.target = value;
        self.remaining = 0;
        self.set(None);
    }

    pub fn take_history(&mut self, old: &Self) {
        if old.active() {
            *self = Self {
                base: self.base,
                ..*old
            };
            // Continue towards the adopted base. The usual commit needs no
            // retargeting at all, so it retains the exact remaining duration.
            self.set(None);
        }
    }
}

#[derive(Debug)]
pub(crate) struct TrackAutomation {
    gain: Option<Curve>,
    pan: Option<Curve>,
    gain_preview: PreviewRamp,
    pan_preview: PreviewRamp,
    pub coefficients: Vec<[f32; 2]>,
    delay: StereoDelay,
    pub initial: [f32; 2],
}
impl TrackAutomation {
    pub fn prepare(
        base_gain: f32,
        base_pan: f32,
        latency: u32,
        lanes: Vec<PreparedAutomationLane>,
        rate: u32,
    ) -> Result<Self, String> {
        let mut result = Self {
            gain: None,
            pan: None,
            gain_preview: PreviewRamp::new(base_gain, rate),
            pan_preview: PreviewRamp::new(base_pan, rate),
            coefficients: vec![[0.0; 2]; MAX_BLOCK_FRAMES],
            delay: StereoDelay::new(latency),
            initial: studio_dsp::pan_coefficients(base_pan).map(|p| p * base_gain),
        };
        for lane in lanes {
            if lane.points.is_empty() || lane.points.len() > 4096 {
                return Err("Invalid envelope point count".into());
            }
            let mut previous = None;
            for p in &lane.points {
                if p.frame < 0
                    || p.frame > i64::from(rate) * 3600
                    || previous.is_some_and(|v| v > p.frame)
                    || !p.value.is_finite()
                    || match lane.parameter {
                        TrackControlParameter::Gain => !(0.0..=4.0).contains(&p.value),
                        TrackControlParameter::Pan => !(-1.0..=1.0).contains(&p.value),
                    }
                {
                    return Err("Invalid prepared envelope point".into());
                }
                previous = Some(p.frame);
            }
            let slot = match lane.parameter {
                TrackControlParameter::Gain => &mut result.gain,
                TrackControlParameter::Pan => &mut result.pan,
            };
            if slot.is_some() {
                return Err("Duplicate automation owner".into());
            }
            *slot = Some(Curve {
                interpolation: lane.interpolation,
                points: lane.points,
            });
        }
        Ok(result)
    }
    pub fn bytes(&self) -> usize {
        self.coefficients.capacity() * 8
            + self.delay.bytes()
            + self.gain.as_ref().map_or(0, Curve::bytes)
            + self.pan.as_ref().map_or(0, Curve::bytes)
    }
    pub fn reset(&mut self) {
        self.delay.reset();
    }
    pub fn preview(&mut self, parameter: TrackControlParameter) -> Option<&mut PreviewRamp> {
        match parameter {
            TrackControlParameter::Gain if self.gain.is_none() => Some(&mut self.gain_preview),
            TrackControlParameter::Pan if self.pan.is_none() => Some(&mut self.pan_preview),
            _ => None,
        }
    }
    fn reading(&self) -> bool {
        self.gain.is_some() || self.pan.is_some()
    }
    pub fn keep_coefficients(&self, old: &Self) -> bool {
        // Removing Read restores the new base immediately. All other changes
        // preserve the coefficients already travelling with the raw audio.
        self.reading() || !old.reading()
    }
    pub fn take_history(&mut self, old: &mut Self) {
        if self.gain.is_none() {
            self.gain_preview.take_history(&old.gain_preview);
        }
        if self.pan.is_none() {
            self.pan_preview.take_history(&old.pan_preview);
        }
        if self.keep_coefficients(old) && self.delay.frames() == old.delay.frames() {
            std::mem::swap(&mut self.delay, &mut old.delay);
            self.initial = old.initial;
        }
    }
    pub fn evaluate(&mut self, clock: BlockClock, manual: Option<(TrackControlParameter, f32)>) {
        // A write pass takes over immediately. Releasing it must restore the
        // exact base or Read, even during the tail of a cancelled preview.
        if let Some((parameter, _)) = manual
            && let Some(control) = self.preview(parameter)
            && control.active()
        {
            control.start_from(control.base);
        }
        for sample in 0..clock.frames() as usize {
            let frame = transport(clock, sample);
            let gain = self
                .gain
                .as_ref()
                .map_or_else(|| self.gain_preview.sample(), |c| c.value(frame));
            let pan = self
                .pan
                .as_ref()
                .map_or_else(|| self.pan_preview.sample(), |c| c.value(frame));
            let (gain, pan) = match manual {
                Some((TrackControlParameter::Gain, v)) => (v, pan),
                Some((TrackControlParameter::Pan, v)) => (gain, v),
                None => (gain, pan),
            };
            let coefficients = studio_dsp::pan_coefficients(pan).map(|p| p * gain);
            // The coefficient travels through the same cumulative latency as
            // its source, before any post-fader route/detector delay is applied.
            self.coefficients[sample] = self.delay.sample_with_initial(coefficients, self.initial);
        }
    }
}

pub(crate) fn transport(clock: BlockClock, sample: usize) -> i64 {
    let mut frame = clock.transport_start().0;
    if clock.playing() && sample >= clock.held_frames() as usize {
        frame = frame.saturating_add((sample - clock.held_frames() as usize) as i64);
        if let Some(range) = clock.loop_range()
            && frame >= range.end.0
        {
            frame = range.start.0 + (frame - range.start.0).rem_euclid(range.end.0 - range.start.0);
        }
    }
    frame
}
#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{EngineEpoch, EngineFrame, ProcessSpec, TransportPosition};
    #[test]
    fn held_countin_prefix_does_not_advance_read_and_interpolation_resumes_at_sample_boundary() {
        let mut automation = TrackAutomation::prepare(
            1.0,
            0.0,
            0,
            vec![PreparedAutomationLane {
                track: 1,
                parameter: TrackControlParameter::Gain,
                interpolation: AutomationInterpolation::Linear,
                points: vec![
                    PreparedAutomationPoint {
                        frame: 0,
                        value: 0.25,
                    },
                    PreparedAutomationPoint {
                        frame: 64,
                        value: 1.0,
                    },
                ],
            }],
            48000,
        )
        .unwrap();
        let clock = BlockClock::new(
            ProcessSpec {
                epoch: EngineEpoch(1),
                sample_rate: 48000,
                max_block_frames: 4096,
            },
            EngineFrame(1000),
            137,
            TransportPosition(0),
            true,
            None,
            17,
            TransportPosition(-17),
        )
        .unwrap();
        automation.evaluate(clock, None);
        assert!(
            automation.coefficients[..18]
                .iter()
                .all(|c| *c == [0.25; 2])
        );
        assert_eq!(automation.coefficients[81], [1.0; 2]);
        assert!(
            automation.coefficients[81..137]
                .iter()
                .all(|c| *c == [1.0; 2])
        );
    }
}
