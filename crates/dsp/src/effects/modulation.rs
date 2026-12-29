//! Two moving delay taps for chorus and a six-stage phase shifter. Phase starts
//! on the first input signal after reset, independent of callback boundaries.
use super::{PreparedEffectProcessor, controls, normal, valid_audio};
use crate::silence_bounded;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EventSlice, ProcessContext, ProcessStatus, RtProcessor,
    SidechainBlock,
};

trait Modulator: Send {
    fn reset(&mut self);
    fn wet(&mut self, input: [f64; 2], sin: f64, cos: f64) -> [f64; 2];
}

struct Modulated<T> {
    rate: u32,
    started: bool,
    mix: f64,
    rotation: (f64, f64),
    phase: (f64, f64),
    effect: T,
}

fn prepare<T: Modulator + 'static>(
    rate: u32,
    rate_hz: f32,
    mix: f32,
    effect: T,
    buffer_bytes: usize,
    tail: u64,
) -> PreparedEffectProcessor {
    let step = TAU * f64::from(rate_hz) / f64::from(rate);
    PreparedEffectProcessor {
        processor: Box::new(Modulated {
            rate,
            started: false,
            mix: f64::from(mix),
            rotation: step.sin_cos(),
            phase: (0.0, 1.0),
            effect,
        }),
        memory_bytes: std::mem::size_of::<Modulated<T>>() + buffer_bytes,
        tail_frames: if mix == 0.0 { 0 } else { tail },
        automated_tail_frames: tail,
        latency_frames: 0,
    }
}

impl<T: Modulator + 'static> RtProcessor for Modulated<T> {
    fn reset(&mut self) {
        self.started = false;
        self.phase = (0.0, 1.0);
        self.effect.reset();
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
        // Inserts also run while stopped. Ignore only the initial silence so
        // live input starts the LFO and subsequent gaps still carry the tail.
        let mut start = 0;
        if !self.started {
            let Some(first) = audio
                .left
                .iter()
                .zip(audio.right.iter())
                .position(|(&l, &r)| l != 0.0 || r != 0.0)
            else {
                return ProcessStatus::Ok;
            };
            self.started = true;
            start = first;
        }
        let (s, c) = self.rotation;
        for (i, (left, right)) in audio
            .left
            .iter_mut()
            .zip(audio.right.iter_mut())
            .enumerate()
            .skip(start)
        {
            let (sin, cos) = self.phase;
            // Keep the quadrature oscillator on the unit circle with one
            // Newton correction. No block-rate reset, trig or table allocation.
            let k = 1.5 - 0.5 * (sin * sin + cos * cos);
            self.phase = (k * (sin * c + cos * s), k * (cos * c - sin * s));
            let dry = [f64::from(*left), f64::from(*right)];
            // Even fully dry samples must seed the taps/filters for automation.
            let wet = self.effect.wet(dry, sin, cos);
            let mix = values.get(i).map_or(self.mix, |&value| f64::from(value));
            *left = ((1.0 - mix) * dry[0] + mix * wet[0]) as f32;
            *right = ((1.0 - mix) * dry[1] + mix * wet[1]) as f32;
            if !left.is_finite() || !right.is_finite() {
                self.reset();
                silence_bounded(audio);
                return ProcessStatus::InvalidBlock;
            }
        }
        ProcessStatus::Ok
    }
}

pub(super) fn chorus(
    rate: u32,
    rate_hz: f32,
    depth: f32,
    width: f32,
    mix: f32,
) -> PreparedEffectProcessor {
    let ms = f64::from(rate) / 1000.0;
    let excursion = 4.0 * ms * f64::from(depth);
    let times = [13.0 * ms, 19.0 * ms];
    // Cubic interpolation also reads two older samples than the central tap.
    let tail = (times[1] + excursion).ceil() as usize + 2;
    let ring = vec![[0.0; 2]; tail.next_power_of_two()];
    let bytes = ring.capacity() * std::mem::size_of::<[f32; 2]>();
    let effect = Chorus {
        ring,
        cursor: 0,
        valid: 0,
        times,
        excursion,
        shift: (FRAC_PI_2 * f64::from(width)).sin_cos(),
    };
    prepare(rate, rate_hz, mix, effect, bytes, tail as u64)
}

struct Chorus {
    ring: Vec<[f32; 2]>,
    cursor: usize,
    valid: usize,
    times: [f64; 2],
    excursion: f64,
    shift: (f64, f64),
}

