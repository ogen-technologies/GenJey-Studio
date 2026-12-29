//! Group-commit disk tests. The injected clock makes batch boundaries independent
//! of host fsync speed; these are functional proofs, never hardware benchmarks.
use super::*;
use crate::{
    tests::Temp,
    writer::{self, Observer, Stage},
};
use std::{
    cell::Cell,
    fs,
    time::{Duration, Instant},
};
use studio_audio_engine::{CaptureRt, capture_pair};
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureId, EngineEpoch, EngineFrame, MAX_BLOCK_FRAMES,
    TransportPosition,
};

struct Observe<'a> {
    origin: Instant,
    elapsed: &'a Cell<Duration>,
    step: Duration,
    action: &'a mut dyn FnMut(Stage) -> Result<(), String>,
}
impl Observer for Observe<'_> {
    fn checkpoint(&mut self, stage: Stage) -> Result<(), String> {
        (self.action)(stage)
    }
    fn now(&self) -> Instant {
        let elapsed = self.elapsed.get();
        self.elapsed.set(elapsed + self.step);
        self.origin + elapsed
    }
}
fn spec() -> CaptureSpec {
    CaptureSpec {
        id: CaptureId(240),
        epoch: EngineEpoch(24),
        sample_rate: 44100,
        track: 7,
        channels: CaptureChannels::Stereo,
        loop_range: None,
    }
}
fn feed(rt: &mut CaptureRt, offset: u64, frames: usize) {
    let left = vec![0.25; frames];
    let right = vec![-0.5; frames];
    rt.process(
        AudioInput {
            left: &left,
            right: &right,
        },
        EngineFrame(1000 + offset),
        TransportPosition(-100 + offset as i64),
        Some(offset as u32),
    );
}
fn finish(rt: &mut CaptureRt, frames: u64) {
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(1000 + frames),
        TransportPosition(-100 + frames as i64),
        None,
        None,
    );
}
fn observer<'a>(
    elapsed: &'a Cell<Duration>,
    action: &'a mut dyn FnMut(Stage) -> Result<(), String>,
) -> Observe<'a> {
    Observe {
        origin: Instant::now(),
        elapsed,
        step: Duration::ZERO,
        action,
    }
}
fn assert_audio(receipt: &RecordingReceipt, frames: u64) {
    let mut wav = hound::WavReader::open(&receipt.wav).unwrap();
    assert_eq!(wav.spec().sample_rate, 44100);
    assert_eq!(wav.duration(), frames as u32);
    for (index, sample) in wav.samples::<f32>().enumerate() {
        assert_eq!(sample.unwrap(), if index % 2 == 0 { 0.25 } else { -0.5 });
    }
}

#[test]
fn group_commit_33_blocks_uses_three_pcm_and_journal_syncs_with_partial_terminal_batch() {
    let temp = Temp::new();
    let path = temp.0.join("take");
    let (mut rt, reader, _) = capture_pair(spec(), 64).unwrap();
    for n in 0..33 {
        feed(&mut rt, n * 13, 13);
    }
    // Terminal is already queued while none of the audio has been drained.
    finish(&mut rt, 33 * 13);
    let progress = Progress::default();
    let elapsed = Cell::new(Duration::ZERO);
    let mut pcm_syncs = 0;
    let mut journal_syncs = 0;
    let mut sizes = Vec::new();
    let mut action = |stage| {
        if stage == Stage::BeforePcmSync {
            sizes.push(progress.written.load(Ordering::Acquire));
        }
        if stage == Stage::PcmSynced {
            pcm_syncs += 1;
        }
        if stage == Stage::JournalSynced {
            journal_syncs += 1;
        }
        Ok(())
    };
    let receipt = writer::run_observed(
        path.clone(),
        reader,
        &progress,
        &mut observer(&elapsed, &mut action),
    )
    .unwrap();
    assert_eq!(sizes, [16 * 13, 32 * 13, 33 * 13]);
    assert_eq!((pcm_syncs, journal_syncs), (3, 3));
    assert_eq!(progress.committed_batches.load(Ordering::Acquire), 3);
    assert_eq!(progress.durable.load(Ordering::Acquire), 429);
    assert_audio(&receipt, 429);
    assert_eq!(recover(&path).unwrap().frames, 429);
}

