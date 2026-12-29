//! Stereo room with discrete early reflections, input diffusion and an
//! eight-line orthogonal feedback delay network. All times and filter gains
//! are prepared on the control thread. Longer decays use the same buffers.
use super::{
    PreparedEffectProcessor, normal,
    space::{self, WetPath},
};
use std::f64::consts::{FRAC_1_SQRT_2, TAU};
use studio_realtime_contracts::ReverbSettings;

type Frame = [f64; 2];
const LINES: usize = 8;
const DELAYS_MS: [f64; LINES] = [23.47, 29.83, 33.13, 39.71, 44.93, 52.51, 61.07, 69.37];

struct Ring<T> {
    samples: Box<[T]>,
    cursor: usize,
    valid: usize,
}
impl<T: Copy + Default> Ring<T> {
    fn new(len: usize) -> Self {
        Self {
            samples: vec![T::default(); len].into_boxed_slice(),
            cursor: 0,
            valid: 0,
        }
    }
    fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.samples)
    }
    fn reset(&mut self) {
        self.cursor = 0;
        self.valid = 0;
    }
    #[inline]
    fn read(&self, delay: usize) -> T {
        if delay > self.valid {
            return T::default();
        }
        let end = if self.cursor >= delay {
            self.cursor
        } else {
            self.cursor + self.samples.len()
        };
        self.samples[end - delay]
    }
    #[inline]
    fn push(&mut self, value: T) {
        self.samples[self.cursor] = value;
        self.valid = (self.valid + 1).min(self.samples.len());
        self.cursor += 1;
        if self.cursor == self.samples.len() {
            self.cursor = 0;
        }
    }
}

struct Line {
    ring: Ring<f64>,
    delay: usize,
    injection: f64,
    gain: f64,
    bass_delta: f64,
    treble_delta: f64,
    lows: f64,
    highs_lp: f64,
    phase: Frame,
    initial: Frame,
    rotation: Frame,
}

impl Line {
    fn new(index: usize, rate: f64, scale: f64, depth: f64, p: ReverbSettings) -> Self {
        let delay = (rate * 0.001 * DELAYS_MS[index] * scale).round() as usize;
        // A trip of length d seconds must lose 60*d/RT60 dB. The matrix
        // redistributes energy without adding any, even in a very small room.
        let loss = -3.0 * delay as f64 / (rate * f64::from(p.decay_s));
        let gain = 10.0_f64.powf(loss);
        let bass = 10.0_f64.powf(loss / f64::from(p.bass_ratio));
        let treble = 10.0_f64.powf(loss * (1.0 + 14.0 * f64::from(p.damping).powi(3)));
        let angle = TAU * f64::from(p.mod_rate_hz) * (0.8 + index as f64 * 0.057) / rate;
        let initial = (index as f64 * 2.4).sin_cos().into();
        Self {
            ring: Ring::new(delay + depth.ceil() as usize + 2),
            delay,
            // Normalize impulse energy instead of attenuating the excitation
            // in proportion to the feedback loss.
            injection: (1.0 - gain * gain).sqrt(),
            gain,
            bass_delta: bass / gain - 1.0,
            treble_delta: treble - gain,
            lows: 0.0,
            highs_lp: 0.0,
            phase: initial,
            initial,
            rotation: angle.sin_cos().into(),
        }
    }

    fn tap(&mut self, depth: f64) -> f64 {
        if depth == 0.0 {
            return self.ring.read(self.delay);
        }
        let [s, c] = self.phase;
        let [ds, dc] = self.rotation;
        self.phase = [s * dc + c * ds, c * dc - s * ds];
        let time = self.delay as f64 + depth * s;
        let i = time as usize;
        let f = time - i as f64;
        // Third-order Lagrange interpolation avoids the severe cumulative
        // high-frequency loss of linear interpolation in a long feedback path.
        let a = self.ring.read(i - 1);
        let b = self.ring.read(i);
        let c = self.ring.read(i + 1);
        let d = self.ring.read(i + 2);
        b + f
            * ((c - b)
                - (f - 1.0) * ((f - 2.0) * (a - 2.0 * b + c) - (f + 1.0) * (b - 2.0 * c + d)) / 6.0)
    }

