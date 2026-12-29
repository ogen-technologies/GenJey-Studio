use super::*;
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use studio_audio_engine::{CaptureRt, capture_pair};
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureId, EngineEpoch, EngineFrame, SourceFrame,
    TransportPosition,
};
static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);
pub(super) struct Temp(pub(super) PathBuf);
impl Temp {
    pub(super) fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "studio-capture-store-{}-{}",
            std::process::id(),
            TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn spec(channels: CaptureChannels) -> CaptureSpec {
    CaptureSpec {
        loop_range: None,
        id: CaptureId(42),
        epoch: EngineEpoch(3),
        sample_rate: 48000,
        track: 5,
        channels,
    }
}
fn feed(rt: &mut CaptureRt, start: u64, len: usize) -> (Vec<f32>, Vec<f32>) {
    let left: Vec<_> = (0..len)
        .map(|i| ((start + i as u64) as f32 * 0.07).sin() * 0.3)
        .collect();
    let right: Vec<_> = left.iter().map(|n| n * 0.5).collect();
    rt.process(
        AudioInput {
            left: &left,
            right: &right,
        },
        EngineFrame(1000 + start),
        TransportPosition(-128 + start as i64),
        Some((u32::MAX - 12).wrapping_add(start as u32)),
    );
    (left, right)
}
fn finish(rt: &mut CaptureRt, frames: u64, reason: CaptureEndReason) {
    rt.finish(
        reason,
        EngineFrame(1000 + frames),
        TransportPosition(-128 + frames as i64),
        None,
        None,
    );
}
fn result(recording: &mut Recording) -> Result<RecordingReceipt, String> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = recording.try_result() {
            return result;
        }
        assert!(Instant::now() < until, "writer did not terminate");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn queued(channels: CaptureChannels) -> (CaptureRt, CaptureReader) {
    let (mut rt, reader, _) = capture_pair(spec(channels), 8).unwrap();
    feed(&mut rt, 0, 31);
    feed(&mut rt, 31, 257);
    feed(&mut rt, 288, 13);
    finish(&mut rt, 301, CaptureEndReason::UserStop);
    (rt, reader)
}
#[test]
fn recording_variable_blocks_stereo_sinus_and_streaming_publication() {
    let temp = Temp::new();
    let (_rt, reader) = queued(CaptureChannels::Stereo);
    let mut rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    let receipt = result(&mut rec).unwrap();
    assert_eq!(
        (
            receipt.frames,
            receipt.durable_frames,
            receipt.first_transport
        ),
        (301, 301, -128)
    );
    assert_eq!(receipt.terminal.last_sequence, 3);
    assert!(rec.status().finished);
    assert_eq!(rec.status().durable, 301);
    let mut wav = hound::WavReader::open(&receipt.wav).unwrap();
    assert_eq!(wav.spec().sample_format, hound::SampleFormat::Float);
    assert_eq!(wav.duration(), 301);
    let audio: Vec<f32> = wav.samples::<f32>().map(Result::unwrap).collect();
    for frame in 0..301 {
        let expected = (frame as f32 * 0.07).sin() * 0.3;
        assert_eq!(audio[frame * 2], expected);
        assert_eq!(audio[frame * 2 + 1], expected * 0.5);
    }
    let repo = studio_project_store::DirectoryRepository::new();
    let media = repo
        .publish_recorded_wav(&temp.0.join("project"), &receipt.wav)
        .unwrap();
    assert_eq!(media.frames().0, 301);
    assert_eq!(media.channels(), 2);
    assert_eq!(
        fs::read(temp.0.join("project").join(media.relative_path())).unwrap(),
        fs::read(receipt.wav).unwrap()
    );
}
#[test]
fn recording_mono_right_and_cancel_preserve_valid_audio() {
    let temp = Temp::new();
    let (mut rt, reader, _) = capture_pair(spec(CaptureChannels::MonoRight), 8).unwrap();
    let (_, right) = feed(&mut rt, 0, 75);
    finish(&mut rt, 75, CaptureEndReason::Cancelled);
    let mut rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    let receipt = result(&mut rec).unwrap();
    assert_eq!(receipt.terminal.reason, CaptureEndReason::Cancelled);
    let mut wav = hound::WavReader::open(receipt.wav).unwrap();
    assert_eq!(wav.spec().channels, 1);
    assert_eq!(
        wav.samples::<f32>().map(Result::unwrap).collect::<Vec<_>>(),
        right
    );
}
#[test]
fn recording_terminal_received_before_drain_includes_all_queued_blocks() {
    let temp = Temp::new();
    let (_rt, reader) = queued(CaptureChannels::MonoLeft);
    let mut rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    let receipt = result(&mut rec).unwrap();
    assert_eq!(receipt.frames, 301);
    assert_eq!(receipt.terminal.frames_captured, SourceFrame(301));
}
#[test]
fn recording_zero_frames_creates_no_wav_and_recovery_reports_empty() {
    let temp = Temp::new();
    let (mut rt, reader, _) = capture_pair(spec(CaptureChannels::Stereo), 2).unwrap();
    finish(&mut rt, 0, CaptureEndReason::UserStop);
    let mut rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    assert!(result(&mut rec).unwrap_err().contains("vide"));
    assert!(!temp.0.join("take/recording.wav").exists());
    assert!(recover(&temp.0.join("take")).is_err());
}
#[test]
fn recording_pool_saturation_finalizes_exact_prefix_and_reason() {
    let temp = Temp::new();
    let (mut rt, reader, _) = capture_pair(spec(CaptureChannels::Stereo), 2).unwrap();
    feed(&mut rt, 0, 16);
    feed(&mut rt, 16, 16);
    feed(&mut rt, 32, 16);
    let mut rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    let receipt = result(&mut rec).unwrap();
    assert_eq!(receipt.frames, 32);
    assert_eq!(receipt.terminal.reason, CaptureEndReason::PoolExhausted);
    assert_eq!(receipt.terminal.first_missing, Some(EngineFrame(1032)));
    assert_eq!(receipt.terminal.lost_frames, Some(16));
}
#[test]
fn recording_stop_and_drop_never_join_or_discard_prefix() {
    let temp = Temp::new();
    let (mut rt, reader, control) = capture_pair(spec(CaptureChannels::Stereo), 8).unwrap();
    feed(&mut rt, 0, 64);
    let rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while rec.status().durable < 64 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let progress = rec.progress.clone();
    let start = Instant::now();
    drop(rec);
    assert!(start.elapsed() < Duration::from_millis(100));
    rt.process(
        AudioInput {
            left: &[],
            right: &[],
        },
        EngineFrame(1064),
        TransportPosition(-64),
        None,
    );
    assert!(control.ended());
    while !progress.finished.load(Ordering::Acquire) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    // Wait for header finalization independently of a detached worker's handle.
    loop {
        if hound::WavReader::open(temp.0.join("take/recording.wav"))
            .is_ok_and(|r| r.duration() == 64)
        {
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(recover(&temp.0.join("take")).unwrap().frames, 64);
}
#[test]
fn recording_fault_injection_each_sync_stage_never_overstates_durable_progress() {
    use writer::Stage::*;
    for stage in [
        HeaderSynced,
        PcmWritten,
        PcmSynced,
        JournalWritten,
        JournalSynced,
        TerminalSynced,
        WavFinalized,
        WavSynced,
        DirectorySynced,
    ] {
        let temp = Temp::new();
        let (_rt, reader) = queued(CaptureChannels::Stereo);
        let progress = Progress::default();
        assert!(
            writer::run(temp.0.join("take"), reader, &progress, Some(stage))
                .unwrap_err()
                .contains("injectée")
        );
        let durable = progress.durable.load(Ordering::Acquire);
        if matches!(
            stage,
            HeaderSynced | PcmWritten | PcmSynced | JournalWritten | JournalSynced
        ) {
            assert_eq!(durable, 0);
        } else {
            assert_eq!(durable, 301);
        }
        let before_pcm = fs::read(temp.0.join("take/capture.pcm")).unwrap();
        let before_journal = fs::read(temp.0.join("take/capture.journal")).unwrap();
        if matches!(stage, HeaderSynced | PcmWritten | PcmSynced) {
            assert!(recover(&temp.0.join("take")).is_err());
        } else {
            let receipt = recover(&temp.0.join("take")).unwrap();
            assert!(receipt.frames >= durable);
        }
        assert_eq!(
            fs::read(temp.0.join("take/capture.pcm")).unwrap(),
            before_pcm
        );
        assert_eq!(
            fs::read(temp.0.join("take/capture.journal")).unwrap(),
            before_journal
        );
    }
}
fn completed(temp: &Temp) -> RecordingReceipt {
    let (_rt, reader) = queued(CaptureChannels::Stereo);
    let mut rec = Recording::spawn(temp.0.join("take"), reader).unwrap();
    result(&mut rec).unwrap()
}
#[test]
fn recovery_truncated_record_checksum_pcm_and_terminal_stop_at_exact_prefix() {
    for corrupt in 0..4 {
        let temp = Temp::new();
        let receipt = completed(&temp);
        let journal = temp.0.join("take/capture.journal");
        let pcm = temp.0.join("take/capture.pcm");
        match corrupt {
            0 => fs::OpenOptions::new()
                .write(true)
                .open(&journal)
                .unwrap()
                .set_len(spool::HEADER_BYTES + spool::CHUNK_BYTES + 10)
                .unwrap(),
            1 => {
                let mut bytes = fs::read(&journal).unwrap();
                bytes[(spool::HEADER_BYTES + spool::CHUNK_BYTES + 18) as usize] ^= 0x1;
                fs::write(&journal, bytes).unwrap();
            }
            2 => {
                let mut file = fs::OpenOptions::new().write(true).open(&pcm).unwrap();
                file.seek(SeekFrom::Start(31 * 8)).unwrap();
                file.write_all(&f32::NAN.to_le_bytes()).unwrap();
            }
            _ => fs::OpenOptions::new()
                .write(true)
                .open(&pcm)
                .unwrap()
                .set_len(31 * 8 + 1)
                .unwrap(),
        }
        let before_journal = fs::read(&journal).unwrap();
        let before_pcm = fs::read(&pcm).unwrap();
        let recovery = recover(&receipt.spool).unwrap();
        assert_eq!(recovery.frames, 31);
        assert_ne!(recovery.wav, receipt.wav);
        assert_eq!(recovery.terminal.reason, CaptureEndReason::WriterIo);
        assert_eq!(fs::read(journal).unwrap(), before_journal);
        assert_eq!(fs::read(pcm).unwrap(), before_pcm);
        assert!(receipt.wav.exists());
    }
}
#[test]
fn recovery_uncommitted_pcm_tail_never_enters_wav_and_repeated_recovery_is_independent() {
    let temp = Temp::new();
    let receipt = completed(&temp);
    let pcm = temp.0.join("take/capture.pcm");
    fs::OpenOptions::new()
        .append(true)
        .open(&pcm)
        .unwrap()
        .write_all(&[0xFE; 101])
        .unwrap();
    let first = recover(&receipt.spool).unwrap();
    let second = recover(&receipt.spool).unwrap();
    assert_eq!(first.frames, 301);
    assert_ne!(first.wav, second.wav);
    assert_eq!(fs::metadata(pcm).unwrap().len(), 301 * 8 + 101);
}
#[test]
fn recovery_invalid_header_and_symlink_parents_are_refused() {
    let temp = Temp::new();
    let receipt = completed(&temp);
    let path = temp.0.join("take/capture.journal");
    let mut bytes = fs::read(&path).unwrap();
    bytes[12] ^= 1;
    fs::write(&path, bytes).unwrap();
    assert!(recover(&receipt.spool).is_err());
    std::os::unix::fs::symlink(temp.0.join("take"), temp.0.join("alias")).unwrap();
    assert!(recover(&temp.0.join("alias")).is_err());
}

#[test]
fn guarded_audio_recording_rejects_missing_and_replaced_roots_without_creating_parents() {
    use studio_project_store::ProjectLease;
    let temp = Temp::new();
    let path = temp.0.join("session");
    let moved = temp.0.join("moved");
    let lease = ProjectLease::acquire(&path, true, None).unwrap();
    let take = || {
        let held = lease.clone();
        let destination = SpoolDestination::in_project(path.join("recordings/take"), move |root| {
            held.verify_directory(root).map_err(|e| e.to_string())
        });
        let (_rt, reader) = queued(CaptureChannels::Stereo);
        result(&mut Recording::spawn(destination, reader).unwrap())
    };
    fs::rename(&path, &moved).unwrap();
    assert!(take().unwrap_err().contains("Dossier projet indisponible"));
    assert!(!path.exists());
    let _other = ProjectLease::acquire(&path, true, None).unwrap();
    assert!(take().unwrap_err().contains("Dossier projet remplacé"));
    assert!(!path.join("recordings").exists());
    assert!(!moved.join("recordings").exists());
    fs::rename(&path, temp.0.join("other")).unwrap();
    fs::rename(&moved, &path).unwrap();
    let receipt = take().unwrap();
    assert_eq!(receipt.frames, 301);
    assert_eq!(receipt.wav, path.join("recordings/take/recording.wav"));
}

#[test]
fn guarded_audio_recording_stays_anchored_when_project_moves_after_validation() {
    use studio_project_store::ProjectLease;
    let temp = Temp::new();
    let path = temp.0.join("session");
    let moved = temp.0.join("moved");
    let lease = ProjectLease::acquire(&path, true, None).unwrap();
    let original = path.clone();
    let target = moved.clone();
    let destination = SpoolDestination::in_project(path.join("recordings/take"), move |root| {
        lease.verify_directory(root).map_err(|e| e.to_string())?;
        // Move at the exact boundary between validation and child creation.
        fs::rename(&original, &target).unwrap();
        fs::create_dir(&original).unwrap();
        Ok(())
    });
    let (_rt, reader) = queued(CaptureChannels::Stereo);
    let mut recording = Recording::spawn(destination, reader).unwrap();
    assert!(
        result(&mut recording)
            .unwrap_err()
            .contains("Dossier projet remplacé")
    );
    assert!(!path.join("recordings").exists());
    assert!(moved.join("recordings/take/recording.wav").is_file());
    assert!(ProjectLease::acquire(&moved, false, None).is_ok());
}

#[test]
fn recording_nested_new_parents_are_created_and_existing_take_is_preserved() {
    let temp = Temp::new();
    let (_rt, reader) = queued(CaptureChannels::Stereo);
    let path = temp.0.join("new-project/recordings/take-1");
    let mut recording = Recording::spawn(path.clone(), reader).unwrap();
    let receipt = result(&mut recording).unwrap();
    assert_eq!(receipt.spool, path);
    let original = fs::read(&receipt.wav).unwrap();
    let (_rt, reader) = queued(CaptureChannels::Stereo);
    let mut second = Recording::spawn(path.clone(), reader).unwrap();
    assert!(result(&mut second).is_err());
    assert_eq!(fs::read(receipt.wav).unwrap(), original);
    std::os::unix::fs::symlink(temp.0.join("new-project"), temp.0.join("alias")).unwrap();
    let (_rt, reader) = queued(CaptureChannels::Stereo);
    let mut linked = Recording::spawn(temp.0.join("alias/recordings/take-2"), reader).unwrap();
    assert!(result(&mut linked).is_err());
    assert!(!temp.0.join("new-project/recordings/take-2").exists());
}
#[test]
fn recovery_every_journal_cut_preserves_complete_prefix_and_original_bytes() {
    let temp = Temp::new();
    let receipt = completed(&temp);
    let journal = fs::read(receipt.spool.join("capture.journal")).unwrap();
    let pcm = fs::read(receipt.spool.join("capture.pcm")).unwrap();
    for cut in 0..=journal.len() {
        let directory = temp.0.join(format!("cut-{cut}"));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("capture.journal"), &journal[..cut]).unwrap();
        fs::write(directory.join("capture.pcm"), &pcm).unwrap();
        let expected = if cut < 296 {
            0
        } else if cut < 464 {
            31
        } else if cut < 632 {
            288
        } else {
            301
        };
        let recovered = recover(&directory);
        if expected == 0 {
            assert!(recovered.is_err(), "cut={cut}");
        } else {
            assert_eq!(recovered.unwrap().frames, expected, "cut={cut}");
        }
        assert_eq!(
            fs::read(directory.join("capture.journal")).unwrap(),
            &journal[..cut]
        );
        assert_eq!(fs::read(directory.join("capture.pcm")).unwrap(), pcm);
    }
}
#[test]
fn recovery_checks_valid_checksum_but_invalid_record_dimensions_and_sequences() {
    use sha2::{Digest, Sha256};
    let temp = Temp::new();
    let receipt = completed(&temp);
    let original = fs::read(receipt.spool.join("capture.journal")).unwrap();
    let pcm = fs::read(receipt.spool.join("capture.pcm")).unwrap();
    for case in 0..5 {
        let directory = temp.0.join(format!("malformed-{case}"));
        fs::create_dir(&directory).unwrap();
        let mut bytes = original.clone();
        let record = (spool::HEADER_BYTES + spool::CHUNK_BYTES) as usize;
        match case {
            0 => bytes[record + 8..record + 12].copy_from_slice(&u32::MAX.to_le_bytes()),
            1 => bytes[record + 16 + 40..record + 16 + 44].copy_from_slice(&u32::MAX.to_le_bytes()),
            2 => bytes[record + 16..record + 24].copy_from_slice(&999_u64.to_le_bytes()),
            3 => bytes[record + 16 + 16..record + 16 + 24].copy_from_slice(&999_u64.to_le_bytes()),
            _ => bytes[record + 16 + 32..record + 16 + 36].copy_from_slice(&2_u32.to_le_bytes()),
        }
        let checksum = Sha256::digest(&bytes[record..record + 136]);
        bytes[record + 136..record + 168].copy_from_slice(&checksum);
        fs::write(directory.join("capture.journal"), &bytes).unwrap();
        fs::write(directory.join("capture.pcm"), &pcm).unwrap();
        if case == 4 {
            assert!(recover(&directory).unwrap_err().contains("non supporté"));
        } else {
            assert_eq!(recover(&directory).unwrap().frames, 31);
        }
        assert_eq!(fs::read(directory.join("capture.journal")).unwrap(), bytes);
    }
}
