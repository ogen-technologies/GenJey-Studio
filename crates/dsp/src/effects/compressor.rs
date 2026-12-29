//! Linked stereo peak compressor. Detector envelopes use one-pole attack and
//! release in linear amplitude; a hard-knee ratio is applied in dB. The algebra
//! below expresses the same dB law as an amplitude power, with no per-sample
//! coefficient preparation. This is a compressor, with no brickwall limiter.
use super::{PreparedEffectProcessor, controls, normal, valid_audio};
use crate::silence_bounded;
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EventSlice, ProcessContext, ProcessStatus, RtProcessor,
    SidechainBlock,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    rate: u32,
    threshold_db: f32,
    ratio: f32,
    attack_ms: f32,
    release_ms: f32,
    makeup_db: f32,
    lookahead_ms: f32,
    mix: f32,
) -> PreparedEffectProcessor {
    let latency = (f64::from(lookahead_ms) * f64::from(rate) / 1000.0).round() as usize;
    let ring = vec![[0.0; 2]; latency];
    let (min, max) = EffectControlParameter::ThresholdDb.range();
    let threshold =
        controls::Table::new(
            threshold_db,
            min,
            max,
            |value| [10.0_f64.powf(value / 20.0)],
        );
    let memory_bytes = threshold.bytes()
        + std::mem::size_of::<Compressor>()
        + ring.capacity() * std::mem::size_of::<[f32; 2]>();
    PreparedEffectProcessor {
        processor: Box::new(Compressor {
            rate,
            threshold,
            exponent: 1.0 / f64::from(ratio) - 1.0,
            attack: (-1000.0 / (f64::from(rate) * f64::from(attack_ms))).exp(),
            release: (-1000.0 / (f64::from(rate) * f64::from(release_ms))).exp(),
            makeup: 10.0_f64.powf(f64::from(makeup_db) / 20.0),
            mix: f64::from(mix),
            envelope: 0.0,
            levels: None,
            ring,
            cursor: 0,
            valid: 0,
        }),
        memory_bytes,
        // The engine adds algorithmic latency separately along every path.
        // A detector envelope cannot emit audio after the delayed input ends.
        tail_frames: 0,
        automated_tail_frames: 0,
        latency_frames: latency as u32,
    }
}

struct Compressor {
    rate: u32,
    threshold: controls::Table<1>,
    exponent: f64,
    attack: f64,
    release: f64,
    makeup: f64,
    mix: f64,
    envelope: f64,
    levels: Option<[f32; 2]>,
    ring: Vec<[f32; 2]>,
    cursor: usize,
    valid: usize,
}
impl RtProcessor for Compressor {
    fn take_tail(&mut self, previous: &mut dyn RtProcessor) -> bool {
        let Some(old) = (previous as &mut dyn std::any::Any).downcast_mut::<Self>() else {
            return false;
        };
        // A threshold edit leaves the detector, timing and gain law intact.
        // Keep the new threshold table and move only the signal history.
        if self.rate != old.rate
            || self.ring.len() != old.ring.len()
            || self.exponent != old.exponent
            || self.attack != old.attack
            || self.release != old.release
            || self.makeup != old.makeup
            || self.mix != old.mix
        {
            return false;
        }
        std::mem::swap(&mut self.ring, &mut old.ring);
        std::mem::swap(&mut self.cursor, &mut old.cursor);
        std::mem::swap(&mut self.valid, &mut old.valid);
        std::mem::swap(&mut self.envelope, &mut old.envelope);
        true
    }

    fn compressor_levels(&self) -> Option<[f32; 2]> {
        self.levels
    }

    fn reset(&mut self) {
        self.levels = None;
        self.envelope = 0.0;
        self.cursor = 0;
        self.valid = 0;
    }
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus {
        self.process_with_sidechain(ctx, audio, events, None)
    }
    fn process_with_sidechain(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        sidechain: Option<SidechainBlock<'_>>,
    ) -> ProcessStatus {
        if !events.is_empty() {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        self.process_automated(ctx, audio, sidechain, &[])
    }
    fn process_automated(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        sidechain: Option<SidechainBlock<'_>>,
        values: &[f32],
    ) -> ProcessStatus {
        // Dimension checks precede iteration, so hostile lengths cannot turn an
        // invalid callback into a scan of arbitrary memory.
        let sidechain_valid = sidechain.is_none_or(|signal| {
            signal.left.len() == audio.left.len()
                && signal.right.len() == audio.left.len()
                && audio.left.len() <= studio_realtime_contracts::MAX_BLOCK_FRAMES
                && signal
                    .left
                    .iter()
                    .chain(signal.right.iter())
                    .all(|x| x.is_finite())
        });
        if !valid_audio(self.rate, ctx, audio)
            || !sidechain_valid
            || !controls::valid(
                EffectControlParameter::ThresholdDb,
                audio.left.len(),
                values,
            )
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        let mut detector = 0_f64;
        let mut min_gain = 1_f64;
        for index in 0..audio.left.len() {
            let input = [audio.left[index], audio.right[index]];
            let peak = match sidechain {
                Some(signal) => f64::from(signal.left[index].abs().max(signal.right[index].abs())),
                None => f64::from(input[0].abs().max(input[1].abs())),
            };
            let coefficient = if peak > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope = normal(peak + coefficient * (self.envelope - peak));
            let [threshold] = self.threshold.at(values.get(index));
            let attenuation = if self.envelope > threshold {
                (self.envelope / threshold).powf(self.exponent)
            } else {
                1.0
            };
            detector = detector.max(self.envelope);
            min_gain = min_gain.min(attenuation);
            let gain = (1.0 - self.mix) + self.mix * self.makeup * attenuation;
            let delayed = if self.ring.is_empty() {
                input
            } else {
                let delayed = if self.valid == self.ring.len() {
                    self.ring[self.cursor]
                } else {
                    [0.0; 2]
                };
                self.ring[self.cursor] = input;
                self.valid = (self.valid + 1).min(self.ring.len());
                self.cursor += 1;
                if self.cursor == self.ring.len() {
                    self.cursor = 0;
                }
                delayed
            };
            audio.left[index] = (f64::from(delayed[0]) * gain) as f32;
            audio.right[index] = (f64::from(delayed[1]) * gain) as f32;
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
        self.levels = Some([detector as f32, min_gain as f32]);
        ProcessStatus::Ok
    }
}