    fn feedback(&mut self, input: f64, bass: f64, treble: f64) -> f64 {
        self.lows = normal(self.lows + bass * (input - self.lows));
        // Cascade two shelving filters so the combined loop gain stays
        // below unity at both ends of the spectrum.
        let shaped = input + self.bass_delta * self.lows;
        self.highs_lp = normal(self.highs_lp + treble * (shaped - self.highs_lp));
        self.gain * shaped + self.treble_delta * (shaped - self.highs_lp)
    }

    fn reset(&mut self) {
        self.ring.reset();
        self.phase = self.initial;
        self.lows = 0.0;
        self.highs_lp = 0.0;
    }
}

fn scatter(x: &mut [f64; LINES]) {
    // Walsh-Hadamard butterfly with 1/sqrt(8) normalization.
    for stride in [1, 2, 4] {
        for chunk in x.chunks_exact_mut(2 * stride) {
            for i in 0..stride {
                let (a, b) = (chunk[i], chunk[i + stride]);
                chunk[i] = a + b;
                chunk[i + stride] = a - b;
            }
        }
    }
    for value in x {
        *value *= 0.5 * FRAC_1_SQRT_2;
    }
}

struct Room {
    scale: f64,
    input: Ring<Frame>,
    predelay: usize,
    taps: [[usize; 2]; 6],
    hp: f64,
    lp: f64,
    low: Frame,
    high: Frame,
    diffusion: f64,
    diffusers: [[Ring<f64>; 4]; 2],
    lines: [Line; LINES],
    depth: f64,
    bass: f64,
    treble: f64,
    early: f64,
    late: f64,
    width: f64,
    remaining: u32,
    tail: u32,
    fade: u32,
}

pub(super) fn prepare(rate: u32, p: ReverbSettings) -> PreparedEffectProcessor {
    let fs = f64::from(rate);
    let scale = 0.32 + 0.88 * f64::from(p.room_size);
    let samples = |ms: f64| (ms * scale * fs * 0.001).round() as usize;
    let predelay = (f64::from(p.predelay_ms) * fs * 0.001).round() as usize;
    let taps = [
        [4.7, 6.1],
        [9.3, 8.2],
        [13.2, 15.4],
        [19.1, 17.8],
        [23.3, 26.8],
        [31.7, 29.3],
    ]
    .map(|pair| pair.map(|ms| predelay + samples(ms)));
    let input = Ring::new(predelay + samples(32.0) + 1);
    let diffusers = [[1.37, 2.83, 4.27, 7.63], [1.73, 2.39, 5.47, 6.71]]
        .map(|delays| delays.map(|ms| Ring::new(samples(ms))));
    let depth = fs * 0.0015 * f64::from(p.mod_depth);
    let lines = std::array::from_fn(|i| Line::new(i, fs, scale, fs * 0.0015, p));
    let bytes = input.bytes()
        + diffusers.iter().flatten().map(Ring::bytes).sum::<usize>()
        + lines.iter().map(|line| line.ring.bytes()).sum::<usize>();
    let pole = |hz: f64| 1.0 - (-TAU * hz / fs).exp();
    // Allow the slowest band to reach -75 dB plus propagation and filter
    // settling time. A reflections-only return has no late decay.
    let seconds = if p.late > 0.0 {
        1.25 * f64::from(p.decay_s) * f64::from(p.bass_ratio.max(1.0)) + 0.35
    } else {
        0.25
    };
    let tail = if p.early == 0.0 && p.late == 0.0 {
        0
    } else {
        predelay as u32 + (fs * seconds).ceil() as u32
    };
    let room = Room {
        scale,
        input,
        predelay,
        taps,
        hp: if p.low_cut_hz <= 20.0 {
            0.0
        } else {
            pole(f64::from(p.low_cut_hz))
        },
        lp: if p.high_cut_hz >= 20_000.0 || f64::from(p.high_cut_hz) >= fs * 0.5 {
            1.0
        } else {
            pole(f64::from(p.high_cut_hz))
        },
        low: [0.0; 2],
        high: [0.0; 2],
        diffusion: 0.75 * f64::from(p.diffusion),
        diffusers,
        lines,
        depth,
        bass: pole(f64::from(p.crossover_hz)),
        treble: pole(2500.0),
        early: f64::from(p.early),
        late: f64::from(p.late),
        width: f64::from(p.width),
        remaining: 0,
        tail,
        fade: rate / 20,
    };
    space::prepare(rate, p.mix, room, bytes, u64::from(tail))
}

