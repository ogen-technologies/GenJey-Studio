use super::*;
use std::os::unix::fs::symlink;

mod pages;
mod rhythm;

pub(super) struct TestDir(PathBuf);

pub(super) fn verified_signal(sample_rate: u32, frames: &[[f32; 2]]) -> (TestDir, VerifiedWav) {
    let dir = TestDir::new();
    let path = dir.file("signal.wav");
    write_wav(&path, sample_rate, frames).unwrap();
    let expected = WavExpectation {
        sample_rate,
        channels: 2,
        frames: frames.len() as u64,
    };
    let reader = VerifiedWav::open(
        &path,
        expected,
        &content_hash(&path).unwrap(),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    (dir, reader)
}

impl TestDir {
    fn new() -> Self {
        let n = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("studio-media-test-{}-{n}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pcm_encodings_and_channels_preserve_signed_full_scale() {
    let dir = TestDir::new();
    for bits in [8, 16, 24, 32] {
        for channels in [1, 2] {
            let path = dir.file(&format!("pcm-{bits}-{channels}.wav"));
            let mut writer = WavWriter::create(
                &path,
                WavSpec {
                    channels,
                    sample_rate: 48_000,
                    bits_per_sample: bits,
                    sample_format: SampleFormat::Int,
                },
            )
            .unwrap();
            let magnitude = 1_i64 << (bits - 1);
            let input = [
                (-magnitude) as i32,
                0,
                (magnitude / 2) as i32,
                (magnitude - 1) as i32,
            ];
            for &sample in &input {
                writer.write_sample(sample).unwrap();
                if channels == 2 {
                    writer.write_sample(-sample.saturating_add(1)).unwrap();
                }
            }
            writer.finalize().unwrap();
            let audio = decode_wav(&path).unwrap();
            let scanned =
                inspect_import_wav(&mut File::open(&path).unwrap(), 3, &|| false).unwrap();
            assert_eq!(scanned.waveform, waveform(&audio.frames, 3));
            assert_eq!(
                (audio.sample_rate, audio.channels, audio.frames.len()),
                (48_000, channels, 4)
            );
            for (i, &sample) in input.iter().enumerate() {
                assert_eq!(
                    audio.frames[i][0],
                    (sample as f64 / magnitude as f64) as f32
                );
                let right = if channels == 1 {
                    sample
                } else {
                    -sample.saturating_add(1)
                };
                assert_eq!(audio.frames[i][1], (right as f64 / magnitude as f64) as f32);
            }
        }
    }
}

#[test]
fn float_audio_is_preserved_and_non_finite_is_rejected() {
    let dir = TestDir::new();
    for (name, values, valid) in [
        ("finite", [0.125, -0.75, 1.5], true),
        ("nan", [0.0, f32::NAN, 0.0], false),
        ("inf", [0.0, f32::INFINITY, 0.0], false),
    ] {
        let path = dir.file(&format!("{name}.wav"));
        let mut writer = WavWriter::create(
            &path,
            WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 32,
                sample_format: SampleFormat::Float,
            },
        )
        .unwrap();
        for value in values {
            writer.write_sample(value).unwrap();
        }
        writer.finalize().unwrap();
        let decoded = decode_wav(&path);
        assert_eq!(decoded.is_ok(), valid);
        assert_eq!(
            inspect_import_wav(&mut File::open(&path).unwrap(), 1, &|| false).is_ok(),
            valid
        );
        if valid {
            assert_eq!(decoded.unwrap().frames, values.map(|x| [x, x]));
        }
    }
}

#[test]
fn malformed_truncated_empty_and_oversized_wav_are_rejected() {
    let dir = TestDir::new();
    let path = dir.file("bad.wav");
    fs::write(&path, b"not a WAV").unwrap();
    assert!(decode_wav(&path).is_err());
    for (name, channels, rate, frames) in [
        ("three-channels", 3, 48_000, 3),
        ("low-rate", 1, 4_000, 1),
        ("empty", 2, 48_000, 0),
    ] {
        let path = dir.file(&format!("{name}.wav"));
        let mut writer = WavWriter::create(
            &path,
            WavSpec {
                channels,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..frames {
            for _ in 0..channels {
                writer.write_sample(1_i16).unwrap();
            }
        }
        writer.finalize().unwrap();
        assert!(decode_wav(&path).is_err());
    }
    write_wav(&path, 48_000, &[[0.25, -0.25]; 8]).unwrap();
    let original = fs::read(&path).unwrap();
    fs::write(&path, &original[..original.len() - 3]).unwrap();
    assert!(decode_wav(&path).is_err());
    let mut declared_huge = original.clone();
    let data = declared_huge.windows(4).position(|x| x == b"data").unwrap();
    declared_huge[data + 4..data + 8].copy_from_slice(&(u32::MAX - 3).to_le_bytes());
    fs::write(&path, declared_huge).unwrap();
    assert!(decode_wav(&path).is_err());
    File::create(&path)
        .unwrap()
        .set_len(MAX_WAV_BYTES + 1)
        .unwrap();
    assert!(decode_wav(&path).is_err());
    assert!(content_hash(&path).is_err());
}

#[test]
fn export_saturates_with_known_quantization_and_preserves_destination_on_invalid_input() {
    let dir = TestDir::new();
    let path = dir.file("export.wav");
    let frames = [[-2.0, 2.0], [-1.0, 1.0], [0.5, -0.5], [0.0, 1.0 / 65536.0]];
    write_wav(&path, 48_000, &frames).unwrap();
    let pcm: Vec<i16> = WavReader::open(&path)
        .unwrap()
        .samples::<i16>()
        .map(Result::unwrap)
        .collect();
    assert_eq!(pcm, [-32768, 32767, -32768, 32767, 16384, -16384, 0, 1]);
    let before = fs::read(&path).unwrap();
    assert!(write_wav(&path, 48_000, &[[f32::NAN, 0.0]]).is_err());
    assert!(write_wav(&path, 0, &[[0.0, 0.0]]).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn hash_is_standard_sha256_and_final_symlinks_are_refused() {
    let dir = TestDir::new();
    let path = dir.file("data.bin");
    fs::write(&path, b"abc").unwrap();
    assert_eq!(
        content_hash(&path).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let link = dir.file("linked.wav");
    symlink(&path, &link).unwrap();
    assert!(content_hash(&link).is_err());
    assert!(decode_wav(&link).is_err());
    assert!(write_wav(&link, 48_000, &[[0.0, 0.0]]).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"abc");
}

#[test]
fn resampling_has_deterministic_positions_duration_and_edge_extension() {
    let audio = DecodedAudio {
        sample_rate: 8_000,
        channels: 1,
        frames: (0..4).map(|i| [i as f32, i as f32]).collect(),
    };
    let doubled = resample_linear(&audio, 16_000);
    assert_eq!(
        doubled,
        [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.0].map(|x| [x, x])
    );
    assert_eq!(resample_linear(&audio, 8_000), audio.frames);
    let audio = DecodedAudio {
        sample_rate: 16_000,
        channels: 2,
        frames: audio.frames,
    };
    assert_eq!(resample_linear(&audio, 8_000), [[0.0, 0.0], [2.0, 2.0]]);
    let audio = DecodedAudio {
        sample_rate: 44_100,
        channels: 2,
        frames: vec![[0.0, 0.0]; 1000],
    };
    assert_eq!(resample_linear(&audio, 48_000).len(), 1088);
    assert!(resample_linear(&audio, 0).is_empty());
    let mut bad = audio.clone();
    bad.frames[4][1] = f32::INFINITY;
    assert!(resample_linear(&bad, 48_000).is_empty());
}

#[test]
fn waveform_preserves_peaks_and_handles_empty_or_excessive_display_requests() {
    let input = [[0.1, 0.2], [-0.8, 0.9], [0.3, 0.4], [-0.1, 0.6]];
    assert_eq!(waveform(&input, 2), [(-0.8, 0.9), (-0.1, 0.6)]);
    assert_eq!(waveform(&input, usize::MAX).len(), input.len());
    assert_eq!(waveform(&input, 0), []);
    assert_eq!(waveform(&[], 3), []);
    assert_eq!(waveform(&[[f32::NAN, f32::INFINITY]], 1), [(0.0, 0.0)]);
}

#[test]
fn fifo_media_is_rejected_without_waiting_for_a_writer() {
    let dir = TestDir::new();
    let fifo = dir.file("fifo.wav");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    assert!(decode_wav(&fifo).is_err());
    assert!(content_hash(&fifo).is_err());
}

#[test]
fn verified_windows_match_the_full_resampler_for_all_wav_types_and_seeks() {
    use std::sync::atomic::AtomicBool;
    let dir = TestDir::new();
    let path = dir.file("slice.wav");
    let cancel = AtomicBool::new(false);
    for (bits, bytes, format) in [
        (8, 1, SampleFormat::Int),
        (16, 2, SampleFormat::Int),
        (24, 3, SampleFormat::Int),
        (24, 4, SampleFormat::Int),
        (32, 4, SampleFormat::Int),
        (32, 4, SampleFormat::Float),
    ] {
        for channels in [1, 2] {
            let spec = WavSpec {
                channels,
                sample_rate: 44_100,
                bits_per_sample: bits,
                sample_format: format,
            };
            let mut writer = WavWriter::new_with_spec_ex(
                std::io::BufWriter::new(File::create(&path).unwrap()),
                hound::WavSpecEx {
                    spec,
                    bytes_per_sample: bytes,
                },
            )
            .unwrap();
            for frame in 0..1031 {
                for channel in 0..channels {
                    let v = (frame * 13 + i32::from(channel) * 47) % 247 - 123;
                    match format {
                        SampleFormat::Int => writer.write_sample(v << (bits - 8)).unwrap(),
                        SampleFormat::Float => writer.write_sample(v as f32 / 93.0).unwrap(),
                    }
                }
            }
            writer.finalize().unwrap();
            let expected = WavExpectation {
                sample_rate: spec.sample_rate,
                channels,
                frames: 1031,
            };
            let mut source =
                VerifiedWav::open(&path, expected, &content_hash(&path).unwrap(), &cancel).unwrap();
            let decoded = decode_wav(&path).unwrap();
            for rate in [8_000, 44_100, 48_000, 192_000] {
                let whole = resample_linear(&decoded, rate);
                let end = whole.len();
                for range in [end - 3..end, 17..91, 0..1, 5..6, 0..end, 83..end - 7] {
                    let window = source
                        .resample_window(rate, range.clone(), &cancel)
                        .unwrap();
                    assert_eq!(
                        window,
                        whole[range.clone()],
                        "{spec:?} {bytes} {rate} {range:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn verified_windows_reject_changed_files_cancelled_reads_and_bad_bounds() {
    use std::sync::atomic::AtomicBool;
    let dir = TestDir::new();
    let path = dir.file("slice.wav");
    write_wav(&path, 48_000, &[[0.25, -0.75]; 32]).unwrap();
    let expected = WavExpectation {
        sample_rate: 48_000,
        channels: 2,
        frames: 32,
    };
    let hash = content_hash(&path).unwrap();
    let cancel = AtomicBool::new(true);
    assert!(VerifiedWav::open(&path, expected, &hash, &cancel).is_err());
    cancel.store(false, Ordering::Release);
    assert!(VerifiedWav::open(&path, expected, "wrong", &cancel).is_err());
    assert!(
        VerifiedWav::open(
            &path,
            WavExpectation {
                channels: 1,
                ..expected
            },
            &hash,
            &cancel
        )
        .is_err()
    );
    let mut verified = VerifiedWav::open(&path, expected, &hash, &cancel).unwrap();
    assert!(verified.resample_window(48_000, 0..33, &cancel).is_err());
    assert!(verified.resample_window(48_000, 3..3, &cancel).is_err());
    assert!(verified.resample_window(0, 0..1, &cancel).is_err());
    assert!(
        verified
            .resample_window(48_000, 0..usize::MAX, &cancel)
            .is_err()
    );
    cancel.store(true, Ordering::Release);
    assert!(verified.resample_window(48_000, 0..1, &cancel).is_err());
    cancel.store(false, Ordering::Release);
    assert_eq!(
        verified.resample_window(48_000, 0..1, &cancel).unwrap(),
        [[0.25, -0.75]]
    );
    let file = OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(file.metadata().unwrap().len() - 2).unwrap();
    assert!(verified.resample_window(48_000, 0..1, &cancel).is_err());
    assert!(VerifiedWav::open(&path, expected, &content_hash(&path).unwrap(), &cancel).is_err());
}

#[test]
fn float_verification_checks_even_the_last_sample_outside_a_trim() {
    use std::sync::atomic::AtomicBool;
    let dir = TestDir::new();
    let path = dir.file("invalid.wav");
    let mut writer = WavWriter::create(
        &path,
        WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        },
    )
    .unwrap();
    for _ in 0..16_384 {
        writer.write_sample(0.0f32).unwrap();
    }
    writer.write_sample(f32::NAN).unwrap();
    writer.finalize().unwrap();
    let expected = WavExpectation {
        sample_rate: 48_000,
        channels: 1,
        frames: 16_385,
    };
    let err = VerifiedWav::open(
        &path,
        expected,
        &content_hash(&path).unwrap(),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(err.contains("non finie"), "{err}");
}

#[test]
fn import_analysis_matches_decoding_and_hash_including_trailing_data() {
    let dir = TestDir::new();
    let path = dir.file("analysis.wav");
    let input = (0..4099)
        .map(|n| {
            [
                ((n % 23) as f32 - 11.0) / 16.0,
                ((n % 31) as f32 - 15.0) / 32.0,
            ]
        })
        .collect::<Vec<_>>();
    write_wav(&path, 48_000, &input).unwrap();
    // Trailing bytes are outside the sample iterator but part of the asset.
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(b"JUNK\x04\x00\x00\x00abcd");
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    fs::write(&path, bytes).unwrap();
    let expected = decode_wav(&path).unwrap();
    let hash = content_hash(&path).unwrap();
    let mut file = File::open(&path).unwrap();
    let dimensions = import_dimensions(&mut file, AudioImportFormat::Wav, &|| false).unwrap();
    for bins in [0, 1, 17, 512, 4096] {
        let analysis = inspect_import_wav(&mut file, bins, &|| false).unwrap();
        assert_eq!(Some(analysis.dimensions), dimensions);
        assert_eq!(analysis.waveform, waveform(&expected.frames, bins));
        assert_eq!(analysis.hash, hash);
    }
    assert!(inspect_import_wav(&mut file, 4097, &|| false).is_err());
    let checks = std::cell::Cell::new(0);
    let cancel = || {
        checks.set(checks.get() + 1);
        checks.get() > 1
    };
    assert!(inspect_import_wav(&mut file, 512, &cancel).is_err());
}
