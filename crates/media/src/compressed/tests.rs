use super::*;
use crate::{content_hash, decode_wav};
use std::{
    cell::Cell,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "studio-mp3-codec-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn output(&self) -> File {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(self.path("output.wav"))
            .unwrap()
    }
    fn program(&self, body: &str) -> PathBuf {
        let path = self.path("decoder-fixture");
        fs::write(&path, format!("#!/usr/bin/python3\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio")
        .join(name)
}

#[test]
fn installed_ffmpeg_preserves_gapless_dimensions_and_finite_float_signal() {
    for (name, rate, channels, frames) in [
        ("synthetic-mono-44100.mp3", 44_100, 1, 4410),
        ("synthetic-stereo-48000.mp3", 48_000, 2, 12000),
    ] {
        let dir = TestDir::new();
        let source = fixture(name);
        let original_hash = content_hash(&source).unwrap();
        FfmpegDecoder::default()
            .decode_mp3(&File::open(&source).unwrap(), &dir.output(), &|| false)
            .unwrap();
        assert_eq!(content_hash(&source).unwrap(), original_hash);
        let output = dir.path("output.wav");
        let audio = decode_wav(&output).unwrap();
        assert_eq!(
            (audio.sample_rate, audio.channels, audio.frames.len()),
            (rate, channels, frames)
        );
        let spec = hound::WavReader::open(&output).unwrap().spec();
        assert_eq!(
            (spec.sample_format, spec.bits_per_sample),
            (hound::SampleFormat::Float, 32)
        );
        assert!(
            audio
                .frames
                .iter()
                .flatten()
                .all(|sample| sample.is_finite() && sample.abs() < 0.5)
        );
        let rms = (audio
            .frames
            .iter()
            .map(|f| f64::from(f[0]).powi(2))
            .sum::<f64>()
            / frames as f64)
            .sqrt();
        assert!(
            (0.12..0.22).contains(&rms),
            "Unexpected decoded signal RMS {rms}"
        );
        if channels == 1 {
            assert!(audio.frames.iter().all(|f| f[0] == f[1]));
        } else {
            let difference = audio
                .frames
                .iter()
                .map(|f| f64::from((f[0] - f[1]).abs()))
                .sum::<f64>()
                / frames as f64;
            assert!(difference > 0.1, "Stereo was downmixed or duplicated");
        }
    }
}

#[test]
fn malformed_empty_and_early_truncated_mp3_are_rejected() {
    let original = fs::read(fixture("synthetic-stereo-48000.mp3")).unwrap();
    for bytes in [b"".as_slice(), b"this is not an MP3", &original[..16]] {
        let dir = TestDir::new();
        let source = dir.path("bad.mp3");
        fs::write(&source, bytes).unwrap();
        assert!(
            FfmpegDecoder::default()
                .decode_mp3(&File::open(&source).unwrap(), &dir.output(), &|| false)
                .is_err()
        );
    }
}

#[test]
fn file_size_limit_stops_the_child_without_changing_parent_limit() {
    let dir = TestDir::new();
    let output = dir.output();
    let decoder = FfmpegDecoder {
        maximum_output_bytes: 1024,
        ..FfmpegDecoder::default()
    };
    assert!(
        decoder
            .decode_mp3(
                &File::open(fixture("synthetic-stereo-48000.mp3")).unwrap(),
                &output,
                &|| false
            )
            .is_err()
    );
    assert!(output.metadata().unwrap().len() <= 1024);
    // An ordinary parent write above the child-only ceiling still succeeds.
    fs::write(dir.path("parent-unrestricted.bin"), [1_u8; 8192]).unwrap();
}

#[test]
fn timeout_kills_and_reaps_a_decoder_that_does_not_finish() {
    let dir = TestDir::new();
    let program =
        dir.program("import os, time\nos.write(1, str(os.getpid()).encode())\ntime.sleep(30)");
    let output = dir.output();
    let decoder = FfmpegDecoder {
        executable: program,
        timeout: Duration::from_millis(200),
        ..FfmpegDecoder::default()
    };
    let started = Instant::now();
    let error = decoder
        .decode_mp3(
            &File::open(fixture("synthetic-mono-44100.mp3")).unwrap(),
            &output,
            &|| false,
        )
        .unwrap_err();
    assert!(error.contains("délai maximal"));
    assert!(started.elapsed() < Duration::from_secs(3));
    let mut output = output;
    output.seek(SeekFrom::Start(0)).unwrap();
    let mut pid = String::new();
    output.read_to_string(&mut pid).unwrap();
    assert!(!pid.is_empty());
    assert!(
        !Path::new("/proc").join(pid).exists(),
        "Timed-out decoder was not reaped"
    );
}

#[test]
fn cancellation_missing_executable_and_empty_output_are_explicit_errors() {
    let dir = TestDir::new();
    let source = File::open(fixture("synthetic-mono-44100.mp3")).unwrap();
    let output = dir.output();
    assert!(
        FfmpegDecoder::default()
            .decode_mp3(&source, &output, &|| true)
            .unwrap_err()
            .contains("annulé")
    );
    let missing = FfmpegDecoder {
        executable: dir.path("missing-program"),
        ..FfmpegDecoder::default()
    };
    assert!(
        missing
            .decode_mp3(&source, &output, &|| false)
            .unwrap_err()
            .contains("/usr/bin/ffmpeg")
    );
    let program = dir.program("import time\ntime.sleep(30)");
    let decoder = FfmpegDecoder {
        executable: program,
        ..FfmpegDecoder::default()
    };
    let polls = Cell::new(0);
    let started = Instant::now();
    assert!(
        decoder
            .decode_mp3(&source, &output, &|| {
                polls.set(polls.get() + 1);
                polls.get() >= 4
            })
            .unwrap_err()
            .contains("annulé")
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    let empty = FfmpegDecoder {
        executable: dir.program("pass"),
        ..FfmpegDecoder::default()
    };
    assert!(
        empty
            .decode_mp3(&source, &output, &|| false)
            .unwrap_err()
            .contains("hors limites")
    );
}

#[test]
fn decoder_refuses_non_empty_or_same_file_destination() {
    let dir = TestDir::new();
    let source = File::open(fixture("synthetic-mono-44100.mp3")).unwrap();
    assert!(
        FfmpegDecoder::default()
            .decode_mp3(&source, &source, &|| false)
            .is_err()
    );
    fs::write(dir.path("occupied.wav"), b"preserve me").unwrap();
    let occupied = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.path("occupied.wav"))
        .unwrap();
    assert!(
        FfmpegDecoder::default()
            .decode_mp3(&source, &occupied, &|| false)
            .is_err()
    );
    assert_eq!(fs::read(dir.path("occupied.wav")).unwrap(), b"preserve me");
}

fn flac_header(rate: u32, channels: u8, bits: u8, frames: u64) -> [u8; 44] {
    let mut bytes = [0; 44];
    bytes[..8].copy_from_slice(b"fLaC\x80\0\0\x22");
    bytes[8..12].copy_from_slice(&[0, 16, 0x10, 0]);
    let packed = (u64::from(rate) << 44)
        | (u64::from(channels - 1) << 41)
        | (u64::from(bits - 1) << 36)
        | frames;
    bytes[18..26].copy_from_slice(&packed.to_be_bytes());
    bytes[42..].copy_from_slice(&[0xff, 0xf8]);
    bytes
}

#[test]
fn flac_metadata_is_priced_for_streaming_independently_of_the_resident_cap() {
    let dir = TestDir::new();
    let path = dir.path("long.flac");
    let frames = crate::MAX_FRAMES + 1;
    fs::write(&path, flac_header(48_000, 2, 24, frames)).unwrap();
    let file = File::open(path).unwrap();
    let info = flac::StreamInfo::read(&file, 44).unwrap();
    assert_eq!(info.dimensions().unwrap().frames, frames);
    assert_eq!(info.pcm_bytes(), frames * 8);
    assert_eq!(info.maximum_wav_bytes(), frames * 8 + 1024 * 1024);
}

#[test]
fn flac_streaminfo_rejects_bad_dimensions_and_blocks_before_starting_a_decoder() {
    let dir = TestDir::new();
    let source = dir.path("input.flac");
    let output = dir.output();
    let decoder = FfmpegDecoder {
        executable: dir.path("must-not-run"),
        ..FfmpegDecoder::default()
    };
    let valid_header = flac_header(48_000, 2, 24, 200);
    let mut cases = vec![
        b"#EXTM3U\nhttps://example.invalid/sound.flac\n".to_vec(),
        valid_header[..41].to_vec(),
        flac_header(7_999, 1, 16, 200).to_vec(),
        flac_header(192_001, 2, 16, 200).to_vec(),
        flac_header(48_000, 3, 16, 200).to_vec(),
        flac_header(48_000, 1, 3, 200).to_vec(),
        // The old resident cutoff no longer decides whether a file fits.
        flac_header(192_000, 2, 16, crate::MAX_WAV_BYTES / 8).to_vec(),
        flac_header(8_000, 1, 16, 8_000 * 3600 + 1).to_vec(),
    ];
    // Wrong container, first block type, length, block bounds and frame sync.
    for (offset, value) in [(0, b'O'), (4, 0x81), (7, 33), (9, 15), (8, 0x20), (43, 0)] {
        let mut bad = valid_header;
        bad[offset] = value;
        cases.push(bad.to_vec());
    }
    let mut duplicate = valid_header[..42].to_vec();
    duplicate[4] = 0;
    duplicate.extend_from_slice(&valid_header[4..]);
    cases.push(duplicate);
    for bytes in cases {
        fs::write(&source, &bytes).unwrap();
        let error = decoder
            .decode_flac(&File::open(&source).unwrap(), &output, &|| false)
            .unwrap_err();
        assert!(!error.contains("démarrage impossible"), "{bytes:?}");
        assert_eq!(output.metadata().unwrap().len(), 0);
    }
}
