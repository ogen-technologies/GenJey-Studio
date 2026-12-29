//! Streaming waveform for finalized takes; scratch memory depends on bins only.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Analyze an immutable float32 WAV on an I/O worker. Header and sample count
/// must match the receipt. Cancellation is checked every 4096 samples.
pub fn waveform_wav_expected(
    path: &Path,
    expected: WavExpectation,
    bins: usize,
    cancel: &AtomicBool,
) -> Result<Vec<(f32, f32)>, String> {
    if bins == 0
        || bins > 4096
        || expected.frames == 0
        || expected.frames > u64::from(expected.sample_rate) * 3600
        || !(8000..=192000).contains(&expected.sample_rate)
        || !(1..=2).contains(&expected.channels)
    {
        return Err("Dimensions de waveform de prise invalides".into());
    }
    let file = open_regular(path)?;
    let bytes = file
        .metadata()
        .map_err(|e| error("Dimensions WAV", e))?
        .len();
    let mut reader = WavReader::new(BufReader::new(file)).map_err(|e| error("Entête WAV", e))?;
    let spec = reader.spec();
    if spec.sample_format != SampleFormat::Float
        || spec.bits_per_sample != 32
        || spec.channels != expected.channels
        || spec.sample_rate != expected.sample_rate
        || u64::from(reader.duration()) != expected.frames
        || u64::from(reader.len()) * 4 > bytes
    {
        return Err("WAV de prise modifié ou tronqué avant waveform".into());
    }
    let count = bins.min(expected.frames as usize);
    let mut peaks = vec![(f32::INFINITY, f32::NEG_INFINITY); count];
    let mut samples = 0_u64;
    let channels = u64::from(spec.channels);
    // The import/reopen scan and waveform() both end bin i just before
    // floor((i + 1) * frames / count). Keep both channels on the same side.
    let mut bin = 0;
    let mut end = expected.frames / count as u64 * channels;
    for value in reader.samples::<f32>() {
        if samples.is_multiple_of(4096) && cancel.load(Ordering::Acquire) {
            return Err("Waveform de prise annulée".into());
        }
        let value = value.map_err(|e| error("Échantillon WAV", e))?;
        if !value.is_finite() {
            return Err("Prise contenant une valeur non finie".into());
        }
        if bin == count {
            return Err("Prise agrandie pendant waveform".into());
        }
        peaks[bin].0 = peaks[bin].0.min(value);
        peaks[bin].1 = peaks[bin].1.max(value);
        samples += 1;
        if samples == end {
            bin += 1;
            end = (bin + 1) as u64 * expected.frames / count as u64 * channels;
        }
    }
    if samples != expected.frames * u64::from(spec.channels) {
        return Err("Échantillons manquants dans la prise".into());
    }
    Ok(peaks)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn odd_take_bins_agree_with_import_and_reopen_in_mono_and_stereo() {
        let path =
            std::env::temp_dir().join(format!("studio-odd-peaks-{}.wav", std::process::id()));
        for channels in [1, 2] {
            let mut writer = WavWriter::create(
                &path,
                WavSpec {
                    channels,
                    sample_rate: 48000,
                    bits_per_sample: 32,
                    sample_format: SampleFormat::Float,
                },
            )
            .unwrap();
            for frame in 0..8195 {
                let value = frame as f32 / 16384.;
                writer.write_sample(value).unwrap();
                if channels == 2 {
                    writer.write_sample(-value / 2.).unwrap();
                }
            }
            writer.finalize().unwrap();
            let decoded = decode_wav(&path).unwrap();
            for bins in [1, 3, 128, 4096] {
                let scan =
                    inspect_import_wav(&mut File::open(&path).unwrap(), bins, &|| false).unwrap();
                let take =
                    waveform_wav_expected(&path, scan.dimensions, bins, &AtomicBool::new(false))
                        .unwrap();
                assert_eq!(take, scan.waveform);
                assert_eq!(take, waveform(&decoded.frames, bins));
            }
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn stereo_peaks_keep_both_channels_and_reject_changed_receipt_and_nan() {
        let path =
            std::env::temp_dir().join(format!("studio-take-peaks-{}.wav", std::process::id()));
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(&path, spec).unwrap();
        for v in [-0.2_f32, 0.3, -0.8, 0.7, 0.4, -0.5, 0.1, 0.6] {
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
        let expected = WavExpectation {
            sample_rate: 48000,
            channels: 2,
            frames: 4,
        };
        let cancel = AtomicBool::new(false);
        assert_eq!(
            waveform_wav_expected(&path, expected, 2, &cancel).unwrap(),
            vec![(-0.8, 0.7), (-0.5, 0.6)]
        );
        assert!(
            waveform_wav_expected(
                &path,
                WavExpectation {
                    frames: 5,
                    ..expected
                },
                2,
                &cancel
            )
            .is_err()
        );
        cancel.store(true, Ordering::Release);
        assert!(waveform_wav_expected(&path, expected, 2, &cancel).is_err());
        let mut writer = WavWriter::create(&path, spec).unwrap();
        for _ in 0..8 {
            writer.write_sample(f32::NAN).unwrap();
        }
        writer.finalize().unwrap();
        cancel.store(false, Ordering::Release);
        assert!(waveform_wav_expected(&path, expected, 2, &cancel).is_err());
        fs::remove_file(path).unwrap();
    }
}
