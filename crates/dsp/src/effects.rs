//! Control-prepared stereo inserts. No table construction, allocation or
//! ring clearing occurs in the audio callback; delay reset changes validity only.
use crate::silence_bounded;
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EffectProgram, EventSlice, MAX_BLOCK_FRAMES,
    ProcessContext, ProcessStatus, RtProcessor, SidechainBlock,
};
mod compressor;
mod controls;
mod eq;
pub use eq::preview::{EqPreview, clear_eq_preview, set_eq_preview};
mod modulation;
mod reverb;
mod reverb2;
mod space;

/// Exclusive DSP ownership, prepared and ultimately destroyed off the audio thread.
pub struct PreparedEffectProcessor {
    pub processor: Box<dyn RtProcessor>,
    pub memory_bytes: usize,
    /// Extra signal decay after the delayed final input, excludes latency_frames.
    pub tail_frames: u64,
    /// Decay bound when an envelope can change the stored program.
    pub automated_tail_frames: u64,
    pub latency_frames: u32,
}

/// Control thread only. Tail bounds are rendering limits, not physical latency.
pub fn prepare_effect(
    rate: u32,
    program: EffectProgram,
) -> Result<PreparedEffectProcessor, String> {
    if !(8_000..=384_000).contains(&rate) {
        return Err("Effect sample rate must be between 8000 and 384000 Hz".into());
    }
    program.validate().map_err(str::to_string)?;
    let (state, bytes, tail_frames) = match program {
        EffectProgram::Chorus {
            rate_hz,
            depth,
            width,
            mix,
        } => return Ok(modulation::chorus(rate, rate_hz, depth, width, mix)),
        EffectProgram::Phaser {
            rate_hz,
            depth,
            feedback,
            mix,
        } => return Ok(modulation::phaser(rate, rate_hz, depth, feedback, mix)),
        EffectProgram::PingPong {
            time_ms,
            feedback,
            damping,
            spread,
            mix,
        } => {
            return Ok(space::ping_pong(
                rate, time_ms, feedback, damping, spread, mix,
            ));
        }
        EffectProgram::Reverb2(settings) => return Ok(reverb2::prepare(rate, settings)),
        EffectProgram::Space {
            room_size,
            damping,
            predelay_ms,
            width,
            low_cut_hz,
            mix,
        } => {
            return Ok(space::space(
                rate,
                room_size,
                damping,
                predelay_ms,
                width,
                low_cut_hz,
                mix,
            ));
        }
        EffectProgram::MultiEq { bands } => return Ok(eq::multi::prepare(rate, bands)),
        EffectProgram::ParametricEq {
            frequency_hz,
            q,
            gain_db,
        } => {
            return Ok(eq::prepare(rate, frequency_hz, q, gain_db));
        }
        EffectProgram::Compressor {
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            makeup_db,
            lookahead_ms,
            mix,
        } => {
            return Ok(compressor::prepare(
                rate,
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                makeup_db,
                lookahead_ms,
                mix,
            ));
        }
        EffectProgram::Reverb {
            room_size,
            damping,
            mix,
        } => {
            return Ok(reverb::prepare(rate, room_size, damping, mix));
        }
        EffectProgram::LowPass { cutoff_hz } => {
            let (minimum, maximum) = EffectControlParameter::CutoffHz.range();
            let maximum = (rate as f32 * 0.45).min(maximum);
            let pole = controls::Table::new(cutoff_hz, minimum, maximum, |cutoff| {
                let exponent = -std::f32::consts::TAU * (cutoff as f32).min(maximum) / rate as f32;
                [f64::from(exponent.exp())]
            });
            let bytes = pole.bytes();
            (
                EffectState::LowPass {
                    pole,
                    last: [0.0; 2],
                },
                bytes,
                u64::from(rate) / 4,
            )
        }
        EffectProgram::Drive { amount, mix } => (EffectState::Drive { amount, mix }, 0, 0),
        EffectProgram::Delay {
            time_ms,
            feedback,
            mix,
        } => {
            let frames = (f64::from(time_ms) * f64::from(rate) / 1000.0).round() as usize;
            let repeats = if feedback == 0.0 {
                1
            } else {
                (0.0001_f64.ln() / f64::from(feedback).ln()).ceil() as u64 + 1
            };
            (
                EffectState::Delay {
                    ring: vec![[0.0; 2]; frames],
                    cursor: 0,
                    valid: 0,
                    feedback,
                    mix,
                },
                frames * std::mem::size_of::<[f32; 2]>(),
                (frames as u64 * repeats).min(u64::from(rate) * 8),
            )
        }
    };
    Ok(PreparedEffectProcessor {
        processor: Box::new(StereoEffect { rate, state }),
        memory_bytes: bytes + std::mem::size_of::<StereoEffect>(),
        tail_frames,
        automated_tail_frames: tail_frames,
        latency_frames: 0,
    })
}

