use super::*;
use super::{
    spool,
    writer::{self, Stage},
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use studio_audio_engine::midi_capture_pair;
use studio_realtime_contracts::{
    EngineEpoch, EngineFrame, LiveEvent, LiveRoute, LiveTarget, MetronomeProgram, MidiCaptureBlock,
    MidiCaptureId, MidiCaptureStamp, ProjectRevision,
};
static NEXT: AtomicU64 = AtomicU64::new(0);
fn dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "studio-midi-store-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}
fn spec() -> MidiRecordingSpec {
    MidiRecordingSpec::new(
        MidiCaptureId(1),
        ProjectRevision(2),
        LiveRoute {
            session: 3,
            stream: 4,
            epoch: EngineEpoch(5),
            sample_rate: 48000,
            target: LiveTarget {
                track: 6,
                device: 7,
            },
        },
        1,
        MetronomeProgram::default(),
    )
    .unwrap()
}
fn stamp(sequence: u64) -> MidiCaptureStamp {
    MidiCaptureStamp {
        spec: spec(),
        sequence,
        engine_start: EngineFrame(1000 + (sequence - 1) * 64),
        transport_start: TransportPosition(24000 + (sequence as i64 - 1) * 64),
        frames: 64,
    }
}
fn id(occurrence: u64) -> LiveNoteHandle {
    LiveNoteHandle {
        stream: 4,
        occurrence,
    }
}
fn on(occurrence: u64, offset: u32) -> LiveEvent {
    LiveEvent::NoteOn {
        offset,
        id: id(occurrence),
        key: 60,
        velocity: 91,
    }
}
fn off(occurrence: u64, offset: u32) -> LiveEvent {
    LiveEvent::NoteOff {
        offset,
        id: id(occurrence),
    }
}
fn run_fixture(
    path: PathBuf,
    injected: Option<Stage>,
) -> (Result<MidiRecordingOutcome, String>, Progress) {
    let (mut rt, reader, _) = midi_capture_pair(spec(), 8).unwrap();
    assert!(rt.push_block(stamp(1), &[on(1, 0), on(2, 17)]));
    assert!(rt.push_block(stamp(2), &[off(1, 21)]));
    assert!(rt.push_block(stamp(3), &[on(3, 29), off(3, 29)]));
    rt.finish(
        MidiCaptureEndReason::UserStop,
        stamp(4).engine_start,
        stamp(4).transport_start,
        None,
        None,
    );
    let progress = Progress::default();
    (writer::run(path, reader, &progress, injected), progress)
}
fn receipt(outcome: MidiRecordingOutcome) -> MidiRecordingReceipt {
    match outcome {
        MidiRecordingOutcome::Completed(r) | MidiRecordingOutcome::Empty(r) => r,
    }
}
fn rewrite_record_hash(bytes: &mut [u8], offset: usize) {
    use sha2::{Digest, Sha256};
    let len = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
    let hash = Sha256::digest(&bytes[offset..offset + 8 + len]);
    bytes[offset + 8 + len..offset + 40 + len].copy_from_slice(&hash);
}
#[test]
fn midi_writer_preserves_polyphony_fifo_zero_duration_and_terminal_closure() {
    let path = dir("complete");
    let (result, progress) = run_fixture(path.clone(), None);
    let r = receipt(result.unwrap());
    assert_eq!(r.notes.len(), 2);
    assert_eq!(r.zero_duration_notes, 1);
    assert_eq!(r.notes[0].id, id(1));
    assert_eq!(r.notes[0].start, TransportPosition(24000));
    assert_eq!(r.notes[0].end, TransportPosition(24085));
    assert!(!r.notes[0].closed_by_terminal);
    assert_eq!(r.notes[1].id, id(2));
    assert_eq!(r.notes[1].end, TransportPosition(24192));
    assert!(r.notes[1].closed_by_terminal);
    assert_eq!(r.start.unwrap().engine_frame, EngineFrame(1000));
    assert_eq!(r.end, TransportPosition(24192));
    assert!(!r.incomplete);
    assert_eq!(progress.written.load(Ordering::Acquire), 3);
    assert_eq!(progress.durable.load(Ordering::Acquire), 3);
    let bytes = fs::read(&r.journal).unwrap();
    let recovered = recover_midi(&path).unwrap();
    assert_eq!(recovered.notes, r.notes);
    assert_eq!(recovered.terminal, r.terminal);
    assert_eq!(fs::read(&r.journal).unwrap(), bytes);
}
#[test]
fn midi_recovery_stops_at_every_truncated_byte_without_modifying_originals() {
    let path = dir("truncate-source");
    let r = receipt(run_fixture(path, None).0.unwrap());
    let bytes = fs::read(r.journal).unwrap();
    let first = 192 + 72 + 2 * 24;
    let second = first + 72 + 24;
    let third = second + 72 + 2 * 24;
    let dest = dir("truncate");
    fs::create_dir(&dest).unwrap();
    let journal = dest.join(spool::NAME);
    for end in 0..bytes.len() {
        fs::write(&journal, &bytes[..end]).unwrap();
        if end < 192 {
            assert!(recover_midi(&dest).is_err());
        } else {
            let r = recover_midi(&dest).unwrap();
            assert!(r.incomplete);
            assert_eq!(
                r.durable_sequence,
                if end >= third {
                    3
                } else if end >= second {
                    2
                } else if end >= first {
                    1
                } else {
                    0
                }
            );
            if r.durable_sequence > 0 {
                assert_eq!(
                    r.end,
                    TransportPosition(24000 + r.durable_sequence as i64 * 64)
                );
            }
        }
        assert_eq!(fs::read(&journal).unwrap(), bytes[..end]);
    }
}
#[test]
fn midi_checksums_and_semantic_errors_keep_only_previous_complete_blocks() {
    let path = dir("corrupt-source");
    let r = receipt(run_fixture(path, None).0.unwrap());
    let original = fs::read(r.journal).unwrap();
    let dest = dir("corrupt");
    fs::create_dir(&dest).unwrap();
    let journal = dest.join(spool::NAME);
    for offset in [0, 16, 96, 160] {
        let mut bytes = original.clone();
        bytes[offset] ^= 1;
        fs::write(&journal, bytes).unwrap();
        assert!(recover_midi(&dest).is_err());
    }
    let second = 192 + 72 + 2 * 24;
    for (offset, value) in [
        (second + 8, 9_u64),
        (second + 16, 9999),
        (second + 24, u64::MAX),
    ] {
        let mut bytes = original.clone();
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        rewrite_record_hash(&mut bytes, second);
        fs::write(&journal, &bytes).unwrap();
        let r = recover_midi(&dest).unwrap();
        assert_eq!(r.durable_sequence, 1);
        assert!(r.incomplete);
        assert_eq!(fs::read(&journal).unwrap(), bytes);
    }
    let mut bytes = original.clone();
    bytes[second + 8 + 32 + 8..second + 8 + 32 + 16].copy_from_slice(&99_u64.to_le_bytes());
    rewrite_record_hash(&mut bytes, second);
    fs::write(&journal, &bytes).unwrap();
    assert_eq!(recover_midi(&dest).unwrap().durable_sequence, 1);
    let terminal = original.len() - 96;
    let mut bytes = original.clone();
    bytes[terminal + 8 + 32..terminal + 8 + 36].copy_from_slice(&17_u32.to_le_bytes());
    rewrite_record_hash(&mut bytes, terminal);
    fs::write(&journal, &bytes).unwrap();
    let r = recover_midi(&dest).unwrap();
    assert_eq!(r.durable_sequence, 3);
    assert!(r.terminal.is_none());
    assert!(r.incomplete);
}
#[test]
fn midi_io_faults_never_acknowledge_a_record_before_fsync() {
    for stage in [
        Stage::HeaderWritten,
        Stage::HeaderSynced,
        Stage::DirectorySynced,
        Stage::RecordWritten,
        Stage::RecordSynced,
        Stage::TerminalWritten,
        Stage::TerminalSynced,
    ] {
        let path = dir("fault");
        let (result, p) = run_fixture(path.clone(), Some(stage));
        assert!(result.is_err());
        if matches!(stage, Stage::RecordWritten | Stage::RecordSynced) {
            assert_eq!(p.written.load(Ordering::Acquire), 1);
            assert_eq!(p.durable.load(Ordering::Acquire), 0);
        }
        if matches!(stage, Stage::TerminalWritten | Stage::TerminalSynced) {
            assert_eq!(p.durable.load(Ordering::Acquire), 3);
        }
        assert!(path.join(spool::NAME).exists());
    }
}
#[test]
fn midi_abandoned_endpoint_finishes_writer_without_inventing_terminal() {
    let path = dir("abandoned");
    let (mut rt, reader, _) = midi_capture_pair(spec(), 4).unwrap();
    assert!(rt.push_block(stamp(1), &[on(1, 0)]));
    drop(rt);
    let mut writer = MidiRecording::spawn(path, reader).unwrap();
    let outcome = (0..1000)
        .find_map(|_| {
            let result = writer.try_outcome();
            if result.is_none() {
                std::thread::sleep(Duration::from_millis(2));
            }
            result
        })
        .expect("writer must finish abandoned endpoint")
        .unwrap();
    let r = receipt(outcome);
    assert!(r.incomplete);
    assert!(r.terminal.is_none());
    assert_eq!(r.notes[0].end, TransportPosition(24064));
    assert!(r.notes[0].closed_by_terminal);
    assert!(writer.status().finished);
    assert_eq!(writer.status().durable_sequence, 1);
}
#[test]
fn midi_empty_cancel_and_zero_length_performance_publish_no_notes() {
    for zero in [false, true] {
        let (mut rt, reader, _) = midi_capture_pair(spec(), 4).unwrap();
        if zero {
            assert!(rt.push_block(stamp(1), &[on(1, 17), off(1, 17)]));
            rt.finish(
                MidiCaptureEndReason::UserStop,
                stamp(2).engine_start,
                stamp(2).transport_start,
                None,
                None,
            );
        } else {
            rt.finish(
                MidiCaptureEndReason::Cancelled,
                EngineFrame(1000),
                TransportPosition(24000),
                None,
                None,
            );
        }
        let result = writer::run(dir("empty"), reader, &Progress::default(), None).unwrap();
        let MidiRecordingOutcome::Empty(r) = result else {
            panic!("empty creates no pattern")
        };
        assert!(r.notes.is_empty());
        assert_eq!(r.zero_duration_notes, u32::from(zero));
        assert!(!r.incomplete);
        assert_eq!(r.start.is_some(), zero);
    }
}
#[test]
fn midi_queue_loss_closes_notes_at_rejected_block_and_remains_explicit() {
    let (mut rt, reader, _) = midi_capture_pair(spec(), 2).unwrap();
    assert!(rt.push_block(stamp(1), &[on(1, 0)]));
    assert!(rt.push_block(stamp(2), &[]));
    assert!(!rt.push_block(stamp(3), &[off(1, 0)]));
    let r = receipt(writer::run(dir("loss"), reader, &Progress::default(), None).unwrap());
    assert!(r.incomplete);
    assert_eq!(r.notes[0].end, TransportPosition(24128));
    let t = r.terminal.unwrap();
    assert_eq!(t.reason, MidiCaptureEndReason::QueueFull);
    assert_eq!(t.first_missing, Some(EngineFrame(1128)));
    assert_eq!(t.lost_frames, Some(64));
}
#[test]
fn midi_import_inputs_and_journal_bounds_reject_links_fifo_and_oversize() {
    let path = dir("safe");
    let r = receipt(run_fixture(path.clone(), None).0.unwrap());
    let link = dir("dir-link");
    symlink(&path, &link).unwrap();
    assert!(recover_midi(&link).is_err());
    let dest = dir("bad-files");
    fs::create_dir(&dest).unwrap();
    let journal = dest.join(spool::NAME);
    symlink(&r.journal, &journal).unwrap();
    assert!(recover_midi(&dest).is_err());
    fs::remove_file(&journal).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&journal)
            .status()
            .unwrap()
            .success()
    );
    assert!(recover_midi(&dest).is_err());
    fs::remove_file(&journal).unwrap();
    let file = fs::File::create(&journal).unwrap();
    file.set_len(spool::MAX_BYTES + 1).unwrap();
    assert!(recover_midi(&dest).is_err());
    // Loss of ownership or an existing destination never replaces old originals.
    let original = fs::read(&r.journal).unwrap();
    let (rt, reader, _) = midi_capture_pair(spec(), 2).unwrap();
    drop(rt);
    assert!(writer::run(path, reader, &Progress::default(), None).is_err());
    assert_eq!(fs::read(&r.journal).unwrap(), original);
}
#[test]
fn guarded_midi_recording_keeps_the_lease_and_rejects_a_replacement_project() {
    use studio_project_store::ProjectLease;
    let temp = crate::tests::Temp::new();
    let path = temp.0.join("session");
    let moved = temp.0.join("moved");
    let lease = ProjectLease::acquire(&path, true, None).unwrap();
    let take = |lease: ProjectLease| {
        let destination =
            crate::SpoolDestination::in_project(path.join("recordings/midi"), move |root| {
                lease.verify_directory(root).map_err(|e| e.to_string())
            });
        let (mut rt, reader, _) = midi_capture_pair(spec(), 4).unwrap();
        assert!(rt.push_block(stamp(1), &[on(1, 0), off(1, 32)]));
        rt.finish(
            MidiCaptureEndReason::UserStop,
            stamp(2).engine_start,
            stamp(2).transport_start,
            None,
            None,
        );
        let mut writer = MidiRecording::spawn(destination, reader).unwrap();
        (0..1000)
            .find_map(|_| {
                let result = writer.try_outcome();
                if result.is_none() {
                    std::thread::sleep(Duration::from_millis(2));
                }
                result
            })
            .expect("guarded MIDI writer must finish")
    };
    fs::rename(&path, &moved).unwrap();
    let _other = ProjectLease::acquire(&path, true, None).unwrap();
    assert!(matches!(take(lease.clone()), Err(e) if e.contains("Dossier projet remplacé")));
    assert!(!path.join("recordings").exists());
    fs::rename(&path, temp.0.join("other")).unwrap();
    fs::rename(&moved, &path).unwrap();
    let output = receipt(take(lease).unwrap());
    assert_eq!(output.notes.len(), 1);
    assert_eq!(output.journal, path.join("recordings/midi/midi.journal"));
    assert!(ProjectLease::acquire(&path, false, None).is_ok());
}

