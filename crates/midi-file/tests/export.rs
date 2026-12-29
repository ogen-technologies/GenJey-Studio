mod support;
use std::sync::atomic::AtomicBool;
use studio_midi_file::{DEFAULT_PPQ, ExportPrecision, ImportPolicy, encode_pattern, parse_smf};
use support::*;
#[derive(Debug)]
struct ReadMidi {
    ppq: u16,
    tempo: u32,
    signature: (u8, u8, u8, u8),
    name: String,
    eot: u64,
    notes: Vec<(u8, u8, u64, u64)>,
    edges: Vec<(u64, bool, u8, u8, u8)>,
}
// Independent closed-subset reader: no midly, no production helpers. It asserts
// header/chunk sizes, counts, full statuses, metas, FIFO pairing and final EOT.
fn read(bytes: &[u8]) -> ReadMidi {
    assert_eq!(&bytes[..12], b"MThd\0\0\0\x06\0\0\0\x01");
    assert_eq!(&bytes[14..18], b"MTrk");
    let length = u32::from_be_bytes(bytes[18..22].try_into().unwrap()) as usize;
    assert_eq!(bytes.len(), 22 + length);
    let mut result = ReadMidi {
        ppq: u16::from_be_bytes(bytes[12..14].try_into().unwrap()),
        tempo: 0,
        signature: (0, 0, 0, 0),
        name: String::new(),
        eot: 0,
        notes: Vec::new(),
        edges: Vec::new(),
    };
    let mut i = 22;
    let mut absolute = 0u64;
    let mut opened = Vec::<(u8, u8, u64)>::new();
    fn vlq(bytes: &[u8], i: &mut usize) -> u64 {
        let mut n = 0;
        for _ in 0..4 {
            let b = bytes[*i];
            *i += 1;
            n = n * 128 + u64::from(b & 127);
            if b < 128 {
                return n;
            }
        }
        panic!("invalid exported VLQ");
    }
    while i < bytes.len() {
        absolute += vlq(bytes, &mut i);
        let status = bytes[i];
        i += 1;
        if status == 0xff {
            let kind = bytes[i];
            i += 1;
            let n = vlq(bytes, &mut i) as usize;
            let payload = &bytes[i..i + n];
            i += n;
            match kind {
                3 => result.name = String::from_utf8(payload.to_vec()).unwrap(),
                0x51 => {
                    assert_eq!(n, 3);
                    result.tempo = (u32::from(payload[0]) << 16)
                        | (u32::from(payload[1]) << 8)
                        | u32::from(payload[2]);
                }
                0x58 => {
                    assert_eq!(n, 4);
                    result.signature = (payload[0], payload[1], payload[2], payload[3]);
                }
                0x2f => {
                    assert_eq!(n, 0);
                    assert_eq!(i, bytes.len());
                    assert!(opened.is_empty());
                    result.eot = absolute;
                }
                _ => panic!("unexpected meta"),
            }
        } else {
            assert!((0x80..=0x9f).contains(&status));
            let key = bytes[i];
            let velocity = bytes[i + 1];
            i += 2;
            assert!(key < 128 && velocity < 128);
            let on = status >> 4 == 9;
            result
                .edges
                .push((absolute, on, status & 15, key, velocity));
            if on {
                assert!(velocity > 0);
                opened.push((key, velocity, absolute));
            } else {
                assert_eq!(velocity, 0);
                let index = opened
                    .iter()
                    .position(|n| n.0 == key)
                    .expect("orphan exported off");
                let (key, velocity, start) = opened.remove(index);
                assert!(absolute > start);
                result.notes.push((key, velocity, start, absolute));
            }
        }
    }
    result
}
#[test]
fn one_quarter_note_has_known_bytes_and_metadata() {
    let pattern = support::pattern(1_920_000, vec![note(60, 100, 0, 960000)]);
    let encoded = encode_pattern(&pattern, spec(ExportPrecision::Exact), &flag()).unwrap();
    let expected: Vec<u8> = vec![
        b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0x25, 0x80, b'M', b'T', b'r', b'k', 0, 0,
        0, 34, 0, 0xff, 3, 1, b'X', 0, 0xff, 0x51, 3, 7, 0xa1, 0x20, 0, 0xff, 0x58, 4, 4, 2, 24, 8,
        0, 0x90, 60, 100, 0xcb, 0, 0x80, 60, 0, 0xcb, 0, 0xff, 0x2f, 0,
    ];
    assert_eq!(encoded.bytes, expected);
    let decoded = read(&encoded.bytes);
    assert_eq!(decoded.ppq, 9600);
    assert_eq!(decoded.tempo, 500000);
    assert_eq!(decoded.signature, (4, 2, 24, 8));
    assert_eq!(decoded.name, "X");
    assert_eq!(decoded.notes, vec![(60, 100, 0, 9600)]);
    assert_eq!(decoded.eot, 19200);
    assert_eq!(encoded.report.rounded_positions, 0);
    assert_eq!(encoded.report.note_count, 1);
}
#[test]
fn independent_reader_confirms_silence_chords_channels_and_off_before_on() {
    let pattern = support::pattern(
        2000,
        vec![
            note(60, 21, 400, 700),
            note(64, 73, 400, 100),
            note(60, 94, 1100, 500),
        ],
    );
    let before = pattern.clone();
    let mut specification = spec(ExportPrecision::Exact);
    specification.channel = 15;
    specification.signature = (7, 8);
    let encoded = encode_pattern(&pattern, specification, &flag()).unwrap();
    let decoded = read(&encoded.bytes);
    assert_eq!(pattern, before);
    assert_eq!(decoded.ppq, DEFAULT_PPQ);
    assert_eq!(decoded.signature, (7, 3, 24, 8));
    assert_eq!(decoded.eot, 20);
    assert_eq!(
        decoded.notes,
        vec![(64, 73, 4, 5), (60, 21, 4, 11), (60, 94, 11, 16)]
    );
    assert!(decoded.edges.iter().all(|e| e.2 == 15));
    let boundary: Vec<_> = decoded.edges.iter().filter(|e| e.0 == 11).collect();
    assert!(!boundary[0].1 && boundary[1].1);
}
#[test]
fn round_reports_each_absolute_endpoint_and_eot_without_mutating_source() {
    let pattern = support::pattern(251, vec![note(60, 100, 49, 2)]);
    let before = pattern.clone();
    assert!(
        encode_pattern(&pattern, spec(ExportPrecision::Exact), &flag())
            .unwrap_err()
            .contains("exactement")
    );
    let encoded = encode_pattern(&pattern, spec(ExportPrecision::Round), &flag()).unwrap();
    let decoded = read(&encoded.bytes);
    assert_eq!(decoded.notes, vec![(60, 100, 0, 1)]);
    assert_eq!(decoded.eot, 3);
    assert_eq!(encoded.report.rounded_positions, 3);
    assert_eq!(encoded.report.max_error_ticks, 49);
    assert_eq!(pattern, before);
    let pattern = support::pattern(300, vec![note(61, 99, 150, 100)]);
    let encoded = encode_pattern(&pattern, spec(ExportPrecision::Round), &flag()).unwrap();
    let decoded = read(&encoded.bytes);
    assert_eq!(decoded.notes, vec![(61, 99, 2, 3)]);
    assert_eq!(encoded.report.max_error_ticks, 50);
    assert_eq!(encoded.report.rounded_positions, 2);
    assert!(
        encode_pattern(
            &support::pattern(100, vec![note(60, 100, 0, 49)]),
            spec(ExportPrecision::Round),
            &flag()
        )
        .unwrap_err()
        .contains("zéro")
    );
}
#[test]
fn same_keys_keep_original_on_chronology_when_round_collapses_unsorted_starts() {
    let pattern = support::pattern(400, vec![note(60, 20, 149, 151), note(60, 100, 101, 99)]);
    let encoded = encode_pattern(&pattern, spec(ExportPrecision::Round), &flag()).unwrap();
    let decoded = read(&encoded.bytes);
    assert_eq!(decoded.notes, vec![(60, 100, 1, 2), (60, 20, 1, 3)]);
    let reparsed = parse_smf(&encoded.bytes, ImportPolicy::RejectUnsupported, &flag()).unwrap();
    assert_eq!(
        reparsed.patterns[0].notes,
        vec![note(60, 100, 100, 100), note(60, 20, 100, 200)]
    );
}
#[test]
fn non_fifo_unison_ends_rejected_but_equal_ends_and_separate_keys_are_valid() {
    let invalid = pattern(500, vec![note(60, 20, 0, 300), note(60, 100, 100, 100)]);
    assert!(
        encode_pattern(&invalid, spec(ExportPrecision::Exact), &flag())
            .unwrap_err()
            .contains("FIFO")
    );
    let tied = pattern(500, vec![note(60, 20, 0, 300), note(60, 100, 100, 200)]);
    let decoded = read(
        &encode_pattern(&tied, spec(ExportPrecision::Exact), &flag())
            .unwrap()
            .bytes,
    );
    assert_eq!(decoded.notes, vec![(60, 20, 0, 3), (60, 100, 1, 3)]);
    let different = pattern(500, vec![note(60, 20, 0, 300), note(61, 100, 100, 100)]);
    assert!(encode_pattern(&different, spec(ExportPrecision::Exact), &flag()).is_ok());
    let equal_start_invalid = pattern(500, vec![note(60, 20, 0, 300), note(60, 100, 0, 200)]);
    assert!(encode_pattern(&equal_start_invalid, spec(ExportPrecision::Exact), &flag()).is_err());
}
#[test]
fn delta_u28_is_checked_and_absolute_position_may_exceed_it() {
    const MAX: i64 = 0x0fff_ffff;
    let p = pattern((MAX + 2) * 100, vec![note(60, 100, MAX * 100, 100)]);
    let decoded = read(
        &encode_pattern(&p, spec(ExportPrecision::Exact), &flag())
            .unwrap()
            .bytes,
    );
    assert_eq!(decoded.notes, vec![(60, 100, MAX as u64, (MAX + 1) as u64)]);
    assert_eq!(decoded.eot, (MAX + 2) as u64);
    let p = pattern((MAX + 3) * 100, vec![note(60, 100, (MAX + 1) * 100, 100)]);
    assert!(
        encode_pattern(&p, spec(ExportPrecision::Exact), &flag())
            .unwrap_err()
            .contains("u28")
    );
    let p = pattern((MAX + 1) * 100, vec![]);
    assert!(
        encode_pattern(&p, spec(ExportPrecision::Exact), &flag())
            .unwrap_err()
            .contains("u28")
    );
}
#[test]
fn tempo_is_rounded_and_reported_u24_overflow_never_masks() {
    let p = pattern(100, vec![]);
    let mut specification = spec(ExportPrecision::Exact);
    specification.tempo_milli_bpm = 137125;
    let encoded = encode_pattern(&p, specification, &flag()).unwrap();
    let expected = ((60_000_000_000u64 + 137125 / 2) / 137125) as u32;
    assert_eq!(encoded.report.tempo_microseconds, expected);
    assert_eq!(read(&encoded.bytes).tempo, expected);
    for tempo in [0, 1, 3576] {
        let mut specification = spec(ExportPrecision::Exact);
        specification.tempo_milli_bpm = tempo;
        assert!(encode_pattern(&p, specification, &flag()).is_err());
    }
}
#[test]
fn invalid_dimensions_values_and_addition_overflow_are_refused() {
    let valid = pattern(1000, vec![note(60, 100, 0, 100)]);
    let mut specification = spec(ExportPrecision::Exact);
    specification.channel = 16;
    assert!(encode_pattern(&valid, specification, &flag()).is_err());
    for signature in [(0, 4), (4, 0), (4, 3)] {
        let mut specification = spec(ExportPrecision::Exact);
        specification.signature = signature;
        assert!(encode_pattern(&valid, specification, &flag()).is_err());
    }
    for n in [
        note(128, 100, 0, 100),
        note(60, 0, 0, 100),
        note(60, 128, 0, 100),
        note(60, 100, -100, 100),
        note(60, 100, 0, 0),
        note(60, 100, 900, 200),
        note(60, 100, i64::MAX - 5, 10),
    ] {
        assert!(
            encode_pattern(
                &pattern(i64::MAX, vec![n]),
                spec(ExportPrecision::Round),
                &flag()
            )
            .is_err()
        );
    }
    for length in [0, -1, 1] {
        assert!(
            encode_pattern(
                &pattern(length, vec![]),
                spec(ExportPrecision::Round),
                &flag()
            )
            .is_err()
        );
    }
    let mut huge_name = valid;
    huge_name.name = "x".repeat(513);
    assert!(encode_pattern(&huge_name, spec(ExportPrecision::Exact), &flag()).is_err());
}
#[test]
fn empty_pattern_exports_extent_and_note_quota_is_exact() {
    let empty = pattern(1000, vec![]);
    let encoded = encode_pattern(&empty, spec(ExportPrecision::Exact), &flag()).unwrap();
    assert_eq!(encoded.report.note_count, 0);
    assert_eq!(read(&encoded.bytes).eot, 10);
    for count in [4096, 4097] {
        let p = pattern(
            (count as i64 + 1) * 100,
            (0..count)
                .map(|i| note(60, 100, i as i64 * 100, 100))
                .collect(),
        );
        let result = encode_pattern(&p, spec(ExportPrecision::Exact), &flag());
        if count == 4096 {
            let bytes = result.unwrap().bytes;
            assert_eq!(read(&bytes).notes.len(), count);
            assert!(bytes.len() < 100000);
        } else {
            assert!(result.unwrap_err().contains("quota"));
        }
    }
}
#[test]
fn export_cancellation_returns_no_encoded_payload() {
    let p = pattern(100, vec![]);
    assert!(
        encode_pattern(&p, spec(ExportPrecision::Exact), &AtomicBool::new(true))
            .unwrap_err()
            .contains("annulée")
    );
}
#[test]
fn round_does_not_hide_non_fifo_original_ends() {
    let original_non_fifo = pattern(500, vec![note(60, 20, 0, 249), note(60, 100, 100, 101)]);
    assert!(
        encode_pattern(&original_non_fifo, spec(ExportPrecision::Round), &flag())
            .unwrap_err()
            .contains("FIFO")
    );
    let original_fifo = pattern(500, vec![note(60, 20, 0, 201), note(60, 100, 100, 149)]);
    let bytes = encode_pattern(&original_fifo, spec(ExportPrecision::Round), &flag())
        .unwrap()
        .bytes;
    assert_eq!(read(&bytes).notes, vec![(60, 20, 0, 2), (60, 100, 1, 2)]);
}
