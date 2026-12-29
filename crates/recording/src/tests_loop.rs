//! Actual on-disk v2 fixtures built from the frozen pure timeline, without an RT mock.
use super::*;
use crate::{spool, tests::Temp};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Seek, Write},
};
use studio_realtime_contracts::{
    CaptureChannels, CaptureId, CaptureLoop, CaptureStamp, CaptureTimeline, EngineEpoch,
    EngineFrame, TransportPosition,
};
fn loop_spec(channels: CaptureChannels, length: i64) -> CaptureSpec {
    CaptureSpec {
        id: CaptureId(71),
        epoch: EngineEpoch(2),
        sample_rate: 48000,
        track: 5,
        channels,
        loop_range: Some(CaptureLoop {
            start: TransportPosition(100),
            end: TransportPosition(100 + length),
        }),
    }
}
struct Fixture {
    directory: PathBuf,
    records: Vec<(usize, u64)>,
    end: CaptureTerminal,
}
fn fixture(
    temp: &Temp,
    channels: CaptureChannels,
    length: i64,
    start: i64,
    sizes: &[u32],
    terminal: bool,
) -> Fixture {
    let directory = temp.0.join("loop");
    fs::create_dir(&directory).unwrap();
    let mut pcm = fs::File::create(directory.join("capture.pcm")).unwrap();
    let mut journal = fs::File::create(directory.join("capture.journal")).unwrap();
    let spec = loop_spec(channels, length);
    spool::write_header(&mut journal, spec).unwrap();
    let mut frames = 0;
    let mut position = TransportPosition(start);
    let mut pass = 0;
    let mut records = Vec::new();
    for (n, size) in sizes.iter().enumerate() {
        let map = CaptureTimeline::for_block(position, spec.loop_range, *size, pass).unwrap();
        let stamp = CaptureStamp {
            spec,
            sequence: n as u64 + 1,
            engine_start: EngineFrame(1000 + frames),
            source_start: SourceFrame(frames),
            transport_start: map.start(),
            device_frame32: Some((u32::MAX - 12).wrapping_add(frames as u32)),
            frames: map.frames(),
        };
        let bytes: Vec<u8> = (0..map.frames())
            .flat_map(|i| {
                let sample = ((frames + i as u64) as f32 * 0.07).sin() * 0.3;
                if channels == CaptureChannels::Stereo {
                    [sample, sample * 0.5]
                        .into_iter()
                        .flat_map(f32::to_le_bytes)
                        .collect::<Vec<_>>()
                } else {
                    sample.to_le_bytes().to_vec()
                }
            })
            .collect();
        pcm.write_all(&bytes).unwrap();
        pcm.sync_all().unwrap();
        spool::append_chunk(
            &mut journal,
            stamp,
            frames * u64::from(channels.count()) * 4,
            &bytes,
            map.spans(),
        )
        .unwrap();
        journal.sync_all().unwrap();
        frames += u64::from(map.frames());
        pass = map.next_pass();
        position = map.next_transport();
        records.push((journal.stream_position().unwrap() as usize, frames));
        if map.reached_pass_limit() {
            break;
        }
    }
    let end = CaptureTerminal {
        spec,
        last_sequence: records.len() as u64,
        frames_captured: SourceFrame(frames),
        engine_end: EngineFrame(1000 + frames),
        transport_end: position,
        reason: if pass == 64 {
            CaptureEndReason::PassLimit
        } else {
            CaptureEndReason::UserStop
        },
        first_missing: None,
        lost_frames: None,
    };
    if terminal {
        spool::append_terminal(&mut journal, end).unwrap();
        journal.sync_all().unwrap();
    }
    Fixture {
        directory,
        records,
        end,
    }
}
fn originals(f: &Fixture) -> (Vec<u8>, Vec<u8>) {
    (
        fs::read(f.directory.join("capture.journal")).unwrap(),
        fs::read(f.directory.join("capture.pcm")).unwrap(),
    )
}
fn assert_originals(f: &Fixture, originals: &(Vec<u8>, Vec<u8>)) {
    assert_eq!(self::originals(f), *originals);
}
fn rehash_record(bytes: &mut [u8], record: usize) {
    let len = u32::from_le_bytes(bytes[record + 8..record + 12].try_into().unwrap()) as usize;
    let end = record + 16 + len;
    let hash = Sha256::digest(&bytes[record..end]);
    bytes[end..end + 32].copy_from_slice(&hash);
}
#[test]
fn recovery_loop_partial_first_complete_middle_and_partial_last_preserves_mapping_and_pcm() {
    for channels in [
        CaptureChannels::MonoLeft,
        CaptureChannels::MonoRight,
        CaptureChannels::Stereo,
    ] {
        let temp = Temp::new();
        let f = fixture(&temp, channels, 1000, 500, &[409, 409, 409, 409, 214], true);
        let before = originals(&f);
        let r = recover(&f.directory).unwrap();
        assert_eq!(r.frames, 1850);
        assert_eq!(r.durable_frames, 1850);
        assert_eq!(r.first_transport, 500);
        assert_eq!(r.terminal, f.end);
        assert_eq!(
            r.passes,
            vec![
                RecordingPass {
                    pass: 0,
                    source_offset: SourceFrame(0),
                    source_length: SourceFrame(600),
                    destination_start: SourceFrame(400)
                },
                RecordingPass {
                    pass: 1,
                    source_offset: SourceFrame(600),
                    source_length: SourceFrame(1000),
                    destination_start: SourceFrame(0)
                },
                RecordingPass {
                    pass: 2,
                    source_offset: SourceFrame(1600),
                    source_length: SourceFrame(250),
                    destination_start: SourceFrame(0)
                },
            ]
        );
        let mut wav = hound::WavReader::open(&r.wav).unwrap();
        assert_eq!(wav.duration(), 1850);
        let actual: Vec<_> = wav.samples::<f32>().map(Result::unwrap).collect();
        let expected: Vec<_> = before
            .1
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        assert_eq!(actual, expected);
        assert_originals(&f, &before);
    }
}
#[test]
fn recovery_loop_many_wraps_per_block_and_exact_end_are_normalized() {
    let temp = Temp::new();
    let f = fixture(
        &temp,
        CaptureChannels::Stereo,
        256,
        300,
        &[128, 2000, 128],
        true,
    );
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.frames, 2256);
    assert_eq!(r.passes[0].destination_start, SourceFrame(200));
    assert_eq!(r.passes[0].source_length, SourceFrame(56));
    assert_eq!(r.terminal.transport_end, TransportPosition(252));
    for p in &r.passes[1..r.passes.len() - 1] {
        assert_eq!(p.destination_start, SourceFrame(0));
        assert_eq!(p.source_length, SourceFrame(256));
    }
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::MonoLeft, 256, 300, &[56], true);
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.terminal.transport_end, TransportPosition(100));
    assert_eq!(r.passes.len(), 1);
}
#[test]
fn recovery_loop_one_frame_reaches_64_passes_without_claiming_loss_or_padding() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 1, 100, &[4096], true);
    let before = originals(&f);
    assert_eq!(before.0.len(), 128 + 1680 + 104);
    assert_eq!(before.1.len(), 64 * 8);
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.frames, 64);
    assert_eq!(r.passes.len(), 64);
    for (n, p) in r.passes.iter().enumerate() {
        assert_eq!(p.pass, n as u8);
        assert_eq!(p.source_offset, SourceFrame(n as u64));
        assert_eq!(p.source_length, SourceFrame(1));
        assert_eq!(p.destination_start, SourceFrame(0));
    }
    assert_eq!(r.terminal.reason, CaptureEndReason::PassLimit);
    assert_eq!(r.terminal.transport_end, TransportPosition(100));
    assert_eq!(r.terminal.first_missing, None);
    assert_eq!(r.terminal.lost_frames, None);
    assert_originals(&f, &before);
}
#[test]
fn recovery_loop_pass63_partial_prefix_and_terminal_before_scan_are_exact() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 4, 102, &[252, 4096], true);
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.frames, 254);
    assert_eq!(r.passes.len(), 64);
    assert_eq!(r.passes[0].source_length, SourceFrame(2));
    assert_eq!(r.passes[63].source_length, SourceFrame(4));
    assert_eq!(r.terminal.reason, CaptureEndReason::PassLimit);
    assert_eq!(r.terminal.engine_end, EngineFrame(1254));
}
#[test]
fn recovery_loop_every_variable_journal_cut_uses_only_complete_durable_blocks() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 10, 105, &[3, 19, 7], true);
    let (journal, pcm) = originals(&f);
    for cut in 0..=journal.len() {
        let directory = temp.0.join(format!("cut-{cut}"));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("capture.journal"), &journal[..cut]).unwrap();
        fs::write(directory.join("capture.pcm"), &pcm).unwrap();
        let expected = f
            .records
            .iter()
            .rfind(|(end, _)| *end <= cut)
            .map_or(0, |(_, frames)| *frames);
        let r = recover(&directory);
        if expected == 0 {
            assert!(r.is_err(), "cut={cut}");
        } else {
            let r = r.unwrap();
            assert_eq!(r.frames, expected, "cut={cut}");
            assert_eq!(
                r.passes.iter().map(|p| p.source_length.0).sum::<u64>(),
                expected
            );
            if cut < journal.len() {
                assert_eq!(r.terminal.reason, CaptureEndReason::WriterIo);
                assert_eq!(r.terminal.first_missing, Some(EngineFrame(1000 + expected)));
                assert_eq!(r.terminal.lost_frames, None);
            }
        }
        assert_eq!(
            fs::read(directory.join("capture.journal")).unwrap(),
            &journal[..cut]
        );
        assert_eq!(fs::read(directory.join("capture.pcm")).unwrap(), pcm);
    }
}
#[test]
fn recovery_loop_invalid_spans_with_valid_checksum_stop_before_corrupt_block() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 10, 105, &[3, 19, 7], true);
    let before = originals(&f);
    let record = f.records[0].0;
    let span = record + 16 + 96;
    for case in 0..12 {
        let directory = temp.0.join(format!("bad-{case}"));
        fs::create_dir(&directory).unwrap();
        let mut journal = before.0.clone();
        match case {
            0 => journal[record + 16 + 88..record + 16 + 92].copy_from_slice(&65_u32.to_le_bytes()),
            1 => journal[span..span + 4].copy_from_slice(&1_u32.to_le_bytes()),
            2 => journal[span + 4..span + 8].copy_from_slice(&0_u32.to_le_bytes()),
            3 => journal[span + 8..span + 16].copy_from_slice(&101_i64.to_le_bytes()),
            4 => journal[span + 16..span + 20].copy_from_slice(&2_u32.to_le_bytes()),
            5 => journal[span + 16..span + 20].copy_from_slice(&64_u32.to_le_bytes()),
            6 => journal[span + 24..span + 28].copy_from_slice(&0_u32.to_le_bytes()),
            7 => {
                journal[record + 16 + 24..record + 16 + 32].copy_from_slice(&109_i64.to_le_bytes())
            }
            8 => {
                journal[record + 16 + 8..record + 16 + 16].copy_from_slice(&5000_u64.to_le_bytes())
            }
            9 => {
                journal[record + 16 + 16..record + 16 + 24].copy_from_slice(&5000_u64.to_le_bytes())
            }
            10 => journal[record + 16 + 36..record + 16 + 40].copy_from_slice(&1_u32.to_le_bytes()),
            _ => journal[span + 24 + 16..span + 24 + 20].copy_from_slice(&0_u32.to_le_bytes()),
        }
        rehash_record(&mut journal, record);
        fs::write(directory.join("capture.journal"), &journal).unwrap();
        fs::write(directory.join("capture.pcm"), &before.1).unwrap();
        let r = recover(&directory).unwrap();
        assert_eq!(r.frames, 3, "case={case}");
        assert_eq!(r.passes.len(), 1);
        assert_eq!(r.passes[0].source_length, SourceFrame(3));
        assert_eq!(
            fs::read(directory.join("capture.journal")).unwrap(),
            journal
        );
    }
}
#[test]
fn recovery_v2_future_versions_types_flags_and_causes_are_explicitly_refused() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 10, 105, &[3, 19, 7], true);
    let before = originals(&f);
    for case in 0..10 {
        let directory = temp.0.join(format!("future-{case}"));
        fs::create_dir(&directory).unwrap();
        let mut journal = before.0.clone();
        let record = f.records[0].0;
        match case {
            0 => journal[7] = b'3',
            1 => journal[8..12].copy_from_slice(&3_u32.to_le_bytes()),
            2 => {
                journal[48..52].copy_from_slice(&2_u32.to_le_bytes());
                let h = Sha256::digest(&journal[..96]);
                journal[96..128].copy_from_slice(&h);
            }
            3 => journal[record + 4..record + 6].copy_from_slice(&3_u16.to_le_bytes()),
            4 => journal[record + 6..record + 8].copy_from_slice(&3_u16.to_le_bytes()),
            5 => journal[record + 12] = 1,
            6 => {
                journal[record + 16 + 32] = 2;
                rehash_record(&mut journal, record);
            }
            7 => {
                journal[record + 16 + 92] = 1;
                rehash_record(&mut journal, record);
            }
            8 => {
                journal[record + 16 + 96 + 20] = 1;
                rehash_record(&mut journal, record);
            }
            _ => {
                let record = f.records.last().unwrap().0;
                journal[record + 16 + 32..record + 16 + 36].copy_from_slice(&20_u32.to_le_bytes());
                rehash_record(&mut journal, record);
            }
        }
        fs::write(directory.join("capture.journal"), &journal).unwrap();
        fs::write(directory.join("capture.pcm"), &before.1).unwrap();
        let error = recover(&directory).unwrap_err();
        assert!(error.contains("non support"), "case={case}: {error}");
        assert_eq!(
            fs::read(directory.join("capture.journal")).unwrap(),
            journal
        );
        assert_eq!(fs::read(directory.join("capture.pcm")).unwrap(), before.1);
        assert!(
            fs::read_dir(&directory).unwrap().all(|p| p
                .unwrap()
                .path()
                .extension()
                .is_none_or(|e| e != "wav"))
        );
    }
}
#[test]
fn recovery_loop_pcm_mutation_and_truncation_never_reconstruct_unconfirmed_passes() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 10, 105, &[3, 19, 7], true);
    let before = originals(&f);
    for case in 0..3 {
        let directory = temp.0.join(format!("pcm-{case}"));
        fs::create_dir(&directory).unwrap();
        let mut pcm = before.1.clone();
        match case {
            0 => pcm[3 * 8..3 * 8 + 4].copy_from_slice(&f32::NAN.to_le_bytes()),
            1 => pcm[3 * 8] ^= 1,
            _ => pcm.truncate(3 * 8 + 1),
        }
        fs::write(directory.join("capture.journal"), &before.0).unwrap();
        fs::write(directory.join("capture.pcm"), &pcm).unwrap();
        let r = recover(&directory).unwrap();
        assert_eq!(r.frames, 3);
        assert_eq!(r.passes.len(), 1);
        assert_eq!(r.passes[0].source_length, SourceFrame(3));
        assert_eq!(fs::read(directory.join("capture.pcm")).unwrap(), pcm);
    }
}
#[test]
fn recovery_loop_all_new_terminal_causes_round_trip_and_observed_gaps_are_preserved() {
    for reason in [
        CaptureEndReason::PassLimit,
        CaptureEndReason::LoopChanged,
        CaptureEndReason::InvalidTimeline,
        CaptureEndReason::DeviceDiscontinuity,
    ] {
        let temp = Temp::new();
        let f = fixture(
            &temp,
            CaptureChannels::Stereo,
            if reason == CaptureEndReason::PassLimit {
                1
            } else {
                10
            },
            105.min(if reason == CaptureEndReason::PassLimit {
                100
            } else {
                105
            }),
            &[4096],
            false,
        );
        let mut end = f.end;
        end.reason = reason;
        if reason == CaptureEndReason::DeviceDiscontinuity {
            end.engine_end.0 += 20;
            end.transport_end.0 += 20;
            end.first_missing = Some(f.end.engine_end);
            end.lost_frames = Some(20);
        }
        let mut journal = fs::OpenOptions::new()
            .append(true)
            .open(f.directory.join("capture.journal"))
            .unwrap();
        spool::append_terminal(&mut journal, end).unwrap();
        journal.sync_all().unwrap();
        assert_eq!(recover(&f.directory).unwrap().terminal, end);
    }
}
#[test]
fn recovery_v1_actual_demo_remains_linear_and_original_fixture_is_unchanged() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/capture/recordings/take-1");
    let original_journal = fs::read(source.join("capture.journal")).unwrap();
    let original_pcm = fs::read(source.join("capture.pcm")).unwrap();
    assert_eq!(&original_journal[..8], b"STUCAP01");
    let temp = Temp::new();
    let directory = temp.0.join("legacy");
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("capture.journal"), &original_journal).unwrap();
    fs::write(directory.join("capture.pcm"), &original_pcm).unwrap();
    let r = recover(&directory).unwrap();
    assert_eq!(r.frames, 96000);
    assert_eq!(r.spec.loop_range, None);
    assert!(r.passes.is_empty());
    let expected = fs::read(source.join("recording.wav")).unwrap();
    assert_eq!(fs::read(r.wav).unwrap(), expected);
    assert_eq!(
        fs::read(source.join("capture.journal")).unwrap(),
        original_journal
    );
    assert_eq!(fs::read(source.join("capture.pcm")).unwrap(), original_pcm);
    assert_eq!(
        fs::read(directory.join("capture.journal")).unwrap(),
        original_journal
    );
    assert_eq!(
        fs::read(directory.join("capture.pcm")).unwrap(),
        original_pcm
    );
}
#[test]
fn recovery_v2_invalid_pass_limit_terminal_does_not_claim_voluntary_completion() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 10, 105, &[3], false);
    let mut end = f.end;
    end.reason = CaptureEndReason::PassLimit;
    let mut journal = fs::OpenOptions::new()
        .append(true)
        .open(f.directory.join("capture.journal"))
        .unwrap();
    spool::append_terminal(&mut journal, end).unwrap();
    journal.sync_all().unwrap();
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.frames, 3);
    assert_eq!(r.terminal.reason, CaptureEndReason::WriterIo);
}

