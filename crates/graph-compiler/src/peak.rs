//! Optional sample-peak protection of a stereo delivery, outside the live graph.
use super::{
    AudioEngine, MixLevel, OFFLINE_QUANTUM, ProjectSnapshot, RenderOptions, RenderReceipt,
    cancelled, compile_delivery, delivery::render_mix, prepare_mix, publish_mix,
};
use std::hash::{DefaultHasher, Hasher};
use std::path::Path;
use std::sync::atomic::AtomicBool;

// 10^(-1/20), rounded down to the nearest representable f32.
const CEILING: f32 = 0.891_250_9;
const CHANGED: &str = "Le mix a changé entre les deux passes. Aucun WAV publié.";

/// Compare the two delivered streams, including their channel order. This
/// process-local checksum is only for detecting render disagreement. Media
/// verification when compiling each plan still applies independently.
#[derive(Default)]
struct Measurement {
    peak: f32,
    frames: u64,
    checksum: DefaultHasher,
}

impl Measurement {
    fn observe(&mut self, left: &[f32], right: &[f32]) -> Result<(), String> {
        for (&l, &r) in left.iter().zip(right) {
            if !l.is_finite() || !r.is_finite() {
                return Err("Crête non mesurable. Aucun WAV publié.".into());
            }
            self.peak = self.peak.max(l.abs()).max(r.abs());
            self.checksum
                .write_u64((u64::from(l.to_bits()) << 32) | u64::from(r.to_bits()));
        }
        self.frames += left.len() as u64;
        Ok(())
    }

    fn gain(&self) -> f64 {
        // Computing the ratio in f64 avoids rounding the output peak up by
        // one float step, even for an input only just over the ceiling.
        if self.peak > CEILING {
            f64::from(CEILING) / f64::from(self.peak)
        } else {
            1.0
        }
    }

    fn verify(&self, replay: &Self, frames: u64) -> Result<(), String> {
        if self.frames != frames
            || replay.frames != frames
            || self.peak != replay.peak
            || self.checksum.finish() != replay.checksum.finish()
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}

/// Render a WAV with at most −1 dBFS sample peak before quantization and
/// dither. This never boosts a quiet signal. One constant gain is shared by
/// the entire stereo output, including any release in the requested span.
/// No true-peak or loudness measurement is performed.
///
/// Progress counts processed frames in both passes, including discarded
/// prefixes. Only delivered samples contribute to the measurement.
pub fn render_with_peak_ceiling(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    options: &RenderOptions,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    render_with_peak_ceiling_at_rate(
        snapshot,
        dir,
        output,
        options.sample_rate,
        options,
        cancel,
        progress,
    )
}

/// Both passes observe the delivered samples after rate conversion, including
/// any peaks produced by the interpolation filter.
pub fn render_with_peak_ceiling_at_rate(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    mix_rate: u32,
    options: &RenderOptions,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    let first = prepare_mix(
        snapshot,
        dir,
        output,
        mix_rate,
        options,
        cancel,
        &mut progress,
    )?;
    let window = options.span(&first)?;
    let frames = window.end_frame - window.start_frame;
    // span() has already bounded the end to at most 3,610 s at 192 kHz.
    let total = window.end_frame * 2;
    publish_mix(
        snapshot.revision,
        output,
        options,
        window,
        cancel,
        |writer| {
            let mut measured = Measurement::default();
            render_mix(
                AudioEngine::new(first),
                window,
                options.sample_rate,
                cancel,
                |done, _| progress(done, total),
                |left, right| measured.observe(left, right),
            )?;
            cancelled(cancel)?;

            // The first engine (and its page readers) has been dropped. Build
            // independent processors so no voice, automation or tail leaks over.
            let second = compile_delivery(snapshot, dir, mix_rate, options, 1, cancel)?;
            if options.span(&second)? != window {
                return Err(CHANGED.into());
            }
            writer.check_storage(frames)?;
            let gain = measured.gain();
            let mut replay = Measurement::default();
            let mut l = [0.0; OFFLINE_QUANTUM];
            let mut r = [0.0; OFFLINE_QUANTUM];
            render_mix(
                AudioEngine::new(second),
                window,
                options.sample_rate,
                cancel,
                |done, _| progress(window.end_frame + done, total),
                |left, right| {
                    replay.observe(left, right)?;
                    if gain == 1.0 {
                        return writer.write_stereo(left, right);
                    }
                    for i in 0..left.len() {
                        l[i] = (f64::from(left[i]) * gain) as f32;
                        r[i] = (f64::from(right[i]) * gain) as f32;
                    }
                    writer.write_stereo(&l[..left.len()], &r[..right.len()])
                },
            )?;
            cancelled(cancel)?;
            measured.verify(&replay, frames)?;
            Ok(MixLevel {
                peak: (f64::from(replay.peak) * gain) as f32,
                gain_db: (20.0 * gain.log10()) as f32,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_float_step_above_the_ceiling_is_attenuated_and_the_ceiling_itself_is_not() {
        for peak in [
            0.,
            CEILING.next_down(),
            CEILING,
            CEILING.next_up(),
            f32::MAX,
        ] {
            let mut measure = Measurement::default();
            measure.observe(&[-peak], &[0.]).unwrap();
            let gain = measure.gain();
            assert!(gain > 0. && gain <= 1.);
            assert_eq!(gain == 1., peak <= CEILING);
            assert_eq!((f64::from(peak) * gain) as f32, peak.min(CEILING));
        }
    }

    #[test]
    fn rejects_changed_samples_even_if_both_peaks_and_durations_match() {
        let mut first = Measurement::default();
        first.observe(&[1., -2.], &[0., 1.]).unwrap();
        let mut second = Measurement::default();
        second.observe(&[1.], &[0.]).unwrap();
        second.observe(&[-2.], &[1.]).unwrap();
        first.verify(&second, 2).unwrap();
        assert!(first.verify(&second, 3).is_err());
        let mut changed = Measurement::default();
        changed.observe(&[1., -2.], &[0., -1.]).unwrap();
        assert!(first.verify(&changed, 2).is_err());
        assert!(changed.observe(&[f32::NAN], &[0.]).is_err());
    }
}
