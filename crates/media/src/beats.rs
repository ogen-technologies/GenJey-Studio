//! Worker-side, local tempo suggestion. Each onset retains its absolute source
//! frame, even when the analysis starts between two beats or inside a trim.
use crate::{MEDIA_BLOCK_FRAMES as BLOCK, VerifiedWav, error, window::checkpoint};
use std::{ops::Range, sync::atomic::AtomicBool};

const SECONDS: usize = 90;
const HZ: usize = 200; // 5 ms onset bins
const MIN_LAG: usize = HZ / 5; // 300 BPM
const MAX_LAG: usize = HZ * 3; // 20 BPM
const UNSTABLE: &str = "Tempo incertain, indiquez le BPM et le premier temps manuellement";

/// Includes VerifiedWav scratch, one stereo block, at most 20 attacks per
/// second plus one, and a histogram of intervals up to three seconds.
pub const BEAT_ANALYSIS_SCRATCH_BYTES: usize = 192 * 1024;

/// A suggestion for a locally steady pulse. The confidence measures agreement
/// between onsets, not the probability of a particular meter or downbeat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatEstimate {
    pub bpm_milli: u32,
    pub first_frame: u64,
    pub confidence: f32,
}

#[derive(Clone, Copy)]
struct Attack {
    frame: usize,
    strength: f64,
}

/// Estimate the pulse in the first 90 seconds of a source-frame range. No
/// resampling is allowed here. Silence or insufficient evidence is an error.
pub fn estimate_beats(
    reader: &mut VerifiedWav,
    rate: u32,
    range: Range<usize>,
    cancel: &AtomicBool,
) -> Result<BeatEstimate, String> {
    checkpoint(cancel)?;
    reader.validate_window(rate, &range)?;
    if rate != reader.source_rate() {
        return Err("L’analyse rythmique requiert la fréquence du média source".into());
    }
    let sr = rate as usize;
    let end = range.end.min(range.start + SECONDS * sr);
    let mut attacks: Vec<Attack> = Vec::new();
    attacks
        .try_reserve_exact(SECONDS * 20 + 1)
        .map_err(|e| error("Mémoire d’analyse rythmique", e))?;
    let mut detector = Detector::default();
    let bass = 1.0 - (-std::f64::consts::TAU * 160.0 / f64::from(rate)).exp();
    let hop = (sr + HZ / 2) / HZ;
    let mut frames = [[0.0; 2]; BLOCK];
    for start in (range.start..end).step_by(BLOCK) {
        let chunk = &mut frames[..(end - start).min(BLOCK)];
        reader.read_block(rate, start, false, chunk, cancel)?;
        for (i, &sample) in chunk.iter().enumerate() {
            let frame = start + i;
            detector.add(frame, sample, bass);
            if (frame + 1 - range.start).is_multiple_of(hop) || frame + 1 == end {
                let Some(attack) = detector.onset(hop) else {
                    continue;
                };
                // Adjacent peaks of a single drum hit count only once.
                if let Some(last) = attacks.last_mut()
                    && attack.frame - last.frame < sr.div_ceil(20)
                {
                    if attack.strength > last.strength {
                        *last = attack;
                    }
                } else {
                    attacks.push(attack);
                }
            }
        }
    }
    checkpoint(cancel)?;
    let peak = attacks.iter().map(|a| a.strength).fold(0., f64::max);
    attacks.retain(|a| a.strength >= 0.1 * peak);
    if attacks.len() < 4 {
        return Err(UNSTABLE.into());
    }
    let total = attacks.iter().map(|a| a.strength).sum::<f64>();
    let (interval, agreement) = estimate_interval(&attacks, sr, cancel)?;
    let (first, period, aligned) = fit_grid(&attacks, interval, sr, cancel)?;
    let confidence = (agreement + aligned) / (2.0 * total);
    if agreement < total * 0.2 || aligned < total * 0.2 || confidence < 0.32 {
        return Err(UNSTABLE.into());
    }
    Ok(BeatEstimate {
        bpm_milli: (60_000.0 * sr as f64 / period)
            .round()
            .clamp(20_000.0, 300_000.0) as u32,
        first_frame: first as u64,
        confidence: confidence.clamp(0.0, 1.0) as f32,
    })
}

#[derive(Default)]
struct Detector {
    low: [f64; 2],
    previous: [f64; 2],
    energy: [f64; 3],
    levels: [f64; 3],
    average: [f64; 3],
    peak: f64,
    frame: usize,
}

