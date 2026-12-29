//! Explicit bounded LE bytes. New writes are v2; legacy reads never rewrite v1.
mod v1;
use crate::RecordingPass;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};
use studio_realtime_contracts::{
    CaptureChannels, CaptureEndReason, CaptureId, CaptureLoop, CaptureSpan, CaptureSpec,
    CaptureStamp, CaptureTerminal, CaptureTimeline, EngineEpoch, EngineFrame, MAX_BLOCK_FRAMES,
    MAX_CAPTURE_SPANS, SourceFrame, TransportPosition,
};
pub(crate) const HEADER_BYTES: u64 = 128;
/// A single-span v2 chunk; larger maps use chunk_bytes instead.
#[cfg(test)]
pub(crate) const CHUNK_BYTES: u64 = 168;
pub(crate) const MAX_JOURNAL_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_PCM_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CHUNK_PAYLOAD: usize = 96 + 24 * MAX_CAPTURE_SPANS;
const MAGIC: &[u8; 8] = b"STUCAP02";
pub(crate) fn max_frames(spec: CaptureSpec) -> u64 {
    (u64::from(spec.sample_rate) * 3600).min(MAX_PCM_BYTES / 8)
}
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
        let value = u32::from_le_bytes(
            self.bytes
                .get(self.offset..self.offset + 4)?
                .try_into()
                .ok()?,
        );
        self.offset += 4;
        Some(value)
    }
    fn u64(&mut self) -> Option<u64> {
        let value = u64::from_le_bytes(
            self.bytes
                .get(self.offset..self.offset + 8)?
                .try_into()
                .ok()?,
        );
        self.offset += 8;
        Some(value)
    }
    fn hash(&mut self) -> Option<[u8; 32]> {
        let value = self
            .bytes
            .get(self.offset..self.offset + 32)?
            .try_into()
            .ok()?;
        self.offset += 32;
        Some(value)
    }
}
pub(crate) fn write_header(journal: &mut File, spec: CaptureSpec) -> Result<(), String> {
    spec.validate().map_err(str::to_owned)?;
    let mut bytes = Vec::with_capacity(HEADER_BYTES as usize);
    bytes.extend_from_slice(MAGIC);
    put32(&mut bytes, 2);
    put32(&mut bytes, 128);
    put64(&mut bytes, spec.id.0);
    put64(&mut bytes, spec.epoch.0);
    put32(&mut bytes, spec.sample_rate);
    put64(&mut bytes, spec.track);
    put32(
        &mut bytes,
        match spec.channels {
            CaptureChannels::MonoLeft => 1,
            CaptureChannels::MonoRight => 2,
            CaptureChannels::Stereo => 3,
        },
    );
    put32(&mut bytes, u32::from(spec.loop_range.is_some()));
    put32(&mut bytes, 0);
    put64(&mut bytes, spec.loop_range.map_or(0, |r| r.start.0 as u64));
    put64(&mut bytes, spec.loop_range.map_or(0, |r| r.end.0 as u64));
    bytes.extend_from_slice(&[0; 24]);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    journal
        .write_all(&bytes)
        .and_then(|()| journal.sync_all())
        .map_err(|e| format!("En-tête de prise : {e}"))
}
fn read_header(journal: &mut File) -> Result<(CaptureSpec, u16), String> {
    let mut lead = [0; 16];
    journal
        .read_exact(&mut lead)
        .map_err(|e| format!("En-tête de prise incomplet : {e}"))?;
    if &lead[..8] == b"STUCAP01" {
        journal
            .seek(SeekFrom::Start(0))
            .map_err(|e| e.to_string())?;
        return v1::read_header(journal).map(|s| (s, 1));
    }
    if &lead[..8] != MAGIC
        || lead[8..12] != 2_u32.to_le_bytes()
        || lead[12..] != 128_u32.to_le_bytes()
    {
        return Err("Version/en-tête de prise non supporté".into());
    }
    let mut bytes = [0; 128];
    bytes[..16].copy_from_slice(&lead);
    journal
        .read_exact(&mut bytes[16..])
        .map_err(|e| format!("En-tête de prise incomplet : {e}"))?;
    if Sha256::digest(&bytes[..96])[..] != bytes[96..] {
        return Err("En-tête de prise invalide/checksum".into());
    }
    if bytes[52..56] != [0; 4] || bytes[72..96] != [0; 24] {
        return Err("Drapeaux/en-tête de prise non supportés".into());
    }
    let mut c = Cursor::new(&bytes[16..72]);
    let id = CaptureId(c.u64().ok_or("ID absent")?);
    let epoch = EngineEpoch(c.u64().ok_or("Époque absente")?);
    let sample_rate = c.u32().ok_or("Fréquence absente")?;
    let track = c.u64().ok_or("Piste absente")?;
    let channels = match c.u32() {
        Some(1) => CaptureChannels::MonoLeft,
        Some(2) => CaptureChannels::MonoRight,
        Some(3) => CaptureChannels::Stereo,
        _ => return Err("Layout capture inconnu".into()),
    };
    let has_loop = c.u32().ok_or("Boucle absente")?;
    let _reserved = c.u32();
    let start = c.u64().ok_or("Début boucle absent")? as i64;
    let end = c.u64().ok_or("Fin boucle absente")? as i64;
    let loop_range = match has_loop {
        0 if start == 0 && end == 0 => None,
        1 => Some(CaptureLoop {
            start: TransportPosition(start),
            end: TransportPosition(end),
        }),
        _ => return Err("Drapeaux de boucle non supportés".into()),
    };
    let spec = CaptureSpec {
        id,
        epoch,
        sample_rate,
        track,
        channels,
        loop_range,
    };
    spec.validate().map_err(str::to_owned)?;
    Ok((spec, 2))
}
pub(crate) fn read_spec(journal: &mut File) -> Result<CaptureSpec, String> {
    read_header(journal).map(|(spec, _)| spec)
}
fn append(journal: &mut impl Write, kind: u16, payload: &[u8]) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(48 + payload.len());
    bytes.extend_from_slice(b"STJR");
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&kind.to_le_bytes());
    put32(&mut bytes, payload.len() as u32);
    put32(&mut bytes, 0);
    bytes.extend_from_slice(payload);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    journal
        .write_all(&bytes)
        .map_err(|e| format!("Écriture journal de prise : {e}"))
}
pub(crate) fn chunk_bytes(spans: &[CaptureSpan]) -> Result<u64, String> {
    if spans.is_empty() || spans.len() > MAX_CAPTURE_SPANS {
        return Err("Dimensions de carte de prise invalides".into());
    }
    Ok(144 + 24 * spans.len() as u64)
}
pub(crate) fn append_chunk(
    journal: &mut impl Write,
    stamp: CaptureStamp,
    offset: u64,
    pcm: &[u8],
    spans: &[CaptureSpan],
) -> Result<(), String> {
    let _ = chunk_bytes(spans)?;
    let mut bytes = Vec::with_capacity(96 + 24 * spans.len());
    put64(&mut bytes, stamp.sequence);
    put64(&mut bytes, stamp.engine_start.0);
    put64(&mut bytes, stamp.source_start.0);
    put64(&mut bytes, stamp.transport_start.0 as u64);
    put32(&mut bytes, u32::from(stamp.device_frame32.is_some()));
    put32(&mut bytes, stamp.device_frame32.unwrap_or(0));
    put32(&mut bytes, stamp.frames);
    put64(&mut bytes, offset);
    put32(&mut bytes, pcm.len() as u32);
    bytes.extend_from_slice(&Sha256::digest(pcm));
    put32(&mut bytes, spans.len() as u32);
    put32(&mut bytes, 0);
    for span in spans {
        put32(&mut bytes, span.offset());
        put32(&mut bytes, span.frames());
        put64(&mut bytes, span.transport_start().0 as u64);
        put32(&mut bytes, u32::from(span.pass()));
        put32(&mut bytes, 0);
    }
    append(journal, 1, &bytes)
}
fn reason_code(reason: CaptureEndReason) -> u32 {
    match reason {
        CaptureEndReason::UserStop => 1,
        CaptureEndReason::Cancelled => 2,
        CaptureEndReason::Seek => 3,
        CaptureEndReason::TransportStopped => 4,
        CaptureEndReason::InvalidEpoch => 5,
        CaptureEndReason::InputLost => 6,
        CaptureEndReason::InvalidInput => 7,
        CaptureEndReason::PoolExhausted => 8,
        CaptureEndReason::WriterLost => 9,
        CaptureEndReason::WriterIo => 10,
        CaptureEndReason::BackendLost => 11,
        CaptureEndReason::ControlBackpressure => 12,
        CaptureEndReason::DeviceDiscontinuity => 13,
        CaptureEndReason::DurationLimit => 14,
        CaptureEndReason::LoopUnsupported => 15,
        CaptureEndReason::PassLimit => 16,
        CaptureEndReason::LoopChanged => 17,
        CaptureEndReason::InvalidTimeline => 18,
        CaptureEndReason::PunchOut => 19,
    }
}
fn reason_from(code: u32) -> Option<CaptureEndReason> {
    Some(match code {
        1 => CaptureEndReason::UserStop,
        2 => CaptureEndReason::Cancelled,
        3 => CaptureEndReason::Seek,
        4 => CaptureEndReason::TransportStopped,
        5 => CaptureEndReason::InvalidEpoch,
        6 => CaptureEndReason::InputLost,
        7 => CaptureEndReason::InvalidInput,
        8 => CaptureEndReason::PoolExhausted,
        9 => CaptureEndReason::WriterLost,
        10 => CaptureEndReason::WriterIo,
        11 => CaptureEndReason::BackendLost,
        12 => CaptureEndReason::ControlBackpressure,
        13 => CaptureEndReason::DeviceDiscontinuity,
        14 => CaptureEndReason::DurationLimit,
        15 => CaptureEndReason::LoopUnsupported,
        16 => CaptureEndReason::PassLimit,
        17 => CaptureEndReason::LoopChanged,
        18 => CaptureEndReason::InvalidTimeline,
        19 => CaptureEndReason::PunchOut,
        _ => return None,
    })
}
pub(crate) fn append_terminal(journal: &mut File, terminal: CaptureTerminal) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(56);
    put64(&mut bytes, terminal.last_sequence);
    put64(&mut bytes, terminal.frames_captured.0);
    put64(&mut bytes, terminal.engine_end.0);
    put64(&mut bytes, terminal.transport_end.0 as u64);
    put32(&mut bytes, reason_code(terminal.reason));
    put32(&mut bytes, u32::from(terminal.first_missing.is_some()));
    put64(
        &mut bytes,
        terminal.first_missing.unwrap_or(EngineFrame(0)).0,
    );
    put32(&mut bytes, u32::from(terminal.lost_frames.is_some()));
    put32(&mut bytes, terminal.lost_frames.unwrap_or(0));
    append(journal, 2, &bytes)
}
enum Record {
    Chunk {
        stamp: CaptureStamp,
        offset: u64,
        bytes: u32,
        hash: [u8; 32],
        timeline: Option<Box<CaptureTimeline>>,
    },
    Terminal(CaptureTerminal),
}
fn read_v2_record(journal: &mut File, spec: CaptureSpec) -> Result<Option<Record>, String> {
    let mut header = [0; 16];
    if journal.read_exact(&mut header).is_err() || &header[..4] != b"STJR" {
        return Ok(None);
    }
    let version = u16::from_le_bytes(header[4..6].try_into().unwrap());
    let kind = u16::from_le_bytes(header[6..8].try_into().unwrap());
    if version != 2 || !matches!(kind, 1 | 2) || header[12..] != [0; 4] {
        return Err("Version/type/drapeaux de record de prise non supportés".into());
    }
    let len = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
    if (kind == 1 && (!(120..=MAX_CHUNK_PAYLOAD).contains(&len) || !(len - 96).is_multiple_of(24)))
        || (kind == 2 && len != 56)
    {
        return Ok(None);
    }
    let mut payload = [0; MAX_CHUNK_PAYLOAD];
    let mut checksum = [0; 32];
    if journal.read_exact(&mut payload[..len]).is_err()
        || journal.read_exact(&mut checksum).is_err()
    {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    hash.update(header);
    hash.update(&payload[..len]);
    if hash.finalize()[..] != checksum {
        return Ok(None);
    }
    decode_v2_payload(kind, &payload[..len], spec)
}
fn decode_v2_payload(
    kind: u16,
    payload: &[u8],
    spec: CaptureSpec,
) -> Result<Option<Record>, String> {
    // The envelope already checked all lengths, so bounded primitives cannot be missing.
    let mut c = Cursor::new(payload);
    let sequence = c.u64().unwrap();
    let first = c.u64().unwrap();
    let second = c.u64().unwrap();
    let third = c.u64().unwrap();
    if kind == 1 {
        let has_device = c.u32().unwrap();
        let device = c.u32().unwrap();
        if has_device > 1 {
            return Err("Drapeau périphérique non supporté".into());
        }
        if has_device == 0 && device != 0 {
            return Ok(None);
        }
        let stamp = CaptureStamp {
            spec,
            sequence,
            engine_start: EngineFrame(first),
            source_start: SourceFrame(second),
            transport_start: TransportPosition(third as i64),
            device_frame32: (has_device == 1).then_some(device),
            frames: c.u32().unwrap(),
        };
        let offset = c.u64().unwrap();
        let bytes = c.u32().unwrap();
        let hash = c.hash().unwrap();
        let count = c.u32().unwrap() as usize;
        if c.u32() != Some(0) {
            return Err("Drapeaux carte non supportés".into());
        }
        if count == 0 || count > MAX_CAPTURE_SPANS || payload.len() != 96 + 24 * count {
            return Ok(None);
        }
        let mut spans = Vec::with_capacity(count);
        for _ in 0..count {
            let offset = c.u32().unwrap();
            let frames = c.u32().unwrap();
            let transport = TransportPosition(c.u64().unwrap() as i64);
            let pass = c.u32().unwrap();
            if c.u32() != Some(0) {
                return Err("Drapeaux span non supportés".into());
            }
            if pass >= 64 {
                return Ok(None);
            }
            let Ok(span) = CaptureSpan::new(offset, frames, transport, pass as u8) else {
                return Ok(None);
            };
            spans.push(span);
        }
        let Ok(timeline) = CaptureTimeline::try_from_spans(
            stamp.transport_start,
            spec.loop_range,
            stamp.frames,
            spans[0].pass(),
            &spans,
        ) else {
            return Ok(None);
        };
        Ok(Some(Record::Chunk {
            stamp,
            offset,
            bytes,
            hash,
            timeline: Some(Box::new(timeline)),
        }))
    } else {
        let reason =
            reason_from(c.u32().unwrap()).ok_or("Cause terminale de prise non supportée")?;
        let has_missing = c.u32().unwrap();
        let missing = c.u64().unwrap();
        let has_lost = c.u32().unwrap();
        let lost = c.u32().unwrap();
        if has_missing > 1 || has_lost > 1 {
            return Err("Drapeaux terminal de prise non supportés".into());
        }
        if (has_missing == 0 && missing != 0) || (has_lost == 0 && lost != 0) {
            return Ok(None);
        }
        Ok(Some(Record::Terminal(CaptureTerminal {
            spec,
            last_sequence: sequence,
            frames_captured: SourceFrame(first),
            engine_end: EngineFrame(second),
            transport_end: TransportPosition(third as i64),
            reason,
            first_missing: (has_missing == 1).then_some(EngineFrame(missing)),
            lost_frames: (has_lost == 1).then_some(lost),
        })))
    }
}
pub(crate) struct Prefix {
    pub(crate) spec: CaptureSpec,
    pub(crate) frames: u64,
    pub(crate) sequence: u64,
    pub(crate) first_transport: i64,
    pub(crate) engine_end: u64,
    pub(crate) transport_end: i64,
    pub(crate) terminal: Option<CaptureTerminal>,
    pub(crate) hash: [u8; 32],
    pub(crate) passes: Vec<RecordingPass>,
}
pub(crate) fn validate_stamp(
    stamp: CaptureStamp,
    spec: CaptureSpec,
    sequence: u64,
    frames: u64,
    next_engine: Option<u64>,
    next_transport: Option<i64>,
    next_device: Option<u32>,
) -> Result<(), String> {
    if stamp.spec != spec
        || stamp.sequence != sequence + 1
        || stamp.source_start.0 != frames
        || stamp.frames == 0
        || stamp.frames as usize > MAX_BLOCK_FRAMES
        || frames
            .checked_add(u64::from(stamp.frames))
            .is_none_or(|n| n > max_frames(spec))
        || stamp
            .engine_start
            .0
            .checked_add(u64::from(stamp.frames))
            .is_none()
        || (spec.loop_range.is_none()
            && stamp
                .transport_start
                .0
                .checked_add(i64::from(stamp.frames))
                .is_none())
        || next_engine.is_some_and(|n| n != stamp.engine_start.0)
        || next_transport.is_some_and(|n| n != stamp.transport_start.0)
        || next_device
            .zip(stamp.device_frame32)
            .is_some_and(|(a, b)| a != b)
    {
        return Err("Bloc de prise discontinu, dimensions ou séquence invalides".into());
    }
    Ok(())
}
pub(crate) fn validate_map(
    stamp: CaptureStamp,
    spans: &[CaptureSpan],
    pass: u8,
) -> Result<CaptureTimeline, String> {
    if spans
        .first()
        .is_none_or(|span| span.transport_start() != stamp.transport_start)
    {
        return Err("Début de carte différent du stamp de prise".into());
    }
    CaptureTimeline::try_from_spans(
        stamp.transport_start,
        stamp.spec.loop_range,
        stamp.frames,
        pass,
        spans,
    )
    .map_err(|_| "Carte de prise discontinue ou invalide".into())
}
fn add_passes(
    passes: &mut Vec<RecordingPass>,
    spec: CaptureSpec,
    stamp: CaptureStamp,
    timeline: CaptureTimeline,
) {
    let Some(range) = spec.loop_range else {
        return;
    };
    for span in timeline.spans() {
        if let Some(last) = passes.last_mut().filter(|p| p.pass == span.pass()) {
            last.source_length.0 += u64::from(span.frames());
        } else {
            passes.push(RecordingPass {
                pass: span.pass(),
                source_offset: SourceFrame(stamp.source_start.0 + u64::from(span.offset())),
                source_length: SourceFrame(u64::from(span.frames())),
                destination_start: SourceFrame((span.transport_start().0 - range.start.0) as u64),
            });
        }
    }
}
pub(crate) fn scan(journal: &mut File, pcm: &mut File) -> Result<Prefix, String> {
    let (spec, version) = read_header(journal)?;
    let mut prefix = Prefix {
        spec,
        frames: 0,
        sequence: 0,
        first_transport: 0,
        engine_end: 0,
        transport_end: 0,
        terminal: None,
        hash: [0; 32],
        passes: Vec::new(),
    };
    let mut bytes = [0; MAX_BLOCK_FRAMES * 8];
    let mut prefix_hash = Sha256::new();
    let mut next_device = None;
    let mut next_pass = 0;
    loop {
        let record = if version == 1 {
            v1::read_record(journal, spec)
        } else {
            read_v2_record(journal, spec)?
        };
        let Some(record) = record else {
            break;
        };
        match record {
            Record::Chunk {
                stamp,
                offset,
                bytes: count,
                hash,
                timeline,
            } => {
                let expected_offset = prefix.frames * u64::from(spec.channels.count()) * 4;
                let expected_count = u64::from(stamp.frames) * u64::from(spec.channels.count()) * 4;
                if offset != expected_offset
                    || u64::from(count) != expected_count
                    || count as usize > bytes.len()
                    || validate_stamp(
                        stamp,
                        spec,
                        prefix.sequence,
                        prefix.frames,
                        (prefix.sequence > 0).then_some(prefix.engine_end),
                        (prefix.sequence > 0).then_some(prefix.transport_end),
                        next_device,
                    )
                    .is_err()
                {
                    break;
                }
                let timeline = if let Some(timeline) = timeline {
                    if validate_map(stamp, timeline.spans(), next_pass).is_err() {
                        break;
                    }
                    *timeline
                } else {
                    let Ok(t) = CaptureTimeline::linear(stamp.transport_start, stamp.frames) else {
                        break;
                    };
                    t
                };
                pcm.seek(SeekFrom::Start(offset))
                    .map_err(|e| e.to_string())?;
                if pcm.read_exact(&mut bytes[..count as usize]).is_err()
                    || Sha256::digest(&bytes[..count as usize])[..] != hash
                    || bytes[..count as usize]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|v| !f32::from_le_bytes(*v).is_finite())
                {
                    break;
                }
                prefix_hash.update(&bytes[..count as usize]);
                if prefix.sequence == 0 {
                    prefix.first_transport = stamp.transport_start.0;
                }
                add_passes(&mut prefix.passes, spec, stamp, timeline);
                prefix.frames += u64::from(stamp.frames);
                prefix.sequence = stamp.sequence;
                prefix.engine_end = stamp.engine_start.0 + u64::from(stamp.frames);
                prefix.transport_end = timeline.next_transport().0;
                next_pass = timeline.next_pass();
                next_device = stamp.device_frame32.map(|n| n.wrapping_add(stamp.frames));
            }
            Record::Terminal(terminal) => {
                let matching = terminal.last_sequence == prefix.sequence
                    && terminal.frames_captured.0 == prefix.frames;
                // v1 preserves its historical terminal policy. v2 verifies the captured signal's end.
                let ends = prefix.sequence == 0
                    || (terminal.engine_end.0 == prefix.engine_end
                        && terminal.transport_end.0 == prefix.transport_end);
                let voluntary = terminal.reason != CaptureEndReason::PassLimit
                    || (next_pass == 64
                        && terminal.first_missing.is_none()
                        && terminal.lost_frames.is_none());
                if matching
                    && (version == 1
                        || (voluntary && (terminal.reason != CaptureEndReason::PassLimit || ends)))
                {
                    prefix.terminal = Some(terminal);
                }
                break;
            }
        }
    }
    prefix.hash = prefix_hash.finalize().into();
    Ok(prefix)
}
