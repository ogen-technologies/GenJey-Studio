use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_media::{Dither, WavEncoding, WavStreamWriter};

static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "studio-export-encoding-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn legacy_pcm16_is_byte_exact_and_blocks_do_not_change_quantization() {
    let f = Fixture::new();
    let samples: Vec<_> = (0..997)
        .map(|i| {
            let x = (i as f32 * 0.17).sin() * 1.3;
            [x, -x * 0.3]
        })
        .collect();
    studio_media::write_wav(&f.path("reference.wav"), 48000, &samples).unwrap();
    let mut writer = WavStreamWriter::create_new(&f.path("legacy.wav"), 48000).unwrap();
    for frames in samples.chunks(137) {
        let left: Vec<_> = frames.iter().map(|v| v[0]).collect();
        let right: Vec<_> = frames.iter().map(|v| v[1]).collect();
        writer.write_stereo(&left, &right).unwrap();
    }
    assert_eq!(writer.finish().unwrap(), 997);
    assert_eq!(
        std::fs::read(f.path("legacy.wav")).unwrap(),
        std::fs::read(f.path("reference.wav")).unwrap()
    );
}

#[test]
fn pcm24_uses_24_effective_bits_and_explicit_saturation() {
    let f = Fixture::new();
    let path = f.path("24.wav");
    let samples = [
        -2.0,
        -1.0,
        -0.5,
        -1.0 / 8388608.0,
        0.0,
        1.0 / 8388608.0,
        0.5,
        1.0,
        2.0,
    ];
    let mut writer =
        WavStreamWriter::create_new_with_options(&path, 44100, WavEncoding::Pcm24, Dither::None)
            .unwrap();
    writer.write_stereo(&samples, &samples).unwrap();
    assert_eq!(writer.finish().unwrap(), samples.len() as u64);
    let mut reader = hound::WavReader::open(path).unwrap();
    assert_eq!(reader.spec().bits_per_sample, 24);
    assert_eq!(reader.spec().sample_format, hound::SampleFormat::Int);
    assert_eq!(reader.spec().channels, 2);
    let actual: Vec<_> = reader
        .samples::<i32>()
        .map(Result::unwrap)
        .step_by(2)
        .collect();
    assert_eq!(
        actual,
        [
            -8388608, -8388608, -4194304, -1, 0, 1, 4194304, 8388607, 8388607
        ]
    );
}

#[test]
fn float32_retains_finite_over_unity_audio_and_rejects_invalid_blocks_atomically() {
    let f = Fixture::new();
    let path = f.path("float.wav");
    let mut writer =
        WavStreamWriter::create_new_with_options(&path, 192000, WavEncoding::Float32, Dither::None)
            .unwrap();
    let samples = [2.25, -3.5, f32::MIN_POSITIVE, -0.0, 0.125];
    writer.write_stereo(&samples, &samples).unwrap();
    assert!(writer.write_stereo(&[0.1, f32::NAN], &[0.2, 0.3]).is_err());
    assert!(writer.write_stereo(&[0.1], &[f32::INFINITY]).is_err());
    assert!(writer.write_stereo(&[0.1], &[]).is_err());
    assert_eq!(writer.finish().unwrap(), samples.len() as u64);
    let mut reader = hound::WavReader::open(&path).unwrap();
    assert_eq!(reader.spec().bits_per_sample, 32);
    assert_eq!(reader.spec().sample_format, hound::SampleFormat::Float);
    let actual: Vec<_> = reader
        .samples::<f32>()
        .map(Result::unwrap)
        .step_by(2)
        .collect();
    assert_eq!(
        actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        samples.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    let rejected = f.path("invalid-dither.wav");
    assert!(
        WavStreamWriter::create_new_with_options(
            &rejected,
            48000,
            WavEncoding::Float32,
            Dither::Tpdf { seed: 0 }
        )
        .is_err()
    );
    assert!(!rejected.exists());
}

fn silence_dither(
    f: &Fixture,
    name: &str,
    encoding: WavEncoding,
    seed: u64,
    quantum: usize,
) -> Vec<i32> {
    let path = f.path(name);
    let mut writer =
        WavStreamWriter::create_new_with_options(&path, 48000, encoding, Dither::Tpdf { seed })
            .unwrap();
    let zero = vec![0.0; quantum];
    let mut done = 0;
    while done < 20000 {
        let n = (20000 - done).min(quantum);
        writer.write_stereo(&zero[..n], &zero[..n]).unwrap();
        done += n;
    }
    writer.finish().unwrap();
    hound::WavReader::open(path)
        .unwrap()
        .samples::<i32>()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn tpdf_is_seeded_block_invariant_unbiased_and_one_lsb_on_both_integer_formats() {
    let f = Fixture::new();
    for encoding in [WavEncoding::Pcm16, WavEncoding::Pcm24] {
        let first = silence_dither(&f, &format!("a-{encoding:?}.wav"), encoding, 0, 137);
        let second = silence_dither(&f, &format!("b-{encoding:?}.wav"), encoding, 0, 256);
        let other = silence_dither(&f, &format!("c-{encoding:?}.wav"), encoding, 42, 256);
        assert_eq!(first, second);
        assert_ne!(first, other);
        assert!(first.iter().all(|v| (-1..=1).contains(v)));
        let mean = first.iter().map(|v| f64::from(*v)).sum::<f64>() / first.len() as f64;
        let nonzero = first.iter().filter(|v| **v != 0).count() as f64 / first.len() as f64;
        assert!(mean.abs() < 0.02, "mean={mean}");
        assert!((0.23..0.27).contains(&nonzero), "nonzero={nonzero}");
        assert!(
            first
                .as_chunks::<2>()
                .0
                .iter()
                .filter(|s| s[0] != s[1])
                .count()
                > 5000
        );
    }
}

#[test]
fn dither_window_skip_is_constant_time_and_matches_full_interleaved_stream() {
    let f = Fixture::new();
    let full = silence_dither(&f, "full.wav", WavEncoding::Pcm24, 91, 137);
    let path = f.path("window.wav");
    let mut writer = WavStreamWriter::create_new_with_options(
        &path,
        48000,
        WavEncoding::Pcm24,
        Dither::Tpdf { seed: 91 },
    )
    .unwrap();
    writer.skip_dither_frames(271);
    writer.write_stereo(&[0.0; 200], &[0.0; 200]).unwrap();
    writer.finish().unwrap();
    let actual: Vec<_> = hound::WavReader::open(path)
        .unwrap()
        .samples::<i32>()
        .map(Result::unwrap)
        .collect();
    assert_eq!(actual, full[271 * 2..471 * 2]);
}

#[test]
fn riff_admission_accounts_for_encoded_channels_and_header() {
    for (encoding, overhead) in [
        (WavEncoding::Pcm16, 36),
        (WavEncoding::Pcm24, 60),
        (WavEncoding::Float32, 60),
    ] {
        let bytes_per_frame = 2 * u64::from(encoding.bits_per_sample() / 8);
        assert!(encoding.max_frames() * bytes_per_frame + overhead <= u64::from(u32::MAX));
        assert!((encoding.max_frames() + 1) * bytes_per_frame + overhead > u64::from(u32::MAX));
    }
}
