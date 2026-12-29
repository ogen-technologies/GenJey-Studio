//! Small checksummed intent. Raw spool recovery deliberately does not depend on it.
use crate::{RecordingIntent, files::Directory};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
pub(crate) const NAME: &str = "capture.intent";
pub(crate) const MAX_PAYLOAD: usize = 4096;
pub(crate) const MAX_BYTES: u64 = (48 + MAX_PAYLOAD) as u64;
const MAGIC: &[u8; 8] = b"STUINT01";
pub(crate) fn encode(intent: RecordingIntent) -> Result<Vec<u8>, String> {
    intent
        .validate()
        .map_err(|e| format!("Intention de capture invalide : {e:?}"))?;
    let payload = serde_json::to_vec(&intent).map_err(|e| e.to_string())?;
    if payload.is_empty() || payload.len() > MAX_PAYLOAD {
        return Err("Intention de capture dépassant 4096 octets".into());
    }
    let mut bytes = Vec::with_capacity(48 + payload.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&payload);
    let hash = Sha256::digest(&bytes);
    bytes.extend_from_slice(&hash);
    Ok(bytes)
}
fn exact_keys(value: &Value, keys: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("Objet d'intention attendu")?;
    if object.len() != keys.len() || !keys.iter().all(|k| object.contains_key(*k)) {
        return Err("Champs d'intention manquants/inconnus : version non supportée".into());
    }
    Ok(())
}
fn validate_shape(value: &Value) -> Result<(), String> {
    exact_keys(value, &["program", "punch"])?;
    let program = &value["program"];
    exact_keys(
        program,
        &[
            "spec",
            "revision",
            "clock",
            "record_at",
            "stop_at",
            "lead_in",
        ],
    )?;
    let spec = &program["spec"];
    exact_keys(
        spec,
        &[
            "id",
            "epoch",
            "sample_rate",
            "track",
            "channels",
            "loop_range",
        ],
    )?;
    if !spec["loop_range"].is_null() {
        exact_keys(&spec["loop_range"], &["start", "end"])?;
    }
    exact_keys(
        &program["clock"],
        &["tempo_milli_bpm", "numerator", "denominator"],
    )?;
    let lead = &program["lead_in"];
    if lead.as_str() != Some("None") {
        let object = lead.as_object().ok_or("Lead-in d'intention inconnu")?;
        if object.len() != 1 {
            return Err("Lead-in d'intention inconnu".into());
        }
        if let Some(count) = object.get("CountIn") {
            exact_keys(count, &["bars"])?;
        } else if let Some(preroll) = object.get("PreRoll") {
            exact_keys(preroll, &["start"])?;
        } else {
            return Err("Lead-in d'intention non supporté".into());
        }
    }
    if !value["punch"].is_null() {
        exact_keys(&value["punch"], &["start", "end"])?;
    }
    Ok(())
}
pub(crate) fn decode(bytes: &[u8]) -> Result<RecordingIntent, String> {
    if bytes.len() < 48 || &bytes[..8] != MAGIC || bytes[8..12] != 1_u32.to_le_bytes() {
        return Err("Version/en-tête d'intention non supporté ou incomplet".into());
    }
    let length = u32::from_le_bytes(
        bytes[12..16]
            .try_into()
            .map_err(|_| "Longueur d'intention absente")?,
    ) as usize;
    if length == 0 || length > MAX_PAYLOAD || bytes.len() != 48 + length {
        return Err("Dimensions d'intention invalides".into());
    }
    let end = 16 + length;
    if Sha256::digest(&bytes[..end])[..] != bytes[end..] {
        return Err("Checksum d'intention invalide".into());
    }
    let value: Value =
        serde_json::from_slice(&bytes[16..end]).map_err(|e| format!("JSON d'intention : {e}"))?;
    validate_shape(&value)?;
    // Parse original bytes, not the Value: serde also detects duplicate fields.
    let intent: RecordingIntent = serde_json::from_slice(&bytes[16..end])
        .map_err(|e| format!("Données d'intention : {e}"))?;
    intent
        .validate()
        .map_err(|e| format!("Intention de capture invalide : {e:?}"))?;
    Ok(intent)
}
pub(crate) fn read(file: &mut File) -> Result<RecordingIntent, String> {
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if !(48..=MAX_BYTES).contains(&len) {
        return Err("Dimensions d'intention invalides".into());
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes)
        .map_err(|e| format!("Intention incomplète : {e}"))?;
    // Refuse growth after the metadata read as well as truncated content.
    let mut tail = [0; 1];
    if file.read(&mut tail).map_err(|e| e.to_string())? != 0 {
        return Err("Intention modifiée pendant lecture".into());
    }
    decode(&bytes)
}
pub(crate) fn load(directory: &Path) -> Result<Option<RecordingIntent>, String> {
    let directory = Directory::open(directory)?;
    let Some(mut file) = directory.read_optional_file(NAME, MAX_BYTES)? else {
        return Ok(None);
    };
    let intent = read(&mut file)?;
    let mut journal = directory.read_file("capture.journal", crate::spool::MAX_JOURNAL_BYTES)?;
    if crate::spool::read_spec(&mut journal)? != intent.program().spec() {
        return Err("Intention et journal de prise incompatibles".into());
    }
    Ok(Some(intent))
}
