//! MIDI journals v1 and v2: bounded explicit LE records, never native Rust memory layouts.
use super::{MidiRecordedControl, MidiRecordedNote, MidiRecordingReceipt};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
    path::PathBuf,
};
use studio_realtime_contracts::{
    CaptureLoop, EngineEpoch, EngineFrame, LiveEvent, LiveNoteHandle, LiveRoute, LiveTarget,
    MAX_LIVE_EVENTS_PER_BLOCK, MAX_LIVE_HELD_NOTES, MAX_MIDI_CAPTURE_CC, MAX_MIDI_CAPTURE_NOTES,
    MetronomeProgram, MidiCaptureBlock, MidiCaptureEndReason, MidiCaptureId, MidiCaptureOptions,
    MidiCaptureStamp, MidiCaptureStart, MidiCaptureTerminal, MidiCapturedControl,
    MidiRecordingSpec, ProjectRevision, TransportPosition,
};
pub(super) const NAME: &str = "midi.journal";
pub(super) const HEADER_BYTES: u64 = 192;
pub(super) const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PAYLOAD: usize = 32 + 27 * MAX_LIVE_EVENTS_PER_BLOCK;
const TERMINAL_BYTES: u64 = 96;
const MAGIC: &[u8; 8] = b"STUMID01";
fn put32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
fn put64(bytes: &mut Vec<u8>, value: u64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
struct Cursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }
    fn u32(&mut self) -> Option<u32> {
        let n = u32::from_le_bytes(
            self.bytes
                .get(self.offset..self.offset + 4)?
                .try_into()
                .ok()?,
        );
        self.offset += 4;
        Some(n)
    }
    fn u64(&mut self) -> Option<u64> {
        let n = u64::from_le_bytes(
            self.bytes
                .get(self.offset..self.offset + 8)?
                .try_into()
                .ok()?,
        );
        self.offset += 8;
        Some(n)
    }
}
pub(super) fn header(spec: MidiRecordingSpec) -> Result<Vec<u8>, String> {
    spec.validate().map_err(str::to_owned)?;
    let route = spec.route();
    let clock = spec.clock();
    let mut bytes = Vec::with_capacity(192);
    bytes.extend_from_slice(MAGIC);
    put32(&mut bytes, 2);
    put32(&mut bytes, 192);
    for n in [
        spec.id().0,
        spec.revision().0,
        route.session,
        route.stream,
        route.epoch.0,
    ] {
        put64(&mut bytes, n);
    }
    put32(&mut bytes, route.sample_rate);
    put32(&mut bytes, clock.tempo_milli_bpm());
    for n in [route.target.track, route.target.device, spec.cut_serial()] {
        put64(&mut bytes, n);
    }
    let (numerator, denominator) = clock.time_signature();
    put32(&mut bytes, u32::from(numerator));
    put32(&mut bytes, u32::from(denominator));
    let options = spec.options();
    for span in [options.loop_range, options.punch] {
        put64(&mut bytes, span.map_or(0, |r| r.start.0 as u64));
        put64(&mut bytes, span.map_or(0, |r| r.end.0 as u64));
    }
    bytes.extend_from_slice(&[options.count_in, options.channel]);
    bytes.extend_from_slice(&[0; 30]);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    Ok(bytes)
}
fn read_header(file: &mut File) -> Result<(MidiRecordingSpec, bool), String> {
    let mut bytes = [0; 192];
    file.read_exact(&mut bytes)
        .map_err(|e| format!("En-tête MIDI incomplet : {e}"))?;
    let v2 = bytes[8..12] == 2_u32.to_le_bytes();
    if &bytes[..8] != MAGIC
        || !v2 && bytes[8..12] != 1_u32.to_le_bytes()
        || bytes[12..16] != 192_u32.to_le_bytes()
        || (!v2 && bytes[96..160] != [0; 64])
        || bytes[130..160] != [0; 30]
        || Sha256::digest(&bytes[..160])[..] != bytes[160..]
    {
        return Err("Version, champs réservés ou checksum d’en-tête MIDI invalide".into());
    }
    let mut c = Cursor::new(&bytes[16..96]);
    let id = MidiCaptureId(c.u64().ok_or("ID MIDI absent")?);
    let revision = ProjectRevision(c.u64().ok_or("Révision MIDI absente")?);
    let session = c.u64().ok_or("Session MIDI absente")?;
    let stream = c.u64().ok_or("Stream MIDI absent")?;
    let epoch = EngineEpoch(c.u64().ok_or("Époque MIDI absente")?);
    let sample_rate = c.u32().ok_or("Fréquence MIDI absente")?;
    let tempo = c.u32().ok_or("Tempo MIDI absent")?;
    let track = c.u64().ok_or("Piste MIDI absente")?;
    let device = c.u64().ok_or("Device MIDI absent")?;
    let serial = c.u64().ok_or("Serial MIDI absent")?;
    let numerator = u8::try_from(c.u32().ok_or("Métrique MIDI absente")?)
        .map_err(|_| "Métrique MIDI débordante")?;
    let denominator = u8::try_from(c.u32().ok_or("Métrique MIDI absente")?)
        .map_err(|_| "Métrique MIDI débordante")?;
    let clock = MetronomeProgram::new(tempo, numerator, denominator)
        .map_err(|_| "Horloge MIDI invalide")?;
    let mut fields = Cursor::new(&bytes[96..128]);
    let mut read_range = || -> Result<Option<CaptureLoop>, String> {
        let start = TransportPosition(fields.u64().ok_or("Début de plage absent")? as i64);
        let end = TransportPosition(fields.u64().ok_or("Fin de plage absente")? as i64);
        Ok((start.0 != 0 || end.0 != 0).then_some(CaptureLoop { start, end }))
    };
    let options = MidiCaptureOptions {
        loop_range: read_range()?,
        punch: read_range()?,
        count_in: bytes[128],
        channel: bytes[129],
    };
    let spec = MidiRecordingSpec::new(
        id,
        revision,
        LiveRoute {
            session,
            stream,
            epoch,
            sample_rate,
            target: LiveTarget { track, device },
        },
        serial,
        clock,
    )?
    .with_options(options)?;
    Ok((spec, v2))
}
fn record(kind: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(40 + payload.len());
    put32(&mut bytes, kind);
    put32(&mut bytes, payload.len() as u32);
    bytes.extend_from_slice(payload);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    bytes
}
pub(super) fn block_record(block: MidiCaptureBlock) -> Vec<u8> {
    let stamp = block.stamp();
    let mut payload = Vec::with_capacity(32 + 24 * block.events().len());
    for n in [
        stamp.sequence,
        stamp.engine_start.0,
        stamp.transport_start.0 as u64,
    ] {
        put64(&mut payload, n);
    }
    put32(&mut payload, stamp.frames);
    put32(&mut payload, block.events().len() as u32);
    for event in block.events() {
        match *event {
            LiveEvent::NoteOn {
                offset,
                id,
                key,
                velocity,
            } => {
                put32(&mut payload, 1);
                put32(&mut payload, offset);
                put64(&mut payload, id.occurrence);
                put32(&mut payload, u32::from(key));
                put32(&mut payload, u32::from(velocity));
            }
            LiveEvent::NoteOff { offset, id } => {
                put32(&mut payload, 2);
                put32(&mut payload, offset);
                put64(&mut payload, id.occurrence);
                put32(&mut payload, 0);
                put32(&mut payload, 0);
            }
        }
    }
    for c in block.controls() {
        payload.extend_from_slice(&[c.channel, c.controller, c.value]);
    }
    record(if block.controls().is_empty() { 1 } else { 3 }, &payload)
}
pub(super) fn terminal_record(t: MidiCaptureTerminal) -> Vec<u8> {
    let mut payload = Vec::with_capacity(56);
    for n in [
        t.last_sequence,
        t.events_captured,
        t.engine_end.0,
        t.transport_end.0 as u64,
    ] {
        put64(&mut payload, n);
    }
    put32(&mut payload, t.reason as u32);
    put32(&mut payload, u32::from(t.first_missing.is_some()));
    put64(&mut payload, t.first_missing.map_or(0, |n| n.0));
    put32(&mut payload, u32::from(t.lost_frames.is_some()));
    put32(&mut payload, t.lost_frames.unwrap_or(0));
    record(2, &payload)
}
pub(super) fn write_record(file: &mut File, bytes: &[u8], written: u64) -> Result<u64, String> {
    let next = written
        .checked_add(bytes.len() as u64)
        .ok_or("Taille MIDI débordante")?;
    if next
        .checked_add(TERMINAL_BYTES)
        .is_none_or(|n| n > MAX_BYTES)
    {
        return Err("Limite du journal MIDI 128 MiB atteinte ; préfixe conservé".into());
    }
    file.write_all(bytes)
        .map_err(|e| format!("Écriture du journal MIDI : {e}"))?;
    Ok(next)
}
#[derive(Clone, Copy)]
struct Active {
    id: LiveNoteHandle,
    index: usize,
}
pub(super) struct Prefix {
    pub(super) spec: MidiRecordingSpec,
    pub(super) sequence: u64,
    pub(super) events: u64,
    pub(super) start: Option<MidiCaptureStart>,
    pub(super) next: Option<MidiCaptureStart>,
    pub(super) terminal: Option<MidiCaptureTerminal>,
    notes: Vec<MidiRecordedNote>,
    controllers: Vec<MidiRecordedControl>,
    elapsed: u64,
    seen: BTreeSet<LiveNoteHandle>,
    active: [Option<Active>; MAX_LIVE_HELD_NOTES],
}
impl Prefix {
    pub(super) fn new(spec: MidiRecordingSpec) -> Self {
        Self {
            spec,
            sequence: 0,
            events: 0,
            start: None,
            next: None,
            terminal: None,
            notes: Vec::new(),
            controllers: Vec::new(),
            elapsed: 0,
            seen: BTreeSet::new(),
            active: [None; MAX_LIVE_HELD_NOTES],
        }
    }
    pub(super) fn validate_block(&self, block: MidiCaptureBlock) -> Result<(), String> {
        let s = block.stamp();
        if s.spec != self.spec
            || self.sequence.checked_add(1) != Some(s.sequence)
            || self.next.is_some_and(|n| {
                n.engine_frame != s.engine_start || n.transport != s.transport_start
            })
            || self.controllers.len() + block.controls().len() > MAX_MIDI_CAPTURE_CC
            || self
                .events
                .checked_add(block.events().len() as u64)
                .is_none_or(|n| n > 8192 + self.controllers.len() as u64)
        {
            return Err("Séquence, route ou horloge MIDI discontinue".into());
        }
        MidiCaptureBlock::new(s, block.events()).map_err(str::to_owned)?;
        let mut active = self.active.map(|slot| slot.map(|n| n.id));
        let mut new_ids = [None; MAX_LIVE_EVENTS_PER_BLOCK];
        let mut ons = 0;
        for e in block.events() {
            match *e {
                LiveEvent::NoteOn { id, .. } => {
                    if self.seen.contains(&id)
                        || new_ids.contains(&Some(id))
                        || self.notes.len() + ons >= MAX_MIDI_CAPTURE_NOTES as usize
                    {
                        return Err("Occurrence MIDI dupliquée ou limite de notes atteinte".into());
                    }
                    let slot = active
                        .iter_mut()
                        .find(|slot| slot.is_none())
                        .ok_or("Plus de 64 notes MIDI tenues")?;
                    *slot = Some(id);
                    new_ids[ons] = Some(id);
                    ons += 1;
                }
                LiveEvent::NoteOff { id, .. } => {
                    let slot = active
                        .iter_mut()
                        .find(|slot| **slot == Some(id))
                        .ok_or("Fin de note MIDI sans occurrence ouverte")?;
                    *slot = None;
                }
            }
        }
        Ok(())
    }
    /// Called only after validate_block, so an invalid late event cannot change prefix.
    pub(super) fn apply_block(&mut self, block: MidiCaptureBlock) {
        let s = block.stamp();
        self.start.get_or_insert(MidiCaptureStart {
            engine_frame: s.engine_start,
            transport: s.transport_start,
        });
        let virtual_start = self.virtual_position().0;
        for &message in block.controls() {
            self.controllers.push(MidiRecordedControl {
                at: TransportPosition(virtual_start),
                message,
            });
        }
        for event in block.events() {
            let at = TransportPosition(virtual_start + i64::from(event.offset()));
            match *event {
                LiveEvent::NoteOn {
                    id, key, velocity, ..
                } => {
                    let index = self.notes.len();
                    self.notes.push(MidiRecordedNote {
                        id,
                        start: at,
                        end: at,
                        key,
                        velocity,
                        closed_by_terminal: false,
                    });
                    self.seen.insert(id);
                    if let Some(slot) = self.active.iter_mut().find(|slot| slot.is_none()) {
                        *slot = Some(Active { id, index });
                    }
                }
                LiveEvent::NoteOff { id, .. } => {
                    if let Some(slot) = self
                        .active
                        .iter_mut()
                        .find(|slot| slot.is_some_and(|n| n.id == id))
                        && let Some(active) = slot.take()
                    {
                        self.notes[active.index].end = at;
                    }
                }
            }
        }
        self.sequence = s.sequence;
        self.events += (block.events().len() + block.controls().len()) as u64;
        self.next = Some(MidiCaptureStart {
            engine_frame: EngineFrame(s.engine_start.0 + u64::from(s.frames)),
            transport: self
                .spec
                .next_transport(s.transport_start, self.elapsed, s.frames),
        });
        self.elapsed += u64::from(s.frames);
    }
    fn virtual_position(&self) -> TransportPosition {
        TransportPosition(
            self.start.map_or(0, |v| v.transport.0) + self.elapsed as i64
                - self.spec.count_in_frames() as i64,
        )
    }
    pub(super) fn validate_terminal(&self, t: MidiCaptureTerminal) -> Result<(), String> {
        if t.spec != self.spec
            || t.last_sequence != self.sequence
            || t.events_captured != self.events
            || t.transport_end.0 < 0
            || t.transport_end.0 > i64::from(self.spec.route().sample_rate) * 3600
            || self
                .next
                .is_some_and(|n| n.engine_frame != t.engine_end || n.transport != t.transport_end)
            || t.first_missing.is_some() != t.lost_frames.is_some()
            || t.first_missing.is_some_and(|n| n != t.engine_end)
            || t.lost_frames
                .is_some_and(|n| n == 0 || t.engine_end.0.checked_add(u64::from(n)).is_none())
        {
            return Err("Terminal MIDI incohérent avec le préfixe enregistré".into());
        }
        Ok(())
    }
    pub(super) fn receipt(mut self, journal: PathBuf) -> MidiRecordingReceipt {
        let end = if let Some(origin) = self.start {
            self.virtual_position().max(origin.transport)
        } else {
            self.terminal
                .map_or(TransportPosition(0), |t| t.transport_end)
        };
        for active in self.active.into_iter().flatten() {
            self.notes[active.index].end = end;
            self.notes[active.index].closed_by_terminal = true;
        }
        let zero_duration_notes = self.notes.iter().filter(|n| n.start == n.end).count() as u32;
        self.notes.retain(|n| n.end.0 > n.start.0);
        let incomplete = self.terminal.is_none_or(|t| {
            t.first_missing.is_some()
                || !matches!(
                    t.reason,
                    MidiCaptureEndReason::UserStop
                        | MidiCaptureEndReason::Cancelled
                        | MidiCaptureEndReason::Seek
                        | MidiCaptureEndReason::TransportStopped
                        | MidiCaptureEndReason::LoopChanged
                        | MidiCaptureEndReason::ProgramChanged
                )
        });
        MidiRecordingReceipt {
            spec: self.spec,
            start: self.start,
            end,
            notes: self.notes,
            controllers: self.controllers,
            zero_duration_notes,
            terminal: self.terminal,
            journal,
            durable_sequence: self.sequence,
            incomplete,
        }
    }
}
enum Record {
    Block {
        stamp: MidiCaptureStamp,
        events: Vec<LiveEvent>,
        controls: Vec<MidiCapturedControl>,
    },
    Terminal(MidiCaptureTerminal),
}
fn decode(kind: u32, bytes: &[u8], spec: MidiRecordingSpec) -> Option<Record> {
    let mut c = Cursor::new(bytes);
    let sequence = c.u64()?;
    if matches!(kind, 1 | 3) {
        let engine_start = EngineFrame(c.u64()?);
        let transport_start = TransportPosition(c.u64()? as i64);
        let frames = c.u32()?;
        let count = c.u32()? as usize;
        if count > MAX_LIVE_EVENTS_PER_BLOCK || bytes.len() < 32 + 24 * count {
            return None;
        }
        let mut events = Vec::with_capacity(count);
        for _ in 0..count {
            let kind = c.u32()?;
            let offset = c.u32()?;
            let id = LiveNoteHandle {
                stream: spec.route().stream,
                occurrence: c.u64()?,
            };
            let key = c.u32()?;
            let velocity = c.u32()?;
            events.push(match kind {
                1 => LiveEvent::NoteOn {
                    offset,
                    id,
                    key: u8::try_from(key).ok()?,
                    velocity: u8::try_from(velocity).ok()?,
                },
                2 if key == 0 && velocity == 0 => LiveEvent::NoteOff { offset, id },
                _ => return None,
            });
        }
        let stamp = MidiCaptureStamp {
            spec,
            sequence,
            engine_start,
            transport_start,
            frames,
        };
        MidiCaptureBlock::new(stamp, &events).ok()?;
        let rest = &bytes[32 + 24 * count..];
        if (kind == 1) != rest.is_empty()
            || !rest.len().is_multiple_of(3)
            || rest.len() > 3 * MAX_LIVE_EVENTS_PER_BLOCK
        {
            return None;
        }
        let controls = rest
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| MidiCapturedControl {
                channel: p[0],
                controller: p[1],
                value: p[2],
            })
            .collect();
        Some(Record::Block {
            stamp,
            events,
            controls,
        })
    } else if kind == 2 && bytes.len() == 56 {
        let events_captured = c.u64()?;
        let engine_end = EngineFrame(c.u64()?);
        let transport_end = TransportPosition(c.u64()? as i64);
        let reason = MidiCaptureEndReason::from_code(c.u32()?)?;
        let has_missing = c.u32()?;
        let missing = c.u64()?;
        let has_lost = c.u32()?;
        let lost = c.u32()?;
        let first_missing = match has_missing {
            0 if missing == 0 => None,
            1 => Some(EngineFrame(missing)),
            _ => return None,
        };
        let lost_frames = match has_lost {
            0 if lost == 0 => None,
            1 => Some(lost),
            _ => return None,
        };
        Some(Record::Terminal(MidiCaptureTerminal {
            spec,
            last_sequence: sequence,
            events_captured,
            engine_end,
            transport_end,
            reason,
            first_missing,
            lost_frames,
        }))
    } else {
        None
    }
}
pub(super) fn scan(file: &mut File) -> Result<Prefix, String> {
    let (spec, v2) = read_header(file)?;
    let mut prefix = Prefix::new(spec);
    let mut read = HEADER_BYTES;
    loop {
        let mut lead = [0; 8];
        if let Err(e) = file.read_exact(&mut lead) {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                break;
            }
            return Err(format!("Lecture du journal MIDI : {e}"));
        }
        let kind = u32::from_le_bytes(lead[..4].try_into().map_err(|_| "Type MIDI absent")?);
        let length =
            u32::from_le_bytes(lead[4..].try_into().map_err(|_| "Longueur MIDI absente")?) as usize;
        if length > MAX_PAYLOAD
            || (!matches!(kind, 1 | 2) && !(kind == 3 && v2))
            || read + 40 + length as u64 > MAX_BYTES
        {
            break;
        }
        let mut bytes = vec![0; length + 32];
        if let Err(e) = file.read_exact(&mut bytes) {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                break;
            }
            return Err(format!("Lecture du journal MIDI : {e}"));
        }
        let mut hash = Sha256::new();
        hash.update(lead);
        hash.update(&bytes[..length]);
        if hash.finalize()[..] != bytes[length..] {
            break;
        }
        read += 40 + length as u64;
        match decode(kind, &bytes[..length], spec) {
            Some(Record::Block {
                stamp,
                events,
                controls,
            }) => {
                let Ok(block) =
                    MidiCaptureBlock::new(stamp, &events).and_then(|b| b.with_controls(&controls))
                else {
                    break;
                };
                if prefix.validate_block(block).is_err() {
                    break;
                }
                prefix.apply_block(block);
            }
            Some(Record::Terminal(t)) if prefix.validate_terminal(t).is_ok() => {
                prefix.terminal = Some(t);
                break;
            }
            _ => break,
        }
    }
    Ok(prefix)
}