#[test]
fn group_commit_maximum_pcm_batch_is_512_kib_without_retaining_audio_blocks() {
    let temp = Temp::new();
    let path = temp.0.join("take");
    let (mut rt, reader, _) = capture_pair(spec(), 32).unwrap();
    for n in 0..17 {
        feed(&mut rt, n * MAX_BLOCK_FRAMES as u64, MAX_BLOCK_FRAMES);
    }
    finish(&mut rt, 17 * MAX_BLOCK_FRAMES as u64);
    let progress = Progress::default();
    let elapsed = Cell::new(Duration::ZERO);
    let mut pcm_sizes = Vec::new();
    let mut action = |stage| {
        if stage == Stage::BeforePcmSync {
            pcm_sizes.push(fs::metadata(path.join("capture.pcm")).unwrap().len());
        }
        Ok(())
    };
    let receipt = writer::run_observed(
        path.clone(),
        reader,
        &progress,
        &mut observer(&elapsed, &mut action),
    )
    .unwrap();
    assert_eq!(pcm_sizes, [512 * 1024, 17 * 32768]);
    assert_eq!(progress.committed_batches.load(Ordering::Acquire), 2);
    assert_audio(&receipt, 17 * MAX_BLOCK_FRAMES as u64);
}

#[test]
fn group_commit_recycles_pool_before_sync_and_never_acknowledges_unflushed_journal() {
    let temp = Temp::new();
    let path = temp.0.join("take");
    let (mut rt, reader, control) = capture_pair(spec(), 2).unwrap();
    feed(&mut rt, 0, 64);
    let progress = Progress::default();
    let elapsed = Cell::new(Duration::ZERO);
    let mut syncs = 0;
    let mut action = |stage| {
        match stage {
            Stage::PcmWritten if syncs == 0 => elapsed.set(Duration::from_millis(20)),
            Stage::BeforePcmSync => {
                syncs += 1;
                if syncs == 1 {
                    assert_eq!(progress.written.load(Ordering::Acquire), 64);
                    assert_eq!(progress.durable.load(Ordering::Acquire), 0);
                    assert_eq!(
                        fs::metadata(path.join("capture.journal")).unwrap().len(),
                        spool::HEADER_BYTES
                    );
                    // Both slots must be available before the first sync: one
                    // was originally free and the other has just been recycled.
                    feed(&mut rt, 64, 17);
                    feed(&mut rt, 81, 31);
                    assert!(
                        !control.ended(),
                        "writer retained a pool block across fsync"
                    );
                    finish(&mut rt, 112);
                }
            }
            Stage::PcmSynced if syncs == 1 => {
                assert_eq!(
                    fs::metadata(path.join("capture.journal")).unwrap().len(),
                    spool::HEADER_BYTES
                );
                assert_eq!(progress.durable.load(Ordering::Acquire), 0);
            }
            Stage::JournalWritten | Stage::JournalSynced if syncs == 1 => {
                assert_eq!(progress.durable.load(Ordering::Acquire), 0);
                assert_eq!(progress.committed_batches.load(Ordering::Acquire), 0);
            }
            _ => {}
        }
        Ok(())
    };
    let receipt = writer::run_observed(
        path.clone(),
        reader,
        &progress,
        &mut observer(&elapsed, &mut action),
    )
    .unwrap();
    assert_eq!(syncs, 2);
    assert_eq!(receipt.terminal.reason, CaptureEndReason::UserStop);
    assert_audio(&receipt, 112);
}

#[test]
fn group_commit_deadline_checked_inside_continuously_fed_drain() {
    let temp = Temp::new();
    let (mut rt, reader, _) = capture_pair(spec(), 32).unwrap();
    for n in 0..10 {
        feed(&mut rt, n * 8, 8);
    }
    finish(&mut rt, 80);
    let progress = Progress::default();
    let elapsed = Cell::new(Duration::ZERO);
    let mut batch_ends = Vec::new();
    let mut action = |stage| {
        if stage == Stage::PcmWritten {
            elapsed.set(elapsed.get() + Duration::from_millis(10));
        }
        if stage == Stage::BeforePcmSync {
            batch_ends.push(progress.written.load(Ordering::Acquire));
        }
        Ok(())
    };
    let receipt = writer::run_observed(
        temp.0.join("take"),
        reader,
        &progress,
        &mut observer(&elapsed, &mut action),
    )
    .unwrap();
    assert_eq!(batch_ends, [16, 32, 48, 64, 80]);
    assert_audio(&receipt, 80);
}

#[test]
fn group_commit_sparse_queue_waits_for_deadline_instead_of_flushing_on_empty() {
    let temp = Temp::new();
    let (mut rt, reader, _) = capture_pair(spec(), 2).unwrap();
    feed(&mut rt, 0, 64);
    let progress = Progress::default();
    let elapsed = Cell::new(Duration::ZERO);
    let mut syncs = 0;
    let mut action = |stage| {
        if stage == Stage::BeforePcmSync {
            syncs += 1;
            assert!(elapsed.get() >= Duration::from_millis(20));
            assert_eq!(progress.durable.load(Ordering::Acquire), 0);
            finish(&mut rt, 64);
        }
        Ok(())
    };
    let mut observe = observer(&elapsed, &mut action);
    observe.step = Duration::from_millis(2);
    let receipt =
        writer::run_observed(temp.0.join("take"), reader, &progress, &mut observe).unwrap();
    assert_eq!(syncs, 1);
    assert_audio(&receipt, 64);
}