/// Admission takes at most the contracted block length, even for invalid slices.
fn valid_audio(rate: u32, ctx: &ProcessContext, audio: &AudioBlock<'_>) -> bool {
    ctx.sample_rate == rate
        && audio.left.len() == audio.right.len()
        && audio.left.len() <= MAX_BLOCK_FRAMES
        && audio
            .left
            .iter()
            .chain(audio.right.iter())
            .all(|x| x.is_finite())
}

// Keep recursive state away from denormals without changing audible tails.
fn normal(value: f64) -> f64 {
    if value.abs() < 1.0e-30 { 0.0 } else { value }
}

enum EffectState {
    LowPass {
        pole: controls::Table<1>,
        last: [f32; 2],
    },
    Drive {
        amount: f32,
        mix: f32,
    },
    Delay {
        ring: Vec<[f32; 2]>,
        cursor: usize,
        valid: usize,
        feedback: f32,
        mix: f32,
    },
}
struct StereoEffect {
    rate: u32,
    state: EffectState,
}
impl RtProcessor for StereoEffect {
    fn take_tail(&mut self, previous: &mut dyn RtProcessor) -> bool {
        let Some(old) = (previous as &mut dyn std::any::Any).downcast_mut::<Self>() else {
            return false;
        };
        match (&mut self.state, &mut old.state) {
            (EffectState::LowPass { last, .. }, EffectState::LowPass { last: prior, .. })
                if self.rate == old.rate =>
            {
                std::mem::swap(last, prior);
                true
            }
            _ => false,
        }
    }

    fn reset(&mut self) {
        match &mut self.state {
            EffectState::LowPass { last, .. } => *last = [0.0; 2],
            EffectState::Drive { .. } => (),
            EffectState::Delay { cursor, valid, .. } => {
                *cursor = 0;
                *valid = 0;
            }
        }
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
        let control = match &self.state {
            EffectState::LowPass { .. } => EffectControlParameter::CutoffHz,
            _ => EffectControlParameter::Mix,
        };
        if !valid_audio(self.rate, ctx, audio)
            || !controls::valid(control, audio.left.len(), values)
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        for (index, (left, right)) in audio
            .left
            .iter_mut()
            .zip(audio.right.iter_mut())
            .enumerate()
        {
            match &mut self.state {
                EffectState::LowPass { pole, last } => {
                    let pole = pole.at(values.get(index))[0] as f32;
                    last[0] = (1.0 - pole) * *left + pole * last[0];
                    last[1] = (1.0 - pole) * *right + pole * last[1];
                    *left = last[0];
                    *right = last[1];
                }
                EffectState::Drive { amount, mix } => {
                    let mix = values.get(index).unwrap_or(mix);
                    *left = (1.0 - *mix) * *left + *mix * (*amount * *left).tanh();
                    *right = (1.0 - *mix) * *right + *mix * (*amount * *right).tanh();
                }
                EffectState::Delay {
                    ring,
                    cursor,
                    valid,
                    feedback,
                    mix,
                } => {
                    let mix = values.get(index).unwrap_or(mix);
                    let delayed = if *valid == ring.len() {
                        ring[*cursor]
                    } else {
                        [0.0; 2]
                    };
                    ring[*cursor] = [
                        *left + *feedback * delayed[0],
                        *right + *feedback * delayed[1],
                    ];
                    // A dry mix still feeds the ring. Reject an overflow before
                    // a later wet sample can read a non-finite delayed signal.
                    if !ring[*cursor][0].is_finite() || !ring[*cursor][1].is_finite() {
                        self.reset();
                        silence_bounded(audio);
                        return ProcessStatus::InvalidBlock;
                    }
                    *left = (1.0 - *mix) * *left + *mix * delayed[0];
                    *right = (1.0 - *mix) * *right + *mix * delayed[1];
                    *valid = (*valid + 1).min(ring.len());
                    *cursor += 1;
                    if *cursor == ring.len() {
                        *cursor = 0;
                    }
                }
            }
        }
        ProcessStatus::Ok
    }
}
