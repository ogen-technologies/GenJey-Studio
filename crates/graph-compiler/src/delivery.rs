//! Offline sample-rate conversion. The graph always runs on the listening
//! clock. Only the completed stereo signal (or each master contribution)
//! crosses to the file clock. No source, edit or DSP block resets the filter.
use super::{AudioEngine, OFFLINE_QUANTUM, RenderWindow, cancelled, render_blocks};
use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;

const RADIUS: usize = 80;
const MAX_WEIGHTS: usize = 524_288;

fn dimensions(input: u32, output: u32) -> (usize, usize) {
    // At most 24:1. Broaden the filter in input samples when decimating.
    let width = 2
        * (RADIUS * input as usize)
            .div_ceil(output as usize)
            .max(RADIUS);
    let (mut a, mut b) = (input, output);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    // Standard rates use exact rational phases. For uncommon coprime
    // rates, interpolate neighbouring phases in a bounded table.
    let phases = (output / a) as usize;
    (width, phases.min(MAX_WEIGHTS / width - 1))
}

pub(super) fn scratch(input: u32, output: u32, streams: usize) -> Result<usize, String> {
    if !(8000..=192000).contains(&input) || !(8000..=192000).contains(&output) {
        return Err("Fréquence de mixage ou de sortie hors limites (8–192 kHz)".into());
    }
    if input == output {
        return Ok(0);
    }
    let (width, phases) = dimensions(input, output);
    Ok((phases + 1) * width * size_of::<f64>()
        + streams * (width + OFFLINE_QUANTUM) * size_of::<[f64; 2]>())
}

struct Kernel {
    input: u64,
    output: u64,
    width: usize,
    phases: usize,
    weights: Vec<f64>,
}

impl Kernel {
    fn new(input: u32, output: u32, cancel: &AtomicBool) -> Result<Self, String> {
        let (width, phases) = dimensions(input, output);
        let mut weights = vec![0.; (phases + 1) * width];
        let cutoff = 0.96 * (f64::from(output) / f64::from(input)).min(1.);
        for (phase, row) in weights.chunks_exact_mut(width).enumerate() {
            cancelled(cancel)?;
            let shift = phase as f64 / phases as f64;
            let mut sum = 0.;
            for (i, weight) in row.iter_mut().enumerate() {
                let t = (i + 1) as f64 - (width / 2) as f64 - shift;
                let angle = PI * t / (width / 2) as f64;
                let blackman = 0.42 + 0.5 * angle.cos() + 0.08 * (2. * angle).cos();
                let x = PI * t * cutoff;
                *weight = blackman * if x == 0. { 1. } else { x.sin() / x };
                sum += *weight;
            }
            for w in row {
                *w /= sum;
            }
        }
        Ok(Self {
            input: input.into(),
            output: output.into(),
            width,
            phases,
            weights,
        })
    }

    // First tap for an absolute file frame, including left silence at zero.
    fn first(&self, frame: u64) -> i64 {
        (frame * self.input / self.output) as i64 + 1 - (self.width / 2) as i64
    }

    fn sample(&self, frame: u64, history: &[[f64; 2]]) -> [f32; 2] {
        let fraction = (frame * self.input % self.output) * self.phases as u64;
        let row = (fraction / self.output) as usize * self.width;
        let extra = fraction % self.output;
        let dot = |start: usize| {
            let mut sum = [0.; 2];
            for (s, w) in history.iter().zip(&self.weights[start..start + self.width]) {
                sum[0] += s[0] * w;
                sum[1] += s[1] * w;
            }
            sum
        };
        let mut sum = dot(row);
        if extra != 0 {
            let next = dot(row + self.width);
            let f = extra as f64 / self.output as f64;
            for c in 0..2 {
                sum[c] += (next[c] - sum[c]) * f;
            }
        }
        [sum[0] as f32, sum[1] as f32]
    }
}

/// One table per render. The input window includes the symmetric filter's
/// look-ahead, so even the last frame of an excerpt matches the full mix.
pub(super) struct Delivery {
    kernel: Option<Kernel>,
    window: RenderWindow,
    pub input: RenderWindow,
}

