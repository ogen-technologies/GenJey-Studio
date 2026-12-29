//! Historical spool v1 reader. Its prefix policy and original bytes are unchanged.
use super::*;
const MAGIC: &[u8; 8] = b"STUCAP01";
pub(super) fn read_header(journal: &mut File) -> Result<CaptureSpec, String> {
    let mut bytes = [0; 96];
    journal
        .read_exact(&mut bytes)
        .map_err(|e| format!("En-tête de prise incomplet : {e}"))?;
    if &bytes[..8] != MAGIC
        || Sha256::digest(&bytes[..64])[..] != bytes[64..]
        || bytes[48..64] != [0; 16]
    {
        return Err("En-tête de prise invalide/checksum".into());
    }
    let mut c = Cursor::new(&bytes[8..48]);
    if c.u32() != Some(1) || c.u32() != Some(96) {
        return Err("Version/en-tête de prise non supporté".into());
    }
    let spec = CaptureSpec {
        loop_range: None,
        id: CaptureId(c.u64().ok_or("ID absent")?),
        epoch: EngineEpoch(c.u64().ok_or("Époque absente")?),
        sample_rate: c.u32().ok_or("Fréquence absente")?,
        track: c.u64().ok_or("Piste absente")?,
        channels: match c.u32() {
            Some(1) => CaptureChannels::MonoLeft,
            Some(2) => CaptureChannels::MonoRight,
            Some(3) => CaptureChannels::Stereo,
            _ => return Err("Layout capture inconnu".into()),
        },
    };
    spec.validate().map_err(str::to_owned)?;
    Ok(spec)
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
        _ => return None,
    })
}
pub(super) fn read_record(journal: &mut File, spec: CaptureSpec) -> Option<Record> {
    let mut header = [0; 16];
    journal.read_exact(&mut header).ok()?;
    if &header[..4] != b"STJR" || header[4..6] != 1_u16.to_le_bytes() || header[12..] != [0; 4] {
        return None;
    }
    let kind = u16::from_le_bytes(header[6..8].try_into().ok()?);
    let len = u32::from_le_bytes(header[8..12].try_into().ok()?) as usize;
    if !matches!((kind, len), (1, 88) | (2, 56)) {
        return None;
    }
    let mut payload = [0; 88];
    let mut checksum = [0; 32];
    journal.read_exact(&mut payload[..len]).ok()?;
    journal.read_exact(&mut checksum).ok()?;
    let mut hash = Sha256::new();
    hash.update(header);
    hash.update(&payload[..len]);
    if hash.finalize()[..] != checksum {
        return None;
    }
    let mut c = Cursor::new(&payload[..len]);
    let sequence = c.u64()?;
    let first = c.u64()?;
    let second = c.u64()?;
    let third = c.u64()?;
    if kind == 1 {
        let has_device = c.u32()?;
        let device = c.u32()?;
        if has_device > 1 || (has_device == 0 && device != 0) {
            return None;
        }
        Some(Record::Chunk {
            stamp: CaptureStamp {
                spec,
                sequence,
                engine_start: EngineFrame(first),
                source_start: SourceFrame(second),
                transport_start: TransportPosition(third as i64),
                device_frame32: (has_device == 1).then_some(device),
                frames: c.u32()?,
            },
            offset: c.u64()?,
            bytes: c.u32()?,
            hash: c.hash()?,
            timeline: None,
        })
    } else {
        let reason = reason_from(c.u32()?)?;
        let has_missing = c.u32()?;
        let missing = c.u64()?;
        let has_lost = c.u32()?;
        let lost = c.u32()?;
        if has_missing > 1
            || has_lost > 1
            || (has_missing == 0 && missing != 0)
            || (has_lost == 0 && lost != 0)
        {
            return None;
        }
        Some(Record::Terminal(CaptureTerminal {
            spec,
            last_sequence: sequence,
            frames_captured: SourceFrame(first),
            engine_end: EngineFrame(second),
            transport_end: TransportPosition(third as i64),
            reason,
            first_missing: (has_missing == 1).then_some(EngineFrame(missing)),
            lost_frames: (has_lost == 1).then_some(lost),
        }))
    }
}
