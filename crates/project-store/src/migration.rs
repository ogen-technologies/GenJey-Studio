//! Strict migration from schemas 1–11 to 12. New effect programs use schemas 13–15. Reads never write originals.
//! Before writing, exact legacy files are content-addressed and durably copied.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use studio_domain::{ClipId, ProjectId, TrackId, TrackKind};
use studio_realtime_contracts::{BeatTime, ProjectRevision};

// Strict historical types also reject duplicate keys and future controls.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPattern {
    id: studio_domain::PatternId,
    name: String,
    length: BeatTime,
    notes: Vec<studio_domain::Note>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyLane {
    id: studio_domain::AutomationLaneId,
    address: LegacyAddress,
    enabled: bool,
    interpolation: studio_domain::AutomationInterpolation,
    points: Vec<LegacyPoint>,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum LegacyAddress {
    TrackControl {
        track: TrackId,
        parameter: studio_domain::TrackControlParameter,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPoint {
    id: studio_domain::AutomationPointId,
    position: BeatTime,
    value: f32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionElevenDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<studio_domain::ClipInstance>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
    take_sets: Vec<studio_domain::TakeSet>,
    track_groups: Vec<studio_domain::TrackGroupLink>,
    scenes: Vec<studio_domain::Scene>,
    launcher_slots: Vec<studio_domain::LauncherSlot>,
    markers: Vec<studio_domain::Marker>,
    automation: Vec<LegacyLane>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionElevenSnapshot {
    revision: ProjectRevision,
    document: VersionElevenDocument,
}

#[derive(Debug)]
pub(super) enum DecodeError {
    Json(serde_json::Error),
    Unsupported(String),
}
impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => e.fmt(f),
            Self::Unsupported(e) => e.fmt(f),
        }
    }
}
pub(super) struct DecodedSnapshot {
    pub snapshot: ProjectSnapshot,
    pub legacy: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyTrack {
    id: TrackId,
    name: String,
    kind: TrackKind,
    gain: f32,
    pan: f32,
    muted: bool,
    color: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyClip {
    id: ClipId,
    asset: AssetId,
    source_offset: SourceFrame,
    source_length: SourceFrame,
    length: BeatTime,
    gain: f32,
    fade_in: BeatTime,
    fade_out: BeatTime,
    reverse: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPlacement {
    clip: ClipId,
    track: TrackId,
    start: BeatTime,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<LegacyTrack>,
    assets: Vec<MediaAsset>,
    clips: Vec<LegacyClip>,
    placements: Vec<LegacyPlacement>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacySnapshot {
    revision: ProjectRevision,
    document: LegacyDocument,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum VersionFiveContent {
    Audio {
        asset: AssetId,
        source_offset: SourceFrame,
        source_length: SourceFrame,
    },
    Notes {
        pattern: studio_domain::PatternId,
        offset: BeatTime,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionFiveClip {
    id: ClipId,
    content: VersionFiveContent,
    length: BeatTime,
    gain: f32,
    fade_in: BeatTime,
    fade_out: BeatTime,
    reverse: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionFiveDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionFiveClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionFiveSnapshot {
    revision: ProjectRevision,
    document: VersionFiveDocument,
}

// Freeze the clip fields accepted by schemas6–8. Reusing the current domain
// ClipInstance would let a future field enter a historical manifest, or make a
// previously valid original unreadable after the domain evolves.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionSixClip {
    id: ClipId,
    content: studio_domain::ClipContent,
    length: BeatTime,
    gain: f32,
    fade_in: BeatTime,
    fade_out: BeatTime,
    reverse: bool,
    comp_crossfades: Vec<studio_domain::CompCrossfade>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionSixDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionSixClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
    take_sets: Vec<studio_domain::TakeSet>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionSixSnapshot {
    revision: ProjectRevision,
    document: VersionSixDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionSevenDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionSixClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
    take_sets: Vec<studio_domain::TakeSet>,
    track_groups: Vec<studio_domain::TrackGroupLink>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionSevenSnapshot {
    revision: ProjectRevision,
    document: VersionSevenDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionEightDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionSixClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
    take_sets: Vec<studio_domain::TakeSet>,
    track_groups: Vec<studio_domain::TrackGroupLink>,
    scenes: Vec<studio_domain::Scene>,
    launcher_slots: Vec<studio_domain::LauncherSlot>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionEightSnapshot {
    revision: ProjectRevision,
    document: VersionEightDocument,
}

// Schemas 9 and 10 required an explicit nullable name but did not yet
// support stretch, source timing or independent fade shapes.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionNineClip {
    id: ClipId,
    #[serde(deserialize_with = "Option::deserialize")]
    name: Option<String>,
    content: studio_domain::ClipContent,
    length: BeatTime,
    gain: f32,
    fade_in: BeatTime,
    fade_out: BeatTime,
    reverse: bool,
    comp_crossfades: Vec<studio_domain::CompCrossfade>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionNineDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionNineClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
    take_sets: Vec<studio_domain::TakeSet>,
    track_groups: Vec<studio_domain::TrackGroupLink>,
    scenes: Vec<studio_domain::Scene>,
    launcher_slots: Vec<studio_domain::LauncherSlot>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionNineSnapshot {
    revision: ProjectRevision,
    document: VersionNineDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionTenDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionNineClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: studio_domain::RoutingGraph,
    take_sets: Vec<studio_domain::TakeSet>,
    track_groups: Vec<studio_domain::TrackGroupLink>,
    scenes: Vec<studio_domain::Scene>,
    launcher_slots: Vec<studio_domain::LauncherSlot>,
    automation: Vec<LegacyLane>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionTenSnapshot {
    revision: ProjectRevision,
    document: VersionTenDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionTwoTrack {
    id: TrackId,
    name: String,
    kind: TrackKind,
    gain: f32,
    pan: f32,
    muted: bool,
    color: String,
    device: Option<studio_domain::DeviceId>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionTwoDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<VersionTwoTrack>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionFiveClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionTwoSnapshot {
    revision: ProjectRevision,
    document: VersionTwoDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionThreeDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionFiveClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionThreeSnapshot {
    revision: ProjectRevision,
    document: VersionThreeDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionFourDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<studio_domain::Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<VersionFiveClip>,
    placements: Vec<LegacyPlacement>,
    patterns: Vec<LegacyPattern>,
    devices: Vec<studio_domain::DeviceInstance>,
    routing: VersionFourRouting,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionFourSnapshot {
    revision: ProjectRevision,
    document: VersionFourDocument,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionFourRouting {
    connections: Vec<studio_domain::RoutingConnection>,
}
fn validate_legacy_devices(devices: &[studio_domain::DeviceInstance]) -> Result<(), DecodeError> {
    if devices.iter().any(|d| matches!(d.kind(), studio_domain::DeviceKind::Effect { program, .. } if !matches!(program, studio_realtime_contracts::EffectProgram::LowPass { .. } | studio_realtime_contracts::EffectProgram::Drive { .. } | studio_realtime_contracts::EffectProgram::Delay { .. }))) {
        return Err(DecodeError::Unsupported("Effet absent de ce schéma legacy".into()));
    }
    Ok(())
}

pub(super) fn decode_snapshot(bytes: &[u8]) -> Result<DecodedSnapshot, DecodeError> {
    // Current snapshots need no generic JSON tree. The typed decoder retains
    // duplicate/unknown-field checks and parses each note only once. The strict
    // legacy/error path below still classifies syntax, schemas and versions.
    if let Ok(snapshot) = serde_json::from_slice::<ProjectSnapshot>(bytes)
        && snapshot.document.version() == snapshot.document.schema_for_effects()
    {
        return Ok(DecodedSnapshot {
            snapshot,
            legacy: false,
        });
    }
    let mut value: serde_json::Value = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
    let version = value
        .get("document")
        .and_then(|d| d.get("version"))
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            DecodeError::Unsupported("Version métier de snapshot absente/invalide".into())
        })?;
    match version {
        1 => {
            // No field from an unrecognized legacy schema may disappear during conversion.
            let old: LegacySnapshot = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            if old
                .document
                .tracks
                .iter()
                .any(|t| t.kind != TrackKind::Audio)
            {
                return Err(DecodeError::Unsupported(
                    "Type de piste absent du schéma1".into(),
                ));
            }
            let document = value
                .get_mut("document")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or_else(|| DecodeError::Unsupported("Document legacy invalide".into()))?;
            document.insert("version".into(), serde_json::json!(2));
            document.insert("patterns".into(), serde_json::json!([]));
            document.insert("devices".into(), serde_json::json!([]));
            for track in document
                .get_mut("tracks")
                .and_then(serde_json::Value::as_array_mut)
                .ok_or_else(|| DecodeError::Unsupported("Pistes legacy invalides".into()))?
            {
                track
                    .as_object_mut()
                    .ok_or_else(|| DecodeError::Unsupported("Piste legacy invalide".into()))?
                    .insert("device".into(), serde_json::Value::Null);
            }
            for clip in document
                .get_mut("clips")
                .and_then(serde_json::Value::as_array_mut)
                .ok_or_else(|| DecodeError::Unsupported("Clips legacy invalides".into()))?
            {
                let fields = clip
                    .as_object_mut()
                    .ok_or_else(|| DecodeError::Unsupported("Clip legacy invalide".into()))?;
                let mut content = serde_json::Map::new();
                content.insert("kind".into(), serde_json::json!("Audio"));
                for key in ["asset", "source_offset", "source_length"] {
                    content.insert(
                        key.into(),
                        fields.remove(key).ok_or_else(|| {
                            DecodeError::Unsupported(format!("Champ audio legacy absent : {key}"))
                        })?,
                    );
                }
                fields.insert("content".into(), serde_json::Value::Object(content));
            }
        }
        2 => {
            let old: VersionTwoSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            if old
                .document
                .tracks
                .iter()
                .any(|t| !matches!(t.kind, TrackKind::Audio | TrackKind::Instrument))
            {
                return Err(DecodeError::Unsupported(
                    "Type de piste absent du schéma2".into(),
                ));
            }
            if old
                .document
                .devices
                .iter()
                .any(|d| matches!(d.kind(), studio_domain::DeviceKind::Effect { .. }))
            {
                return Err(DecodeError::Unsupported(
                    "Effet dans un schéma2 non supporté".into(),
                ));
            }
        }
        3 => {
            let old: VersionThreeSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            if old
                .document
                .tracks
                .iter()
                .any(|t| !matches!(t.kind(), TrackKind::Audio | TrackKind::Instrument))
            {
                return Err(DecodeError::Unsupported(
                    "Type de piste absent du schéma3".into(),
                ));
            }
            validate_legacy_devices(&old.document.devices)?;
        }
        4 => {
            let old: VersionFourSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            validate_legacy_devices(&old.document.devices)?;
            if old.document.routing.connections.iter().any(|c| {
                matches!(c.source(), studio_domain::PortId::SidechainInput(_))
                    || matches!(c.destination(), studio_domain::PortId::SidechainInput(_))
            }) {
                return Err(DecodeError::Unsupported(
                    "Port sidechain absent du schéma4".into(),
                ));
            }
        }
        5 => {
            let _: VersionFiveSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
        }
        6 => {
            let old: VersionSixSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            if old
                .document
                .tracks
                .iter()
                .any(|t| matches!(t.kind(), TrackKind::Group | TrackKind::Master))
            {
                return Err(DecodeError::Unsupported(
                    "Type de piste absent du schéma6".into(),
                ));
            }
            let document = value
                .get_mut("document")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or_else(|| DecodeError::Unsupported("Document6 invalide".into()))?;
            document.insert("track_groups".into(), serde_json::json!([]));
            document.insert("scenes".into(), serde_json::json!([]));
            document.insert("launcher_slots".into(), serde_json::json!([]));
            // Preserve all v6 take sets, comp regions, crossfades, devices and routing.
            return finish_legacy_snapshot(value);
        }
        7 => {
            let _: VersionSevenSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            let document = value
                .get_mut("document")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or_else(|| DecodeError::Unsupported("Document7 invalide".into()))?;
            document.insert("scenes".into(), serde_json::json!([]));
            document.insert("launcher_slots".into(), serde_json::json!([]));
            return finish_legacy_snapshot(value);
        }
        8 => {
            let _: VersionEightSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            return finish_legacy_snapshot(value);
        }
        9 => {
            let _: VersionNineSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            return finish_legacy_snapshot(value);
        }
        10 => {
            let _: VersionTenSnapshot = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            return finish_legacy_snapshot(value);
        }
        11 => {
            let _: VersionElevenSnapshot =
                serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            return finish_legacy_snapshot(value);
        }
        12..=15 => {
            // The fast path accepted every well-typed snapshot matching its
            // effect vocabulary. Do not silently downgrade an unknown effect.
            let _: ProjectSnapshot = serde_json::from_slice(bytes).map_err(DecodeError::Json)?;
            return Err(DecodeError::Unsupported(
                "Les effets de ce projet ne correspondent pas à sa version.".into(),
            ));
        }
        _ => {
            return Err(DecodeError::Unsupported(format!(
                "Version métier {version} non supportée ; aucun écrasement autorisé"
            )));
        }
    }
    let document = value
        .get_mut("document")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| DecodeError::Unsupported("Document legacy invalide".into()))?;
    document.insert("track_groups".into(), serde_json::json!([]));
    document.insert("take_sets".into(), serde_json::json!([]));
    document.insert("scenes".into(), serde_json::json!([]));
    document.insert("launcher_slots".into(), serde_json::json!([]));
    for clip in document
        .get_mut("clips")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| DecodeError::Unsupported("Clips legacy invalides".into()))?
    {
        clip.as_object_mut()
            .ok_or_else(|| DecodeError::Unsupported("Clip legacy invalide".into()))?
            .insert("comp_crossfades".into(), serde_json::json!([]));
    }
    let mut connections = Vec::new();
    for track in document
        .get_mut("tracks")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| DecodeError::Unsupported("Pistes legacy invalides".into()))?
    {
        let track = track
            .as_object_mut()
            .ok_or_else(|| DecodeError::Unsupported("Piste legacy invalide".into()))?;
        if track
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|k| k == "Group" || k == "Master")
        {
            return Err(DecodeError::Unsupported(
                "Type de piste absent de cet ancien schéma".into(),
            ));
        }
        if version <= 2 {
            track.insert("solo".into(), serde_json::json!(false));
            track.insert("effects".into(), serde_json::json!([]));
        }
        let id = track
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| DecodeError::Unsupported("Identité piste legacy invalide".into()))?;
        connections.push(
            serde_json::json!({"id":{"Main":id},"source":{"TrackOutput":id},
            "destination":"MasterInput","gain":1.0,"tap":"PostFader"}),
        );
    }
    if version <= 3 {
        document.insert(
            "routing".into(),
            serde_json::json!({"connections":connections,"sidechains":[]}),
        );
    } else if version == 4 {
        document
            .get_mut("routing")
            .and_then(serde_json::Value::as_object_mut)
            .ok_or_else(|| DecodeError::Unsupported("Graphe legacy absent".into()))?
            .insert("sidechains".into(), serde_json::json!([]));
    }
    finish_legacy_snapshot(value)
}

// Only called after the original bytes passed their strict historical DTO.
// The null label preserves legacy pattern/track-name inheritance without
// inventing a filename or changing any musical/sample data.
fn finish_legacy_snapshot(mut value: serde_json::Value) -> Result<DecodedSnapshot, DecodeError> {
    let version = value["document"]["version"]
        .as_u64()
        .ok_or_else(|| DecodeError::Unsupported("Version legacy invalide".into()))?;
    if version < 10 {
        validate_legacy_pattern_ownership(&value)?;
    }
    let document = value
        .get_mut("document")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| DecodeError::Unsupported("Document legacy invalide".into()))?;
    document.insert("version".into(), serde_json::json!(12));
    document.insert("performance_regions".into(), serde_json::json!([]));
    document.insert("frozen_tracks".into(), serde_json::json!([]));
    for pat in document
        .get_mut("patterns")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| DecodeError::Unsupported("Motifs absents".into()))?
    {
        pat["channel"] = serde_json::json!(0);
        pat["controllers"] = serde_json::json!([]);
    }
    if version < 11 {
        document.insert("markers".into(), serde_json::json!([]));
        if version < 10 {
            document.insert("automation".into(), serde_json::json!([]));
        }
        for clip in document
            .get_mut("clips")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or_else(|| DecodeError::Unsupported("Clips legacy invalides".into()))?
        {
            let fields = clip
                .as_object_mut()
                .ok_or_else(|| DecodeError::Unsupported("Clip legacy invalide".into()))?;
            if version < 9 {
                fields.insert("name".into(), serde_json::Value::Null);
            }
            fields.insert(
                "stretch_ppm".into(),
                serde_json::json!(studio_domain::NOMINAL_STRETCH_PPM),
            );
            fields.insert("pitch_cents".into(), serde_json::json!(0));
            fields.insert("source_bpm_milli".into(), serde_json::Value::Null);
            fields.insert("cue".into(), serde_json::Value::Null);
            fields.insert("power_in".into(), serde_json::json!(false));
            fields.insert("power_out".into(), serde_json::json!(false));
        }
    }
    let snapshot: ProjectSnapshot = serde_json::from_value(value).map_err(DecodeError::Json)?;
    if snapshot.document.schema_for_effects() != 12 {
        return Err(DecodeError::Unsupported(
            "Effet absent du schéma historique".into(),
        ));
    }
    Ok(DecodedSnapshot {
        snapshot,
        legacy: true,
    })
}

// Editable links first appeared in schema 10. Its semantics must never
// retroactively accept a formerly invalid shared pattern.
fn validate_legacy_pattern_ownership(value: &serde_json::Value) -> Result<(), DecodeError> {
    let mut owned = std::collections::HashSet::new();
    if let Some(clips) = value
        .get("document")
        .and_then(|d| d.get("clips"))
        .and_then(serde_json::Value::as_array)
    {
        for clip in clips {
            if let Some(content) = clip.get("content")
                && content.get("kind").and_then(serde_json::Value::as_str) == Some("Notes")
                && let Some(pattern) = content.get("pattern").and_then(serde_json::Value::as_u64)
                && !owned.insert(pattern)
            {
                return Err(DecodeError::Unsupported(
                    "Partage éditable de pattern absent des schémas1–9".into(),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod note_links_tests;

#[derive(Clone, Copy, Debug, PartialEq)]
enum BackupStage {
    FileSynced,
    Published,
    DirectorySynced,
}
fn fail(stage: BackupStage, fault: Option<BackupStage>) -> Result<(), StorageError> {
    if Some(stage) == fault {
        Err(StorageError(format!(
            "Interruption migration de test à {stage:?}"
        )))
    } else {
        Ok(())
    }
}
fn backup_file(
    directory: &Directory,
    name: &str,
    maximum: u64,
    fault: Option<BackupStage>,
) -> Result<(), StorageError> {
    let mut source = directory.open_regular(name)?;
    let size = source
        .metadata()
        .map_err(|e| err("Dimensions original migration", e))?
        .len();
    if size > maximum {
        return Err(StorageError("Original migration hors limites".into()));
    }
    let mut temporary = Temporary::new(directory, "migration-v1")?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 65536];
    let mut copied = 0_u64;
    loop {
        let count = source
            .read(&mut buffer)
            .map_err(|e| err("Lecture original migration", e))?;
        if count == 0 {
            break;
        }
        copied += count as u64;
        if copied > maximum {
            return Err(StorageError(
                "Original migration agrandi hors limites".into(),
            ));
        }
        hash.update(&buffer[..count]);
        temporary
            .file
            .write_all(&buffer[..count])
            .map_err(|e| err("Copie original migration", e))?;
    }
    if copied != size {
        return Err(StorageError(
            "Original migration modifié pendant copie".into(),
        ));
    }
    temporary
        .file
        .sync_all()
        .map_err(|e| err("Synchronisation backup migration", e))?;
    fail(BackupStage::FileSynced, fault)?;
    let hash = format!("{:x}", hash.finalize());
    let (stem, extension) = match name {
        "project.json" => ("project", "json"),
        "previous.json" => ("previous", "json"),
        "journal.bin" => ("journal", "bin"),
        _ => return Err(StorageError("Nom original migration invalide".into())),
    };
    let destination_name = format!("migration-v1-{stem}-{hash}.{extension}");
    let destination = directory.path(&destination_name);
    match fs::hard_link(&temporary.path, &destination) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            directory.regular_exists(&destination_name)?;
            if content_hash(&destination).map_err(|e| err("Vérification backup migration", e))?
                != hash
            {
                return Err(StorageError(
                    "Backup migration altéré ; aucun remplacement autorisé".into(),
                ));
            }
            directory
                .open_regular(&destination_name)?
                .sync_all()
                .map_err(|e| err("Synchronisation backup existant", e))?;
        }
        Err(e) => return Err(err("Publication backup migration", e)),
    }
    fail(BackupStage::Published, fault)?;
    directory.sync()?;
    fail(BackupStage::DirectorySynced, fault)
}
pub(super) fn backup_before_write(
    directory: &Directory,
    has_legacy: bool,
    has_current: bool,
) -> Result<(), StorageError> {
    backup_impl(directory, has_legacy, has_current, None)
}
fn backup_impl(
    directory: &Directory,
    has_legacy: bool,
    has_current: bool,
    fault: Option<BackupStage>,
) -> Result<(), StorageError> {
    backup_with_manifest(directory, has_legacy, has_current, None, fault)
}
pub(super) fn backup_before_save(
    directory: &Directory,
    has_legacy: bool,
    has_current: bool,
    manifest: Option<&LoadedManifest>,
) -> Result<(), StorageError> {
    backup_with_manifest(directory, has_legacy, has_current, Some(manifest), None)
}
fn backup_with_manifest(
    directory: &Directory,
    has_legacy: bool,
    has_current: bool,
    loaded_manifest: Option<Option<&LoadedManifest>>,
    fault: Option<BackupStage>,
) -> Result<(), StorageError> {
    let mut legacy_manifest = false;
    for name in ["project.json", "previous.json"] {
        if name == "project.json"
            && let Some(manifest) = loaded_manifest
        {
            if manifest.is_some_and(|manifest| manifest.legacy) {
                legacy_manifest = true;
                backup_file(directory, name, MAX_MANIFEST_BYTES, fault)?;
            }
            continue;
        }
        if directory.regular_exists(name)? {
            let manifest = DirectoryRepository::read_manifest_data(directory, name)?;
            if manifest.legacy {
                legacy_manifest |= name == "project.json";
                backup_file(directory, name, MAX_MANIFEST_BYTES, fault)?;
            }
        }
    }
    // A mixed journal already contains current business-schema records; its
    // original legacy bytes were preserved before the first current append.
    // Avoid copying a growing mixed journal on every edit. The binary journal
    // envelope stays version1 independently of the project's business schema.
    if !has_current && (legacy_manifest || has_legacy) && directory.regular_exists("journal.bin")? {
        backup_file(directory, "journal.bin", 256 * 1024 * 1024, fault)?;
    }
    Ok(())
}

#[cfg(test)]
mod clip_name_tests;
#[cfg(test)]
mod launcher_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod automation_tests;
#[cfg(test)]
mod timing_tests;