impl Delivery {
    pub fn new(
        input: u32,
        output: u32,
        window: RenderWindow,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        let kernel = (input != output)
            .then(|| Kernel::new(input, output, cancel))
            .transpose()?;
        let input = match &kernel {
            Some(k) if window.end_frame > window.start_frame => RenderWindow {
                start_frame: k.first(window.start_frame).max(0) as u64,
                end_frame: (k.first(window.end_frame - 1) + k.width as i64) as u64,
            },
            _ => window,
        };
        Ok(Self {
            kernel,
            window,
            input,
        })
    }

    pub fn progress(&self, mut report: impl FnMut(u64, u64)) -> impl FnMut(u64, u64) {
        move |done, total| {
            let end = self.window.end_frame;
            report((done * end).checked_div(total).unwrap_or(0), end);
        }
    }

    pub fn stream(&self) -> Stream<'_> {
        let mut history = Vec::new();
        if let Some(k) = &self.kernel {
            history.reserve_exact(k.width + OFFLINE_QUANTUM);
            history.resize((-k.first(self.window.start_frame)).max(0) as usize, [0.; 2]);
        }
        Stream {
            delivery: self,
            next: self.window.start_frame,
            history,
        }
    }
}

pub(super) struct Stream<'a> {
    delivery: &'a Delivery,
    next: u64,
    history: Vec<[f64; 2]>,
}