impl Chorus {
    fn tap(&self, channel: usize, delay: f64) -> f64 {
        let age = delay as usize; // at least 9 ms, even at maximum depth
        let t = delay - age as f64;
        let read = |lag| {
            if lag > self.valid {
                return 0.0;
            }
            let index = self.cursor.wrapping_sub(lag) & (self.ring.len() - 1);
            f64::from(self.ring[index][channel])
        };
        // Catmull-Rom in the age direction. The neighbouring segments share
        // their slopes when the moving playhead crosses an integer sample.
        let a = read(age - 1);
        let b = read(age);
        let c = read(age + 1);
        let d = read(age + 2);
        b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
    }
}

impl Modulator for Chorus {
    fn reset(&mut self) {
        self.cursor = 0;
        self.valid = 0;
    }

    fn wet(&mut self, input: [f64; 2], sin: f64, cos: f64) -> [f64; 2] {
        let (s, c) = self.shift;
        let phases = [(sin, cos), (sin * c + cos * s, cos * c - sin * s)];
        let output = std::array::from_fn(|ch| {
            let (a, b) = phases[ch];
            let first = self.tap(ch, self.times[0] + self.excursion * a);
            let second = self.tap(ch, self.times[1] + self.excursion * (0.6 * b - 0.8 * a));
            (first + second) * 0.5
        });
        self.ring[self.cursor] = [input[0] as f32, input[1] as f32];
        self.cursor = (self.cursor + 1) & (self.ring.len() - 1);
        self.valid = (self.valid + 1).min(self.ring.len());
        output
    }
}

const STAGES: usize = 6;
const CENTER_HZ: f64 = 760.0;

pub(super) fn phaser(
    rate: u32,
    rate_hz: f32,
    depth: f32,
    feedback: f32,
    mix: f32,
) -> PreparedEffectProcessor {
    let fs = f64::from(rate);
    let span = 2.0 * f64::from(depth);
    let coefficients = controls::Table::new(0.0, -1.0, 1.0, |phase| {
        let frequency = CENTER_HZ * (span * phase).exp2();
        let g = (PI * frequency / fs).tan();
        [(1.0 - g) / (1.0 + g), 2.0 * g.sqrt() / (1.0 + g)]
    });
    let bytes = coefficients.bytes();
    let feedback = f64::from(feedback);
    let effect = Phaser {
        coefficients,
        feedback,
        drive: (1.0 - feedback * feedback).sqrt(),
        states: [[0.0; STAGES]; 2],
        last: [0.0; 2],
    };
    // Estimate a render limit from the longest group delay across the sweep,
    // a one-frame feedback tap and 100 dB of decay. Allow extra filter settling.
    let g_min = (PI * CENTER_HZ * (-span).exp2() / fs).tan();
    let g_max = (PI * CENTER_HZ * span.exp2() / fs).tan();
    let pass = 1.0 + STAGES as f64 * g_min.recip().max(g_max);
    let repeats = (1.0e-5_f64.ln() / feedback.abs().max(1.0e-5).ln()).ceil();
    let tail = (pass * (repeats + 6.0)).ceil() as u64;
    prepare(rate, rate_hz, mix, effect, bytes, tail)
}

struct Phaser {
    coefficients: controls::Table<2>,
    feedback: f64,
    drive: f64,
    states: [[f64; STAGES]; 2],
    last: [f64; 2],
}

impl Modulator for Phaser {
    fn reset(&mut self) {
        self.states = [[0.0; STAGES]; 2];
        self.last = [0.0; 2];
    }

    fn wet(&mut self, input: [f64; 2], sin: f64, _cos: f64) -> [f64; 2] {
        let [a, b] = self.coefficients.at(Some(&(sin as f32)));
        // Each allpass section rotates (input, state). The prepared pairs
        // have unit norm, and their linear interpolation stays inside the
        // unit disk. Sweeping the notches therefore cannot inject energy.
        for (ch, sample) in input.into_iter().enumerate() {
            let mut x = self.drive * sample + self.feedback * self.last[ch];
            for memory in &mut self.states[ch] {
                let y = b * *memory - a * x;
                *memory = normal(b * x + a * *memory);
                x = y;
            }
            self.last[ch] = normal(x);
        }
        self.last
    }
}
