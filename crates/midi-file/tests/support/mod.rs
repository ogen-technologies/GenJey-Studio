#![allow(dead_code)]
use std::sync::atomic::AtomicBool;
use studio_midi_file::{BeatTime, ExportPrecision, ExportSpec, NoteInput, NotePatternInput};
pub fn flag() -> AtomicBool {
    AtomicBool::new(false)
}
pub fn vlq(mut value: u32) -> Vec<u8> {
    let mut reversed = vec![(value & 127) as u8];
    value >>= 7;
    while value != 0 {
        reversed.push((value & 127) as u8 | 128);
        value >>= 7;
    }
    reversed.reverse();
    reversed
}
pub fn event(out: &mut Vec<u8>, delta: u32, body: &[u8]) {
    out.extend(vlq(delta));
    out.extend_from_slice(body);
}
pub fn meta(out: &mut Vec<u8>, delta: u32, kind: u8, payload: &[u8]) {
    out.extend(vlq(delta));
    out.extend_from_slice(&[0xff, kind]);
    out.extend(vlq(payload.len() as u32));
    out.extend_from_slice(payload);
}
pub fn eot(out: &mut Vec<u8>, delta: u32) {
    meta(out, delta, 0x2f, &[]);
}
pub fn smf(format: u16, ppq: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"MThd\0\0\0\x06".to_vec();
    bytes.extend(format.to_be_bytes());
    bytes.extend((tracks.len() as u16).to_be_bytes());
    bytes.extend(ppq.to_be_bytes());
    for track in tracks {
        bytes.extend_from_slice(b"MTrk");
        bytes.extend((track.len() as u32).to_be_bytes());
        bytes.extend_from_slice(track);
    }
    bytes
}
pub fn sequential_notes(count: usize) -> Vec<u8> {
    let mut track = Vec::new();
    for _ in 0..count {
        event(&mut track, 0, &[0x90, 60, 100]);
        event(&mut track, 1, &[0x80, 60, 0]);
    }
    eot(&mut track, 1);
    track
}
pub fn note(key: u8, velocity: u8, start: i64, length: i64) -> NoteInput {
    NoteInput {
        key,
        velocity,
        start: BeatTime::from_ticks(start),
        length: BeatTime::from_ticks(length),
    }
}
pub fn pattern(length: i64, notes: Vec<NoteInput>) -> NotePatternInput {
    NotePatternInput {
        channel: 0,
        controllers: vec![],
        name: "X".into(),
        length: BeatTime::from_ticks(length),
        notes,
    }
}
pub fn spec(precision: ExportPrecision) -> ExportSpec {
    ExportSpec {
        channel: 0,
        precision,
        tempo_milli_bpm: 120000,
        signature: (4, 4),
    }
}
