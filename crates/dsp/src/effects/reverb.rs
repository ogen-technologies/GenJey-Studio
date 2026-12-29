//! Original small Schroeder reverberator: four damped feedback combs feed two
//! allpass diffusers per channel. Independent asymmetric times produce stereo
//! diffusion without loading third-party reverb code or copying Freeverb.
//! Equations: Julius O. Smith, Physical Audio Signal Processing,
//! https://www.dsprelated.com/freebooks/pasp/Schroeder_Reverberators.html
use super::{PreparedEffectProcessor, controls, normal, valid_audio};
use crate::silence_bounded;
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EventSlice, ProcessContext, ProcessStatus, RtProcessor,
    SidechainBlock,
};

pub(super) fn prepare(
    rate: u32,
    room_size: f32,
    damping: f32,
    mix: f32,
) -> PreparedEffectProcessor {
    let network = Network::new(rate, room_size, damping);
    let memory_bytes = std::mem::size_of::<Reverb>() + network.ring_bytes();
    let tail_frames = network.tail_frames(rate);
    PreparedEffectProcessor {
        processor: Box::new(Reverb {
            rate,
            network,
            mix: f64::from(mix),
        }),
        memory_bytes,
        tail_frames,
        automated_tail_frames: tail_frames,
        latency_frames: 0,
    }
}

/// Common wet path. Legacy Reverb drives both channels directly, while Space
/// can condition the input and shape the stereo return outside this network.
pub(super) struct Network {
    channels: [ReverbChannel; 2],
    feedback: f64,
    pole: f64,
}

impl Network {
    pub(super) fn new(rate: u32, room_size: f32, damping: f32) -> Self {
        Self {
            channels: [
                ReverbChannel::new(rate, [29.7, 37.1, 41.1, 43.7], [5.3, 1.7]),
                ReverbChannel::new(rate, [30.7, 36.1, 40.3, 45.1], [5.9, 2.3]),
            ],
            // Strictly below unity at every admissible setting.
            feedback: 0.45 + 0.43 * f64::from(room_size),
            pole: 0.05 + 0.85 * f64::from(damping),
        }
    }

    pub(super) fn ring_bytes(&self) -> usize {
        self.channels.iter().map(ReverbChannel::ring_bytes).sum()
    }

    pub(super) fn tail_frames(&self, rate: u32) -> u64 {
        // Conservative rendering limit, including diffusion and damping.
        // This is not a measured RT60 or a guarantee of absolute silence.
        ((0.0001_f64.ln() / self.feedback.ln()).ceil() * (f64::from(rate) * 0.046).ceil()
            + f64::from(rate) * 0.25)
            .min(f64::from(rate) * 8.0)
            .ceil() as u64
    }

    pub(super) fn reset(&mut self) {
        for channel in &mut self.channels {
            channel.reset();
        }
    }

    pub(super) fn sample(&mut self, input: [f64; 2]) -> [f64; 2] {
        [
            self.channels[0].sample(input[0], self.feedback, self.pole),
            self.channels[1].sample(input[1], self.feedback, self.pole),
        ]
    }
}

struct DelayLine {
    ring: Vec<f64>,
    cursor: usize,
    valid: usize,
}
impl DelayLine {
    fn new(rate: u32, ms: f64) -> Self {
        let frames = (f64::from(rate) * ms / 1000.0).round().max(1.0) as usize;
        Self {
            ring: vec![0.0; frames],
            cursor: 0,
            valid: 0,
        }
    }
    fn read(&self) -> f64 {
        if self.valid == self.ring.len() {
            self.ring[self.cursor]
        } else {
            0.0
        }
    }
    fn write(&mut self, value: f64) {
        self.ring[self.cursor] = normal(value);
        self.valid = (self.valid + 1).min(self.ring.len());
        self.cursor += 1;
        if self.cursor == self.ring.len() {
            self.cursor = 0;
        }
    }
    fn reset(&mut self) {
        self.cursor = 0;
        self.valid = 0;
    }
    fn bytes(&self) -> usize {
        self.ring.capacity() * std::mem::size_of::<f64>()
    }
}
struct Comb {
    delay: DelayLine,
    filtered: f64,
}
struct ReverbChannel {
    combs: [Comb; 4],
    diffusers: [DelayLine; 2],
}
impl ReverbChannel {
    fn new(rate: u32, combs_ms: [f64; 4], diffuser_ms: [f64; 2]) -> Self {
        Self {
            combs: combs_ms.map(|ms| Comb {
                delay: DelayLine::new(rate, ms),
                filtered: 0.0,
            }),
            diffusers: diffuser_ms.map(|ms| DelayLine::new(rate, ms)),
        }
    }
    fn reset(&mut self) {
        for comb in &mut self.combs {
            comb.delay.reset();
            comb.filtered = 0.0;
        }
        for diffuser in &mut self.diffusers {
            diffuser.reset();
        }
    }
    fn ring_bytes(&self) -> usize {
        self.combs
            .iter()
            .map(|comb| comb.delay.bytes())
            .chain(self.diffusers.iter().map(DelayLine::bytes))
            .sum()
    }
    fn sample(&mut self, input: f64, feedback: f64, pole: f64) -> f64 {
        let mut sum = 0.0;
        for comb in &mut self.combs {
            let delayed = comb.delay.read();
            comb.filtered = normal((1.0 - pole) * delayed + pole * comb.filtered);
            // DC normalization keeps room-size changes from creating runaway
            // steady-state gain. The network remains linear and has no limiter.
            comb.delay
                .write((1.0 - feedback) * input + feedback * comb.filtered);
            sum += delayed * 0.25;
        }
        for diffuser in &mut self.diffusers {
            let delayed = diffuser.read();
            let output = delayed - 0.5 * sum;
            diffuser.write(sum + 0.5 * output);
            sum = output;
        }
        sum
    }
}
struct Reverb {
    rate: u32,
    network: Network,
    mix: f64,
}
impl RtProcessor for Reverb {
    fn reset(&mut self) {
        self.network.reset();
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
            || !controls::valid(EffectControlParameter::Mix, audio.left.len(), values)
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
            let mix = values.get(index).map_or(self.mix, |&v| f64::from(v));
            let input = [f64::from(*left), f64::from(*right)];
            let wet = self.network.sample(input);
            *left = ((1.0 - mix) * input[0] + mix * wet[0]) as f32;
            *right = ((1.0 - mix) * input[1] + mix * wet[1]) as f32;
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