#[test]
fn recovery_loop_stamp_start_must_equal_first_span_after_normalization() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 10, 105, &[3, 19, 7], true);
    let mut journal = originals(&f).0;
    let record = f.records[0].0;
    // 128 normalizes to the expected 108, but is not the first span's timestamp.
    journal[record + 16 + 24..record + 16 + 32].copy_from_slice(&128_i64.to_le_bytes());
    rehash_record(&mut journal, record);
    fs::write(f.directory.join("capture.journal"), &journal).unwrap();
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.frames, 3);
    assert_eq!(r.passes[0].source_length, SourceFrame(3));
}

#[test]
fn recovery_loop_beyond_end_start_has_only_pass_zero_at_its_normalized_position() {
    let temp = Temp::new();
    let f = fixture(&temp, CaptureChannels::Stereo, 1000, 2500, &[200], true);
    let r = recover(&f.directory).unwrap();
    assert_eq!(r.first_transport, 500);
    assert_eq!(
        r.passes,
        vec![RecordingPass {
            pass: 0,
            source_offset: SourceFrame(0),
            source_length: SourceFrame(200),
            destination_start: SourceFrame(400),
        }]
    );
}

#[test]
fn recovery_v1_future_record_type_keeps_its_historical_prefix_policy() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/capture/recordings/take-1");
    let mut journal = fs::read(source.join("capture.journal")).unwrap();
    let pcm = fs::read(source.join("capture.pcm")).unwrap();
    let first_frames =
        u32::from_le_bytes(journal[96 + 16 + 40..96 + 16 + 44].try_into().unwrap()) as u64;
    let record = 96 + 136;
    journal[record + 6..record + 8].copy_from_slice(&3_u16.to_le_bytes());
    rehash_record(&mut journal, record);
    let temp = Temp::new();
    let directory = temp.0.join("legacy-future");
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("capture.journal"), &journal).unwrap();
    fs::write(directory.join("capture.pcm"), &pcm).unwrap();
    let r = recover(&directory).unwrap();
    assert_eq!(r.frames, first_frames);
    assert!(r.passes.is_empty());
    assert_eq!(r.spec.loop_range, None);
    assert_eq!(r.terminal.reason, CaptureEndReason::WriterIo);
    assert_eq!(
        fs::read(directory.join("capture.journal")).unwrap(),
        journal
    );
}

