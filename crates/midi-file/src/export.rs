//! Closed SMF0/1 note and controller writer: full statuses, no implicit masking or I/O.
use crate::validation::{MAX_DELTA, check_cancel};
use crate::{
    DEFAULT_PPQ, EncodedMidi, ExportPrecision, ExportReport, ExportSpec, MAX_SMF_BYTES,
    NotePatternInput,
};
use std::sync::atomic::AtomicBool;
use studio_domain::MAX_PATTERN_CONTROLLERS;
use studio_realtime_contracts::{MAX_PATTERN_NOTES, TICKS_PER_BEAT};
struct Note {
    start: u64,
    end: u64,
    original_start: i64,
    original_end: i64,
    index: usize,
    key: u8,
    velocity: u8,
}
#[derive(Clone, Copy)]
enum EdgeKind {
    Controller(u8, u8, u8),
    Off(u8),
    On(u8, u8),
}
struct Edge {
    at: u64,
    rank: usize,
    kind: EdgeKind,
}
fn position(
    ticks: i64,
    precision: ExportPrecision,
    report: &mut ExportReport,
) -> Result<u64, String> {
    if ticks < 0 {
        return Err("Position MIDI négative".into());
    }
    let quantum = TICKS_PER_BEAT / i64::from(DEFAULT_PPQ);
    let n = i128::from(ticks);
    let q = i128::from(quantum);
    if precision == ExportPrecision::Exact && n % q != 0 {
        return Err(
            "Position non représentable exactement à PPQ9600 ; choisir Round explicitement".into(),
        );
    }
    let result = (n + q / 2) / q;
    let difference = (result * q - n).unsigned_abs();
    if difference != 0 {
        report.rounded_positions += 1;
        report.max_error_ticks = report.max_error_ticks.max(difference as u64);
    }
    u64::try_from(result).map_err(|_| "Position SMF débordée".into())
}
fn vlq(value: u64, out: &mut Vec<u8>) -> Result<(), String> {
    if value > MAX_DELTA {
        return Err("Delta/longueur SMF dépasse u28 (quatre octets VLQ)".into());
    }
    let mut data = [0u8; 4];
    let mut i = 3;
    let mut remaining = value;
    data[i] = (remaining & 127) as u8;
    while {
        remaining >>= 7;
        remaining != 0
    } {
        i -= 1;
        data[i] = ((remaining & 127) as u8) | 128;
    }
    out.extend_from_slice(&data[i..]);
    Ok(())
}
/// Export a frozen local pattern. Round reports absolute starts/ends/CC/EOT, with
/// <=50 Studio ticks of error per position; duration error may reach 100 ticks.
pub fn encode_pattern(
    pattern: &NotePatternInput,
    spec: ExportSpec,
    cancel: &AtomicBool,
) -> Result<EncodedMidi, String> {
    encode_track(pattern, spec, true, cancel)
}

/// SMF1 preserves the channel of each part. Only the first track carries
/// the project tempo and meter. No playback offset is added to the patterns.
pub fn encode_patterns(
    patterns: &[NotePatternInput],
    precision: ExportPrecision,
    tempo_milli_bpm: u32,
    signature: (u8, u8),
    cancel: &AtomicBool,
) -> Result<EncodedMidi, String> {
    use studio_domain::MAX_PROJECT_CONTROLLERS;
    use studio_realtime_contracts::MAX_PROJECT_NOTES;
    check_cancel(cancel)?;
    if patterns.is_empty() || patterns.len() > crate::validation::MAX_PARTS {
        return Err("SMF1 exige 1 à 64 parties".into());
    }
    let mut total_notes = 0usize;
    let mut total_cc = 0usize;
    let mut parts = 0u32;
    for pattern in patterns {
        check_cancel(cancel)?;
        if pattern.channel > 15
            || pattern.notes.len() > MAX_PATTERN_NOTES
            || pattern.controllers.len() > MAX_PATTERN_CONTROLLERS
            || (pattern.notes.is_empty() && pattern.controllers.is_empty())
        {
            return Err("Partie MIDI vide, canal ou dimensions hors limites".into());
        }
        total_notes += pattern.notes.len();
        total_cc += pattern.controllers.len();
        let mut channels = if pattern.notes.is_empty() {
            0u16
        } else {
            1u16 << pattern.channel
        };
        for cc in &pattern.controllers {
            if cc.channel > 15 {
                return Err("Canal CC invalide".into());
            }
            channels |= 1u16 << cc.channel;
        }
        parts += channels.count_ones();
        if total_notes > MAX_PROJECT_NOTES
            || total_cc > MAX_PROJECT_CONTROLLERS
            || parts > crate::validation::MAX_PARTS as u32
        {
            return Err("SMF1 hors limites de parties, notes ou contrôleurs".into());
        }
    }
    let spec = |pattern: &NotePatternInput| ExportSpec {
        channel: pattern.channel,
        precision,
        tempo_milli_bpm,
        signature,
    };
    let mut output = encode_track(&patterns[0], spec(&patterns[0]), true, cancel)?;
    output.bytes[8..10].copy_from_slice(&1u16.to_be_bytes());
    output.bytes[10..12].copy_from_slice(&(patterns.len() as u16).to_be_bytes());
    for pattern in &patterns[1..] {
        let next = encode_track(pattern, spec(pattern), false, cancel)?;
        let chunk = next.bytes.get(14..).ok_or("En-tête SMF absent")?;
        if output.bytes.len() + chunk.len() > MAX_SMF_BYTES {
            return Err("Export MIDI dépassant 8 Mio".into());
        }
        output.bytes.extend_from_slice(chunk);
        output.report.note_count += next.report.note_count;
        output.report.controller_count += next.report.controller_count;
        output.report.rounded_positions += next.report.rounded_positions;
        output.report.max_error_ticks = output
            .report
            .max_error_ticks
            .max(next.report.max_error_ticks);
    }
    check_cancel(cancel)?;
    Ok(output)
}

