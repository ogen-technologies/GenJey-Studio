//! Assembled tests: real engine preview, RT queues, recording worker and disk recovery.
use super::*;
use crate::{tests::Temp, writer};
use sha2::{Digest, Sha256};
use std::{
    fs,
    time::{Duration, Instant},
};
use studio_audio_engine::{
    AudioEngine, CaptureControl, CaptureReader, CaptureRt, PreparedTrack, RenderPlan, capture_pair,
};
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureId, CaptureLoop, EngineEpoch, EngineFrame,
    InputMonitorRoute, ProjectRevision, TransportPosition,
};

struct Endpoint {
    engine: AudioEngine,
    rt: CaptureRt,
    control: CaptureControl,
    device: u32,
}
fn endpoint(
    channels: CaptureChannels,
    length: i64,
    start: i64,
    pool: usize,
) -> (Endpoint, CaptureReader) {
    let spec = CaptureSpec {
        id: CaptureId(91),
        epoch: EngineEpoch(2),
        sample_rate: 48000,
        track: 5,
        channels,
        loop_range: Some(CaptureLoop {
            start: TransportPosition(100),
            end: TransportPosition(100 + length),
        }),
    };
    let (rt, reader, control) = capture_pair(spec, pool).unwrap();
    let plan = RenderPlan::new(ProjectRevision(1), spec.epoch, spec.sample_rate, vec![])
        .unwrap()
        .with_tracks(vec![PreparedTrack {
            track_id: spec.track,
            accepts_audio_input: true,
            gain: 0.5,
            pan: 0.,
            muted: false,
            effects: vec![],
        }])
        .unwrap();
    let mut engine = AudioEngine::new(plan);
    engine.set_loop(Some((100, 100 + length)));
    engine.seek(TransportPosition(start));
    engine.play(true);
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: spec.track,
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    (
        Endpoint {
            engine,
            rt,
            control,
            device: u32::MAX - 12,
        },
        reader,
    )
}
impl Endpoint {
    /// All preparation/waits are non-RT test control; this is not a hardware deadline test.
    fn feed(&mut self, count: usize) -> Vec<f32> {
        let before = self.engine.engine_frame();
        let map = self
            .engine
            .capture_timeline(count as u32, self.rt.next_pass())
            .unwrap();
        let left: Vec<_> = (0..count)
            .map(|n| ((before.0 + n as u64) as f32 * 0.07).sin() * 0.3)
            .collect();
        let right: Vec<_> = left.iter().map(|sample| sample * -0.5).collect();
        let input = AudioInput {
            left: &left,
            right: &right,
        };
        self.rt
            .process_timeline(input, before, Some(self.device), map);
        let mut out_left = vec![0.; count];
        let mut out_right = vec![0.; count];
        self.engine
            .process_input_current(&mut out_left, &mut out_right, Some(input));
        assert_eq!(
            self.engine.engine_frame().0,
            before.0 + count as u64,
            "render the whole callback exactly once, including a capture prefix"
        );
        for n in 0..count {
            assert_eq!(out_left[n], left[n] * 0.5);
            assert_eq!(out_right[n], right[n] * 0.5);
        }
        let range = self.rt.spec().loop_range.unwrap();
        assert_eq!(
            self.engine.position().0,
            range.start.0
                + (map.start().0 - range.start.0 + count as i64) % (range.end.0 - range.start.0)
        );
        self.device = self.device.wrapping_add(count as u32);
        (0..map.frames() as usize)
            .flat_map(|n| match self.rt.spec().channels {
                CaptureChannels::MonoLeft => vec![left[n]],
                CaptureChannels::MonoRight => vec![right[n]],
                CaptureChannels::Stereo => vec![left[n], right[n]],
            })
            .collect()
    }
    fn service_stop(&mut self) {
        if self.control.ended() {
            return;
        }
        let map = self
            .engine
            .capture_timeline(0, self.rt.next_pass())
            .unwrap();
        self.rt.process_timeline(
            AudioInput {
                left: &[],
                right: &[],
            },
            self.engine.engine_frame(),
            Some(self.device),
            map,
        );
    }
    fn stop(&mut self, reason: CaptureEndReason) {
        self.control.request_stop(reason);
        self.service_stop();
        assert!(self.control.ended());
    }
}
fn wait_durable(recording: &Recording, frames: u64) {
    let until = Instant::now() + Duration::from_secs(5);
    while recording.status().durable < frames {
        assert!(
            Instant::now() < until,
            "writer did not acknowledge {frames} frames"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn wait_result(recording: &mut Recording) -> Result<RecordingReceipt, String> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = recording.try_result() {
            return result;
        }
        assert!(Instant::now() < until, "writer did not terminate");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn read_samples(path: &Path) -> Vec<f32> {
    hound::WavReader::open(path)
        .unwrap()
        .samples::<f32>()
        .map(Result::unwrap)
        .collect()
}
fn source_bytes(path: &Path) -> (Vec<u8>, Vec<u8>) {
    (
        fs::read(path.join("capture.journal")).unwrap(),
        fs::read(path.join("capture.pcm")).unwrap(),
    )
}
fn assert_recovery(receipt: &RecordingReceipt, expected: &[f32]) {
    let before = source_bytes(&receipt.spool);
    let wav = fs::read(&receipt.wav).unwrap();
    let first = recover(&receipt.spool).unwrap();
    let second = recover(&receipt.spool).unwrap();
    assert_eq!(first.spec, receipt.spec);
    assert_eq!(first.frames, receipt.frames);
    assert_eq!(first.durable_frames, receipt.frames);
    assert_eq!(first.passes, receipt.passes);
    assert_eq!(first.terminal, receipt.terminal);
    assert_eq!(read_samples(&first.wav), expected);
    assert_eq!(read_samples(&second.wav), expected);
    assert_eq!(
        Sha256::digest(fs::read(&first.wav).unwrap()),
        Sha256::digest(&wav)
    );
    assert_ne!(first.wav, second.wav);
    assert_ne!(first.wav, receipt.wav);
    assert_eq!(source_bytes(&receipt.spool), before);
    assert_eq!(fs::read(&receipt.wav).unwrap(), wav);
}
fn pass(pass: u8, offset: u64, length: u64, destination: u64) -> RecordingPass {
    RecordingPass {
        pass,
        source_offset: SourceFrame(offset),
        source_length: SourceFrame(length),
        destination_start: SourceFrame(destination),
    }
}

#[test]
fn recording_loop_live_writer_all_layouts_preserves_partial_full_takes_and_raw_audio() {
    for channels in [
        CaptureChannels::MonoLeft,
        CaptureChannels::MonoRight,
        CaptureChannels::Stereo,
    ] {
        let temp = Temp::new();
        let (mut endpoint, reader) = endpoint(channels, 1000, 500, 2);
        let mut recording = Recording::spawn(temp.0.join("take"), reader).unwrap();
        let mut raw = Vec::new();
        let mut frames = 0;
        for count in [409, 409, 409, 409, 214] {
            raw.extend(endpoint.feed(count));
            frames += count as u64;
            wait_durable(&recording, frames);
            let status = recording.status();
            assert_eq!(
                (status.captured, status.written, status.durable),
                (frames, frames, frames)
            );
        }
        recording.request_stop(CaptureEndReason::UserStop);
        endpoint.service_stop();
        let receipt = wait_result(&mut recording).unwrap();
        assert_eq!(receipt.frames, 1850);
        assert_eq!(receipt.first_transport, 500);
        assert_eq!(
            receipt.passes,
            vec![
                pass(0, 0, 600, 400),
                pass(1, 600, 1000, 0),
                pass(2, 1600, 250, 0)
            ]
        );
        assert_eq!(receipt.terminal.reason, CaptureEndReason::UserStop);
        assert_eq!(receipt.terminal.last_sequence, 5);
        assert_eq!(read_samples(&receipt.wav), raw);
        assert_recovery(&receipt, &raw);
        let source = fs::read(&receipt.wav).unwrap();
        let media = studio_project_store::DirectoryRepository::new()
            .publish_recorded_wav(&temp.0.join("project"), &receipt.wav)
            .unwrap();
        assert_eq!(media.frames(), SourceFrame(1850));
        assert_eq!(media.hash(), format!("{:x}", Sha256::digest(&source)));
        assert_eq!(
            fs::read(temp.0.join("project").join(media.relative_path())).unwrap(),
            source
        );
        assert_eq!(fs::read(&receipt.wav).unwrap(), source);
    }
}

#[test]
fn recording_loop_partial_only_keeps_its_destination_without_padding() {
    let temp = Temp::new();
    let (mut endpoint, reader) = endpoint(CaptureChannels::Stereo, 1000, 500, 2);
    let raw = endpoint.feed(75);
    endpoint.stop(CaptureEndReason::UserStop);
    let mut recording = Recording::spawn(temp.0.join("partial"), reader).unwrap();
    let receipt = wait_result(&mut recording).unwrap();
    assert_eq!(receipt.passes, vec![pass(0, 0, 75, 400)]);
    assert_eq!(receipt.frames, 75);
    assert_eq!(hound::WavReader::open(&receipt.wav).unwrap().duration(), 75);
    assert_recovery(&receipt, &raw);
}

#[test]
fn recording_loop_pass_limit_and_terminal_before_drain_use_only_the_capture_prefix() {
    for (length, start, sizes, total) in [
        (1, 100, vec![4096], 64),
        (4, 102, vec![252, 4096], 254),
        (256, 300, vec![4096; 4], 16184),
    ] {
        for channels in [
            CaptureChannels::MonoLeft,
            CaptureChannels::MonoRight,
            CaptureChannels::Stereo,
        ] {
            let temp = Temp::new();
            let (mut endpoint, reader) = endpoint(channels, length, start, 8);
            let mut raw = Vec::new();
            for count in &sizes {
                raw.extend(endpoint.feed(*count));
            }
            assert!(endpoint.control.ended());
            assert_eq!(endpoint.rt.next_pass(), 64);
            assert_eq!(
                endpoint.engine.engine_frame().0,
                sizes.iter().sum::<usize>() as u64
            );
            let mut recording = Recording::spawn(temp.0.join("limited"), reader).unwrap();
            let receipt = wait_result(&mut recording).unwrap();
            assert_eq!(receipt.frames, total);
            assert_eq!(receipt.passes.len(), 64);
            assert_eq!(receipt.terminal.reason, CaptureEndReason::PassLimit);
            assert_eq!(receipt.terminal.engine_end, EngineFrame(total));
            assert_eq!(receipt.terminal.transport_end, TransportPosition(100));
            assert_eq!(
                (receipt.terminal.first_missing, receipt.terminal.lost_frames),
                (None, None)
            );
            let first_len = (100 + length - start) as u64;
            assert_eq!(
                receipt.passes[0],
                pass(0, 0, first_len, (start - 100) as u64)
            );
            for n in 1..64 {
                assert_eq!(
                    receipt.passes[n],
                    pass(
                        n as u8,
                        first_len + (n - 1) as u64 * length as u64,
                        length as u64,
                        0
                    )
                );
            }
            assert_recovery(&receipt, &raw);
        }
    }
}

#[test]
fn recording_loop_writer_faults_at_every_sync_stage_preserve_durable_take_prefix() {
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
        let (mut endpoint, reader) = endpoint(CaptureChannels::Stereo, 256, 300, 8);
        let mut raw = Vec::new();
        for count in [128, 2000, 17] {
            raw.extend(endpoint.feed(count));
        }
        endpoint.stop(CaptureEndReason::UserStop);
        let progress = Progress::default();
        let directory = temp.0.join("fault");
        let error = writer::run(directory.clone(), reader, &progress, Some(stage)).unwrap_err();
        assert!(error.contains("injectée"));
        assert!(endpoint.control.ended());
        let durable = progress.durable.load(Ordering::Acquire);
        let early = matches!(
            stage,
            HeaderSynced | PcmWritten | PcmSynced | JournalWritten | JournalSynced
        );
        assert_eq!(durable, if early { 0 } else { 2145 });
        let before = source_bytes(&directory);
        let recovery = recover(&directory);
        if matches!(stage, HeaderSynced | PcmWritten | PcmSynced) {
            assert!(recovery.is_err());
        } else {
            let receipt = recovery.unwrap();
            // JournalWritten/JournalSynced now cover the whole prepared lot.
            let frames = progress.written.load(Ordering::Acquire);
            assert_eq!(receipt.frames, frames);
            assert!(receipt.durable_frames >= durable);
            let mut expected = vec![pass(0, 0, 56, 200)];
            let mut source_offset = 56;
            let mut pass_index = 1;
            while source_offset < frames {
                let length = (frames - source_offset).min(256);
                expected.push(pass(pass_index, source_offset, length, 0));
                source_offset += length;
                pass_index += 1;
            }
            if early {
                assert_eq!(receipt.terminal.reason, CaptureEndReason::WriterIo);
                assert_eq!(receipt.terminal.first_missing, Some(EngineFrame(frames)));
            } else {
                assert_eq!(receipt.terminal.reason, CaptureEndReason::UserStop);
            }
            assert_eq!(receipt.passes, expected);
            assert_eq!(read_samples(&receipt.wav), raw[..frames as usize * 2]);
        }
        assert_eq!(source_bytes(&directory), before);
    }
}

#[test]
fn recording_loop_pool_two_saturation_keeps_takes_and_exact_missing_range() {
    let temp = Temp::new();
    let (mut endpoint, reader) = endpoint(CaptureChannels::Stereo, 256, 300, 2);
    let mut raw = endpoint.feed(128);
    raw.extend(endpoint.feed(128));
    endpoint.feed(128);
    assert!(endpoint.control.ended());
    assert_eq!(endpoint.engine.engine_frame(), EngineFrame(384));
    let mut recording = Recording::spawn(temp.0.join("saturated"), reader).unwrap();
    let receipt = wait_result(&mut recording).unwrap();
    assert_eq!(receipt.frames, 256);
    assert_eq!(
        receipt.passes,
        vec![pass(0, 0, 56, 200), pass(1, 56, 200, 0)]
    );
    assert_eq!(receipt.terminal.reason, CaptureEndReason::PoolExhausted);
    assert_eq!(receipt.terminal.first_missing, Some(EngineFrame(256)));
    assert_eq!(receipt.terminal.lost_frames, Some(128));
    assert_recovery(&receipt, &raw);
}

#[test]
fn recording_loop_changed_invalid_map_and_observed_gap_preserve_only_valid_passes() {
    for case in 0..3 {
        let temp = Temp::new();
        let (mut endpoint, reader) = endpoint(CaptureChannels::Stereo, 256, 300, 2);
        let raw = endpoint.feed(128);
        let expected_reason = match case {
            0 => CaptureEndReason::LoopChanged,
            1 => CaptureEndReason::InvalidTimeline,
            _ => CaptureEndReason::DeviceDiscontinuity,
        };
        if case == 0 {
            endpoint.stop(expected_reason);
        } else {
            let range = endpoint.engine.loop_range().unwrap();
            let range = if case == 1 {
                CaptureLoop {
                    end: TransportPosition(range.end.0 + 1),
                    ..range
                }
            } else {
                range
            };
            let map = studio_realtime_contracts::CaptureTimeline::for_block(
                endpoint.engine.position(),
                Some(range),
                16,
                endpoint.rt.next_pass(),
            )
            .unwrap();
            let engine =
                EngineFrame(endpoint.engine.engine_frame().0 + if case == 2 { 7 } else { 0 });
            endpoint.rt.process_timeline(
                AudioInput {
                    left: &[0.25; 16],
                    right: &[-0.5; 16],
                },
                engine,
                Some(endpoint.device),
                map,
            );
        }
        assert!(endpoint.control.ended());
        let mut recording = Recording::spawn(temp.0.join("stopped"), reader).unwrap();
        let receipt = wait_result(&mut recording).unwrap();
        assert_eq!(receipt.frames, 128);
        assert_eq!(
            receipt.passes,
            vec![pass(0, 0, 56, 200), pass(1, 56, 72, 0)]
        );
        assert_eq!(receipt.terminal.reason, expected_reason);
        if case == 2 {
            assert_eq!(receipt.terminal.engine_end, EngineFrame(135));
            assert_eq!(receipt.terminal.first_missing, Some(EngineFrame(128)));
            assert_eq!(receipt.terminal.lost_frames, Some(7));
        }
        assert_recovery(&receipt, &raw);
    }
}

#[test]
fn recording_loop_writer_io_failure_during_live_capture_requests_stop_and_keeps_verified_map() {
    let temp = Temp::new();
    let (mut endpoint, reader) = endpoint(CaptureChannels::Stereo, 256, 300, 2);
    let progress = Arc::new(Progress::default());
    let worker_progress = progress.clone();
    let directory = temp.0.join("live-error");
    let worker_directory = directory.clone();
    let worker = std::thread::spawn(move || {
        writer::run(
            worker_directory,
            reader,
            &worker_progress,
            Some(writer::Stage::JournalSynced),
        )
    });
    let raw = endpoint.feed(128);
    let until = Instant::now() + Duration::from_secs(5);
    while !endpoint.control.ended() {
        assert!(
            Instant::now() < until,
            "writer failure did not stop the RT endpoint"
        );
        endpoint.service_stop();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(worker.join().unwrap().unwrap_err().contains("injectée"));
    assert_eq!(progress.durable.load(Ordering::Acquire), 0);
    let before = source_bytes(&directory);
    let receipt = recover(&directory).unwrap();
    assert_eq!(receipt.frames, 128);
    assert_eq!(
        receipt.passes,
        vec![pass(0, 0, 56, 200), pass(1, 56, 72, 0)]
    );
    assert_eq!(receipt.terminal.reason, CaptureEndReason::WriterIo);
    assert_eq!(read_samples(&receipt.wav), raw);
    assert_eq!(source_bytes(&directory), before);
}

#[test]
fn recording_loop_drop_never_joins_and_writer_finishes_original_partial_takes() {
    let temp = Temp::new();
    let (mut endpoint, reader) = endpoint(CaptureChannels::Stereo, 256, 300, 2);
    let recording = Recording::spawn(temp.0.join("dropped"), reader).unwrap();
    let raw = endpoint.feed(128);
    wait_durable(&recording, 128);
    let progress = recording.progress.clone();
    let until = Instant::now() + Duration::from_secs(5);
    let start = Instant::now();
    drop(recording);
    assert!(start.elapsed() < Duration::from_millis(100));
    endpoint.service_stop();
    assert!(endpoint.control.ended());
    while !progress.finished.load(Ordering::Acquire) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let receipt = recover(&temp.0.join("dropped")).unwrap();
    assert_eq!(receipt.terminal.reason, CaptureEndReason::Cancelled);
    assert_eq!(
        receipt.passes,
        vec![pass(0, 0, 56, 200), pass(1, 56, 72, 0)]
    );
    assert_eq!(read_samples(&receipt.wav), raw);
}
