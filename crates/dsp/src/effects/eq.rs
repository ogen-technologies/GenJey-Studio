//! Original Rust peaking biquad using the equations in the W3C Audio EQ
//! Cookbook, Working Group Note 2021-06-08 (Robert Bristow-Johnson).
//! https://www.w3.org/TR/2021/NOTE-audio-eq-cookbook-20210608/
pub(super) mod multi;
pub(super) mod preview;

use super::{PreparedEffectProcessor, controls, normal, valid_audio};
use crate::silence_bounded;
use preview::Preview;
use studio_realtime_contracts::{
    AudioBlock, EQ_BANDS, EffectControlParameter, EventSlice, ProcessContext, ProcessStatus,
    RtProcessor, SidechainBlock,
};

fn bell(rate: u32, frequency: f32, q: f32) -> impl Fn(f64) -> [f64; 5] + Copy {
    let omega =
        std::f64::consts::TAU * f64::from(frequency).min(f64::from(rate) * 0.45) / f64::from(rate);
    let alpha = omega.sin() / (2.0 * f64::from(q));
    let cosine = omega.cos();
    move |db: f64| {
        let amplitude = 10.0_f64.powf(db / 40.0);
        let a0 = 1.0 + alpha / amplitude;
        [
            (1.0 + alpha * amplitude) / a0,
            -2.0 * cosine / a0,
            (1.0 - alpha * amplitude) / a0,
            -2.0 * cosine / a0,
            (1.0 - alpha / amplitude) / a0,
        ]
    }
}

fn tick_bell(state: &mut [f64; 2], input: f64, [b0, b1, b2, a1, a2]: [f64; 5]) -> f64 {
    let output = b0 * input + state[0];
    state[0] = normal(b1 * input - a1 * output + state[1]);
    state[1] = normal(b2 * input - a2 * output);
    output
}

pub(super) fn prepare(rate: u32, frequency: f32, q: f32, gain_db: f32) -> PreparedEffectProcessor {
    let at = bell(rate, frequency, q);
    let (min, max) = EffectControlParameter::EqGainDb.range();
    let coefficients = controls::Table::new(gain_db, min, max, at);
    let memory_bytes = std::mem::size_of::<PeakingEq>() + coefficients.bytes();
    let tail_frames = if gain_db == 0.0 {
        0
    } else {
        tail(rate, at(f64::from(gain_db)))
    };
    // The highest pole radius over the permitted damping interval is
    // attained at an endpoint, even if the base insert is completely flat.
    let automated_tail_frames = tail(rate, at(f64::from(min))).max(tail(rate, at(f64::from(max))));
    PreparedEffectProcessor {
        processor: Box::new(PeakingEq {
            rate,
            frequency,
            q,
            coefficients,
            state: [[0.0; 2]; 2],
            preview: Preview::default(),
        }),
        memory_bytes,
        tail_frames,
        automated_tail_frames,
        latency_frames: 0,
    }
}

fn tail(rate: u32, coefficients: [f64; 5]) -> u64 {
    let [_, _, _, a1, a2] = coefficients;
    pole_tail(rate, a1, a2)
}

fn pole_tail(rate: u32, a1: f64, a2: f64) -> u64 {
    // Largest pole magnitude bounds recursive decay. Eight seconds remains an
    // explicit render limit for extreme low-frequency/high-Q settings.
    let discriminant = a1 * a1 - 4.0 * a2;
    let radius = if discriminant < 0.0 {
        a2.sqrt()
    } else {
        ((-a1 + discriminant.sqrt()) * 0.5)
            .abs()
            .max(((-a1 - discriminant.sqrt()) * 0.5).abs())
    };
    (0.0001_f64.ln() / radius.ln())
        .ceil()
        .max(0.0)
        .min(f64::from(rate) * 8.0) as u64
}

struct PeakingEq {
    rate: u32,
    frequency: f32,
    q: f32,
    // b0,b1,b2,a1,a2, normalized a0=1; all prepared in f64.
    coefficients: controls::Table<5>,
    state: [[f64; 2]; 2],
    preview: Preview,
}
impl RtProcessor for PeakingEq {
    fn take_tail(&mut self, previous: &mut dyn RtProcessor) -> bool {
        let previous = previous as &mut dyn std::any::Any;
        if let Some(bank) = previous.downcast_mut::<multi::MultiEq>() {
            return bank.swap_legacy(self);
        }
        let Some(old) = previous.downcast_mut::<Self>() else {
            return false;
        };
        if self.rate != old.rate || self.frequency != old.frequency || self.q != old.q {
            return false;
        }
        std::mem::swap(&mut self.state, &mut old.state);
        true
    }

    fn reset(&mut self) {
        self.state = [[0.0; 2]; 2];
        self.preview = Preview::default();
    }
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus {
        if !events.is_empty() {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        self.process_automated(ctx, audio, None, &[])
    }
    fn process_automated(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _sidechain: Option<SidechainBlock<'_>>,
        values: &[f32],
    ) -> ProcessStatus {
        if !valid_audio(self.rate, ctx, audio)
            || !controls::valid(EffectControlParameter::EqGainDb, audio.left.len(), values)
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        let audition = self.preview.active();
        for (index, (left, right)) in audio
            .left
            .iter_mut()
            .zip(audio.right.iter_mut())
            .enumerate()
        {
            let coefficients = self.coefficients.at(values.get(index));
            let input = [f64::from(*left), f64::from(*right)];
            if audition {
                self.preview
                    .begin_legacy(self.rate, &coefficients, &self.state);
            }
            let mut frame = [
                tick_bell(&mut self.state[0], input[0], coefficients),
                tick_bell(&mut self.state[1], input[1], coefficients),
            ];
            if audition {
                // A new point in any later slot follows the existing bell.
                let mut inputs = [frame; EQ_BANDS];
                inputs[0] = input;
                frame = self.preview.mix(self.rate, frame, &inputs, &[]);
            }
            *left = frame[0] as f32;
            *right = frame[1] as f32;
        }
        if !audio
            .left
            .iter()
            .chain(audio.right.iter())
            .all(|sample| sample.is_finite())
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        ProcessStatus::Ok
    }
}
