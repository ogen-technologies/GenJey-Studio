//! Real container writes with fixed memory, not a timed hardware capture.
use studio_media::WavStreamWriter;

#[test]
fn real_streamed_wav_preserves_release_past_one_hour_and_rejects_excess_without_truncation() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "studio-wav-release-{}-{nonce}.wav",
        std::process::id()
    ));
    let rate = 8000;
    let frames = u64::from(rate) * 3660 + 2;
    let mut writer = WavStreamWriter::create_new(&path, rate).unwrap();
    let left = [0.125; 4096];
    let right = [-0.25; 4096];
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(4096) as usize;
        writer.write_stereo(&left[..n], &right[..n]).unwrap();
        done += n as u64;
    }
    assert!(
        writer
            .write_stereo(&[0.75], &[0.75])
            .unwrap_err()
            .contains("release")
    );
    assert_eq!(writer.finish().unwrap(), frames);
    let mut read = hound::WavReader::open(&path).unwrap();
    assert_eq!(read.duration() as u64, frames);
    assert_eq!(read.spec().sample_rate, rate);
    assert_eq!(read.spec().channels, 2);
    read.seek(frames as u32 - 1).unwrap();
    let tail: Vec<_> = read.samples::<i16>().map(Result::unwrap).collect();
    assert_eq!(tail, [4096, -8192]);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 44 + frames * 4);
    std::fs::remove_file(path).unwrap();
}