impl Room {
    fn excite(&mut self, mut dry: Frame) -> (Frame, Frame) {
        for (i, x) in dry.iter_mut().enumerate() {
            self.low[i] = normal(self.low[i] + self.hp * (*x - self.low[i]));
            self.high[i] = normal(self.high[i] + self.lp * (*x - self.low[i] - self.high[i]));
            *x = self.high[i];
        }
        let mut feed = if self.predelay == 0 {
            dry
        } else {
            self.input.read(self.predelay)
        };
        let mut early = [0.0; 2];
        if self.early != 0.0 {
            for (i, weight) in [0.57, -0.46, 0.38, 0.34, -0.29, 0.21]
                .into_iter()
                .enumerate()
            {
                let [l, r] = self.taps[i];
                let cross = usize::from(i == 2 || i == 4);
                early[0] += weight * self.input.read(l)[cross];
                early[1] += weight * self.input.read(r)[1 - cross];
            }
        }
        self.input.push(dry);
        if self.diffusion > 0.0 {
            for (x, stages) in feed.iter_mut().zip(&mut self.diffusers) {
                for delay in stages {
                    let y = delay.read(delay.samples.len()) - self.diffusion * *x;
                    delay.push(normal(*x + self.diffusion * y));
                    *x = y;
                }
            }
        }
        (early, feed)
    }

    fn field(&mut self, feed: Frame) -> Frame {
        if self.late == 0.0 {
            return [0.0; 2];
        }
        let mut returns = [0.0; LINES];
        let mut out = [0.0; 2];
        for (i, line) in self.lines.iter_mut().enumerate() {
            let v = line.tap(self.depth);
            out[0] += if (i & 2) == 0 { v } else { -v };
            out[1] += if (i & 4) == 0 { v } else { -v };
            returns[i] = line.feedback(v, self.bass, self.treble);
        }
        scatter(&mut returns);
        for (i, line) in self.lines.iter_mut().enumerate() {
            let source = if (i & 4) == 0 {
                feed[i & 1]
            } else {
                -feed[i & 1]
            };
            line.ring
                .push(normal(returns[(i + 3) % LINES] + line.injection * source));
        }
        out.map(|v| v * 0.5 * FRAC_1_SQRT_2)
    }
}

impl WetPath for Room {
    const EXTENDED_RELEASE: bool = true;
    fn take_tail(&mut self, old: &mut Self) -> bool {
        // Only a new geometry requires reprime. In particular, changing decay
        // while a chord rings must keep the actual circulating samples.
        if self.predelay != old.predelay
            || self.scale != old.scale
            || (self.late == 0.0) != (old.late == 0.0)
        {
            return false;
        }
        let remaining = self.tail.saturating_sub(old.tail - old.remaining);
        if old.remaining == 0 || remaining == 0 {
            return false;
        }
        self.remaining = remaining;
        self.low = if self.hp == 0.0 { [0.0; 2] } else { old.low };
        self.high = old.high;
        std::mem::swap(&mut self.input, &mut old.input);
        if self.diffusion > 0.0 && old.diffusion > 0.0 {
            std::mem::swap(&mut self.diffusers, &mut old.diffusers);
        }
        for (next, prior) in self.lines.iter_mut().zip(&mut old.lines) {
            std::mem::swap(&mut next.ring, &mut prior.ring);
            next.lows = prior.lows;
            next.highs_lp = prior.highs_lp;
            next.phase = prior.phase;
        }
        true
    }

    fn sample(&mut self, dry: Frame) -> Frame {
        if dry != [0.0; 2] {
            self.remaining = self.tail;
        }
        if self.remaining == 0 {
            return [0.0; 2];
        }
        let (early, feed) = self.excite(dry);
        let late = self.field(feed);
        let [l, r] = std::array::from_fn(|i| self.early * early[i] + self.late * late[i]);
        let mid = 0.5 * (l + r);
        let side = 0.5 * (l - r) * self.width;
        let gain = if dry == [0.0; 2] {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.reset();
            }
            f64::from(self.remaining.min(self.fade)) / f64::from(self.fade)
        } else {
            1.0
        };
        [gain * (mid + side), gain * (mid - side)]
    }

    fn reset(&mut self) {
        self.remaining = 0;
        self.input.reset();
        self.low = [0.0; 2];
        self.high = [0.0; 2];
        for diffuser in self.diffusers.iter_mut().flatten() {
            diffuser.reset();
        }
        for line in &mut self.lines {
            line.reset();
        }
    }
}