#[test]
fn midi_actual_permission_error_preserves_destination_and_requests_stop() {
    let parent = dir("permission");
    fs::create_dir(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
    let (mut rt, reader, c) = midi_capture_pair(spec(), 2).unwrap();
    let mut worker = MidiRecording::spawn(parent.join("new"), reader).unwrap();
    let stopped = (0..1000).any(|_| {
        if c.requested_stop().is_some() {
            true
        } else {
            std::thread::sleep(Duration::from_millis(2));
            false
        }
    });
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(stopped);
    assert_eq!(c.requested_stop(), Some(MidiCaptureEndReason::WriterIo));
    rt.service_requested_stop(EngineFrame(1000), TransportPosition(24000));
    let result = (0..1000)
        .find_map(|_| {
            let result = worker.try_outcome();
            if result.is_none() {
                std::thread::sleep(Duration::from_millis(2));
            }
            result
        })
        .expect("I/O owner must finish after RT stop");
    assert!(result.is_err());
    assert!(c.ended());
    assert!(!parent.join("new").exists());
}
#[test]
fn midi_invalid_late_event_does_not_partially_apply_block() {
    let mut p = spool::Prefix::new(spec());
    let b = MidiCaptureBlock::new(stamp(1), &[on(1, 0), off(99, 1)]).unwrap();
    assert!(p.validate_block(b).is_err());
    assert_eq!(p.sequence, 0);
    assert_eq!(p.events, 0);
    assert!(p.start.is_none());
    let good = MidiCaptureBlock::new(stamp(1), &[on(1, 0)]).unwrap();
    p.validate_block(good).unwrap();
    p.apply_block(good);
    let repeated = MidiCaptureBlock::new(stamp(2), &[off(1, 0), on(1, 1)]).unwrap();
    assert!(p.validate_block(repeated).is_err());
    assert_eq!(p.sequence, 1);
}
#[test]
fn midi_record_capacity_reserves_terminal_and_refuses_unbounded_growth() {
    let path = dir("size");
    fs::create_dir(&path).unwrap();
    let mut file = fs::File::create(path.join(spool::NAME)).unwrap();
    let bytes = spool::block_record(MidiCaptureBlock::new(stamp(1), &[]).unwrap());
    assert_eq!(bytes.len(), 72);
    assert!(spool::write_record(&mut file, &bytes, spool::MAX_BYTES - 96 - 72).is_ok());
    assert!(spool::write_record(&mut file, &bytes, spool::MAX_BYTES - 96 - 71).is_err());
    assert!(spool::write_record(&mut file, &bytes, u64::MAX).is_err());
}

#[test]
fn midi_durable_progress_publishes_only_synced_records_and_stop_closes_live_held_note() {
    let path = dir("live-durable");
    let (mut rt, reader, c) = midi_capture_pair(spec(), 4).unwrap();
    let mut worker = MidiRecording::spawn(path.clone(), reader).unwrap();
    assert!(rt.push_block(stamp(1), &[on(1, 7)]));
    let durable = (0..1000).any(|_| {
        if worker.status().durable_sequence == 1 {
            true
        } else {
            std::thread::sleep(Duration::from_millis(2));
            false
        }
    });
    assert!(durable);
    let before = recover_midi(&path).unwrap();
    assert_eq!(before.durable_sequence, 1);
    assert!(before.incomplete);
    assert!(before.terminal.is_none());
    worker.request_stop(MidiCaptureEndReason::UserStop);
    assert_eq!(c.requested_stop(), Some(MidiCaptureEndReason::UserStop));
    rt.service_requested_stop(stamp(2).engine_start, stamp(2).transport_start);
    let outcome = (0..1000)
        .find_map(|_| {
            let result = worker.try_outcome();
            if result.is_none() {
                std::thread::sleep(Duration::from_millis(2));
            }
            result
        })
        .expect("writer completes after stop")
        .unwrap();
    let r = receipt(outcome);
    assert!(!r.incomplete);
    assert_eq!(r.notes.len(), 1);
    assert_eq!(r.notes[0].start, TransportPosition(24007));
    assert_eq!(r.notes[0].end, TransportPosition(24064));
    assert!(r.notes[0].closed_by_terminal);
}
#[test]
fn midi_semantic_terminal_errors_and_fault_causes_are_visible_without_corrupting_prefix() {
    use studio_realtime_contracts::MidiCaptureTerminal;
    let mut p = spool::Prefix::new(spec());
    let b = MidiCaptureBlock::new(stamp(1), &[on(1, 0)]).unwrap();
    p.validate_block(b).unwrap();
    p.apply_block(b);
    let terminal = MidiCaptureTerminal {
        spec: spec(),
        last_sequence: 1,
        events_captured: 1,
        engine_end: stamp(2).engine_start,
        transport_end: stamp(2).transport_start,
        reason: MidiCaptureEndReason::InvalidInput,
        first_missing: Some(stamp(2).engine_start),
        lost_frames: Some(64),
    };
    p.validate_terminal(terminal).unwrap();
    for invalid in [
        MidiCaptureTerminal {
            last_sequence: 2,
            ..terminal
        },
        MidiCaptureTerminal {
            events_captured: 2,
            ..terminal
        },
        MidiCaptureTerminal {
            engine_end: EngineFrame(999),
            ..terminal
        },
        MidiCaptureTerminal {
            transport_end: TransportPosition(999),
            ..terminal
        },
        MidiCaptureTerminal {
            lost_frames: None,
            ..terminal
        },
        MidiCaptureTerminal {
            first_missing: Some(EngineFrame(1)),
            ..terminal
        },
        MidiCaptureTerminal {
            lost_frames: Some(0),
            ..terminal
        },
    ] {
        assert!(p.validate_terminal(invalid).is_err());
    }
    p.terminal = Some(terminal);
    let r = p.receipt(PathBuf::from("midi.journal"));
    assert!(r.incomplete);
    assert_eq!(r.notes.len(), 1);
    assert_eq!(
        r.terminal.unwrap().reason,
        MidiCaptureEndReason::InvalidInput
    );
}
#[test]
fn midi_note_budget_and_held_voice_budget_are_checked_before_any_partial_publication() {
    let mut p = spool::Prefix::new(spec());
    let ons: Vec<_> = (1..=64).map(|n| on(n, 0)).collect();
    let b = MidiCaptureBlock::new(stamp(1), &ons).unwrap();
    p.validate_block(b).unwrap();
    p.apply_block(b);
    assert!(
        p.validate_block(MidiCaptureBlock::new(stamp(2), &[on(65, 0)]).unwrap())
            .is_err()
    );
    assert_eq!(p.sequence, 1);
    let mut p = spool::Prefix::new(spec());
    for seq in 1..=128 {
        let mut events = Vec::new();
        for n in 0..32 {
            let occurrence = (seq - 1) * 32 + n + 1;
            events.push(on(occurrence, 0));
            events.push(off(occurrence, 1));
        }
        events.sort_by_key(|e| e.offset());
        let b = MidiCaptureBlock::new(stamp(seq), &events).unwrap();
        p.validate_block(b).unwrap();
        p.apply_block(b);
    }
    assert_eq!(p.events, 8192);
    assert!(
        p.validate_block(MidiCaptureBlock::new(stamp(129), &[on(4097, 0)]).unwrap())
            .is_err()
    );
    assert_eq!(p.sequence, 128);
}

#[test]
fn midi_invalid_callback_loss_can_exceed_block_capacity_without_clamping_or_overflow() {
    use studio_realtime_contracts::MidiCaptureTerminal;
    let p = spool::Prefix::new(spec());
    let t = MidiCaptureTerminal {
        spec: spec(),
        last_sequence: 0,
        events_captured: 0,
        engine_end: EngineFrame(1000),
        transport_end: TransportPosition(24000),
        reason: MidiCaptureEndReason::InvalidInput,
        first_missing: Some(EngineFrame(1000)),
        lost_frames: Some(4097),
    };
    p.validate_terminal(t).unwrap();
    assert!(
        p.validate_terminal(MidiCaptureTerminal {
            lost_frames: Some(0),
            ..t
        })
        .is_err()
    );
    assert!(
        p.validate_terminal(MidiCaptureTerminal {
            engine_end: EngineFrame(u64::MAX),
            first_missing: Some(EngineFrame(u64::MAX)),
            ..t
        })
        .is_err()
    );
    p.validate_terminal(MidiCaptureTerminal {
        engine_end: EngineFrame(u64::MAX - 4097),
        first_missing: Some(EngineFrame(u64::MAX - 4097)),
        ..t
    })
    .unwrap();
    let mut p = spool::Prefix::new(spec());
    p.terminal = Some(t);
    let r = p.receipt(PathBuf::from("midi.journal"));
    assert!(r.incomplete);
    assert_eq!(r.terminal.unwrap().lost_frames, Some(4097));
}

#[test]
fn midi_loop_punch_cc_and_held_notes_survive_roundtrip_and_recovery() {
    use studio_realtime_contracts::{CaptureLoop, MidiCaptureOptions, MidiCapturedControl};
    let path = dir("passes");
    let range = |a, b| CaptureLoop {
        start: TransportPosition(a),
        end: TransportPosition(b),
    };
    let spec = spec()
        .with_options(MidiCaptureOptions {
            loop_range: Some(range(24000, 24100)),
            punch: Some(range(24020, 24070)),
            count_in: 0,
            channel: 9,
        })
        .unwrap();
    let (mut rt, reader, control) = midi_capture_pair(spec, 8).unwrap();
    let mut s = stamp(1);
    s.spec = spec;
    let message = MidiCapturedControl {
        channel: 9,
        controller: 64,
        value: 127,
    };
    control.send_cc(message).unwrap();
    assert!(rt.push_block(s, &[on(1, 7)]));
    for n in 2..=4 {
        let mut s = stamp(n);
        s.spec = spec;
        s.transport_start.0 = 24000 + (n as i64 - 1) * 64 % 100;
        let events = if n == 4 { vec![off(1, 42)] } else { vec![] };
        assert!(rt.push_block(s, &events));
    }
    rt.finish(
        MidiCaptureEndReason::UserStop,
        stamp(5).engine_start,
        TransportPosition(24056),
        None,
        None,
    );
    let r = receipt(writer::run(path.clone(), reader, &Progress::default(), None).unwrap());
    assert_eq!(r.notes[0].end, TransportPosition(24234));
    let recovered = recover_midi(&path).unwrap();
    assert_eq!(recovered.spec, spec);
    assert_eq!(recovered.notes, r.notes);
    assert_eq!(recovered.controllers, r.controllers);
    let passes = recovered.passes();
    assert_eq!(passes.len(), 3);
    for (i, p) in passes.iter().enumerate() {
        assert_eq!(p.number, i as u8 + 1);
        assert_eq!(p.start, TransportPosition(24020));
        assert_eq!(p.end, TransportPosition(if i == 2 { 24056 } else { 24070 }));
        assert_eq!(p.partial, i == 2);
        assert_eq!(p.notes.len(), 1);
        assert_eq!(p.notes[0].start, TransportPosition(24020));
        assert_eq!(
            p.notes[0].end,
            TransportPosition(if i == 2 { 24034 } else { 24070 })
        );
        assert_eq!(p.controllers[0].message, message);
        assert_eq!(p.controllers[0].at, p.start);
    }
    let bytes = fs::read(&r.journal).unwrap();
    fs::write(&r.journal, &bytes[..bytes.len() - 22]).unwrap();
    let prefix = recover_midi(&path).unwrap();
    assert!(prefix.incomplete);
    assert_eq!(prefix.passes().len(), 3);
    assert_eq!(prefix.controllers, r.controllers);
}

#[test]
fn midi_legacy_v1_header_and_linear_journal_still_read_without_rewrite() {
    use sha2::{Digest, Sha256};
    let path = dir("old-version");
    let r = receipt(run_fixture(path.clone(), None).0.unwrap());
    let mut bytes = fs::read(&r.journal).unwrap();
    bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
    let sum = Sha256::digest(&bytes[..160]);
    bytes[160..192].copy_from_slice(&sum);
    fs::write(&r.journal, &bytes).unwrap();
    let old = recover_midi(&path).unwrap();
    assert_eq!(old.spec, r.spec);
    assert_eq!(old.notes, r.notes);
    assert_eq!(old.passes().len(), 1);
    assert_eq!(fs::read(&r.journal).unwrap(), bytes);
}
