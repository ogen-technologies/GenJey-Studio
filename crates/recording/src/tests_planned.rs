//! Planned writer uses real RT queues/files; scheduling itself belongs to the RT lot.
use super::*;
use crate::{intent_store, tests::Temp, writer};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};
use studio_audio_engine::{CaptureReader, CaptureRt, capture_pair};
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureId, CaptureLoop, CaptureTimeline, EngineEpoch, EngineFrame,
    MetronomeProgram, PreparedRecording, ProjectRevision, PunchMask, RecordingLeadIn,
    TransportPosition,
};
fn intent(looped: bool, lead: RecordingLeadIn) -> RecordingIntent {
    let spec = CaptureSpec {
        id: CaptureId(91),
        epoch: EngineEpoch(3),
        sample_rate: 48000,
        track: 5,
        channels: CaptureChannels::Stereo,
        loop_range: looped.then_some(CaptureLoop {
            start: TransportPosition(100),
            end: TransportPosition(1100),
        }),
    };
    let program = PreparedRecording::new(
        spec,
        ProjectRevision(7),
        MetronomeProgram::new(123456, 7, 8).unwrap(),
        TransportPosition(100),
        (!looped).then_some(TransportPosition(401)),
        lead,
    )
    .unwrap();
    RecordingIntent::new(
        program,
        looped.then_some(
            PunchMask::new(SourceFrame(137), SourceFrame(800), SourceFrame(1000)).unwrap(),
        ),
    )
    .unwrap()
}
fn queued(intent: RecordingIntent, empty: bool) -> (CaptureRt, CaptureReader, Vec<f32>) {
    let spec = intent.program().spec();
    let (mut rt, reader, _) = capture_pair(spec, 8).unwrap();
    let mut frames = 0;
    let mut transport = TransportPosition(100);
    let mut raw = Vec::new();
    if !empty {
        for count in [31, 257, 13] {
            let left: Vec<_> = (0..count)
                .map(|n| ((frames + n as u64) as f32 * 0.07).sin() * 0.3)
                .collect();
            let right: Vec<_> = left.iter().map(|n| n * -0.5).collect();
            let map = CaptureTimeline::for_block(
                transport,
                spec.loop_range,
                count as u32,
                rt.next_pass(),
            )
            .unwrap();
            rt.process_timeline(
                AudioInput {
                    left: &left,
                    right: &right,
                },
                EngineFrame(1000 + frames),
                Some((u32::MAX - 12).wrapping_add(frames as u32)),
                map,
            );
            raw.extend(left.into_iter().zip(right).flat_map(|(l, r)| [l, r]));
            frames += count as u64;
            transport = map.next_transport();
        }
    }
    rt.finish(
        if empty {
            CaptureEndReason::Cancelled
        } else if spec.loop_range.is_some() {
            CaptureEndReason::UserStop
        } else {
            CaptureEndReason::PunchOut
        },
        EngineFrame(1000 + frames),
        transport,
        None,
        None,
    );
    (rt, reader, raw)
}
fn outcome(recording: &mut Recording) -> Result<RecordingOutcome, String> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = recording.try_outcome() {
            return result;
        }
        assert!(Instant::now() < until, "writer did not terminate");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn completed(temp: &Temp, intent: RecordingIntent) -> RecordingReceipt {
    let (_rt, reader, raw) = queued(intent, false);
    let mut recording = Recording::spawn_planned(temp.0.join("take"), reader, intent).unwrap();
    let RecordingOutcome::Completed(receipt) = outcome(&mut recording).unwrap() else {
        panic!("expected audio");
    };
    assert_eq!(recording.status().durable, 301);
    assert_eq!(samples(&receipt.wav), raw);
    receipt
}
fn samples(path: &Path) -> Vec<f32> {
    hound::WavReader::open(path)
        .unwrap()
        .samples::<f32>()
        .map(Result::unwrap)
        .collect()
}
fn originals(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    (
        fs::read(dir.join("capture.journal")).unwrap(),
        fs::read(dir.join("capture.pcm")).unwrap(),
    )
}
fn encode_value(value: &serde_json::Value) -> Vec<u8> {
    let payload = serde_json::to_vec(value).unwrap();
    let mut bytes = b"STUINT01".to_vec();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&payload);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    bytes
}
#[test]
fn planned_writer_roundtrips_all_lead_modes_and_preserves_raw_audio_and_punchout() {
    for looped in [false, true] {
        for lead in [
            RecordingLeadIn::None,
            RecordingLeadIn::CountIn { bars: 2 },
            RecordingLeadIn::PreRoll {
                start: TransportPosition(-100),
            },
        ] {
            let temp = Temp::new();
            let wanted = intent(looped, lead);
            let receipt = completed(&temp, wanted);
            assert_eq!(load_intent(&receipt.spool).unwrap(), Some(wanted));
            assert_eq!(receipt.frames, 301);
            assert_eq!(receipt.first_transport, 100);
            assert_eq!(
                receipt.terminal.reason,
                if looped {
                    CaptureEndReason::UserStop
                } else {
                    CaptureEndReason::PunchOut
                }
            );
            let before = originals(&receipt.spool);
            let metadata = fs::read(receipt.spool.join(intent_store::NAME)).unwrap();
            let recovered = recover(&receipt.spool).unwrap();
            assert_eq!(recovered.terminal, receipt.terminal);
            assert_eq!(recovered.passes, receipt.passes);
            assert_eq!(
                fs::read(recovered.wav).unwrap(),
                fs::read(receipt.wav).unwrap()
            );
            assert_eq!(originals(&receipt.spool), before);
            assert_eq!(
                fs::read(receipt.spool.join(intent_store::NAME)).unwrap(),
                metadata
            );
        }
    }
}
#[test]
fn planned_writer_intent_is_valid_when_first_pcm_durable_ack_is_observed() {
    let temp = Temp::new();
    let wanted = intent(false, RecordingLeadIn::None);
    let (mut rt, reader, _) = capture_pair(wanted.program().spec(), 2).unwrap();
    let mut recording = Recording::spawn_planned(temp.0.join("active"), reader, wanted).unwrap();
    rt.process(
        AudioInput {
            left: &[0.25; 31],
            right: &[-0.5; 31],
        },
        EngineFrame(1000),
        TransportPosition(100),
        None,
    );
    let until = Instant::now() + Duration::from_secs(5);
    while recording.status().durable < 31 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(load_intent(&temp.0.join("active")).unwrap(), Some(wanted));
    assert_eq!(recording.status().written, 31);
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(1031),
        TransportPosition(131),
        None,
        None,
    );
    assert!(matches!(
        outcome(&mut recording).unwrap(),
        RecordingOutcome::Completed(_)
    ));
}
#[test]
fn planned_empty_terminal_is_typed_and_legacy_result_remains_an_error_without_wav() {
    let temp = Temp::new();
    let wanted = intent(true, RecordingLeadIn::CountIn { bars: 1 });
    let (_rt, reader, _) = queued(wanted, true);
    let mut recording = Recording::spawn_planned(temp.0.join("empty"), reader, wanted).unwrap();
    let RecordingOutcome::Empty(empty) = outcome(&mut recording).unwrap() else {
        panic!("expected empty");
    };
    assert_eq!(empty.intent, Some(wanted));
    assert_eq!(empty.terminal.frames_captured, SourceFrame(0));
    assert_eq!(empty.terminal.last_sequence, 0);
    assert_eq!(empty.terminal.reason, CaptureEndReason::Cancelled);
    assert_eq!(load_intent(&empty.spool).unwrap(), Some(wanted));
    assert!(!empty.spool.join("recording.wav").exists());
    assert_eq!(
        fs::metadata(empty.spool.join("capture.pcm")).unwrap().len(),
        0
    );
    assert_eq!(recording.status().durable, 0);
    assert!(recover(&empty.spool).is_err());
    let (_rt, reader, _) = queued(wanted, true);
    let mut legacy = Recording::spawn_planned(temp.0.join("legacy"), reader, wanted).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = legacy.try_result() {
            assert!(result.unwrap_err().contains("Prise vide"));
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!temp.0.join("legacy/recording.wav").exists());
}
#[test]
fn planned_writer_rejects_spec_mismatch_before_directory_creation() {
    let temp = Temp::new();
    let wanted = intent(false, RecordingLeadIn::None);
    let mut other = wanted.program().spec();
    other.id = CaptureId(92);
    let (_rt, reader, _) = capture_pair(other, 2).unwrap();
    assert!(Recording::spawn_planned(temp.0.join("mismatch"), reader, wanted).is_err());
    assert!(!temp.0.join("mismatch").exists());
}
#[test]
fn planned_sidecar_faults_before_during_after_sync_never_acknowledge_pcm() {
    use writer::Stage::*;
    for stage in [
        IntentBefore,
        IntentCreated,
        IntentPartialWritten,
        IntentWritten,
        IntentSynced,
        IntentDirectorySynced,
    ] {
        let temp = Temp::new();
        let wanted = intent(false, RecordingLeadIn::None);
        let (_rt, reader, _) = queued(wanted, false);
        let progress = Progress::default();
        let dir = temp.0.join("fault");
        assert!(
            writer::run_planned(dir.clone(), reader, &progress, Some(stage), Some(wanted))
                .unwrap_err()
                .contains("injectée")
        );
        assert_eq!(progress.durable.load(Ordering::Acquire), 0);
        assert_eq!(progress.written.load(Ordering::Acquire), 0);
        let before = originals(&dir);
        assert_eq!(before.1.len(), 0);
        let sidecar = fs::read(dir.join(intent_store::NAME)).ok();
        match stage {
            IntentBefore => assert_eq!(load_intent(&dir).unwrap(), None),
            IntentCreated | IntentPartialWritten => assert!(load_intent(&dir).is_err()),
            _ => assert_eq!(load_intent(&dir).unwrap(), Some(wanted)),
        }
        assert!(recover(&dir).is_err());
        assert_eq!(originals(&dir), before);
        assert_eq!(fs::read(dir.join(intent_store::NAME)).ok(), sidecar);
        assert!(!dir.join("recording.wav").exists());
    }
}
#[test]
fn planned_writer_existing_fault_stages_keep_intent_before_audio_durability() {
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
        let wanted = intent(false, RecordingLeadIn::None);
        let (_rt, reader, raw) = queued(wanted, false);
        let progress = Progress::default();
        let dir = temp.0.join("fault");
        assert!(
            writer::run_planned(dir.clone(), reader, &progress, Some(stage), Some(wanted)).is_err()
        );
        let early = matches!(
            stage,
            HeaderSynced | PcmWritten | PcmSynced | JournalWritten | JournalSynced
        );
        assert_eq!(
            progress.durable.load(Ordering::Acquire),
            if early { 0 } else { 301 }
        );
        if stage == HeaderSynced {
            assert_eq!(load_intent(&dir).unwrap(), None);
        } else {
            assert_eq!(load_intent(&dir).unwrap(), Some(wanted));
        }
        let before = originals(&dir);
        if matches!(stage, HeaderSynced | PcmWritten | PcmSynced) {
            assert!(recover(&dir).is_err());
        } else {
            let receipt = recover(&dir).unwrap();
            // The individual records describe the whole synchronized batch.
            let frames = progress.written.load(Ordering::Acquire);
            assert_eq!(receipt.frames, frames);
            assert_eq!(samples(&receipt.wav), raw[..frames as usize * 2]);
        }
        assert_eq!(originals(&dir), before);
    }
}
#[test]
fn planned_intent_every_cut_is_refused_while_raw_recovery_stays_exact() {
    let temp = Temp::new();
    let wanted = intent(true, RecordingLeadIn::CountIn { bars: 2 });
    let receipt = completed(&temp, wanted);
    let encoded = fs::read(receipt.spool.join(intent_store::NAME)).unwrap();
    let before = originals(&receipt.spool);
    let wav = fs::read(&receipt.wav).unwrap();
    for cut in 0..=encoded.len() {
        let directory = temp.0.join(format!("cut-{cut}"));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("capture.journal"), &before.0).unwrap();
        fs::write(directory.join("capture.pcm"), &before.1).unwrap();
        fs::write(directory.join(intent_store::NAME), &encoded[..cut]).unwrap();
        if cut == encoded.len() {
            assert_eq!(load_intent(&directory).unwrap(), Some(wanted));
        } else {
            assert!(load_intent(&directory).is_err(), "cut={cut}");
        }
        let recovery = recover(&directory).unwrap();
        assert_eq!(fs::read(recovery.wav).unwrap(), wav);
        assert_eq!(originals(&directory), before);
        assert_eq!(
            fs::read(directory.join(intent_store::NAME)).unwrap(),
            encoded[..cut]
        );
    }
}
#[test]
fn planned_intent_unknown_fields_are_refused_at_every_nested_level() {
    let temp = Temp::new();
    let wanted = intent(true, RecordingLeadIn::CountIn { bars: 1 });
    let receipt = completed(&temp, wanted);
    let original = serde_json::to_value(wanted).unwrap();
    let before = originals(&receipt.spool);
    for pointer in [
        "",
        "/program",
        "/program/spec",
        "/program/spec/loop_range",
        "/program/clock",
        "/program/lead_in",
        "/program/lead_in/CountIn",
        "/punch",
    ] {
        let mut value = original.clone();
        value
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("future".into(), true.into());
        let encoded = encode_value(&value);
        fs::write(receipt.spool.join(intent_store::NAME), &encoded).unwrap();
        assert!(load_intent(&receipt.spool).is_err(), "pointer={pointer}");
        assert_eq!(originals(&receipt.spool), before);
        assert_eq!(
            fs::read(receipt.spool.join(intent_store::NAME)).unwrap(),
            encoded
        );
    }
}
#[test]
fn planned_intent_invalid_clock_position_duration_spec_and_punch_fail_before_use() {
    let temp = Temp::new();
    let wanted = intent(true, RecordingLeadIn::CountIn { bars: 1 });
    let receipt = completed(&temp, wanted);
    let original = serde_json::to_value(wanted).unwrap();
    for (pointer, value) in [
        ("/program/clock/denominator", serde_json::json!(0)),
        ("/program/clock/tempo_milli_bpm", serde_json::json!(0)),
        ("/program/spec/epoch", serde_json::json!(0)),
        ("/program/spec/id", serde_json::json!(0)),
        ("/program/spec/track", serde_json::json!(0)),
        ("/program/spec/sample_rate", serde_json::json!(384000)),
        ("/program/spec/loop_range/end", serde_json::json!(100)),
        ("/program/record_at", serde_json::json!(101)),
        ("/program/stop_at", serde_json::json!(120)),
        ("/program/lead_in/CountIn/bars", serde_json::json!(0)),
        ("/program/lead_in/CountIn/bars", serde_json::json!(5)),
        ("/punch/start", serde_json::json!(800)),
        ("/punch/end", serde_json::json!(1001)),
        ("/punch/start", serde_json::json!(-1)),
        (
            "/program/lead_in",
            serde_json::json!({"PreRoll":{"start":101}}),
        ),
        ("/program/lead_in", serde_json::json!({"Future":{}})),
    ] {
        let mut mutated = original.clone();
        *mutated.pointer_mut(pointer).unwrap() = value;
        let bytes = encode_value(&mutated);
        fs::write(receipt.spool.join(intent_store::NAME), &bytes).unwrap();
        assert!(load_intent(&receipt.spool).is_err(), "pointer={pointer}");
        assert_eq!(
            fs::read(receipt.spool.join(intent_store::NAME)).unwrap(),
            bytes
        );
    }
    let mut slow = original;
    slow["program"]["clock"] =
        serde_json::json!({"tempo_milli_bpm":20000,"numerator":32,"denominator":1});
    fs::write(receipt.spool.join(intent_store::NAME), encode_value(&slow)).unwrap();
    assert!(load_intent(&receipt.spool).is_err());
}
#[test]
fn planned_intent_envelope_checksum_dimensions_and_future_version_are_explicit_errors() {
    let temp = Temp::new();
    let wanted = intent(false, RecordingLeadIn::None);
    let receipt = completed(&temp, wanted);
    let original = fs::read(receipt.spool.join(intent_store::NAME)).unwrap();
    for case in 0..6 {
        let mut bytes = original.clone();
        match case {
            0 => bytes[0] ^= 1,
            1 => bytes[8..12].copy_from_slice(&2_u32.to_le_bytes()),
            2 => bytes[12..16].copy_from_slice(&4097_u32.to_le_bytes()),
            3 => bytes[20] ^= 1,
            4 => bytes.push(0),
            _ => bytes = vec![0; intent_store::MAX_BYTES as usize + 1],
        };
        fs::write(receipt.spool.join(intent_store::NAME), &bytes).unwrap();
        assert!(load_intent(&receipt.spool).is_err());
        assert_eq!(
            fs::read(receipt.spool.join(intent_store::NAME)).unwrap(),
            bytes
        );
    }
}
#[test]
fn planned_intent_from_another_capture_is_refused_even_with_valid_checksum() {
    let temp = Temp::new();
    let wanted = intent(false, RecordingLeadIn::None);
    let receipt = completed(&temp, wanted);
    let mut value = serde_json::to_value(wanted).unwrap();
    value["program"]["spec"]["id"] = 92.into();
    fs::write(receipt.spool.join(intent_store::NAME), encode_value(&value)).unwrap();
    assert!(
        load_intent(&receipt.spool)
            .unwrap_err()
            .contains("incompatibles")
    );
    assert_eq!(recover(&receipt.spool).unwrap().frames, 301);
}
#[test]
fn planned_missing_or_corrupt_intent_never_prevents_raw_recovery() {
    let temp = Temp::new();
    let receipt = completed(&temp, intent(false, RecordingLeadIn::None));
    let before = originals(&receipt.spool);
    let wav = fs::read(&receipt.wav).unwrap();
    fs::remove_file(receipt.spool.join(intent_store::NAME)).unwrap();
    assert_eq!(load_intent(&receipt.spool).unwrap(), None);
    assert_eq!(fs::read(recover(&receipt.spool).unwrap().wav).unwrap(), wav);
    fs::write(receipt.spool.join(intent_store::NAME), b"unknown").unwrap();
    assert!(load_intent(&receipt.spool).is_err());
    assert_eq!(fs::read(recover(&receipt.spool).unwrap().wav).unwrap(), wav);
    assert_eq!(originals(&receipt.spool), before);
}
#[test]
fn planned_intent_symlink_fifo_and_parent_link_refuse_without_touching_targets() {
    let temp = Temp::new();
    let receipt = completed(&temp, intent(false, RecordingLeadIn::None));
    let file = receipt.spool.join(intent_store::NAME);
    fs::remove_file(&file).unwrap();
    let victim = temp.0.join("victim");
    fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(&victim, &file).unwrap();
    assert!(load_intent(&receipt.spool).is_err());
    assert_eq!(fs::read(&victim).unwrap(), b"keep");
    fs::remove_file(&file).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let start = Instant::now();
    assert!(load_intent(&receipt.spool).is_err());
    assert!(start.elapsed() < Duration::from_secs(1));
    std::os::unix::fs::symlink(&receipt.spool, temp.0.join("alias")).unwrap();
    assert!(load_intent(&temp.0.join("alias")).is_err());
    assert_eq!(recover(&receipt.spool).unwrap().frames, 301);
}
#[test]
fn planned_writer_real_directory_permission_error_preserves_existing_data() {
    let temp = Temp::new();
    let parent = temp.0.join("read-only");
    fs::create_dir(&parent).unwrap();
    fs::write(parent.join("existing"), b"preserve").unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
    let wanted = intent(false, RecordingLeadIn::None);
    let (_rt, reader, _) = queued(wanted, false);
    let mut recording = Recording::spawn_planned(parent.join("take"), reader, wanted).unwrap();
    let result = outcome(&mut recording);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.is_err());
    assert_eq!(recording.status().durable, 0);
    assert!(!parent.join("take").exists());
    assert_eq!(fs::read(parent.join("existing")).unwrap(), b"preserve");
}
#[test]
fn planned_duplicate_fields_are_refused_instead_of_last_value_winning() {
    let temp = Temp::new();
    let wanted = intent(false, RecordingLeadIn::None);
    let receipt = completed(&temp, wanted);
    let json = serde_json::to_string(&wanted).unwrap();
    let duplicated = json.replacen(
        "\"record_at\":100",
        "\"record_at\":100,\"record_at\":100",
        1,
    );
    assert_ne!(duplicated, json);
    let payload = duplicated.as_bytes();
    let mut bytes = b"STUINT01".to_vec();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(payload);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    fs::write(receipt.spool.join(intent_store::NAME), bytes).unwrap();
    assert!(load_intent(&receipt.spool).is_err());
}

