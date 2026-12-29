mod support;
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicBool, Ordering},
};
use studio_midi_file::{BeatTime, ImportPolicy, MAX_SMF_BYTES, parse_smf};
use support::*;
const STRICT: ImportPolicy = ImportPolicy::RejectUnsupported;
#[test]
fn smf0_preserves_initial_and_tail_silence_running_status_and_velocity() {
    let mut track = Vec::new();
    meta(&mut track, 0, 3, b"Melodie");
    event(&mut track, 480, &[0x92, 60, 93]);
    event(&mut track, 480, &[60, 0]);
    eot(&mut track, 480);
    let parsed = parse_smf(&smf(0, 480, &[track]), STRICT, &flag()).unwrap();
    let p = &parsed.patterns[0];
    assert_eq!(p.name, "Melodie · canal 3");
    assert_eq!(p.length.ticks(), 2_880_000);
    assert_eq!(p.notes, vec![note(60, 93, 960000, 960000)]);
    assert_eq!(parsed.report.ignored_events, 0);
}
#[test]
fn smf1_uses_source_track_channel_parts_and_reports_conductor_metas() {
    let mut conductor = Vec::new();
    meta(&mut conductor, 0, 0x51, &[7, 0xa1, 0x20]);
    meta(&mut conductor, 0, 0x58, &[3, 2, 24, 8]);
    meta(&mut conductor, 120, 0x51, &[9, 0x27, 0xc0]);
    eot(&mut conductor, 120);
    let mut music = Vec::new();
    meta(&mut music, 0, 3, b"Accord");
    event(&mut music, 0, &[0x90, 60, 101]);
    event(&mut music, 0, &[0x90, 64, 102]);
    event(&mut music, 0, &[0x91, 60, 73]);
    event(&mut music, 120, &[0x80, 60, 0]);
    event(&mut music, 0, &[0x80, 64, 0]);
    event(&mut music, 0, &[0x81, 60, 0]);
    eot(&mut music, 120);
    let parsed = parse_smf(&smf(1, 480, &[conductor, music]), STRICT, &flag()).unwrap();
    assert_eq!(parsed.patterns.len(), 2);
    assert_eq!(parsed.patterns[0].notes.len(), 2);
    assert_eq!(parsed.patterns[1].notes[0].velocity, 73);
    assert!(parsed.patterns[0].name.ends_with("canal 1"));
    assert!(parsed.patterns[1].name.ends_with("canal 2"));
    assert_eq!(parsed.report.source_tracks, 2);
    assert_eq!(parsed.report.tempo_events, 2);
    assert_eq!(parsed.report.signature_events, 1);
    assert!(
        parsed
            .report
            .warnings
            .iter()
            .any(|w| w.contains("tempo du projet"))
    );
    assert!(
        parsed
            .report
            .warnings
            .iter()
            .any(|w| w.contains("celle du projet"))
    );
}
#[test]
fn duplicate_keys_pair_fifo_without_merging_and_absolute_rounding_is_once() {
    let mut track = Vec::new();
    event(&mut track, 0, &[0x90, 60, 10]);
    event(&mut track, 1, &[0x90, 60, 20]);
    event(&mut track, 1, &[0x80, 60, 0]);
    event(&mut track, 1, &[0x80, 60, 0]);
    eot(&mut track, 0);
    let parsed = parse_smf(&smf(0, 1, &[track]), STRICT, &flag()).unwrap();
    assert_eq!(
        parsed.patterns[0].notes,
        vec![note(60, 10, 0, 1920000), note(60, 20, 960000, 1920000)]
    );
    for ppq in [1, 480, 32767] {
        let mut track = Vec::new();
        event(&mut track, 1, &[0x90, 60, 95]);
        event(&mut track, 1, &[0x80, 60, 0]);
        eot(&mut track, 1);
        let parsed = parse_smf(&smf(0, ppq, &[track]), STRICT, &flag()).unwrap();
        let p = &parsed.patterns[0];
        let round = |n: i128| ((n * 960000 + i128::from(ppq) / 2) / i128::from(ppq)) as i64;
        assert_eq!(p.notes[0].start.ticks(), round(1));
        assert_eq!(p.notes[0].length.ticks(), round(2) - round(1));
        assert_eq!(p.length.ticks(), round(3));
        if ppq == 32767 {
            assert_eq!(p.notes[0].length.ticks(), 30);
            assert!(parsed.report.warnings.iter().any(|w| w.contains("arrondi")));
        }
    }
}
#[test]
fn policies_explicitly_report_sustain_and_release_velocity_without_extending_notes() {
    let mut track = Vec::new();
    event(&mut track, 0, &[0x90, 60, 100]);
    event(&mut track, 1, &[0xb0, 64, 127]);
    event(&mut track, 1, &[0x80, 60, 75]);
    eot(&mut track, 5);
    let bytes = smf(0, 480, &[track]);
    let retained = parse_smf(&bytes, STRICT, &flag()).unwrap();
    assert_eq!(retained.patterns[0].notes[0].length.ticks(), 4000);
    assert_eq!(retained.patterns[0].controllers.len(), 1);
    let sustain = retained.patterns[0].controllers[0];
    assert_eq!(
        (sustain.channel, sustain.controller, sustain.value),
        (0, 64, 127)
    );
    assert_eq!(sustain.position.ticks(), 2000);
    assert_eq!(retained.report.ignored_events, 1);
    let parsed = parse_smf(&bytes, ImportPolicy::NotesOnly, &flag()).unwrap();
    assert_eq!(parsed.patterns[0].notes[0].length.ticks(), 4000);
    assert_eq!(parsed.patterns[0].length.ticks(), 14000);
    assert_eq!(parsed.report.ignored_events, 2);
    assert!(
        parsed
            .report
            .warnings
            .iter()
            .any(|w| w.contains("note-offs physiques"))
    );
    assert!(
        parsed
            .report
            .warnings
            .iter()
            .any(|w| w.contains("relâchement"))
    );
    let mut track = Vec::new();
    event(&mut track, 0, &[0x90, 60, 100]);
    event(&mut track, 1, &[0x80, 60, 64]);
    eot(&mut track, 1);
    let parsed = parse_smf(&smf(0, 480, &[track]), STRICT, &flag()).unwrap();
    assert_eq!(parsed.report.ignored_events, 1);
}
#[test]
fn unsupported_performance_categories_and_sysex_never_leak_payload_into_warnings() {
    let unsupported: [&[u8]; 7] = [
        &[0xc0, 3],
        &[0xe0, 1, 64],
        &[0xa0, 60, 90],
        &[0xd0, 90],
        &[0xf0, 6, b'S', b'E', b'C', b'R', b'E', b'T'],
        &[0xf7, 6, b'S', b'E', b'C', b'R', b'E', b'T'],
        &[0xff, 0x7f, 6, b'S', b'E', b'C', b'R', b'E', b'T'],
    ];
    for extra in unsupported {
        let mut track = Vec::new();
        event(&mut track, 0, extra);
        track.extend(sequential_notes(1));
        let bytes = smf(0, 480, &[track]);
        assert!(parse_smf(&bytes, STRICT, &flag()).is_err());
        let parsed = parse_smf(&bytes, ImportPolicy::NotesOnly, &flag()).unwrap();
        assert_eq!(parsed.report.ignored_events, 1);
        assert!(
            parsed
                .report
                .warnings
                .iter()
                .all(|w| w.len() <= 256 && !w.contains("SECRET"))
        );
        assert!(parsed.report.warnings.len() <= 16);
    }
}
#[test]
fn orphan_unfinished_zero_duration_and_cross_track_channel_pairs_fail_completely() {
    for (on, off) in [
        ([0x90, 60, 100], [0x80, 61, 0]),
        ([0x91, 60, 100], [0x80, 60, 0]),
    ] {
        let mut track = Vec::new();
        event(&mut track, 0, &on);
        event(&mut track, 1, &off);
        eot(&mut track, 0);
        assert!(parse_smf(&smf(0, 480, &[track]), ImportPolicy::NotesOnly, &flag()).is_err());
    }
    let mut orphan = Vec::new();
    event(&mut orphan, 1, &[0x80, 60, 0]);
    eot(&mut orphan, 1);
    assert!(parse_smf(&smf(0, 480, &[orphan.clone()]), STRICT, &flag()).is_err());
    let mut unfinished = Vec::new();
    event(&mut unfinished, 0, &[0x90, 60, 100]);
    eot(&mut unfinished, 10);
    assert!(parse_smf(&smf(1, 480, &[unfinished.clone(), orphan]), STRICT, &flag()).is_err());
    assert!(
        parse_smf(&smf(0, 480, &[unfinished]), STRICT, &flag())
            .unwrap_err()
            .contains("non terminées")
    );
    let mut zero = Vec::new();
    event(&mut zero, 0, &[0x90, 60, 100]);
    event(&mut zero, 0, &[0x80, 60, 0]);
    eot(&mut zero, 1);
    assert!(
        parse_smf(&smf(0, 480, &[zero]), STRICT, &flag())
            .unwrap_err()
            .contains("durée nulle")
    );
}
#[test]
fn exact_header_chunks_track_count_and_supported_timing_are_required() {
    let valid = smf(0, 480, &[sequential_notes(1)]);
    for offset in 0..valid.len() {
        assert!(
            parse_smf(&valid[..offset], STRICT, &flag()).is_err(),
            "truncated at {offset}"
        );
    }
    for (position, value) in [(7, 7), (9, 2), (11, 2), (12, 0x80), (12, 0), (13, 0)] {
        let mut changed = valid.clone();
        changed[position] = value;
        if position == 12 && value == 0 {
            changed[13] = 0;
        }
        if position == 13 && value == 0 {
            changed[12] = 0;
        }
        assert!(
            parse_smf(&changed, STRICT, &flag()).is_err(),
            "mutated {position}/{value}"
        );
    }
    let mut trailing = valid.clone();
    trailing.push(0);
    assert!(parse_smf(&trailing, STRICT, &flag()).is_err());
    let mut unknown = valid.clone();
    unknown[14..18].copy_from_slice(b"JUNK");
    assert!(parse_smf(&unknown, STRICT, &flag()).is_err());
    assert!(parse_smf(b"RIFF\x00\x00\x00\x00RMID", STRICT, &flag()).is_err());
    assert!(parse_smf(&smf(2, 480, &[sequential_notes(1)]), STRICT, &flag()).is_err());
    assert!(parse_smf(&smf(0, 0, &[sequential_notes(1)]), STRICT, &flag()).is_err());
    assert!(parse_smf(&smf(0, 32768, &[sequential_notes(1)]), STRICT, &flag()).is_err());
}
#[test]
fn wrapper_rejects_meta_extra_bytes_missing_or_nonfinal_eot_and_long_vlq() {
    let corrupt: [&[u8]; 9] = [
        &[0, 0xff, 0x2f, 1, 0],
        &[0, 0xff, 0x51, 4, 7, 0xa1, 0x20, 0],
        &[0, 0xff, 0x58, 5, 4, 2, 24, 8, 0],
        &[0, 0xff, 0x51, 2, 7, 0xa1],
        &[0, 0xff, 0x58, 3, 4, 2, 24],
        &[0x80, 0x80, 0x80, 0x80, 0, 0x90, 60, 90],
        &[0, 0xff, 1, 0x80, 0x80, 0x80, 0x80, 0],
        &[0, 0x90, 128, 90],
        &[0, 0xf8],
    ];
    for body in corrupt {
        let mut track = body.to_vec();
        eot(&mut track, 0);
        assert!(
            parse_smf(&smf(0, 480, &[track]), ImportPolicy::NotesOnly, &flag()).is_err(),
            "{body:?}"
        );
    }
    let missing = vec![0, 0x90, 60, 100, 1, 0x80, 60, 0];
    assert!(
        parse_smf(&smf(0, 480, &[missing]), STRICT, &flag())
            .unwrap_err()
            .contains("EOT")
    );
    let mut after = sequential_notes(1);
    after.extend_from_slice(&[0, 0x90, 60, 100]);
    assert!(parse_smf(&smf(0, 480, &[after]), STRICT, &flag()).is_err());
    for invalid in [[0, 0xff, 0x2f, 0, 0], [0, 0xff, 0x2f, 0, 0xff]] {
        assert!(parse_smf(&smf(0, 480, &[invalid.to_vec()]), STRICT, &flag()).is_err());
    }
}
#[test]
fn running_status_is_cancelled_by_each_meta_or_sysex_event() {
    for separator in [
        vec![0, 0xff, 1, 0],
        vec![0, 0xf0, 1, 0xf7],
        vec![0, 0xf7, 0],
    ] {
        let mut track = vec![0, 0x90, 60, 100];
        track.extend(separator);
        track.extend_from_slice(&[1, 60, 0]);
        eot(&mut track, 0);
        assert!(
            parse_smf(&smf(0, 480, &[track]), ImportPolicy::NotesOnly, &flag())
                .unwrap_err()
                .contains("Running status")
        );
    }
}
#[test]
fn name_utf8_and_suffix_are_bounded_without_payload_in_warnings() {
    let mut track = Vec::new();
    let mut name = "🎹".repeat(300).into_bytes();
    name.extend_from_slice(&[0xff, 0, 10]);
    meta(&mut track, 0, 3, &name);
    track.extend(sequential_notes(1));
    let parsed = parse_smf(&smf(0, 480, &[track]), STRICT, &flag()).unwrap();
    let name = &parsed.patterns[0].name;
    assert!(name.len() <= 512);
    assert!(name.ends_with("canal 1"));
    assert!(!name.contains('\0'));
    assert!(parsed.report.warnings.iter().any(|w| w.contains("Noms")));
    assert!(parsed.report.warnings.iter().all(|w| w.len() <= 256));
    let mut track = Vec::new();
    meta(&mut track, 0, 3, &[0xff, 0x80, 0]);
    track.extend(sequential_notes(1));
    assert!(
        parse_smf(&smf(0, 480, &[track]), STRICT, &flag())
            .unwrap()
            .patterns[0]
            .name
            .len()
            <= 512
    );
}
#[test]
fn quota_per_part_and_global_count_include_all_admitted_note_ons() {
    let parsed = parse_smf(&smf(0, 480, &[sequential_notes(4096)]), STRICT, &flag()).unwrap();
    assert_eq!(parsed.patterns[0].notes.len(), 4096);
    assert!(
        parse_smf(&smf(0, 480, &[sequential_notes(4097)]), STRICT, &flag())
            .unwrap_err()
            .contains("4096")
    );
    let mut unfinished = Vec::new();
    for _ in 0..4097 {
        event(&mut unfinished, 0, &[0x90, 60, 100]);
    }
    eot(&mut unfinished, 1);
    assert!(
        parse_smf(&smf(0, 480, &[unfinished]), STRICT, &flag())
            .unwrap_err()
            .contains("4096")
    );
    for total in [100000, 100001] {
        let mut remaining = total;
        let mut tracks = Vec::new();
        while remaining > 0 {
            let n = remaining.min(4096);
            tracks.push(sequential_notes(n));
            remaining -= n;
        }
        let parsed = parse_smf(&smf(1, 480, &tracks), STRICT, &flag());
        if total == 100000 {
            assert_eq!(
                parsed
                    .unwrap()
                    .patterns
                    .iter()
                    .map(|p| p.notes.len())
                    .sum::<usize>(),
                100000
            );
        } else {
            assert!(parsed.unwrap_err().contains("100000"));
        }
    }
}
#[test]
fn quota_tracks_and_useful_parts_are_exact() {
    let mut empty = Vec::new();
    eot(&mut empty, 0);
    let mut tracks = vec![empty.clone(); 256];
    tracks[0] = sequential_notes(1);
    assert_eq!(
        parse_smf(&smf(1, 480, &tracks), STRICT, &flag())
            .unwrap()
            .report
            .source_tracks,
        256
    );
    tracks.push(empty);
    assert!(
        parse_smf(&smf(1, 480, &tracks), STRICT, &flag())
            .unwrap_err()
            .contains("256")
    );
    let mut tracks = Vec::new();
    for _ in 0..4 {
        let mut track = Vec::new();
        for c in 0..16 {
            event(&mut track, 0, &[0x90 | c, 60, 100]);
        }
        for c in 0..16 {
            event(&mut track, u32::from(c == 0), &[0x80 | c, 60, 0]);
        }
        eot(&mut track, 0);
        tracks.push(track);
    }
    assert_eq!(
        parse_smf(&smf(1, 480, &tracks), STRICT, &flag())
            .unwrap()
            .patterns
            .len(),
        64
    );
    tracks.push(sequential_notes(1));
    assert!(
        parse_smf(&smf(1, 480, &tracks), STRICT, &flag())
            .unwrap_err()
            .contains("64 parties")
    );
}
fn many_events(total: usize) -> Vec<u8> {
    let mut track = Vec::with_capacity(total * 4);
    for _ in 0..total - 3 {
        track.extend_from_slice(&[0, 0xff, 1, 0]);
    }
    track.extend(sequential_notes(1));
    smf(0, 480, &[track])
}
#[test]
fn event_and_byte_quotas_are_exact_before_collection() {
    let parsed = parse_smf(&many_events(1_000_000), STRICT, &flag()).unwrap();
    assert_eq!(parsed.report.ignored_events, 999997);
    assert!(
        parse_smf(&many_events(1_000_001), STRICT, &flag())
            .unwrap_err()
            .contains("million")
    );
    let mut track = Vec::new();
    meta(&mut track, 0, 1, &vec![0; MAX_SMF_BYTES - 41]);
    track.extend(sequential_notes(1));
    let bytes = smf(0, 480, &[track]);
    assert_eq!(bytes.len(), MAX_SMF_BYTES);
    assert_eq!(
        parse_smf(&bytes, STRICT, &flag()).unwrap().patterns.len(),
        1
    );
    let mut bytes = bytes;
    bytes.push(0);
    assert!(
        parse_smf(&bytes, STRICT, &flag())
            .unwrap_err()
            .contains("8 MiB")
    );
}
#[test]
fn overflow_of_absolute_studio_position_is_rejected_before_note_collection() {
    let mut track = sequential_notes(1);
    track.truncate(track.len() - 4);
    for _ in 0..36000 {
        meta(&mut track, 0x0fff_ffff, 1, &[]);
    }
    eot(&mut track, 0);
    assert!(
        parse_smf(&smf(0, 1, &[track]), STRICT, &flag())
            .unwrap_err()
            .contains("déborde BeatTime")
    );
}
#[test]
fn cancellation_before_and_during_large_scan_returns_no_partial_patterns() {
    let cancel = AtomicBool::new(true);
    assert!(
        parse_smf(&smf(0, 480, &[sequential_notes(1)]), STRICT, &cancel)
            .unwrap_err()
            .contains("annulée")
    );
    let bytes = many_events(1_000_000);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let started = Arc::new(Barrier::new(2));
    let worker_started = Arc::clone(&started);
    let worker = std::thread::spawn(move || {
        worker_started.wait();
        parse_smf(&bytes, STRICT, &worker_cancel)
    });
    started.wait();
    std::thread::sleep(std::time::Duration::from_millis(1));
    cancel.store(true, Ordering::Release);
    assert!(worker.join().unwrap().unwrap_err().contains("annulée"));
}
#[test]
fn malformed_byte_variations_do_not_panic_or_return_partial_data() {
    let base = smf(0, 480, &[sequential_notes(2)]);
    let mut state = 0x139abadu64;
    for _ in 0..2000 {
        let mut bytes = base.clone();
        for _ in 0..3 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let i = (state as usize) % bytes.len();
            bytes[i] = (state >> 32) as u8;
        }
        let outcome =
            std::panic::catch_unwind(|| parse_smf(&bytes, ImportPolicy::NotesOnly, &flag()));
        assert!(outcome.is_ok());
        if let Ok(parsed) = outcome.unwrap() {
            assert!(
                parsed
                    .patterns
                    .iter()
                    .all(|p| p.notes.iter().all(|n| n.length > BeatTime::ZERO))
            );
        }
    }
}