impl Detector {
    fn add(&mut self, frame: usize, sample: [f32; 2], bass: f64) {
        // Separate channel energies preserve phase-opposed transients.
        let mut power = 0.0;
        for (i, x) in sample.into_iter().map(f64::from).enumerate() {
            self.low[i] += bass * (x - self.low[i]);
            let delta = x - self.previous[i];
            self.previous[i] = x;
            self.energy[0] += self.low[i] * self.low[i];
            self.energy[1] += delta * delta;
            power += x * x;
        }
        self.energy[2] += power;
        if power > self.peak {
            self.peak = power;
            self.frame = frame;
        }
    }

    fn onset(&mut self, hop: usize) -> Option<Attack> {
        // Positive change over both the preceding bin and an adaptive noise
        // floor. The square root compresses differences between accents.
        let mut rise = 0.0;
        for i in 0..3 {
            let level = (self.energy[i] / hop as f64).sqrt();
            let floor = (1.1 * self.levels[i]).max(1.3 * self.average[i]);
            rise += (level - floor).max(0.0);
            self.levels[i] = level;
            self.average[i] += (level - self.average[i]) * 0.1;
        }
        self.energy.fill(0.0);
        self.peak = 0.0;
        (rise > 0.0001).then_some(Attack {
            frame: self.frame,
            strength: rise.sqrt(),
        })
    }
}

/// A smoothed interval histogram tolerates small variations in timing. Keep
/// weighted sample distances too, so BPM is not quantized to 5 ms steps.
fn estimate_interval(
    attacks: &[Attack],
    sr: usize,
    cancel: &AtomicBool,
) -> Result<(f64, f64), String> {
    let mut bins = [(0.0, 0.0); MAX_LAG + 1];
    for (i, a) in attacks.iter().enumerate() {
        checkpoint(cancel)?;
        for b in &attacks[i + 1..] {
            let distance = b.frame - a.frame;
            let lag = (distance * HZ + sr / 2) / sr;
            if lag > MAX_LAG + 3 {
                break;
            }
            let left = lag.saturating_sub(3).max(MIN_LAG);
            for (k, bin) in bins.iter_mut().enumerate().take(lag + 4).skip(left) {
                let weight = a.strength.min(b.strength) * (1.0 - k.abs_diff(lag) as f64 / 4.0);
                bin.0 += weight;
                bin.1 += weight * distance as f64;
            }
        }
    }
    let (score, sum) = bins.into_iter().fold(
        (0.0, 0.0),
        |best, bin| {
            if bin.0 > best.0 { bin } else { best }
        },
    );
    if score == 0.0 {
        return Err(UNSTABLE.into());
    }
    Ok((sum / score, score))
}

/// Find the most supported phase and fit a line through those onsets. Ignore
/// isolated pickups before the first matching attack. Gaps may span many beats.
fn fit_grid(
    attacks: &[Attack],
    interval: f64,
    sr: usize,
    cancel: &AtomicBool,
) -> Result<(usize, f64, f64), String> {
    let tolerance = 0.025 * sr as f64;
    let matched = |frame: usize, anchor: usize| {
        let delta = frame as f64 - anchor as f64;
        let beat = (delta / interval).round();
        ((delta - beat * interval).abs() <= tolerance).then_some(beat)
    };
    let mut best = 0.0;
    let mut anchor = 0;
    for a in attacks {
        checkpoint(cancel)?;
        let weight = attacks
            .iter()
            .filter(|b| matched(b.frame, a.frame).is_some())
            .map(|b| b.strength)
            .sum();
        if weight > best {
            best = weight;
            anchor = a.frame;
        }
    }
    let mut first = None;
    let (mut n, mut x, mut y, mut xx, mut xy) = (0., 0., 0., 0., 0.);
    for a in attacks {
        if let Some(beat) = matched(a.frame, anchor) {
            first.get_or_insert(a.frame);
            let frame = a.frame as f64 - anchor as f64;
            n += 1.0;
            x += beat;
            y += frame;
            xx += beat * beat;
            xy += beat * frame;
        }
    }
    let variance = n * xx - x * x;
    if n < 4.0 || variance <= 0.0 {
        return Err(UNSTABLE.into());
    }
    Ok((first.ok_or(UNSTABLE)?, (n * xy - x * y) / variance, best))
}