#[test]
fn planned_loop_multiple_passes_keep_entire_raw_pcm_regardless_of_punch_mask() {
    let temp = Temp::new();
    let wanted = intent(true, RecordingLeadIn::None);
    let spec = wanted.program().spec();
    let (mut rt, reader, _) = capture_pair(spec, 8).unwrap();
    let mut frames = 0;
    let mut transport = TransportPosition(100);
    let mut raw = Vec::new();
    for count in [400, 700, 23] {
        let left: Vec<_> = (0..count)
            .map(|n| ((frames + n as u64) as f32 * 0.07).sin() * 0.3)
            .collect();
        let right: Vec<_> = left.iter().map(|n| n * -0.5).collect();
        let map =
            CaptureTimeline::for_block(transport, spec.loop_range, count as u32, rt.next_pass())
                .unwrap();
        rt.process_timeline(
            AudioInput {
                left: &left,
                right: &right,
            },
            EngineFrame(1000 + frames),
            None,
            map,
        );
        raw.extend(left.into_iter().zip(right).flat_map(|(l, r)| [l, r]));
        frames += count as u64;
        transport = map.next_transport();
    }
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(1000 + frames),
        transport,
        None,
        None,
    );
    let mut recording = Recording::spawn_planned(temp.0.join("multi"), reader, wanted).unwrap();
    let RecordingOutcome::Completed(receipt) = outcome(&mut recording).unwrap() else {
        panic!("expected raw");
    };
    assert_eq!(receipt.frames, 1123);
    assert_eq!(receipt.passes.len(), 2);
    assert_eq!(
        receipt.passes[0],
        RecordingPass {
            pass: 0,
            source_offset: SourceFrame(0),
            source_length: SourceFrame(1000),
            destination_start: SourceFrame(0)
        }
    );
    assert_eq!(
        receipt.passes[1],
        RecordingPass {
            pass: 1,
            source_offset: SourceFrame(1000),
            source_length: SourceFrame(123),
            destination_start: SourceFrame(0)
        }
    );
    assert_eq!(samples(&receipt.wav), raw);
    assert_eq!(load_intent(&receipt.spool).unwrap(), Some(wanted));
    let before = originals(&receipt.spool);
    let recovered = recover(&receipt.spool).unwrap();
    assert_eq!(recovered.passes, receipt.passes);
    assert_eq!(samples(&recovered.wav), raw);
    assert_eq!(originals(&receipt.spool), before);
}
#[test]
fn planned_sidecar_io_error_requests_live_endpoint_stop_without_durable_ack() {
    let temp = Temp::new();
    let wanted = intent(false, RecordingLeadIn::None);
    let (mut rt, reader, control) = capture_pair(wanted.program().spec(), 2).unwrap();
    let progress = Arc::new(Progress::default());
    let worker_progress = progress.clone();
    let directory = temp.0.join("sidecar-error");
    let worker_directory = directory.clone();
    let worker = std::thread::spawn(move || {
        writer::run_planned(
            worker_directory,
            reader,
            &worker_progress,
            Some(writer::Stage::IntentSynced),
            Some(wanted),
        )
    });
    rt.process(
        AudioInput {
            left: &[0.25; 31],
            right: &[-0.5; 31],
        },
        EngineFrame(1000),
        TransportPosition(100),
        None,
    );
    let until = Instant::now() + Duration::from_secs(5);
    while !control.ended() {
        assert!(Instant::now() < until);
        rt.service_requested_stop(EngineFrame(1031), TransportPosition(131));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(worker.join().unwrap().unwrap_err().contains("injectée"));
    assert_eq!(progress.durable.load(Ordering::Acquire), 0);
    assert_eq!(progress.written.load(Ordering::Acquire), 0);
    assert_eq!(load_intent(&directory).unwrap(), Some(wanted));
    assert_eq!(
        fs::metadata(directory.join("capture.pcm")).unwrap().len(),
        0
    );
    assert!(recover(&directory).is_err());
}