fn encode_track(
    pattern: &NotePatternInput,
    spec: ExportSpec,
    include_tempo: bool,
    cancel: &AtomicBool,
) -> Result<EncodedMidi, String> {
    check_cancel(cancel)?;
    if spec.channel > 15 {
        return Err("Canal MIDI hors 0..15".into());
    }
    if !(1..=32767).contains(&DEFAULT_PPQ) {
        return Err("PPQ export déborde u15".into());
    }
    if pattern.channel > 15
        || pattern.controllers.len() > MAX_PATTERN_CONTROLLERS
        || pattern.notes.len() > MAX_PATTERN_NOTES
        || pattern.name.len() > 512
        || pattern.length.ticks() <= 0
    {
        return Err("Motif MIDI invalide (longueur, canal, nom ou quota de notes et CC)".into());
    }
    if spec.tempo_milli_bpm == 0 {
        return Err("Tempo nul non exportable".into());
    }
    let tempo =
        (60_000_000_000u64 + u64::from(spec.tempo_milli_bpm) / 2) / u64::from(spec.tempo_milli_bpm);
    if tempo == 0 || tempo > 0xff_ffff {
        return Err("Tempo microsecondes/quart déborde u24".into());
    }
    let (numerator, denominator) = spec.signature;
    if numerator == 0 || !denominator.is_power_of_two() {
        return Err("Métrique MIDI invalide".into());
    }
    let mut report = ExportReport {
        note_count: pattern.notes.len(),
        controller_count: pattern.controllers.len(),
        rounded_positions: 0,
        max_error_ticks: 0,
        tempo_microseconds: tempo as u32,
    };
    let end = position(pattern.length.ticks(), spec.precision, &mut report)?;
    if end == 0 {
        return Err("Longueur du pattern arrondie à zéro".into());
    }
    let mut notes = Vec::with_capacity(pattern.notes.len());
    for (index, note) in pattern.notes.iter().enumerate() {
        check_cancel(cancel)?;
        let original_end = note
            .start
            .ticks()
            .checked_add(note.length.ticks())
            .ok_or("Fin de note débordée")?;
        if note.key > 127
            || note.velocity == 0
            || note.velocity > 127
            || note.start.ticks() < 0
            || note.length.ticks() <= 0
            || original_end > pattern.length.ticks()
        {
            return Err("Note MIDI incohérente ou hors du pattern".into());
        }
        let start = position(note.start.ticks(), spec.precision, &mut report)?;
        let finish = position(original_end, spec.precision, &mut report)?;
        if finish <= start {
            return Err("Durée de note arrondie à zéro".into());
        }
        notes.push(Note {
            start,
            end: finish,
            original_start: note.start.ticks(),
            original_end,
            index,
            key: note.key,
            velocity: note.velocity,
        });
    }
    check_cancel(cancel)?;
    // Original chronology remains the tie breaker if Round collapses starts.
    notes.sort_unstable_by_key(|n| (n.start, n.original_start, n.index));
    let mut previous_end = [None; 128];
    let mut previous_original_end = [None; 128];
    let mut edges = Vec::with_capacity(notes.len() * 2 + pattern.controllers.len());
    // Map the primary channel together with its notes. Keep other channels
    // intact, refusing a remap that would collapse two independent CC streams.
    let mut previous_cc = 0;
    for (rank, cc) in pattern.controllers.iter().enumerate() {
        check_cancel(cancel)?;
        if !cc.valid_for(pattern.length) || cc.position.ticks() < previous_cc {
            return Err("Événement CC non valide ou mal ordonné".into());
        }
        let channel = if cc.channel == pattern.channel {
            spec.channel
        } else if cc.channel == spec.channel {
            return Err("Ce canal de sortie fusionnerait deux flux de contrôleurs".into());
        } else {
            cc.channel
        };
        previous_cc = cc.position.ticks();
        edges.push(Edge {
            at: position(previous_cc, spec.precision, &mut report)?,
            rank,
            kind: EdgeKind::Controller(channel, cc.controller, cc.value),
        });
    }
    for (rank, note) in notes.iter().enumerate() {
        check_cancel(cancel)?;
        let previous = &mut previous_end[usize::from(note.key)];
        let original = &mut previous_original_end[usize::from(note.key)];
        if previous.is_some_and(|end| end > note.end)
            || original.is_some_and(|end| end > note.original_end)
        {
            return Err("Unisons aux fins non FIFO : roundtrip MIDI ambigu".into());
        }
        *previous = Some(note.end);
        *original = Some(note.original_end);
        edges.push(Edge {
            at: note.start,
            rank,
            kind: EdgeKind::On(note.key, note.velocity),
        });
        edges.push(Edge {
            at: note.end,
            rank,
            kind: EdgeKind::Off(note.key),
        });
    }
    edges.sort_unstable_by_key(|e| {
        (
            e.at,
            match e.kind {
                EdgeKind::Controller(..) => 0,
                EdgeKind::Off(_) => 1,
                EdgeKind::On(..) => 2,
            },
            e.rank,
        )
    });
    check_cancel(cancel)?;
    // Maximum fourteen bytes per note pair, plus bounded textual/meta/header
    // overhead. Validate before reserving; no payload-sized unchecked reserve.
    let capacity = 22 + pattern.name.len() + 256 + notes.len() * 16 + pattern.controllers.len() * 7;
    if capacity > MAX_SMF_BYTES {
        return Err("Export MIDI dépasse 8 MiB".into());
    }
    let mut bytes = Vec::with_capacity(capacity);
    bytes.extend_from_slice(b"MThd\0\0\0\x06\0\0\0\x01");
    bytes.extend_from_slice(&DEFAULT_PPQ.to_be_bytes());
    bytes.extend_from_slice(b"MTrk\0\0\0\0");
    bytes.extend_from_slice(&[0, 0xff, 3]);
    vlq(pattern.name.len() as u64, &mut bytes)?;
    bytes.extend_from_slice(pattern.name.as_bytes());
    if include_tempo {
        bytes.extend_from_slice(&[
            0,
            0xff,
            0x51,
            3,
            (tempo >> 16) as u8,
            (tempo >> 8) as u8,
            tempo as u8,
        ]);
        bytes.extend_from_slice(&[
            0,
            0xff,
            0x58,
            4,
            numerator,
            denominator.trailing_zeros() as u8,
            24,
            8,
        ]);
    }
    let mut previous = 0;
    for edge in edges {
        check_cancel(cancel)?;
        vlq(
            edge.at
                .checked_sub(previous)
                .ok_or("Ordre d’événements MIDI incohérent")?,
            &mut bytes,
        )?;
        previous = edge.at;
        match edge.kind {
            EdgeKind::Controller(channel, controller, value) => {
                bytes.extend_from_slice(&[0xb0 | channel, controller, value])
            }
            EdgeKind::Off(key) => bytes.extend_from_slice(&[0x80 | spec.channel, key, 0]),
            EdgeKind::On(key, velocity) => {
                bytes.extend_from_slice(&[0x90 | spec.channel, key, velocity])
            }
        };
    }
    vlq(
        end.checked_sub(previous)
            .ok_or("EOT avant la dernière note")?,
        &mut bytes,
    )?;
    bytes.extend_from_slice(&[0xff, 0x2f, 0]);
    let length = u32::try_from(bytes.len() - 22).map_err(|_| "Longueur de chunk SMF débordée")?;
    bytes[18..22].copy_from_slice(&length.to_be_bytes());
    check_cancel(cancel)?;
    Ok(EncodedMidi { bytes, report })
}
