use crate::{
    DeviceInstance, DeviceKind, DrumPad, DrumPadImport, MAX_DRUM_PADS, Note, NotePattern,
    NotePatternInput, SampleParameters, SamplerProgram, SynthParameters,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use studio_realtime_contracts::{
    BeatTime, MAX_CLIPS, MAX_PATTERN_NOTES, MAX_PROJECT_NOTES, MAX_TRACKS, ProjectRevision,
    SourceFrame, TICKS_PER_BEAT,
};

macro_rules! identity {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(u64);
        impl $name {
            pub const fn new(value: u64) -> Self {
                Self(value)
            }
            pub const fn get(self) -> u64 {
                self.0
            }
        }
    };
}
identity!(ProjectId);
identity!(TrackId);
identity!(AssetId);
identity!(ClipId);
identity!(NoteId);
identity!(ControllerId);
identity!(PatternId);
identity!(DeviceId);
identity!(PadId);
identity!(SidechainId);
identity!(TakeSetId);
identity!(TakeLaneId);
identity!(CompRegionId);
identity!(SceneId);
identity!(SlotId);
identity!(AutomationLaneId);
identity!(AutomationPointId);
identity!(MarkerId);
identity!(PerformanceRegionId);
mod controllers;
mod markers;
pub use markers::*;
mod performance;
pub use performance::*;
mod timing;
pub use timing::*;
mod automation;
pub use automation::*;
mod launcher;
pub use launcher::*;
mod groups;
pub use groups::*;
mod recorded_notes;
mod takes;
pub use takes::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainError(pub String);
impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for DomainError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Audio,
    Instrument,
    Bus,
    Group,
    Master,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    id: TrackId,
    name: String,
    kind: TrackKind,
    gain: f32,
    pan: f32,
    muted: bool,
    color: String,
    device: Option<DeviceId>,
    solo: bool,
    effects: Vec<DeviceId>,
}
impl Track {
    pub fn solo(&self) -> bool {
        self.solo
    }
    pub fn effects(&self) -> &[DeviceId] {
        &self.effects
    }
    pub fn id(&self) -> TrackId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn kind(&self) -> TrackKind {
        self.kind
    }
    pub fn gain(&self) -> f32 {
        self.gain
    }
    pub fn pan(&self) -> f32 {
        self.pan
    }
    pub fn muted(&self) -> bool {
        self.muted
    }
    pub fn color(&self) -> &str {
        &self.color
    }
    pub fn device(&self) -> Option<DeviceId> {
        self.device
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaAsset {
    id: AssetId,
    hash: String,
    relative_path: String,
    sample_rate: u32,
    channels: u16,
    frames: SourceFrame,
}
impl MediaAsset {
    pub fn new(
        id: AssetId,
        hash: String,
        relative_path: String,
        sample_rate: u32,
        channels: u16,
        frames: SourceFrame,
    ) -> Result<Self, DomainError> {
        let a = Self {
            id,
            hash,
            relative_path,
            sample_rate,
            channels,
            frames,
        };
        a.validate()?;
        Ok(a)
    }
    pub fn with_id(mut self, id: AssetId) -> Self {
        self.id = id;
        self
    }
    pub fn id(&self) -> AssetId {
        self.id
    }
    pub fn hash(&self) -> &str {
        &self.hash
    }
    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn frames(&self) -> SourceFrame {
        self.frames
    }
    fn validate(&self) -> Result<(), DomainError> {
        if self.hash.len() != 64 || !self.hash.bytes().all(|x| x.is_ascii_hexdigit()) {
            return Err(DomainError("Empreinte SHA-256 invalide".into()));
        }
        if self.relative_path != format!("media/{}.wav", self.hash) {
            return Err(DomainError("Chemin média non canonique".into()));
        }
        if !(8000..=192000).contains(&self.sample_rate)
            || !(1..=2).contains(&self.channels)
            || self.frames.0 == 0
            || self.frames.0 > u64::from(self.sample_rate) * 3600
        {
            return Err(DomainError("Dimensions média hors limites M1".into()));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum ClipContent {
    Audio {
        asset: AssetId,
        source_offset: SourceFrame,
        source_length: SourceFrame,
    },
    CompAudio {
        take_set: TakeSetId,
        source_offset: SourceFrame,
        source_length: SourceFrame,
    },
    Notes {
        pattern: PatternId,
        offset: BeatTime,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipInstance {
    id: ClipId,
    #[serde(deserialize_with = "required_nullable")]
    name: Option<String>,
    content: ClipContent,
    length: BeatTime,
    gain: f32,
    fade_in: BeatTime,
    fade_out: BeatTime,
    reverse: bool,
    comp_crossfades: Vec<CompCrossfade>,
    stretch_ppm: u32,
    // The first schema 11 snapshots predate independent transposition.
    #[serde(default)]
    pitch_cents: i16,
    #[serde(deserialize_with = "required_nullable")]
    source_bpm_milli: Option<u32>,
    #[serde(deserialize_with = "required_nullable")]
    cue: Option<SourceFrame>,
    power_in: bool,
    power_out: bool,
}
// Every nullable key is mandatory. A plain Option would accept omission.
fn required_nullable<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}
impl ClipInstance {
    fn new(id: ClipId, name: Option<String>, content: ClipContent, length: BeatTime) -> Self {
        Self {
            id,
            name,
            content,
            length,
            gain: 1.0,
            fade_in: BeatTime::ZERO,
            fade_out: BeatTime::ZERO,
            reverse: false,
            comp_crossfades: Vec::new(),
            stretch_ppm: NOMINAL_STRETCH_PPM,
            pitch_cents: 0,
            source_bpm_milli: None,
            cue: None,
            power_in: false,
            power_out: false,
        }
    }

    /// Instance-local label. None inherits the pattern/track label for legacy clips.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    pub fn comp_crossfades(&self) -> &[CompCrossfade] {
        &self.comp_crossfades
    }
    pub fn take_set(&self) -> Option<TakeSetId> {
        match self.content {
            ClipContent::CompAudio { take_set, .. } => Some(take_set),
            _ => None,
        }
    }
    pub fn id(&self) -> ClipId {
        self.id
    }
    pub fn content(&self) -> &ClipContent {
        &self.content
    }
    pub fn asset(&self) -> Option<AssetId> {
        match self.content {
            ClipContent::Audio { asset, .. } => Some(asset),
            _ => None,
        }
    }
    pub fn source_offset(&self) -> Option<SourceFrame> {
        match self.content {
            ClipContent::Audio { source_offset, .. }
            | ClipContent::CompAudio { source_offset, .. } => Some(source_offset),
            _ => None,
        }
    }
    pub fn source_length(&self) -> Option<SourceFrame> {
        match self.content {
            ClipContent::Audio { source_length, .. }
            | ClipContent::CompAudio { source_length, .. } => Some(source_length),
            _ => None,
        }
    }
    pub fn length(&self) -> BeatTime {
        self.length
    }
    pub fn gain(&self) -> f32 {
        self.gain
    }
    pub fn fade_in(&self) -> BeatTime {
        self.fade_in
    }
    pub fn fade_out(&self) -> BeatTime {
        self.fade_out
    }
    pub fn reverse(&self) -> bool {
        self.reverse
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArrangementPlacement {
    clip: ClipId,
    track: TrackId,
    start: BeatTime,
}
impl ArrangementPlacement {
    pub fn clip(&self) -> ClipId {
        self.clip
    }
    pub fn track(&self) -> TrackId {
        self.track
    }
    pub fn start(&self) -> BeatTime {
        self.start
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDocument {
    version: u32,
    id: ProjectId,
    name: String,
    next_id: u64,
    tempo_milli_bpm: u32,
    numerator: u8,
    denominator: u8,
    tracks: Vec<Track>,
    assets: Vec<MediaAsset>,
    clips: Vec<ClipInstance>,
    placements: Vec<ArrangementPlacement>,
    patterns: Vec<NotePattern>,
    devices: Vec<DeviceInstance>,
    routing: crate::RoutingGraph,
    take_sets: Vec<TakeSet>,
    track_groups: Vec<TrackGroupLink>,
    scenes: Vec<Scene>,
    launcher_slots: Vec<LauncherSlot>,
    automation: Vec<AutomationLane>,
    markers: Vec<Marker>,
    performance_regions: Vec<PerformanceRegion>,
    frozen_tracks: Vec<FrozenTrack>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSnapshot {
    pub revision: ProjectRevision,
    pub document: ProjectDocument,
}
impl ProjectDocument {
    /// Deterministic fixture/legacy constructor. Application composition must
    /// inject a fresh ProjectId with `with_id` for every newly created project.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            version: 12,
            id: ProjectId::new(1),
            name: name.into(),
            next_id: 2,
            tempo_milli_bpm: 120000,
            numerator: 4,
            denominator: 4,
            tracks: vec![],
            assets: vec![],
            clips: vec![],
            placements: vec![],
            patterns: vec![],
            devices: vec![],
            routing: crate::RoutingGraph::default(),
            take_sets: Vec::new(),
            track_groups: Vec::new(),
            scenes: Vec::new(),
            launcher_slots: Vec::new(),
            automation: Vec::new(),
            markers: Vec::new(),
            performance_regions: Vec::new(),
            frozen_tracks: Vec::new(),
        }
    }
    pub fn with_id(name: impl Into<String>, id: ProjectId) -> Result<Self, DomainError> {
        let mut document = Self::new(name);
        document.id = id;
        document.validate()?;
        Ok(document)
    }
    pub fn take_sets(&self) -> &[TakeSet] {
        &self.take_sets
    }
    pub fn take_set(&self, id: TakeSetId) -> Option<&TakeSet> {
        self.take_sets.iter().find(|t| t.id() == id)
    }
    /// Write the oldest schema capable of representing every insert.
    pub fn schema_for_effects(&self) -> u32 {
        self.devices
            .iter()
            .map(|device| match device.kind() {
                DeviceKind::Effect {
                    program: studio_realtime_contracts::EffectProgram::MultiEq { .. },
                    ..
                } => 15,
                DeviceKind::Effect {
                    program: studio_realtime_contracts::EffectProgram::Reverb2(_),
                    ..
                } => 14,
                DeviceKind::Effect { program, .. } if program.requires_schema_13() => 13,
                _ => 12,
            })
            .max()
            .unwrap_or(12)
    }

    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn id(&self) -> ProjectId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn tempo_milli_bpm(&self) -> u32 {
        self.tempo_milli_bpm
    }
    pub fn time_signature(&self) -> (u8, u8) {
        (self.numerator, self.denominator)
    }
    pub fn routing(&self) -> &crate::RoutingGraph {
        &self.routing
    }
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }
    pub fn assets(&self) -> &[MediaAsset] {
        &self.assets
    }
    pub fn clips(&self) -> &[ClipInstance] {
        &self.clips
    }
    pub fn patterns(&self) -> &[NotePattern] {
        &self.patterns
    }
    pub fn devices(&self) -> &[DeviceInstance] {
        &self.devices
    }
    pub fn pattern(&self, id: PatternId) -> Option<&NotePattern> {
        self.patterns.iter().find(|p| p.id() == id)
    }
    pub fn device(&self, id: DeviceId) -> Option<&DeviceInstance> {
        self.devices.iter().find(|d| d.id() == id)
    }
    pub fn pattern_for_clip(&self, id: ClipId) -> Option<&NotePattern> {
        match self.clip(id)?.content {
            ClipContent::Notes { pattern, .. } => self.pattern(pattern),
            _ => None,
        }
    }
    pub fn placements(&self) -> &[ArrangementPlacement] {
        &self.placements
    }
    pub fn clip(&self, id: ClipId) -> Option<&ClipInstance> {
        self.clips.iter().find(|x| x.id == id)
    }
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|x| x.id == id)
    }
    pub fn asset(&self, id: AssetId) -> Option<&MediaAsset> {
        self.assets.iter().find(|x| x.id == id)
    }
    pub fn placement(&self, id: ClipId) -> Option<&ArrangementPlacement> {
        self.placements.iter().find(|x| x.clip == id)
    }
    fn next(&mut self) -> u64 {
        if self.next_id == self.id.get() {
            self.next_id += 1;
        }
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    /// Keep identifiers reserved by undone edits from being reused by a new edit.
    pub fn retain_identifier_high_water(&mut self, other: &Self) {
        self.next_id = self.next_id.max(other.next_id);
    }
    pub fn import_audio(
        &mut self,
        asset: MediaAsset,
        name: String,
        start: BeatTime,
    ) -> Result<ClipId, DomainError> {
        if self.tracks.len() >= MAX_TRACKS
            || self.routing.connections.len() >= routing_editing::MAX_CONNECTIONS
            || self.clips.len() >= MAX_CLIPS
            || start.ticks() < 0
            || start.ticks() > TICKS_PER_BEAT * 32_000
            || self.next_id > u64::MAX - 10
        {
            return Err(DomainError(
                "Limite de pistes/clips ou position invalide".into(),
            ));
        }
        asset.validate()?;
        clip_editing::validate_clip_name(&name)?;
        let duration = BeatTime::from_frames(
            asset.frames.0 as i64,
            asset.sample_rate,
            self.tempo_milli_bpm,
        );
        if duration.ticks() <= 0 {
            return Err(DomainError("Média trop court".into()));
        }
        let aid = AssetId::new(self.next());
        let tid = TrackId::new(self.next());
        let cid = ClipId::new(self.next());
        let colors = ["#68b9d9", "#d5a768", "#98bc7a", "#b69dd9"];
        self.tracks.push(Track {
            id: tid,
            name: name.clone(),
            kind: TrackKind::Audio,
            gain: 1.0,
            pan: 0.0,
            muted: false,
            color: colors[self.tracks.len() % colors.len()].into(),
            device: None,
            solo: false,
            effects: Vec::new(),
        });
        self.routing.main(tid);
        let source_length = asset.frames;
        self.assets.push(asset.with_id(aid));
        self.clips.push(ClipInstance::new(
            cid,
            Some(name),
            ClipContent::Audio {
                asset: aid,
                source_offset: SourceFrame(0),
                source_length,
            },
            duration,
        ));
        self.placements.push(ArrangementPlacement {
            clip: cid,
            track: tid,
            start,
        });
        Ok(cid)
    }
    pub fn move_clip(&mut self, id: ClipId, start: BeatTime) -> Result<(), DomainError> {
        if matches!(self.clip_context(id), Some(ClipContext::Launcher { .. })) {
            return Err(DomainError("Le clip du lanceur n'a pas de position arrangement ; utiliser déplacer vers l'arrangement".into()));
        }
        if start.ticks() < 0 || start.ticks() > TICKS_PER_BEAT * 32_000 {
            return Err(DomainError("Position hors limites".into()));
        }
        self.placements
            .iter_mut()
            .find(|x| x.clip == id)
            .ok_or_else(|| DomainError("Clip absent".into()))?
            .start = start;
        Ok(())
    }
    pub fn set_fades(
        &mut self,
        id: ClipId,
        fade_in: BeatTime,
        fade_out: BeatTime,
    ) -> Result<(), DomainError> {
        let clip = self
            .clips
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        if matches!(clip.content, ClipContent::Notes { .. }) {
            return Err(DomainError(
                "Fondus non pris en charge pour un clip de notes".into(),
            ));
        }
        if fade_in.ticks() < 0
            || fade_out.ticks() < 0
            || fade_in.ticks().saturating_add(fade_out.ticks()) > clip.length.ticks()
        {
            return Err(DomainError("Fondus négatifs ou dépassant le clip".into()));
        }
        clip.fade_in = fade_in;
        clip.fade_out = fade_out;
        Ok(())
    }
    pub fn split_clip(&mut self, id: ClipId, at: BeatTime) -> Result<ClipId, DomainError> {
        self.edit_tracks(|next| next.split_clip_inner(id, at))
    }
    fn split_clip_inner(&mut self, id: ClipId, at: BeatTime) -> Result<ClipId, DomainError> {
        if matches!(self.clip_context(id), Some(ClipContext::Launcher { .. })) {
            return Err(DomainError("Découpe arrangement indisponible pour un slot ; déplacer le clip vers l'arrangement".into()));
        }
        if self.clips.len() >= MAX_CLIPS {
            return Err(DomainError("Trop de clips".into()));
        }
        let original = self
            .clip(id)
            .cloned()
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        let bounds = self.cut_bounds(&original)?;
        if at.ticks() <= 0
            || at.ticks() >= original.length.ticks()
            || at.ticks() < original.fade_in.ticks()
            || at.ticks() > original.length.ticks() - original.fade_out.ticks()
        {
            return Err(DomainError("Découpe hors clip ou dans un fondu".into()));
        }
        let place = self
            .placement(id)
            .cloned()
            .ok_or_else(|| DomainError("Placement absent".into()))?;
        let offset = bounds.frames_for(at, true);
        if offset == 0 || offset >= bounds.length_frames() {
            return Err(DomainError("Découpe inférieure à un sample".into()));
        }
        let left_bounds = bounds.crop(0, bounds.length_frames() - offset)?;
        let right_bounds = bounds.crop(offset, 0)?;
        if left_bounds.duration_ticks() < original.fade_in.ticks()
            || right_bounds.duration_ticks() < original.fade_out.ticks()
        {
            return Err(DomainError("Découpe arrondie dans un fondu".into()));
        }
        let right_start = BeatTime::from_ticks(place.start.ticks() + left_bounds.duration_ticks());
        let mut right = original;
        self.copy_comp_content(&mut right)?;
        self.reserve_ids(1)?;
        let new_id = ClipId::new(self.next());
        right.id = new_id;
        right_bounds.apply(&mut right)?;
        right.fade_in = BeatTime::ZERO;
        right.power_in = false;
        let left = self.clips.iter_mut().find(|x| x.id == id).unwrap();
        left_bounds.apply(left)?;
        left.fade_out = BeatTime::ZERO;
        left.power_out = false;
        self.clips.push(right);
        self.placements.push(ArrangementPlacement {
            clip: new_id,
            track: place.track,
            start: right_start,
        });
        self.copy_clip_automation(id, new_id, place.track, None)?;
        Ok(new_id)
    }
    /// Trim removes source frames, never edits the immutable media. Timeline
    /// follows the canonical source boundary, preserving the resampling origin.
    pub fn trim_clip(
        &mut self,
        id: ClipId,
        left: BeatTime,
        right: BeatTime,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| next.trim_clip_inner(id, left, right))
    }
    fn trim_clip_inner(
        &mut self,
        id: ClipId,
        left: BeatTime,
        right: BeatTime,
    ) -> Result<(), DomainError> {
        if left.ticks() < 0 || right.ticks() < 0 {
            return Err(DomainError("Rognage négatif".into()));
        }
        let original = self
            .clip(id)
            .cloned()
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        let bounds = self.cut_bounds(&original)?;
        let cut_l = bounds.frames_for(left, true);
        let cut_r = bounds.frames_for(right, false);
        if !(1..bounds.length_frames()).contains(&cut_l.saturating_add(cut_r)) {
            return Err(DomainError(
                "Rognage inférieur à un sample ou supprimant tout le clip".into(),
            ));
        }
        let cropped = bounds.crop(cut_l, cut_r)?;
        let removed_left = bounds.shift(&cropped);
        let removed_right = original.length.ticks() - cropped.duration_ticks() - removed_left;
        if (cut_l > 0 && removed_left < original.fade_in.ticks())
            || (cut_r > 0 && removed_right < original.fade_out.ticks())
        {
            return Err(DomainError(
                "Rognage dans un fondu refusé pour conserver l'enveloppe audible".into(),
            ));
        }
        match self
            .clip_context(id)
            .ok_or_else(|| DomainError("Contexte du clip absent".into()))?
        {
            ClipContext::Arrangement { start, .. } => {
                let shifted = start
                    .ticks()
                    .checked_add(removed_left)
                    .ok_or_else(|| DomainError("Position dépassée".into()))?;
                self.placements
                    .iter_mut()
                    .find(|p| p.clip == id)
                    .unwrap()
                    .start = BeatTime::from_ticks(shifted);
            }
            ClipContext::Launcher { .. } => {} // Local trim never creates a timeline placement.
        }
        let clip = self.clips.iter_mut().find(|c| c.id == id).unwrap();
        cropped.apply(clip)?;
        if cut_l > 0 {
            clip.fade_in = BeatTime::ZERO;
            clip.power_in = false;
        }
        if cut_r > 0 {
            clip.fade_out = BeatTime::ZERO;
            clip.power_out = false;
        }
        Ok(())
    }
    /// Copies are independently editable; only immutable audio/programs are shared.
    pub fn duplicate_clip(&mut self, id: ClipId, start: BeatTime) -> Result<ClipId, DomainError> {
        if self.clip(id).is_some_and(|c| c.take_set().is_some()) || self.has_clip_automation(id) {
            self.edit_tracks(|next| next.duplicate_clip_inner(id, start))
        } else {
            // Plain clips already admit their entire copy before mutating.
            // Keep the existing fast path for bulk fixture construction.
            self.duplicate_clip_inner(id, start)
        }
    }
    fn duplicate_clip_inner(&mut self, id: ClipId, start: BeatTime) -> Result<ClipId, DomainError> {
        let copy = self
            .clip(id)
            .cloned()
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        let track = self
            .clip_context(id)
            .ok_or_else(|| DomainError("Contexte du clip absent".into()))?
            .track();
        self.place_copy(copy, track, start, None)
    }

    fn place_copy(
        &mut self,
        mut copy: ClipInstance,
        track: TrackId,
        start: BeatTime,
        frozen: Option<&Self>,
    ) -> Result<ClipId, DomainError> {
        if self.clips.len() >= MAX_CLIPS
            || start.ticks() < 0
            || start.ticks() > TICKS_PER_BEAT * 32_000
        {
            return Err(DomainError("Duplication hors limites".into()));
        }
        if start
            .ticks()
            .checked_add(copy.length.ticks())
            .is_none_or(|end| end > i64::from(self.tempo_milli_bpm) * 57_600)
        {
            return Err(DomainError("Duplication dépassant une heure".into()));
        }
        let mut pattern_copy = match copy.content {
            ClipContent::CompAudio { .. } => {
                self.copy_comp_content_from(&mut copy, frozen)?;
                self.reserve_ids(1)?;
                None
            }
            ClipContent::Notes { pattern, offset } => {
                self.admit_scheduled_notes(
                    frozen
                        .unwrap_or(self)
                        .pattern(pattern)
                        .ok_or_else(|| DomainError("Pattern absent".into()))?
                        .notes
                        .len(),
                )?;
                let mut pattern = frozen
                    .unwrap_or(self)
                    .pattern(pattern)
                    .cloned()
                    .ok_or_else(|| DomainError("Pattern absent".into()))?;
                if self.patterns.len() >= MAX_CLIPS
                    || self.note_count().saturating_add(pattern.notes.len()) > 100_000
                {
                    return Err(DomainError("Limite de notes/patterns dépassée".into()));
                }
                self.admit_controllers(pattern.controllers.len())?;
                self.reserve_ids(pattern.notes.len() + pattern.controllers.len() + 2)?;
                pattern.id = PatternId::new(self.next());
                for note in &mut pattern.notes {
                    note.id = NoteId::new(self.next());
                }
                for event in &mut pattern.controllers {
                    event.id = ControllerId::new(self.next());
                }
                copy.content = ClipContent::Notes {
                    pattern: pattern.id,
                    offset,
                };
                Some(pattern)
            }
            _ => {
                self.reserve_ids(1)?;
                None
            }
        };
        let original = copy.id;
        let new_id = ClipId::new(self.next());
        copy.id = new_id;
        if let Some(pattern) = pattern_copy.take() {
            self.patterns.push(pattern);
        }
        self.clips.push(copy);
        self.placements.push(ArrangementPlacement {
            clip: new_id,
            track,
            start,
        });
        self.copy_clip_automation(original, new_id, track, frozen)?;
        Ok(new_id)
    }
    pub fn set_clip_properties(
        &mut self,
        id: ClipId,
        gain: f32,
        reverse: bool,
    ) -> Result<(), DomainError> {
        if !gain.is_finite() || !(0.0..=4.0).contains(&gain) {
            return Err(DomainError("Gain du clip attendu entre 0 et 4".into()));
        }
        let reverse_changed =
            self.clip(id).is_some_and(|c| c.reverse != reverse) && self.has_clip_automation(id);
        if reverse_changed {
            return self.edit_tracks(|next| next.write_clip_properties(id, gain, reverse));
        }
        self.write_clip_properties(id, gain, reverse)
    }
    fn write_clip_properties(
        &mut self,
        id: ClipId,
        gain: f32,
        reverse: bool,
    ) -> Result<(), DomainError> {
        let clip = self
            .clips
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        if reverse && matches!(clip.content, ClipContent::Notes { .. }) {
            return Err(DomainError(
                "Reverse non pris en charge pour un clip de notes".into(),
            ));
        }
        clip.gain = gain;
        clip.reverse = reverse;
        Ok(())
    }
    pub fn set_track_mix(
        &mut self,
        id: TrackId,
        gain: f32,
        pan: f32,
        muted: bool,
    ) -> Result<(), DomainError> {
        if !gain.is_finite()
            || !(0.0..=4.0).contains(&gain)
            || !pan.is_finite()
            || !(-1.0..=1.0).contains(&pan)
        {
            return Err(DomainError("Gain/pan hors limites".into()));
        }
        let t = self
            .tracks
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or_else(|| DomainError("Piste absente".into()))?;
        t.gain = gain;
        t.pan = pan;
        t.muted = muted;
        Ok(())
    }
    pub fn set_tempo(&mut self, tempo: u32) -> Result<(), DomainError> {
        self.edit_tracks(|next| next.set_tempo_inner(tempo, false))
    }
    fn note_count(&self) -> usize {
        self.patterns
            .iter()
            .fold(0_usize, |sum, p| sum.saturating_add(p.notes.len()))
    }
    fn reserve_ids(&self, count: usize) -> Result<(), DomainError> {
        if self
            .next_id
            .checked_add(count as u64 + 1)
            .is_none_or(|end| end > u64::MAX - 10)
        {
            return Err(DomainError("Identifiants épuisés".into()));
        }
        Ok(())
    }
    fn notes_pattern_id(&self, clip: ClipId) -> Result<PatternId, DomainError> {
        match self
            .clip(clip)
            .ok_or_else(|| DomainError("Clip absent".into()))?
            .content
        {
            ClipContent::Notes {
                pattern,
                offset: BeatTime::ZERO,
            } => Ok(pattern),
            _ => Err(DomainError(
                "Cette commande exige un clip de notes sans offset".into(),
            )),
        }
    }
    pub fn create_instrument_clip(
        &mut self,
        name: String,
        start: BeatTime,
        length: BeatTime,
        params: SynthParameters,
    ) -> Result<ClipId, DomainError> {
        params.validate()?;
        self.validate_instrument_creation(&name, start, length)?;
        self.reserve_ids(4)?;
        Ok(self.append_instrument_clip(name, start, length, DeviceKind::SubtractiveSynth(params)))
    }
    /// Control-thread batch edit. Inputs have no identities; the document assigns
    /// all IDs together and publishes only a fully validated candidate. Import
    /// preserves note order, duplicates and off-grid positions without changing
    /// the existing project tempo, meter, instruments or media.
    pub fn import_note_patterns(
        &mut self,
        patterns: Vec<NotePatternInput>,
        start: BeatTime,
        params: SynthParameters,
    ) -> Result<Vec<ClipId>, DomainError> {
        params.validate()?;
        self.validate()?;
        let parts = patterns.len();
        if parts == 0
            || parts > MAX_TRACKS
            || self.tracks.len() + parts > MAX_TRACKS
            || self.routing.connections.len() + parts > routing_editing::MAX_CONNECTIONS
            || self.devices.len() + parts > MAX_TRACKS
            || self.patterns.len() + parts > MAX_CLIPS
            || self.clips.len() + parts > MAX_CLIPS
        {
            return Err(DomainError(
                "Import de patterns vide ou capacités de projet dépassées".into(),
            ));
        }
        let existing_notes = self.note_count();
        let existing_scheduled = self.scheduled_note_count();
        let mut note_count = 0;
        let mut controller_count = 0;
        for pattern in &patterns {
            self.validate_instrument_creation(&pattern.name, start, pattern.length)?;
            Self::validate_controller_input(pattern)?;
            if (pattern.notes.is_empty() && pattern.controllers.is_empty())
                || pattern.notes.len() > MAX_PATTERN_NOTES
            {
                return Err(DomainError(
                    "Partie MIDI vide ou dépassant 4096 notes".into(),
                ));
            }
            controller_count += pattern.controllers.len();
            note_count += pattern.notes.len();
            if existing_notes + note_count > MAX_PROJECT_NOTES
                || existing_scheduled.saturating_add(note_count) > MAX_PROJECT_NOTES
            {
                return Err(DomainError("Limite de notes du projet atteinte".into()));
            }
            for note in &pattern.notes {
                Note::validate_values(
                    note.key,
                    note.velocity,
                    note.start,
                    note.length,
                    pattern.length,
                )?;
            }
        }
        self.admit_controllers(controller_count)?;
        self.reserve_ids(4 * parts + note_count + controller_count)?;
        let mut next = self.clone();
        let mut clips = Vec::with_capacity(parts);
        for pattern in patterns {
            let clip = next.append_instrument_clip(
                pattern.name,
                start,
                pattern.length,
                DeviceKind::SubtractiveSynth(params),
            );
            let mut notes = Vec::with_capacity(pattern.notes.len());
            for input in pattern.notes {
                notes.push(Note {
                    id: NoteId::new(next.next()),
                    key: input.key,
                    velocity: input.velocity,
                    start: input.start,
                    length: input.length,
                });
            }
            let controllers = next.allocate_controllers(pattern.controllers);
            let target = next
                .patterns
                .last_mut()
                .ok_or_else(|| DomainError("Pattern importé non préparé".into()))?;
            target.notes = notes;
            target.channel = pattern.channel;
            target.controllers = controllers;
            clips.push(clip);
        }
        next.validate()?;
        *self = next;
        Ok(clips)
    }
    fn validate_instrument_creation(
        &self,
        name: &str,
        start: BeatTime,
        length: BeatTime,
    ) -> Result<(), DomainError> {
        if name.len() > 512
            || self.tracks.len() >= MAX_TRACKS
            || self.routing.connections.len() >= routing_editing::MAX_CONNECTIONS
            || self.clips.len() >= MAX_CLIPS
            || self.patterns.len() >= MAX_CLIPS
            || self.devices.len() >= MAX_TRACKS
            || start.ticks() < 0
            || start.ticks() > TICKS_PER_BEAT * 32_000
            || length.ticks() <= 0
            || start
                .ticks()
                .checked_add(length.ticks())
                .is_none_or(|end| end > i64::from(self.tempo_milli_bpm) * 57_600)
        {
            return Err(DomainError("Piste instrument/clip hors limites".into()));
        }
        Ok(())
    }
    // Called only after all dimensions and IDs are reserved. There is one
    // instrument track and canonical pattern, never one sequencer per pad.
    fn append_instrument_clip(
        &mut self,
        name: String,
        start: BeatTime,
        length: BeatTime,
        kind: DeviceKind,
    ) -> ClipId {
        let track = TrackId::new(self.next());
        let device = DeviceId::new(self.next());
        let pattern = PatternId::new(self.next());
        let clip = ClipId::new(self.next());
        let colors = ["#68b9d9", "#d5a768", "#98bc7a", "#b69dd9"];
        self.tracks.push(Track {
            id: track,
            name: name.clone(),
            kind: TrackKind::Instrument,
            gain: 1.0,
            pan: 0.0,
            muted: false,
            color: colors[self.tracks.len() % colors.len()].into(),
            device: Some(device),
            solo: false,
            effects: Vec::new(),
        });
        self.routing.main(track);
        self.devices.push(DeviceInstance { id: device, kind });
        self.patterns.push(NotePattern {
            channel: 0,
            controllers: Vec::new(),
            id: pattern,
            name,
            length,
            notes: Vec::new(),
        });
        self.clips.push(ClipInstance::new(
            clip,
            None,
            ClipContent::Notes {
                pattern,
                offset: BeatTime::ZERO,
            },
            length,
        ));
        self.placements
            .push(ArrangementPlacement { clip, track, start });
        clip
    }
    fn validate_sample_source(asset: &MediaAsset) -> Result<(), DomainError> {
        asset.validate()?;
        if asset.frames.0 < 2 || asset.frames.0 > u64::from(asset.sample_rate) * 60 {
            return Err(DomainError(
                "Source sample attendue : 2 frames à 60 secondes".into(),
            ));
        }
        Ok(())
    }
    fn same_media_metadata(left: &MediaAsset, right: &MediaAsset) -> bool {
        left.hash == right.hash
            && left.relative_path == right.relative_path
            && left.sample_rate == right.sample_rate
            && left.channels == right.channels
            && left.frames == right.frames
    }
    // Temporary imports carry no trusted identity. Matching immutable content
    // can reuse an existing project asset, including a missing-file placeholder.
    fn prepare_sample_assets(
        &self,
        sources: &[&MediaAsset],
    ) -> Result<Vec<MediaAsset>, DomainError> {
        let mut fresh: Vec<MediaAsset> = Vec::new();
        for source in sources {
            Self::validate_sample_source(source)?;
            let mut known = false;
            for candidate in self.assets.iter().chain(fresh.iter()) {
                if candidate.hash == source.hash {
                    if !Self::same_media_metadata(candidate, source) {
                        return Err(DomainError(
                            "Même empreinte média, métadonnées contradictoires".into(),
                        ));
                    }
                    known = true;
                }
            }
            if !known {
                if self.assets.len() + fresh.len() >= MAX_CLIPS {
                    return Err(DomainError("Limite de médias du projet atteinte".into()));
                }
                fresh.push((*source).clone());
            }
        }
        Ok(fresh)
    }
    fn install_sample_assets(&mut self, fresh: Vec<MediaAsset>) {
        for asset in fresh {
            let id = AssetId::new(self.next());
            self.assets.push(asset.with_id(id));
        }
    }
    pub fn create_sampler_clip(
        &mut self,
        asset: MediaAsset,
        name: String,
        start: BeatTime,
        length: BeatTime,
        params: SampleParameters,
    ) -> Result<ClipId, DomainError> {
        params.validate()?;
        self.validate()?;
        self.validate_instrument_creation(&name, start, length)?;
        let fresh = self.prepare_sample_assets(&[&asset])?;
        self.reserve_ids(4 + fresh.len())?;
        let mut next = self.clone();
        next.install_sample_assets(fresh);
        let source = next
            .assets
            .iter()
            .find(|a| a.hash == asset.hash)
            .ok_or_else(|| DomainError("Source sample non préparée".into()))?
            .id;
        let clip = next.append_instrument_clip(
            name,
            start,
            length,
            DeviceKind::Sampler(SamplerProgram::new(source, params)?),
        );
        next.validate()?;
        *self = next;
        Ok(clip)
    }
    pub fn create_drum_rack_clip(
        &mut self,
        pads: Vec<DrumPadImport>,
        name: String,
        start: BeatTime,
        length: BeatTime,
    ) -> Result<ClipId, DomainError> {
        if pads.is_empty() || pads.len() > MAX_DRUM_PADS {
            return Err(DomainError("Le drum rack exige 1 à 16 pads".into()));
        }
        let mut mapped = [false; 128];
        for pad in &pads {
            if pad.note > 127 || pad.name.len() > 64 {
                return Err(DomainError("Pad importé hors limites".into()));
            }
            if mapped[usize::from(pad.note)] {
                return Err(DomainError("Mapping de note du drum rack dupliqué".into()));
            }
            mapped[usize::from(pad.note)] = true;
            pad.params.validate()?;
        }
        self.validate()?;
        self.validate_instrument_creation(&name, start, length)?;
        let sources: Vec<_> = pads.iter().map(|p| &p.asset).collect();
        let fresh = self.prepare_sample_assets(&sources)?;
        self.reserve_ids(4 + fresh.len() + pads.len())?;
        let mut next = self.clone();
        next.install_sample_assets(fresh);
        let mut prepared = Vec::with_capacity(pads.len());
        for pad in pads {
            let source = next
                .assets
                .iter()
                .find(|a| a.hash == pad.asset.hash)
                .ok_or_else(|| DomainError("Source du pad non préparée".into()))?
                .id;
            let id = PadId::new(next.next());
            prepared.push(DrumPad::new(
                id,
                pad.note,
                pad.name,
                SamplerProgram::new(source, pad.params)?,
            )?);
        }
        let clip = next.append_instrument_clip(name, start, length, DeviceKind::DrumRack(prepared));
        next.validate()?;
        *self = next;
        Ok(clip)
    }
    pub fn set_sampler_parameters(
        &mut self,
        device: DeviceId,
        params: SampleParameters,
    ) -> Result<(), DomainError> {
        params.validate()?;
        let instance = self
            .devices
            .iter_mut()
            .find(|d| d.id == device)
            .ok_or_else(|| DomainError("Device sampler absent".into()))?;
        let DeviceKind::Sampler(program) = &mut instance.kind else {
            return Err(DomainError("Cette commande exige un device sampler".into()));
        };
        program.params = params;
        Ok(())
    }
    pub fn set_drum_pad_parameters(
        &mut self,
        device: DeviceId,
        pad: PadId,
        params: SampleParameters,
    ) -> Result<(), DomainError> {
        params.validate()?;
        let instance = self
            .devices
            .iter_mut()
            .find(|d| d.id == device)
            .ok_or_else(|| DomainError("Device drum rack absent".into()))?;
        let DeviceKind::DrumRack(pads) = &mut instance.kind else {
            return Err(DomainError(
                "Cette commande exige un device drum rack".into(),
            ));
        };
        let target = pads
            .iter_mut()
            .find(|p| p.id == pad)
            .ok_or_else(|| DomainError("Pad absent de ce drum rack".into()))?;
        target.program.params = params;
        Ok(())
    }
    /// Control-thread edit of the program owned by this device. Every clip of
    /// its instrument track uses this program; notes and allocated IDs stay intact.
    pub fn set_synth_parameters(
        &mut self,
        device: DeviceId,
        params: SynthParameters,
    ) -> Result<(), DomainError> {
        params.validate()?;
        let instance = self
            .devices
            .iter_mut()
            .find(|instance| instance.id == device)
            .ok_or_else(|| {
                DomainError("Synthétiseur absent pour cette identité de device".into())
            })?;
        match &mut instance.kind {
            DeviceKind::SubtractiveSynth(current) => *current = params,
            _ => {
                return Err(DomainError(
                    "Cette commande exige un synthétiseur soustractif".into(),
                ));
            }
        }
        Ok(())
    }
    pub fn add_note(
        &mut self,
        clip: ClipId,
        key: u8,
        velocity: u8,
        start: BeatTime,
        length: BeatTime,
    ) -> Result<NoteId, DomainError> {
        let pattern = self.notes_pattern_id(clip)?;
        let content = self
            .pattern(pattern)
            .ok_or_else(|| DomainError("Pattern absent".into()))?;
        Note::validate_values(key, velocity, start, length, content.length)?;
        if content.notes.len() >= 4096 || self.note_count() >= 100_000 {
            return Err(DomainError("Limite de notes atteinte".into()));
        }
        self.admit_scheduled_notes(self.pattern_instances(pattern))?;
        self.reserve_ids(1)?;
        let id = NoteId::new(self.next());
        self.patterns
            .iter_mut()
            .find(|p| p.id == pattern)
            .ok_or_else(|| DomainError("Pattern absent".into()))?
            .notes
            .push(Note {
                id,
                key,
                velocity,
                start,
                length,
            });
        Ok(id)
    }
    pub fn set_note(
        &mut self,
        clip: ClipId,
        note: NoteId,
        key: u8,
        velocity: u8,
        start: BeatTime,
        length: BeatTime,
    ) -> Result<(), DomainError> {
        let pattern = self.notes_pattern_id(clip)?;
        let content = self
            .patterns
            .iter_mut()
            .find(|p| p.id == pattern)
            .ok_or_else(|| DomainError("Pattern absent".into()))?;
        Note::validate_values(key, velocity, start, length, content.length)?;
        let target = content
            .notes
            .iter_mut()
            .find(|n| n.id == note)
            .ok_or_else(|| DomainError("Note absente de ce clip".into()))?;
        *target = Note {
            id: note,
            key,
            velocity,
            start,
            length,
        };
        Ok(())
    }
    pub fn remove_note(&mut self, clip: ClipId, note: NoteId) -> Result<(), DomainError> {
        let pattern = self.notes_pattern_id(clip)?;
        let content = self
            .patterns
            .iter_mut()
            .find(|p| p.id == pattern)
            .ok_or_else(|| DomainError("Pattern absent".into()))?;
        let index = content
            .notes
            .iter()
            .position(|n| n.id == note)
            .ok_or_else(|| DomainError("Note absente de ce clip".into()))?;
        content.notes.remove(index);
        Ok(())
    }
    pub fn quantize_notes(
        &mut self,
        clip: ClipId,
        grid: BeatTime,
        swing: f32,
    ) -> Result<(), DomainError> {
        if grid.ticks() <= 0 || !swing.is_finite() || !(0.0..=1.0).contains(&swing) {
            return Err(DomainError(
                "Grille positive et swing entre 0 et 1 attendus".into(),
            ));
        }
        let pattern = self.notes_pattern_id(clip)?;
        let content = self
            .patterns
            .iter_mut()
            .find(|p| p.id == pattern)
            .ok_or_else(|| DomainError("Pattern absent".into()))?;
        let grid_ticks = i128::from(grid.ticks());
        let swing_ticks = (grid.ticks() as f64 * f64::from(swing) / 2.0).round() as i128;
        let positions: Result<Vec<_>, _> = content
            .notes
            .iter()
            .map(|note| {
                let index = (i128::from(note.start.ticks()) * 2 + grid_ticks) / (grid_ticks * 2);
                let ticks = index * grid_ticks + if index % 2 == 1 { swing_ticks } else { 0 };
                let ticks = i64::try_from(ticks)
                    .map_err(|_| DomainError("Position quantifiée débordante".into()))?;
                let start = BeatTime::from_ticks(ticks);
                Note::validate_values(note.key, note.velocity, start, note.length, content.length)?;
                Ok(start)
            })
            .collect();
        for (note, start) in content.notes.iter_mut().zip(positions?) {
            note.start = start;
        }
        Ok(())
    }
    pub fn end(&self) -> BeatTime {
        BeatTime::from_ticks(
            self.placements
                .iter()
                .filter_map(|p| {
                    self.clip(p.clip)
                        .map(|c| p.start.ticks().saturating_add(c.length.ticks()))
                })
                .chain(
                    self.performance_regions
                        .iter()
                        .filter(|r| r.enabled())
                        .map(|r| r.end().ticks()),
                )
                .max()
                .unwrap_or(8 * TICKS_PER_BEAT),
        )
    }
    pub fn validate(&self) -> Result<(), DomainError> {
        let fail = |s: &str| Err(DomainError(s.into()));
        if self.version != self.schema_for_effects() {
            return fail("Version de projet non supportée ; aucun écrasement autorisé");
        }
        if self.id.get() == 0 {
            return fail("Identité du projet absente");
        }
        if self.name.len() > 512
            || self.tracks.len() > MAX_TRACKS
            || self.clips.len() > MAX_CLIPS
            || self.assets.len() > MAX_CLIPS
            || self.patterns.len() > MAX_CLIPS
            || self.take_sets.len() > MAX_TAKE_SETS
            || self
                .take_sets
                .iter()
                .map(|t| t.lanes().len())
                .sum::<usize>()
                > MAX_PROJECT_TAKE_LANES
            || self
                .take_sets
                .iter()
                .map(|t| t.regions().len())
                .sum::<usize>()
                > MAX_PROJECT_COMP_REGIONS
            || self.devices.len() > MAX_TRACKS * (1 + studio_realtime_contracts::MAX_TRACK_EFFECTS)
            || self.note_count() > 100_000
            || self.scenes.len() > MAX_SCENES
            || self.launcher_slots.len() > MAX_LAUNCHER_SLOTS
            || self.next_id == 0
            || self.next_id > u64::MAX - 10
        {
            return fail("Dimensions de projet invalides");
        }
        if self.routing.connections.len() + self.routing.sidechains.len()
            > routing_editing::MAX_CONNECTIONS
        {
            return fail("Graphe limité à 256 connexions audio et sidechains");
        }
        if !(20_000..=300_000).contains(&self.tempo_milli_bpm)
            || !(1..=32).contains(&self.numerator)
            || ![1, 2, 4, 8, 16, 32].contains(&self.denominator)
        {
            return fail("Tempo/métrique invalides");
        }
        self.validate_automation()?;
        self.validate_markers()?;
        self.validate_performance()?;
        self.admit_scheduled_notes(0)?;
        self.admit_controllers(0)?;
        let mut ids = std::collections::HashSet::new();
        ids.insert(self.id.0);
        for id in
            self.tracks
                .iter()
                .map(|t| t.id.0)
                .chain(self.markers.iter().map(|m| m.id().get()))
                .chain(self.performance_regions.iter().map(|r| r.id().get()))
                .chain(self.automation.iter().map(|l| l.id().get()))
                .chain(
                    self.automation
                        .iter()
                        .flat_map(|l| l.points().iter().map(|p| p.id().get())),
                )
                .chain(self.assets.iter().map(|a| a.id.0))
                .chain(self.clips.iter().map(|c| c.id.0))
                .chain(self.scenes.iter().map(|s| s.id().get()))
                .chain(self.launcher_slots.iter().map(|s| s.id().get()))
                .chain(self.take_sets.iter().map(|t| t.id().get()))
                .chain(
                    self.take_sets
                        .iter()
                        .flat_map(|t| t.lanes().iter().map(|l| l.id().get())),
                )
                .chain(
                    self.take_sets
                        .iter()
                        .flat_map(|t| t.regions().iter().map(|r| r.id().get())),
                )
                .chain(self.patterns.iter().map(|p| p.id().get()))
                .chain(
                    self.patterns
                        .iter()
                        .flat_map(|p| p.controllers().iter().map(|c| c.id().get())),
                )
                .chain(self.devices.iter().map(|d| d.id().get()))
                .chain(
                    self.devices
                        .iter()
                        .filter_map(|d| match &d.kind {
                            DeviceKind::DrumRack(pads) => Some(pads),
                            _ => None,
                        })
                        .flatten()
                        .map(|pad| pad.id().get()),
                )
                .chain(
                    self.patterns
                        .iter()
                        .flat_map(|p| p.notes().iter().map(|n| n.id().get())),
                )
                .chain(self.routing.connections.iter().filter_map(
                    |connection| match connection.id {
                        crate::ConnectionId::Send(id) => Some(id),
                        crate::ConnectionId::Main(_) => None,
                    },
                ))
                .chain(
                    self.routing
                        .sidechains
                        .iter()
                        .map(|connection| connection.id.get()),
                )
        {
            if id == 0 || id >= self.next_id || !ids.insert(id) {
                return fail("Identités dupliquées ou non réservées");
            }
        }
        for asset in &self.assets {
            asset.validate()?;
        }
        for take_set in &self.take_sets {
            take_set.validate(self)?;
        }
        for device in &self.devices {
            device.validate()?;
            let validate_program = |program: &SamplerProgram| {
                let source = self
                    .asset(program.asset)
                    .ok_or_else(|| DomainError("Référence média du device absente".into()))?;
                Self::validate_sample_source(source)
            };
            match &device.kind {
                DeviceKind::Effect { .. } => {}
                DeviceKind::SubtractiveSynth(_) => {}
                DeviceKind::Sampler(program) => validate_program(program)?,
                DeviceKind::DrumRack(pads) => {
                    for pad in pads {
                        validate_program(&pad.program)?;
                    }
                }
            }
        }
        self.validate_track_groups()?;
        let mut assigned_devices = std::collections::HashSet::new();
        for track in &self.tracks {
            if track.name.len() > 512
                || track.color.len() > 64
                || !track.gain.is_finite()
                || !(0.0..=4.0).contains(&track.gain)
                || !track.pan.is_finite()
                || !(-1.0..=1.0).contains(&track.pan)
            {
                return fail("Piste/mix invalide");
            }
            match (track.kind, track.device) {
                (TrackKind::Audio | TrackKind::Bus | TrackKind::Group, None) => {}
                (TrackKind::Instrument, Some(id))
                    if self
                        .device(id)
                        .is_some_and(|d| !matches!(d.kind(), DeviceKind::Effect { .. }))
                        && assigned_devices.insert(id) => {}
                _ => {
                    return fail(
                        "Type de piste/device incompatible ou device partagé entre pistes",
                    );
                }
            }
        }
        for track in &self.tracks {
            if track.effects.len() > studio_realtime_contracts::MAX_TRACK_EFFECTS {
                return fail("Chaîne limitée à quatre effets par piste");
            }
            for id in &track.effects {
                if !self
                    .device(*id)
                    .is_some_and(|d| matches!(d.kind(), DeviceKind::Effect { .. }))
                    || !assigned_devices.insert(*id)
                {
                    return fail("Effet absent, incompatible ou partagé entre pistes");
                }
            }
        }
        for pattern in &self.patterns {
            if pattern.name.len() > 512
                || pattern.length.ticks() <= 0
                || pattern.length.ticks() > i64::from(self.tempo_milli_bpm) * 57_600
                || pattern.notes.len() > 4096
            {
                return fail("Pattern hors limites");
            }
            Self::validate_controller_events(pattern)?;
            for note in pattern.notes() {
                Note::validate_values(
                    note.key(),
                    note.velocity(),
                    note.start(),
                    note.length(),
                    pattern.length(),
                )?;
            }
        }
        let mut placed = std::collections::HashSet::new();
        for place in &self.placements {
            let Some(track) = self.track(place.track) else {
                return fail("Piste de placement absente");
            };
            let Some(clip) = self.clip(place.clip) else {
                return fail("Clip de placement absent");
            };
            if place.start.ticks() < 0
                || place.start.ticks() > TICKS_PER_BEAT * 32_000
                || !placed.insert(place.clip)
                || !matches!(
                    (&clip.content, track.kind),
                    (
                        ClipContent::Audio { .. } | ClipContent::CompAudio { .. },
                        TrackKind::Audio
                    ) | (ClipContent::Notes { .. }, TrackKind::Instrument)
                )
            {
                return fail("Placement/contenu incompatible");
            }
        }
        self.validate_launcher(&mut placed)?;
        if placed.len() != self.clips.len() {
            return fail("Chaque instance de clip exige un seul contexte arrangement ou lanceur");
        }
        for clip in &self.clips {
            if let Some(name) = &clip.name {
                clip_editing::validate_clip_name(name)?;
            }
            if clip.length.ticks() <= 0
                || clip.length.ticks() > i64::from(self.tempo_milli_bpm) * 57_600
                || !clip.gain.is_finite()
                || !(0.0..=4.0).contains(&clip.gain)
                || clip.fade_in.ticks() < 0
                || clip.fade_out.ticks() < 0
                || clip.fade_in.ticks().saturating_add(clip.fade_out.ticks()) > clip.length.ticks()
            {
                return fail("Clip invalide");
            }
            self.validate_comp_clip(clip)?;
            clip.validate_timing()?;
            match clip.content {
                ClipContent::CompAudio { .. } => {}
                ClipContent::Audio {
                    asset,
                    source_offset,
                    source_length,
                } => {
                    let Some(asset) = self.asset(asset) else {
                        return fail("Référence média absente");
                    };
                    let Some(end) = source_offset.0.checked_add(source_length.0) else {
                        return fail("Frontière média débordante");
                    };
                    if source_length.0 == 0
                        || source_offset.0 >= asset.frames.0
                        || end > asset.frames.0
                        || clip.cue.is_some_and(|cue| cue.0 >= asset.frames.0)
                        || clip.length
                            != clip.audio_duration(asset.sample_rate, self.tempo_milli_bpm)
                    {
                        return fail("Clip au-delà de son média ou durée physique incohérente");
                    }
                }
                ClipContent::Notes { pattern, offset } => {
                    let Some(pattern) = self.pattern(pattern) else {
                        return fail("Référence pattern absente");
                    };
                    if offset != BeatTime::ZERO
                        || clip.length != pattern.length()
                        || clip.reverse
                        || clip.power_in
                        || clip.power_out
                        || clip.fade_in != BeatTime::ZERO
                        || clip.fade_out != BeatTime::ZERO
                    {
                        return fail("Transformation de clip notes non prise en charge");
                    }
                }
            }
        }
        self.validate_routing()?;
        // Exactly 3600s * milli-BPM / 60000 * 960000 ticks; no Fs-dependent rounding.
        if self.end().ticks() > i64::from(self.tempo_milli_bpm) * 57_600 {
            return fail("Projet dépassant une heure");
        }
        Ok(())
    }
}

mod arrangement;
mod clip_editing;
mod selection;
pub use selection::SelectionEdit;
mod comp_editing;
#[cfg(test)]
mod comp_tests;
mod meter;
#[cfg(test)]
mod midi_tests;
mod note_links;
#[cfg(test)]
mod note_links_tests;
mod punched_takes;
mod recorded_takes;
mod routing_editing;
#[cfg(test)]
mod routing_tests;
#[cfg(test)]
mod sample_tests;
mod sidechain_editing;
#[cfg(test)]
mod sidechain_tests;
#[cfg(test)]
mod tests;
mod track_editing;
#[cfg(test)]
mod track_tests;