impl Stream<'_> {
    pub fn push(
        &mut self,
        left: &[f32],
        right: &[f32],
        mut write: impl FnMut(&[f32], &[f32]) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(k) = &self.delivery.kernel else {
            self.next += left.len() as u64;
            return write(left, right);
        };
        self.history
            .extend(left.iter().zip(right).map(|(&l, &r)| [l.into(), r.into()]));
        let mut l = [0.; OFFLINE_QUANTUM];
        let mut r = l;
        let mut count = 0;
        let first = k.first(self.next);
        let mut offset = 0;
        while self.next < self.delivery.window.end_frame && offset + k.width <= self.history.len() {
            [l[count], r[count]] = k.sample(self.next, &self.history[offset..]);
            self.next += 1;
            offset = (k.first(self.next) - first) as usize;
            count += 1;
            if count == OFFLINE_QUANTUM {
                write(&l, &r)?;
                count = 0;
            }
        }
        // A step never exceeds the filter width, even at 192 → 8 kHz.
        self.history.copy_within(offset.., 0);
        self.history.truncate(self.history.len() - offset);
        if count > 0 {
            write(&l[..count], &r[..count])?;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<(), String> {
        if self.next != self.delivery.window.end_frame {
            return Err("Longueur du mix converti incohérente. Aucun WAV publié.".into());
        }
        Ok(())
    }
}

pub(super) fn render_mix(
    engine: AudioEngine,
    window: RenderWindow,
    rate: u32,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
    mut write: impl FnMut(&[f32], &[f32]) -> Result<(), String>,
) -> Result<(), String> {
    let delivery = Delivery::new(engine.sample_rate(), rate, window, cancel)?;
    let mut stream = delivery.stream();
    render_blocks(
        engine,
        delivery.input,
        cancel,
        delivery.progress(progress),
        |_, _, l, r| stream.push(l, r, &mut write),
    )?;
    stream.finish()
}

/// Eight seconds of the delivered stereo mix around the edit cursor. The
/// excerpt has the same pre-roll and sample-rate conversion as the file, but
/// precedes optional peak attenuation, quantization and dither.
pub fn render_excerpt(
    snapshot: &super::ProjectSnapshot,
    dir: &std::path::Path,
    mix_rate: u32,
    options: &super::RenderOptions,
    cursor: u64,
    cancel: &AtomicBool,
) -> Result<Vec<[f32; 2]>, String> {
    options.validate()?;
    let rate = options.sample_rate;
    let length = 8 * u64::from(rate);
    let bytes = scratch(mix_rate, rate, 1)? + length as usize * size_of::<[f32; 2]>();
    let plan = super::compile_with_output_budget(
        snapshot,
        dir,
        mix_rate,
        super::EngineEpoch(1),
        cancel,
        bytes,
    )?;
    let full = options.span(&plan)?;
    if full.start_frame == full.end_frame {
        return Err("Aucun son à préécouter".into());
    }
    let start_frame = cursor
        .saturating_sub(2 * u64::from(rate))
        .min(full.end_frame.saturating_sub(length))
        .max(full.start_frame);
    let end_frame = (start_frame + length).min(full.end_frame);
    let mut buffer = Vec::with_capacity((end_frame - start_frame) as usize);
    render_mix(
        AudioEngine::new(plan),
        RenderWindow {
            start_frame,
            end_frame,
        },
        rate,
        cancel,
        |_, _| {},
        |left, right| {
            buffer.extend(left.iter().zip(right).map(|(&l, &r)| [l, r]));
            Ok(())
        },
    )?;
    cancelled(cancel)?;
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(
        input: u32,
        output: u32,
        window: RenderWindow,
        block: usize,
        signal: impl Fn(u64) -> [f32; 2],
    ) -> Vec<[f32; 2]> {
        let d = Delivery::new(input, output, window, &AtomicBool::new(false)).unwrap();
        let mut stream = d.stream();
        let mut result = Vec::new();
        let mut at = d.input.start_frame;
        while at < d.input.end_frame {
            let count = (d.input.end_frame - at).min(block as u64);
            let frames: Vec<_> = (at..at + count).map(&signal).collect();
            let l: Vec<_> = frames.iter().map(|s| s[0]).collect();
            let r: Vec<_> = frames.iter().map(|s| s[1]).collect();
            stream
                .push(&l, &r, |l, r| {
                    assert!(l.len() <= OFFLINE_QUANTUM);
                    result.extend(l.iter().zip(r).map(|(&l, &r)| [l, r]));
                    Ok(())
                })
                .unwrap();
            at += count;
        }
        stream.finish().unwrap();
        assert_eq!(result.len() as u64, window.end_frame - window.start_frame);
        result
    }

    #[test]
    fn continuous_rational_phases_and_dc_at_extreme_and_coprime_rates() {
        for (input, output) in [
            (48_000, 44_100),
            (44_100, 96_000),
            (8_000, 192_000),
            (192_000, 8_000),
            (48_001, 44_100),
        ] {
            let signal = |frame: u64| {
                [
                    (frame as f64 * 700. * 2. * PI / f64::from(input)).sin() as f32,
                    -0.75,
                ]
            };
            let base = u64::from(output) * 3599;
            let whole = convert(
                input,
                output,
                RenderWindow {
                    start_frame: base,
                    end_frame: base + 777,
                },
                256,
                signal,
            );
            let part = convert(
                input,
                output,
                RenderWindow {
                    start_frame: base + 137,
                    end_frame: base + 591,
                },
                31,
                signal,
            );
            assert_eq!(part, whole[137..591]);
            for (i, [l, r]) in whole.into_iter().enumerate() {
                let t = (base + i as u64) as f64 / f64::from(output);
                assert!(
                    (f64::from(l) - (t * 700. * 2. * PI).sin()).abs() < 1e-5,
                    "{input} to {output} at {i}"
                );
                assert_eq!(r, -0.75);
            }
            assert!(scratch(input, output, 64).unwrap() <= 9 * 1024 * 1024);
        }
    }

    #[test]
    fn decimation_preserves_the_passband_rejects_aliasing_and_has_no_phase_delay() {
        let w = RenderWindow {
            start_frame: 0,
            end_frame: 5000,
        };
        let samples = convert(48_000, 44_100, w, 101, |i| {
            let p = i as f64 * 2. * PI / 48_000.;
            [(p * 19_500.).sin() as f32, (p * 23_000.).cos() as f32]
        });
        for (i, frame) in samples.iter().enumerate().skip(100) {
            let expected = (i as f64 * 2. * PI * 19_500. / 44_100.).sin();
            assert!((f64::from(frame[0]) - expected).abs() < 0.0001);
            assert!(frame[1].abs() < 0.0001);
        }
        let impulse = convert(48_000, 44_100, w, 13, |i| {
            [f32::from(i == 1600), f32::from(i == 0)]
        });
        assert!(impulse[0][1] > 0.8);
        assert!(impulse[1470][0] > 0.8);
        assert_eq!(impulse[1469][0], impulse[1471][0]);
    }
}