#[test]
fn group_commit_stop_request_flushes_before_terminal_and_before_deadline() {
    let temp = Temp::new();
    let (mut rt, reader, control) = capture_pair(spec(), 2).unwrap();
    feed(&mut rt, 0, 64);
    let progress = Progress::default();
    let elapsed = Cell::new(Duration::ZERO);
    let mut syncs = 0;
    let mut action = |stage| {
        if stage == Stage::PcmWritten {
            assert!(control.request_stop(CaptureEndReason::UserStop));
            assert!(!control.ended());
        }
        if stage == Stage::BeforePcmSync {
            syncs += 1;
            assert_eq!(elapsed.get(), Duration::ZERO);
            assert!(!control.ended());
            // The owner only publishes terminal after the writer has started
            // committing the Stop-requested partial batch.
            rt.process(
                AudioInput {
                    left: &[],
                    right: &[],
                },
                EngineFrame(1064),
                TransportPosition(-36),
                Some(64),
            );
            assert!(control.ended());
        }
        Ok(())
    };
    let receipt = writer::run_observed(
        temp.0.join("take"),
        reader,
        &progress,
        &mut observer(&elapsed, &mut action),
    )
    .unwrap();
    assert_eq!(syncs, 1);
    assert_eq!(receipt.terminal.reason, CaptureEndReason::UserStop);
    assert_audio(&receipt, 64);
}

#[test]
fn group_commit_faults_in_first_and_second_batches_preserve_exact_ack_and_recoverable_prefix() {
    for occurrence in [1, 2] {
        for selected in [
            Stage::PcmWritten,
            Stage::BeforePcmSync,
            Stage::PcmSynced,
            Stage::JournalWritten,
            Stage::JournalSynced,
        ] {
            let temp = Temp::new();
            let path = temp.0.join("take");
            let (mut rt, reader, _) = capture_pair(spec(), 64).unwrap();
            for n in 0..33 {
                feed(&mut rt, n * 7, 7);
            }
            finish(&mut rt, 231);
            let progress = Progress::default();
            let elapsed = Cell::new(Duration::ZERO);
            let mut occurrences = 0;
            let mut action = |stage| {
                // PcmWritten is per block, select the first block in each batch.
                let eligible = stage == selected
                    && (stage != Stage::PcmWritten
                        || progress.written.load(Ordering::Acquire) % (16 * 7) == 7);
                if eligible {
                    occurrences += 1;
                    if occurrences == occurrence {
                        return Err("Faute I/O injectée de lot".into());
                    }
                }
                Ok(())
            };
            assert!(
                writer::run_observed(
                    path.clone(),
                    reader,
                    &progress,
                    &mut observer(&elapsed, &mut action)
                )
                .unwrap_err()
                .contains("injectée")
            );
            let ack = (occurrence - 1) as u64 * 16 * 7;
            assert_eq!(
                progress.durable.load(Ordering::Acquire),
                ack,
                "{selected:?}/{occurrence}"
            );
            assert_eq!(
                progress.committed_batches.load(Ordering::Acquire),
                occurrence as u64 - 1
            );
            let before = (
                fs::read(path.join("capture.pcm")).unwrap(),
                fs::read(path.join("capture.journal")).unwrap(),
            );
            let recoverable = if matches!(selected, Stage::JournalWritten | Stage::JournalSynced) {
                occurrence as u64 * 16 * 7
            } else {
                ack
            };
            if recoverable == 0 {
                assert!(recover(&path).is_err());
            } else {
                let receipt = recover(&path).unwrap();
                assert_audio(&receipt, recoverable);
            }
            assert_eq!(
                before,
                (
                    fs::read(path.join("capture.pcm")).unwrap(),
                    fs::read(path.join("capture.journal")).unwrap()
                )
            );
        }
    }
}

#[test]
fn recording_status_uses_take_rate_and_consistent_progress_order() {
    let temp = Temp::new();
    let (mut rt, reader, _) = capture_pair(spec(), 8).unwrap();
    feed(&mut rt, 0, 31);
    finish(&mut rt, 31);
    let mut recording = Recording::spawn(temp.0.join("take"), reader).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = recording.status();
        assert_eq!(status.sample_rate, 44100);
        assert!(status.captured >= status.written && status.written >= status.durable);
        if let Some(receipt) = recording.try_result() {
            assert_eq!(receipt.unwrap().frames, 31);
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let status = recording.status();
    assert!(status.finished);
    assert_eq!(
        (
            status.captured,
            status.written,
            status.durable,
            status.committed_batches
        ),
        (31, 31, 31, 1)
    );
}
