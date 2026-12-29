//! Rolling, ungated stereo readings (EBU Tech 3341 §2.2). This object
//! lives on the control side only. No project edits or programme buffers.
use super::{Filter, Peak, db, input_spectrum, weighting};
use serde_json::{Value, json};
use std::collections::VecDeque;

const FFT_FRAMES: usize = 4096;
const MOMENTARY: usize = 40;
const SHORT: usize = 300;

#[derive(Default, Copy, Clone)]
struct Hop {
    frames: u32,
    weighted: f64,
    left: f64,
    right: f64,
    cross: f64,
}
impl Hop {
    fn loudness(self) -> Option<f64> {
        (self.frames > 0 && self.weighted > 1e-14 * f64::from(self.frames))
            .then(|| -0.691 + 10. * (self.weighted / f64::from(self.frames)).log10())
    }
}

pub struct LiveMonitor {
    rate: u32,
    shelf: Filter,
    highpass: Filter,
    peak: Peak,
    sample_peak: f64,
    frames: u64,
    phase: u32,
    current: Hop,
    completed: VecDeque<Hop>,
    waveform: VecDeque<[f32; 2]>,
}

impl LiveMonitor {
    pub fn new(rate: u32) -> Self {
        let rate = rate.clamp(8000, 192000);
        let (shelf, highpass) = weighting(rate);
        Self {
            rate,
            shelf,
            highpass,
            peak: Peak::new(),
            sample_peak: 0.,
            frames: 0,
            phase: 0,
            current: Hop::default(),
            completed: VecDeque::with_capacity(SHORT),
            waveform: VecDeque::with_capacity(FFT_FRAMES),
        }
    }

    pub fn push(&mut self, input: &[[f32; 2]]) {
        for &sample in input {
            let frame = sample.map(|x| if x.is_finite() { x } else { 0. });
            if self.waveform.len() == FFT_FRAMES {
                self.waveform.pop_front();
            }
            self.waveform.push_back(frame);
            let [l, r] = frame.map(f64::from);
            self.peak.push([l, r]);
            self.sample_peak = self.sample_peak.max(l.abs()).max(r.abs());
            let [a, b] = self.highpass.process(self.shelf.process([l, r]));
            self.current.frames += 1;
            self.current.left += l * l;
            self.current.right += r * r;
            self.current.cross += l * r;
            self.current.weighted += a * a + b * b;
            self.frames += 1;
            // Keep fractional 10 ms boundaries at unusual device rates.
            self.phase += 100;
            if self.phase >= self.rate {
                self.phase -= self.rate;
                if self.completed.len() == SHORT {
                    self.completed.pop_front();
                }
                self.completed.push_back(std::mem::take(&mut self.current));
            }
        }
    }

    fn window(&self, n: usize) -> Hop {
        if self.completed.len() < n {
            return Hop::default();
        }
        let mut sum = Hop::default();
        for hop in self.completed.iter().rev().take(n) {
            sum.frames += hop.frames;
            sum.weighted += hop.weighted;
            sum.left += hop.left;
            sum.right += hop.right;
            sum.cross += hop.cross;
        }
        sum
    }

    /// Flush only the interpolation kernel. Waiting for the last taps
    /// must never add silence to the loudness or spectrum windows.
    pub fn finish(mut self) -> Value {
        for _ in 0..super::N {
            self.peak.push([0., 0.]);
        }
        self.reading()
    }

    pub fn reading(&mut self) -> Value {
        let m = self.window(MOMENTARY);
        let s = self.window(SHORT);
        let product = (m.left * m.right).sqrt();
        let power = m.left + m.right;
        let correlation = (product > 1e-12).then(|| (m.cross / product).clamp(-1., 1.));
        // Compare mean stereo power with (L + R) / 2 duplicated on L and R.
        let mono = (power > 1e-12).then(|| {
            10. * ((power + 2. * m.cross) / (2. * power))
                .clamp(1e-9, 1.)
                .log10()
        });
        let spectrum = (self.waveform.len() == FFT_FRAMES)
            .then(|| input_spectrum(self.rate, self.waveform.make_contiguous()));
        json!({
            "rate":self.rate, "frames": self.frames,
            "momentary":m.loudness(), "shortTerm":s.loudness(),
            "peak":(self.sample_peak > 1e-8).then(|| db(self.sample_peak)),
            "truePeak":(self.peak.peak > 1e-8).then(|| db(self.peak.peak)),
            "correlation":correlation, "monoDelta":mono,
            "bands":spectrum.as_ref().map(|bins| bins.as_slice())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolling_windows_match_stereo_reference_and_expire() {
        for rate in [44100, 48000, 96000, 192000] {
            let mut monitor = LiveMonitor::new(rate);
            let mut offset = 0;
            let mut tone = |m: &mut LiveMonitor, count: u32| {
                for _ in 0..count {
                    let x =
                        (std::f64::consts::TAU * 1000. * f64::from(offset) / f64::from(rate)).sin();
                    m.push(&[[x as f32 * 0.1; 2]]);
                    offset += 1;
                }
            };
            tone(&mut monitor, rate * 4 / 10 - 1);
            assert!(monitor.reading()["momentary"].is_null());
            tone(&mut monitor, 1);
            let v = monitor.reading();
            assert!(v["shortTerm"].is_null());
            assert!((v["momentary"].as_f64().unwrap() + 20.).abs() < 0.12);
            assert_eq!(v["correlation"], 1.);
            assert_eq!(v["monoDelta"], 0.);
            tone(&mut monitor, rate * 26 / 10);
            let v = monitor.reading();
            assert!((v["shortTerm"].as_f64().unwrap() + 20.).abs() < 0.12);
            assert_eq!(v["bands"].as_array().unwrap().len(), 100);
            for _ in 0..rate / 100 {
                monitor.push(&[[0., 0.]; 50]);
            }
            let tail = monitor.reading();
            assert!(tail["momentary"].is_null());
            assert!(tail["shortTerm"].is_number());
            assert!(tail["correlation"].is_null());
            assert!(tail["monoDelta"].is_null());
            assert_eq!(monitor.completed.len(), SHORT);
            assert_eq!(monitor.waveform.len(), FFT_FRAMES);
        }
    }

    #[test]
    fn mono_cancellation_overload_and_silent_input_are_distinct() {
        let mut monitor = LiveMonitor::new(48000);
        for _ in 0..150 {
            monitor.push(&[[f32::NAN, f32::INFINITY]; 128]);
        }
        let blank = monitor.reading();
        assert!(blank["truePeak"].is_null() && blank["correlation"].is_null());
        for _ in 0..150 {
            monitor.push(&[[1.25, -1.25]; 128]);
        }
        let v = monitor.reading();
        assert_eq!(v["correlation"], -1.);
        assert_eq!(v["monoDelta"], -90.);
        assert!(v["truePeak"].as_f64().unwrap() >= v["peak"].as_f64().unwrap());
        assert!(v["peak"].as_f64().unwrap() > 0.);
    }
}