#[test]
fn recovery_loop_near_max_transport_uses_span_ends_instead_of_linear_overflow() {
    let temp = Temp::new();
    let directory = temp.0.join("high-position");
    fs::create_dir(&directory).unwrap();
    let mut spec = loop_spec(CaptureChannels::MonoLeft, 4);
    spec.loop_range = Some(CaptureLoop {
        start: TransportPosition(i64::MAX - 8),
        end: TransportPosition(i64::MAX - 4),
    });
    let map = CaptureTimeline::for_block(spec.loop_range.unwrap().start, spec.loop_range, 4096, 0)
        .unwrap();
    let stamp = CaptureStamp {
        spec,
        sequence: 1,
        engine_start: EngineFrame(10),
        source_start: SourceFrame(0),
        transport_start: map.start(),
        device_frame32: None,
        frames: map.frames(),
    };
    let bytes = vec![0; map.frames() as usize * 4];
    fs::write(directory.join("capture.pcm"), &bytes).unwrap();
    let mut journal = fs::File::create(directory.join("capture.journal")).unwrap();
    spool::write_header(&mut journal, spec).unwrap();
    spool::append_chunk(&mut journal, stamp, 0, &bytes, map.spans()).unwrap();
    journal.sync_all().unwrap();
    let r = recover(&directory).unwrap();
    assert_eq!(r.frames, 256);
    assert_eq!(r.passes.len(), 64);
    assert_eq!(r.terminal.transport_end, map.next_transport());
}
