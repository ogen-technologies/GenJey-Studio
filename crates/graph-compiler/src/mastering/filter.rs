//! Local stereo biquads, gentle bus compression and linked peak control.
use super::meter::{db, gain};
use std::collections::VecDeque;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub(super) struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}
impl Biquad {
    pub fn normalize(b: [f64; 3], [d, a1, a2]: [f64; 3]) -> Self {
        Self {
            b: b.map(|v| v / d),
            a: [a1 / d, a2 / d],
        }
    }
    pub fn bell(rate: u32, hz: f64, q: f64, amount: f64) -> Self {
        let w = 2. * PI * hz / f64::from(rate);
        let alpha = w.sin() / (2. * q);
        let a = gain(amount * 0.5);
        let b1 = -2. * w.cos();
        Self::normalize(
            [1. + alpha * a, b1, 1. - alpha * a],
            [1. + alpha / a, b1, 1. - alpha / a],
        )
    }
    pub fn low_cut(rate: u32, hz: f64) -> Self {
        let w = 2. * PI * hz / f64::from(rate);
        let c = w.cos();
        let a = w.sin() / 2.0_f64.sqrt();
        Self::normalize(
            [(1. + c) / 2., -(1. + c), (1. + c) / 2.],
            [1. + a, -2. * c, 1. - a],
        )
    }
}
pub(super) struct Filter {
    c: Biquad,
    z1: [f64; 2],
    z2: [f64; 2],
}
impl Filter {
    pub fn new(c: Biquad) -> Self {
        Self {
            c,
            z1: [0.; 2],
            z2: [0.; 2],
        }
    }
    pub fn process(&mut self, mut x: [f64; 2]) -> [f64; 2] {
        for (i, s) in x.iter_mut().enumerate() {
            let y = self.c.b[0] * *s + self.z1[i];
            self.z1[i] = self.c.b[1] * *s - self.c.a[0] * y + self.z2[i];
            self.z2[i] = self.c.b[2] * *s - self.c.a[1] * y;
            *s = y;
        }
        x
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    pub rate: u32,
    pub cut: f64,
    pub eq: [f64; 3],
    pub width: f64,
    pub threshold: f64,
    pub ratio: f64,
    pub drive: f64,
    pub ceiling: f64,
}

pub(super) struct Chain {
    filters: Vec<Filter>,
    width: f64,
    drive: f64,
    threshold: f64,
    slope: f64,
    attack: f64,
    release: f64,
    reduction: f64,
    ceiling: f64,
    look: usize,
    hold: VecDeque<(usize, f64)>,
    delay: VecDeque<[f64; 2]>,
    index: usize,
    limiter: f64,
    recovery: f64,
    limiter_attack: f64,
    pub max_compression: f64,
    pub max_limiting: f64,
}
impl Chain {
    pub fn new(p: Settings) -> Self {
        let mut filters = Vec::new();
        if p.cut > 0. {
            filters.push(Filter::new(Biquad::low_cut(p.rate, p.cut)));
        }
        for ((hz, q), amount) in [(95., 0.68), (340., 0.85), (5500., 0.55)]
            .into_iter()
            .zip(p.eq)
        {
            if amount != 0. {
                filters.push(Filter::new(Biquad::bell(p.rate, hz, q, amount)));
            }
        }
        let sr = f64::from(p.rate);
        let look = (0.004 * sr).round() as usize;
        let smoothing = |ms: f64| 1. - (-1000. / (sr * ms)).exp();
        Self {
            filters,
            width: p.width,
            drive: gain(p.drive),
            threshold: p.threshold,
            slope: 1. - 1. / p.ratio,
            attack: smoothing(24.),
            release: smoothing(175.),
            reduction: 0.,
            ceiling: gain(p.ceiling - 0.15),
            look,
            hold: VecDeque::with_capacity(look + 2),
            delay: VecDeque::with_capacity(look + 1),
            index: 0,
            limiter: 1.,
            recovery: smoothing(88.),
            limiter_attack: 1. - (-7. / look as f64).exp(),
            max_compression: 0.,
            max_limiting: 0.,
        }
    }
    pub fn latency(&self) -> usize {
        self.look
    }
    pub fn push(&mut self, mut x: [f64; 2]) -> Option<[f64; 2]> {
        for f in &mut self.filters {
            x = f.process(x);
        }
        let mid = (x[0] + x[1]) * 0.5;
        let side = (x[0] - x[1]) * 0.5 * self.width;
        x = [mid + side, mid - side];
        let peak = x[0].abs().max(x[1].abs());
        let delta = db(peak) - self.threshold;
        let knee = if delta < -3. {
            0.
        } else if delta > 3. {
            delta
        } else {
            (delta + 3.).powi(2) / 12.
        };
        let aim = (knee * self.slope).min(2.5);
        self.reduction += (aim - self.reduction)
            * if aim > self.reduction {
                self.attack
            } else {
                self.release
            };
        self.max_compression = self.max_compression.max(self.reduction);
        let g = self.drive * gain(-self.reduction);
        // Sliding maximum over current + future samples. A single envelope
        // controls both channels. The delayed samples are flushed at EOF.
        let level = peak * g;
        while self.hold.back().is_some_and(|&(_, p)| p <= level) {
            self.hold.pop_back();
        }
        self.hold.push_back((self.index, level));
        while self
            .hold
            .front()
            .is_some_and(|&(i, _)| i + self.look < self.index)
        {
            self.hold.pop_front();
        }
        self.index += 1;
        self.delay.push_back(x.map(|v| v * g));
        let target = (self.ceiling / self.hold[0].1.max(1e-12)).min(1.);
        let smooth = if target < self.limiter {
            self.limiter_attack
        } else {
            self.recovery
        };
        self.limiter += (target - self.limiter) * smooth;
        if self.delay.len() <= self.look {
            return None;
        }
        let frame = self.delay.pop_front()?;
        let limit = self
            .limiter
            .min(self.ceiling / frame[0].abs().max(frame[1].abs()).max(1e-12));
        self.max_limiting = self.max_limiting.max(-db(limit));
        Some(frame.map(|v| v * limit))
    }
}
