//! Commands and control-thread ports; no audio callbacks or Qt objects.
mod arrangement;
mod sync;
pub use sync::{BeatAnchor, SyncTransition};
#[cfg(test)]
mod audio_import_tests;
pub use arrangement::RangeEdit;
#[cfg(test)]
mod arrangement_tests;
#[cfg(test)]
mod performance;
mod recorded_notes;
pub use recorded_notes::recorded_note_pattern;
use serde::{Deserialize, Serialize};
use std::{fmt, path::Path};
use studio_domain::{
    ClipId, CompRegionId, ConnectionId, DeviceId, DomainError, DrumPadImport, GroupRouting,
    MediaAsset, NoteId, NotePatternInput, PadId, ProjectDocument, ProjectId, ProjectSnapshot,
    RecordedTakeInput, SampleParameters, SceneId, SendTap, SlotId, SynthParameters, TakeLaneId,
    TakeSetId, TrackId,
};
use studio_realtime_contracts::{
    BeatTime, EffectProgram, LaunchQuantization, ProjectRevision, SourceFrame,
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudioImportItem {
    pub asset: MediaAsset,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum EditCommand {
    CommitPerformance {
        regions: Vec<studio_domain::PerformanceRegionInput>,
    },
    EditPerformance {
        id: studio_domain::PerformanceRegionId,
        #[serde(deserialize_with = "Option::deserialize")]
        region: Option<studio_domain::PerformanceRegionInput>,
    },
    SetPerformanceEnabled {
        enabled: bool,
    },
    FreezeTrack {
        track: TrackId,
        asset: MediaAsset,
    },
    UnfreezeTrack {
        track: TrackId,
    },
    Marker {
        id: Option<studio_domain::MarkerId>,
        name: String,
        at: BeatTime,
        remove: bool,
    },
    PitchClip {
        clip: ClipId,
        cents: i16,
    },
    StretchClip {
        clip: ClipId,
        ppm: u32,
    },
    SetTempoKeepingAudio {
        milli_bpm: u32,
    },
    Synchronize(SyncTransition),
    Transition {
        first: ClipId,
        second: ClipId,
        overlap: Option<BeatTime>,
        equal_power: bool,
    },
    PasteSelection {
        frozen: Box<ProjectDocument>,
        clips: Vec<ClipId>,
        at: BeatTime,
    },
    EditSelection {
        clips: Vec<ClipId>,
        edit: studio_domain::SelectionEdit,
    },
    SetAutomation {
        address: studio_domain::ParameterAddress,
        enabled: bool,
        interpolation: studio_domain::AutomationInterpolation,
        points: Vec<studio_domain::AutomationPointInput>,
    },
    RemoveAutomation {
        address: studio_domain::ParameterAddress,
    },
    SetClipName {
        clip: ClipId,
        name: Option<String>,
    },
    RemoveClip {
        clip: ClipId,
    },
    /// One undo transaction; new tracks stack vertically, an explicit track sequences files.
    ImportAudioBatch {
        items: Vec<AudioImportItem>,
        track: Option<TrackId>,
        start: BeatTime,
    },
    CreateScene {
        name: String,
        quantization: LaunchQuantization,
    },
    SetSceneIdentity {
        scene: SceneId,
        name: String,
        quantization: LaunchQuantization,
    },
    RemoveScene {
        scene: SceneId,
    },
    MoveClipToLauncher {
        clip: ClipId,
        scene: SceneId,
    },
    MoveLauncherClipToArrangement {
        slot: SlotId,
        start: BeatTime,
    },
    DuplicateClipToLauncher {
        clip: ClipId,
        track: TrackId,
        scene: SceneId,
    },
    SetStopSlot {
        track: TrackId,
        scene: SceneId,
    },
    ClearLauncherSlot {
        slot: SlotId,
    },
    CreateTrackGroup {
        name: String,
        members: Vec<TrackId>,
        routing: GroupRouting,
    },
    SetTrackGroupParent {
        track: TrackId,
        parent: Option<TrackId>,
    },
    DissolveTrackGroup {
        group: TrackId,
    },
    ImportRecordedNotesToTrack {
        track: TrackId,
        device: DeviceId,
        start: BeatTime,
        pattern: NotePatternInput,
    },
    SetTimeSignature {
        numerator: u8,
        denominator: u8,
    },
    ImportPunchedLoop {
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
        length: SourceFrame,
        punch_start: SourceFrame,
        punch_end: SourceFrame,
        takes: Vec<RecordedTakeInput>,
    },
    ImportRecordedLoop {
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
        length: SourceFrame,
        takes: Vec<RecordedTakeInput>,
    },
    CreateTakeSet {
        clip: ClipId,
    },
    AddTakeLane {
        take_set: TakeSetId,
        asset: MediaAsset,
        name: String,
        source_offset: SourceFrame,
        source_length: SourceFrame,
        destination_start: SourceFrame,
    },
    SplitCompRegion {
        take_set: TakeSetId,
        region: CompRegionId,
        at: SourceFrame,
    },
    SelectCompRegion {
        take_set: TakeSetId,
        region: CompRegionId,
        lane: Option<TakeLaneId>,
    },
    SetCompCrossfade {
        clip: ClipId,
        right_region: CompRegionId,
        frames: SourceFrame,
    },
    DuplicateClipLinked {
        clip: ClipId,
        start: BeatTime,
    },
    MakeClipIndependent {
        clip: ClipId,
    },
    CreateBusTrack {
        name: String,
    },
    RouteTrackMains {
        members: Vec<TrackId>,
        destination: Option<TrackId>,
        new_bus: Option<String>,
        replace_inputs: bool,
    },
    SetTrackOutput {
        track: TrackId,
        bus: Option<TrackId>,
    },
    AddSend {
        track: TrackId,
        bus: TrackId,
        gain: f32,
        tap: SendTap,
    },
    SetSend {
        id: ConnectionId,
        gain: f32,
        tap: SendTap,
    },
    RemoveSend {
        id: ConnectionId,
    },
    SetSidechain {
        device: DeviceId,
        source: Option<TrackId>,
        gain: f32,
        tap: SendTap,
    },
    CreateAudioTrack {
        name: String,
    },
    CreateInstrumentTrack {
        name: String,
        params: SynthParameters,
    },
    CreateNoteClip {
        track: TrackId,
        start: BeatTime,
        length: BeatTime,
    },
    SetTrackIdentity {
        track: TrackId,
        name: String,
        color: String,
    },
    SetTrackSolo {
        track: TrackId,
        solo: bool,
    },
    MoveTrack {
        track: TrackId,
        before: Option<TrackId>,
    },
    DuplicateTrack {
        track: TrackId,
    },
    RemoveTrack {
        track: TrackId,
    },
    MoveClipToTrack {
        clip: ClipId,
        track: TrackId,
        start: BeatTime,
    },
    IsolateAudioClip {
        clip: ClipId,
    },
    ImportAudioToTrack {
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
    },
    AddEffect {
        track: TrackId,
        program: EffectProgram,
    },
    /// Ordered program/bypass pairs, with no identities or links to a source track.
    AppendEffectChain {
        track: TrackId,
        effects: Vec<(EffectProgram, bool)>,
    },
    MoveReverbToReturn {
        track: TrackId,
        device: DeviceId,
    },
    SetEffectChainBypass {
        track: TrackId,
        bypassed: bool,
    },
    SetEffect {
        device: DeviceId,
        program: EffectProgram,
        bypassed: bool,
    },
    MoveEffect {
        track: TrackId,
        device: DeviceId,
        before: Option<DeviceId>,
    },
    RemoveEffect {
        track: TrackId,
        device: DeviceId,
    },
    SetController {
        clip: ClipId,
        id: Option<studio_domain::ControllerId>,
        event: studio_domain::ControllerInput,
    },
    RemoveController {
        clip: ClipId,
        id: studio_domain::ControllerId,
    },
    ImportNotePatterns {
        patterns: Vec<NotePatternInput>,
        start: BeatTime,
        params: SynthParameters,
    },
    CreateInstrumentClip {
        name: String,
        start: BeatTime,
        length: BeatTime,
        params: SynthParameters,
    },
    SetSynthParameters {
        device: DeviceId,
        params: SynthParameters,
    },
    CreateSamplerClip {
        asset: MediaAsset,
        name: String,
        start: BeatTime,
        length: BeatTime,
        params: SampleParameters,
    },
    CreateDrumRackClip {
        pads: Vec<DrumPadImport>,
        name: String,
        start: BeatTime,
        length: BeatTime,
    },
    SetSamplerParameters {
        device: DeviceId,
        params: SampleParameters,
    },
    SetDrumPadParameters {
        device: DeviceId,
        pad: PadId,
        params: SampleParameters,
    },
    AddNote {
        clip: ClipId,
        key: u8,
        velocity: u8,
        start: BeatTime,
        length: BeatTime,
    },
    SetNote {
        clip: ClipId,
        note: NoteId,
        key: u8,
        velocity: u8,
        start: BeatTime,
        length: BeatTime,
    },
    RemoveNote {
        clip: ClipId,
        note: NoteId,
    },
    QuantizeNotes {
        clip: ClipId,
        grid: BeatTime,
        swing: f32,
    },

    ImportAudio {
        asset: MediaAsset,
        name: String,
        start: BeatTime,
    },
    MoveClip {
        clip: ClipId,
        start: BeatTime,
    },
    SplitClip {
        clip: ClipId,
        at: BeatTime,
    },
    ResizeAudioClip {
        clip: ClipId,
        left: BeatTime,
        right: BeatTime,
    },
    EditAudioRange {
        clip: ClipId,
        from: BeatTime,
        to: BeatTime,
        edit: RangeEdit,
    },
    CrossfadeClips {
        first: ClipId,
        second: ClipId,
    },
    SequenceAudioClips {
        first: ClipId,
        second: ClipId,
        overlap: BeatTime,
    },
    CopyClipToTrack {
        clip: ClipId,
        track: TrackId,
        start: BeatTime,
    },
    TrimClip {
        clip: ClipId,
        left: BeatTime,
        right: BeatTime,
    },
    DuplicateClip {
        clip: ClipId,
        start: BeatTime,
    },
    SetClipProperties {
        clip: ClipId,
        gain: f32,
        reverse: bool,
    },
    SetFades {
        clip: ClipId,
        fade_in: BeatTime,
        fade_out: BeatTime,
    },
    SetTrackMix {
        track: TrackId,
        gain: f32,
        pan: f32,
        muted: bool,
    },
    SetTempo {
        milli_bpm: u32,
    },
}
#[derive(Clone, Debug)]
pub struct StorageError(pub String);
impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for StorageError {}
/// Non-RT identity source injected by the desktop/render composition. Domain
/// construction itself does not depend on a clock, random device or platform.
pub trait ProjectIdentitySource {
    fn fresh_id(&self) -> Result<ProjectId, StorageError>;
}
pub fn create_document(
    name: impl Into<String>,
    source: &dyn ProjectIdentitySource,
) -> Result<ProjectDocument, StorageError> {
    ProjectDocument::with_id(name, source.fresh_id()?).map_err(|e| StorageError(e.to_string()))
}
#[derive(Clone, Debug)]
pub struct SaveReceipt {
    pub revision: ProjectRevision,
    pub manifest_path: std::path::PathBuf,
    pub durable: bool,
}
#[derive(Clone, Debug)]
pub struct JournalReceipt {
    pub revision: ProjectRevision,
    pub sequence: u64,
    pub durable: bool,
}
#[derive(Clone, Debug)]
pub struct RecoveryReceipt {
    pub snapshot: ProjectSnapshot,
    pub sequence: u64,
    pub recovered: bool,
    pub incomplete_tail: bool,
}
/// Control/I/O thread only. A successful receipt acknowledges the stated durability.
pub trait ProjectRepository {
    fn load(&self, location: &Path) -> Result<ProjectSnapshot, StorageError>;
    fn save(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
    ) -> Result<SaveReceipt, StorageError>;
    /// I/O worker only. A full validated snapshot is an autonomous recovery
    /// representation, including undo/redo outcomes and media dependencies.
    fn append_snapshot(
        &self,
        _location: &Path,
        _snapshot: &ProjectSnapshot,
    ) -> Result<JournalReceipt, StorageError> {
        Err(StorageError(
            "Journal non disponible pour ce repository".into(),
        ))
    }
    fn recover(&self, location: &Path) -> Result<RecoveryReceipt, StorageError> {
        self.load(location).map(|snapshot| RecoveryReceipt {
            snapshot,
            sequence: 0,
            recovered: false,
            incomplete_tail: false,
        })
    }
}
pub struct ProjectController {
    snapshot: ProjectSnapshot,
    undo: Vec<ProjectDocument>,
    redo: Vec<ProjectDocument>,
}
impl ProjectController {
    pub fn new(document: ProjectDocument) -> Result<Self, DomainError> {
        document.validate()?;
        Ok(Self {
            snapshot: ProjectSnapshot {
                revision: ProjectRevision(0),
                document,
            },
            undo: vec![],
            redo: vec![],
        })
    }
    pub fn from_snapshot(snapshot: ProjectSnapshot) -> Result<Self, DomainError> {
        snapshot.document.validate()?;
        Ok(Self {
            snapshot,
            undo: vec![],
            redo: vec![],
        })
    }
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn execute(&mut self, command: EditCommand) -> Result<(), DomainError> {
        let mut next = self.snapshot.document.clone();
        match command {
            EditCommand::CommitPerformance { regions } => next.commit_performance(regions)?,
            EditCommand::EditPerformance { id, region } => next.edit_performance(id, region)?,
            EditCommand::SetPerformanceEnabled { enabled } => {
                next.set_performance_enabled(enabled)?
            }
            EditCommand::FreezeTrack { track, asset } => next.freeze_track(track, asset)?,
            EditCommand::UnfreezeTrack { track } => next.unfreeze_track(track)?,
            EditCommand::Marker {
                id,
                name,
                at,
                remove,
            } => match (id, remove) {
                (None, false) => {
                    next.add_marker(name, at)?;
                }
                (Some(id), false) => {
                    next.rename_marker(id, name)?;
                    next.move_marker(id, at)?;
                }
                (Some(id), true) => next.remove_marker(id)?,
                (None, true) => return Err(DomainError("Repère à supprimer absent".into())),
            },
            EditCommand::PitchClip { clip, cents } => next.set_audio_pitch(clip, cents)?,
            EditCommand::StretchClip { clip, ppm } => {
                let instance = next
                    .clip(clip)
                    .ok_or_else(|| DomainError("Clip audio absent".into()))?;
                next.set_audio_timing(clip, ppm, instance.source_bpm_milli(), instance.cue())?;
            }
            EditCommand::SetTempoKeepingAudio { milli_bpm } => {
                next.set_tempo_preserving_audio(milli_bpm)?
            }
            EditCommand::Synchronize(s) => s.apply(&mut next)?,
            EditCommand::Transition {
                first,
                second,
                overlap,
                equal_power,
            } => {
                if let Some(duration) = overlap {
                    arrangement::sequence(&mut next, first, second, duration)?;
                } else {
                    next.crossfade_clips(first, second)?;
                }
                if overlap != Some(BeatTime::ZERO) {
                    sync::set_curve(&mut next, first, second, equal_power)?;
                }
            }
            EditCommand::SetAutomation {
                address,
                enabled,
                interpolation,
                points,
            } => next.set_automation(address, enabled, interpolation, points)?,
            EditCommand::RemoveAutomation { address } => next.remove_automation(address)?,
            EditCommand::SetClipName { clip, name } => next.set_clip_name(clip, name)?,
            EditCommand::RemoveClip { clip } => next.remove_clip(clip)?,
            EditCommand::CreateScene { name, quantization } => {
                next.create_scene(name, quantization)?;
            }
            EditCommand::SetSceneIdentity {
                scene,
                name,
                quantization,
            } => next.set_scene_identity(scene, name, quantization)?,
            EditCommand::RemoveScene { scene } => next.remove_scene(scene)?,
            EditCommand::MoveClipToLauncher { clip, scene } => {
                next.move_clip_to_launcher(clip, scene)?;
            }
            EditCommand::MoveLauncherClipToArrangement { slot, start } => {
                next.move_launcher_clip_to_arrangement(slot, start)?
            }
            EditCommand::DuplicateClipToLauncher { clip, track, scene } => {
                next.duplicate_clip_to_launcher(clip, track, scene)?;
            }
            EditCommand::SetStopSlot { track, scene } => {
                next.set_stop_slot(track, scene)?;
            }
            EditCommand::ClearLauncherSlot { slot } => next.clear_launcher_slot(slot)?,
            EditCommand::SetTimeSignature {
                numerator,
                denominator,
            } => {
                next.set_time_signature(numerator, denominator)?;
            }
            EditCommand::ImportRecordedNotesToTrack {
                track,
                device,
                start,
                pattern,
            } => {
                next.import_recorded_notes_to_track(track, device, start, pattern)?;
            }
            EditCommand::ImportPunchedLoop {
                track,
                asset,
                start,
                length,
                punch_start,
                punch_end,
                takes,
            } => {
                next.import_punched_loop(
                    track,
                    asset,
                    start,
                    length,
                    punch_start,
                    punch_end,
                    takes,
                )?;
            }
            EditCommand::ImportRecordedLoop {
                track,
                asset,
                start,
                length,
                takes,
            } => {
                next.import_recorded_loop(track, asset, start, length, takes)?;
            }
            EditCommand::CreateTakeSet { clip } => {
                next.create_take_set(clip)?;
            }
            EditCommand::AddTakeLane {
                take_set,
                asset,
                name,
                source_offset,
                source_length,
                destination_start,
            } => {
                next.add_take_lane(
                    take_set,
                    asset,
                    name,
                    source_offset,
                    source_length,
                    destination_start,
                )?;
            }
            EditCommand::SplitCompRegion {
                take_set,
                region,
                at,
            } => {
                next.split_comp_region(take_set, region, at)?;
            }
            EditCommand::SelectCompRegion {
                take_set,
                region,
                lane,
            } => {
                next.select_comp_region(take_set, region, lane)?;
            }
            EditCommand::SetCompCrossfade {
                clip,
                right_region,
                frames,
            } => next.set_comp_crossfade(clip, right_region, frames)?,
            EditCommand::DuplicateClipLinked { clip, start } => {
                next.duplicate_clip_linked(clip, start)?;
            }
            EditCommand::MakeClipIndependent { clip } => next.make_clip_independent(clip)?,
            EditCommand::CreateTrackGroup {
                name,
                members,
                routing,
            } => {
                next.create_track_group(name, members, routing)?;
            }
            EditCommand::SetTrackGroupParent { track, parent } => {
                next.set_track_group_parent(track, parent)?
            }
            EditCommand::DissolveTrackGroup { group } => next.dissolve_track_group(group)?,
            EditCommand::CreateBusTrack { name } => {
                next.create_bus_track(name)?;
            }
            EditCommand::RouteTrackMains {
                members,
                destination,
                new_bus,
                replace_inputs,
            } => {
                next.route_track_mains(members, destination, new_bus, replace_inputs)?;
            }
            EditCommand::SetTrackOutput { track, bus } => next.set_track_output(track, bus)?,
            EditCommand::AddSend {
                track,
                bus,
                gain,
                tap,
            } => {
                next.add_send(track, bus, gain, tap)?;
            }
            EditCommand::SetSend { id, gain, tap } => next.set_send(id, gain, tap)?,
            EditCommand::RemoveSend { id } => next.remove_send(id)?,
            EditCommand::SetSidechain {
                device,
                source,
                gain,
                tap,
            } => {
                next.set_sidechain(device, source, gain, tap)?;
            }
            EditCommand::CreateAudioTrack { name } => {
                next.create_audio_track(name)?;
            }
            EditCommand::CreateInstrumentTrack { name, params } => {
                next.create_instrument_track(name, params)?;
            }
            EditCommand::CreateNoteClip {
                track,
                start,
                length,
            } => {
                next.add_note_clip(track, start, length)?;
            }
            EditCommand::SetTrackIdentity { track, name, color } => {
                next.set_track_identity(track, name, color)?
            }
            EditCommand::SetTrackSolo { track, solo } => next.set_track_solo(track, solo)?,
            EditCommand::MoveTrack { track, before } => next.move_track(track, before)?,
            EditCommand::DuplicateTrack { track } => {
                next.duplicate_track(track)?;
            }
            EditCommand::RemoveTrack { track } => next.remove_track(track)?,
            EditCommand::MoveClipToTrack { clip, track, start } => {
                next.move_clip_to_track(clip, track, start)?
            }
            EditCommand::IsolateAudioClip { clip } => {
                next.isolate_audio_clip(clip)?;
            }
            EditCommand::ImportAudioToTrack {
                track,
                asset,
                start,
            } => {
                next.import_audio_to_track(track, asset, start)?;
            }
            EditCommand::AddEffect { track, program } => {
                next.add_effect(track, program)?;
            }
            EditCommand::AppendEffectChain { track, effects } => {
                next.append_effect_chain(track, &effects)?;
            }
            EditCommand::MoveReverbToReturn { track, device } => {
                next.move_reverb_to_return(track, device)?;
            }
            EditCommand::SetEffectChainBypass { track, bypassed } => {
                next.set_effect_chain_bypass(track, bypassed)?;
            }
            EditCommand::SetEffect {
                device,
                program,
                bypassed,
            } => next.set_effect(device, program, bypassed)?,
            EditCommand::MoveEffect {
                track,
                device,
                before,
            } => next.move_effect(track, device, before)?,
            EditCommand::RemoveEffect { track, device } => next.remove_effect(track, device)?,
            EditCommand::SetController { clip, id, event } => {
                next.set_controller(clip, id, event)?;
            }
            EditCommand::RemoveController { clip, id } => next.remove_controller(clip, id)?,
            EditCommand::ImportNotePatterns {
                patterns,
                start,
                params,
            } => {
                next.import_note_patterns(patterns, start, params)?;
            }
            EditCommand::CreateInstrumentClip {
                name,
                start,
                length,
                params,
            } => {
                next.create_instrument_clip(name, start, length, params)?;
            }
            EditCommand::SetSynthParameters { device, params } => {
                next.set_synth_parameters(device, params)?
            }
            EditCommand::CreateSamplerClip {
                asset,
                name,
                start,
                length,
                params,
            } => {
                next.create_sampler_clip(asset, name, start, length, params)?;
            }
            EditCommand::CreateDrumRackClip {
                pads,
                name,
                start,
                length,
            } => {
                next.create_drum_rack_clip(pads, name, start, length)?;
            }
            EditCommand::SetSamplerParameters { device, params } => {
                next.set_sampler_parameters(device, params)?;
            }
            EditCommand::SetDrumPadParameters {
                device,
                pad,
                params,
            } => {
                next.set_drum_pad_parameters(device, pad, params)?;
            }
            EditCommand::AddNote {
                clip,
                key,
                velocity,
                start,
                length,
            } => {
                next.add_note(clip, key, velocity, start, length)?;
            }
            EditCommand::SetNote {
                clip,
                note,
                key,
                velocity,
                start,
                length,
            } => next.set_note(clip, note, key, velocity, start, length)?,
            EditCommand::RemoveNote { clip, note } => next.remove_note(clip, note)?,
            EditCommand::QuantizeNotes { clip, grid, swing } => {
                next.quantize_notes(clip, grid, swing)?
            }

            EditCommand::ImportAudioBatch {
                items,
                track,
                start,
            } => {
                if items.is_empty() || items.len() > 16 {
                    return Err(DomainError(
                        "Choisir de un à seize fichiers WAV / MP3 / FLAC".into(),
                    ));
                }
                let mut cursor = start;
                for item in items {
                    if let Some(track) = track {
                        let id = next.import_audio_to_track(track, item.asset, cursor)?;
                        next.set_clip_name(id, Some(item.name))?;
                        cursor = BeatTime::from_ticks(
                            cursor
                                .ticks()
                                .checked_add(
                                    next.clip(id)
                                        .ok_or_else(|| DomainError("Clip importé absent".into()))?
                                        .length()
                                        .ticks(),
                                )
                                .ok_or_else(|| {
                                    DomainError("Position du lot hors limites".into())
                                })?,
                        );
                    } else {
                        next.import_audio(item.asset, item.name, start)?;
                    }
                }
            }
            EditCommand::ImportAudio { asset, name, start } => {
                next.import_audio(asset, name, start)?;
            }
            EditCommand::PasteSelection { frozen, clips, at } => {
                next.paste_selection(&frozen, &clips, at)?
            }
            EditCommand::EditSelection { clips, edit } => next.edit_selection(&clips, edit)?,
            EditCommand::MoveClip { clip, start } => next.move_clip(clip, start)?,
            EditCommand::SplitClip { clip, at } => {
                next.split_clip(clip, at)?;
            }
            EditCommand::ResizeAudioClip { clip, left, right } => {
                next.resize_audio_clip(clip, left, right)?
            }
            EditCommand::EditAudioRange {
                clip,
                from,
                to,
                edit,
            } => arrangement::edit_range(&mut next, clip, from, to, edit)?,
            EditCommand::CrossfadeClips { first, second } => next.crossfade_clips(first, second)?,
            EditCommand::SequenceAudioClips {
                first,
                second,
                overlap,
            } => arrangement::sequence(&mut next, first, second, overlap)?,
            EditCommand::CopyClipToTrack { clip, track, start } => {
                let copy = next.duplicate_clip(clip, start)?;
                next.move_clip_to_track(copy, track, start)?;
            }
            EditCommand::TrimClip { clip, left, right } => next.trim_clip(clip, left, right)?,
            EditCommand::DuplicateClip { clip, start } => {
                next.duplicate_clip(clip, start)?;
            }
            EditCommand::SetClipProperties {
                clip,
                gain,
                reverse,
            } => next.set_clip_properties(clip, gain, reverse)?,
            EditCommand::SetFades {
                clip,
                fade_in,
                fade_out,
            } => next.set_fades(clip, fade_in, fade_out)?,
            EditCommand::SetTrackMix {
                track,
                gain,
                pan,
                muted,
            } => next.set_track_mix(track, gain, pan, muted)?,
            EditCommand::SetTempo { milli_bpm } => next.set_tempo(milli_bpm)?,
        }
        next.validate()?;
        next.validate_frozen_edits(&self.snapshot.document)?;
        let decoded = next
            .assets()
            .iter()
            .try_fold(0u64, |sum, asset| {
                asset
                    .frames()
                    .0
                    .checked_mul(8)
                    .and_then(|bytes| sum.checked_add(bytes))
            })
            .ok_or_else(|| DomainError("Budget média dépassé".into()))?;
        if decoded > studio_domain::MAX_PROJECT_DECODED_BYTES {
            return Err(DomainError(
                "Budget cumulé des médias du projet dépassé".into(),
            ));
        }
        let revision = self
            .snapshot
            .revision
            .0
            .checked_add(1)
            .ok_or_else(|| DomainError("Révisions épuisées".into()))?;
        self.undo
            .push(std::mem::replace(&mut self.snapshot.document, next));
        if self.undo.len() > 128 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.snapshot.revision = ProjectRevision(revision);
        Ok(())
    }
    pub fn undo(&mut self) -> bool {
        if self.snapshot.revision.0 == u64::MAX {
            return false;
        }
        if let Some(mut previous) = self.undo.pop() {
            previous.retain_identifier_high_water(&self.snapshot.document);
            self.redo
                .push(std::mem::replace(&mut self.snapshot.document, previous));
            self.snapshot.revision.0 += 1;
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self) -> bool {
        if self.snapshot.revision.0 == u64::MAX {
            return false;
        }
        if let Some(mut next) = self.redo.pop() {
            next.retain_identifier_high_water(&self.snapshot.document);
            self.undo
                .push(std::mem::replace(&mut self.snapshot.document, next));
            self.snapshot.revision.0 += 1;
            true
        } else {
            false
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CommandDescriptor {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub category: &'static str,
    pub explanation: &'static str,
}
pub const COMMAND_REGISTRY: &[CommandDescriptor] = &[
    CommandDescriptor {
        id: "arrange.pointer",
        label: "Outil de déplacement",
        shortcut: "",
        category: "Montage",
        explanation: "Glisser les clips ou ajuster leurs bords et leurs fondus",
    },
    CommandDescriptor {
        id: "transport.loopSelection",
        label: "Boucler la sélection audio",
        shortcut: "Ctrl+L",
        category: "Montage",
        explanation: "Boucler la plage ou le clip sur la sortie active, ou désactiver la boucle",
    },
    CommandDescriptor {
        id: "arrange.blade",
        label: "Activer ou quitter les ciseaux",
        shortcut: "B",
        category: "Montage",
        explanation: "Cliquer sur un clip audio pour le découper à la position visée",
    },
    CommandDescriptor {
        id: "arrange.focus",
        label: "Agrandir ou restaurer la zone de montage",
        shortcut: "F4",
        category: "Montage",
        explanation: "Masquer les panneaux latéraux et le bas de fenêtre ou retrouver la disposition précédente",
    },
    CommandDescriptor {
        id: "arrange.mixer",
        label: "Afficher ou masquer la console",
        shortcut: "F3",
        category: "Montage",
        explanation: "Régler les niveaux et les inserts des pistes pendant le montage",
    },
    CommandDescriptor {
        id: "arrange.follow",
        label: "Suivre la tête de lecture",
        shortcut: "F",
        category: "Montage",
        explanation: "Faire défiler l’arrangement pendant la lecture",
    },
    CommandDescriptor {
        id: "arrange.snap",
        label: "Activer ou désactiver la grille",
        shortcut: "G",
        category: "Montage",
        explanation: "Basculer entre le déplacement libre et le dernier pas de grille",
    },
    CommandDescriptor {
        id: "arrange.markers",
        label: "Repères de l’arrangement",
        shortcut: "M",
        category: "Montage",
        explanation: "Nommer une position et retrouver un passage au clavier",
    },
    CommandDescriptor {
        id: "arrange.sync",
        label: "Synchroniser deux morceaux",
        shortcut: "",
        category: "Montage",
        explanation: "Détecter les tempos, écouter et caler une transition à hauteur constante",
    },
    CommandDescriptor {
        id: "arrange.selectAll",
        label: "Sélectionner tous les clips de l’arrangement",
        shortcut: "Ctrl+A",
        category: "Montage",
        explanation: "Sélectionner toutes les pistes, sans les clips du lanceur",
    },
    CommandDescriptor {
        id: "arrange.copy",
        label: "Copier les clips",
        shortcut: "Ctrl+C",
        category: "Montage",
        explanation: "Mémoriser la sélection et ses positions relatives dans le projet",
    },
    CommandDescriptor {
        id: "arrange.cut",
        label: "Couper les clips",
        shortcut: "Ctrl+X",
        category: "Montage",
        explanation: "Copier et retirer les clips en conservant les médias",
    },
    CommandDescriptor {
        id: "arrange.paste",
        label: "Coller au curseur",
        shortcut: "Ctrl+V",
        category: "Montage",
        explanation: "Créer des copies indépendantes sur leurs pistes d’origine",
    },
    CommandDescriptor {
        id: "arrange.align",
        label: "Placer au curseur",
        shortcut: "",
        category: "Montage",
        explanation: "Placer le début de la sélection à la tête de lecture",
    },
    CommandDescriptor {
        id: "arrange.earlier",
        label: "Décaler la sélection vers la gauche",
        shortcut: "Alt+Left",
        category: "Montage",
        explanation: "Reculer d’un pas de grille ou de 10 ms en mode libre",
    },
    CommandDescriptor {
        id: "arrange.later",
        label: "Décaler la sélection vers la droite",
        shortcut: "Alt+Right",
        category: "Montage",
        explanation: "Avancer d’un pas de grille ou de 10 ms en mode libre",
    },
    CommandDescriptor {
        id: "clip.splitCursor",
        label: "Couper au curseur",
        shortcut: "S",
        category: "Montage",
        explanation: "Découper les clips audio sélectionnés traversés par la tête de lecture",
    },
    CommandDescriptor {
        id: "clip.keepRange",
        label: "Garder la sélection audio",
        shortcut: "",
        category: "Montage",
        explanation: "Rogner le clip audio de chaque côté de la plage sélectionnée",
    },
    CommandDescriptor {
        id: "clip.splitRange",
        label: "Détacher la sélection audio",
        shortcut: "",
        category: "Montage",
        explanation: "Découper les deux bords de la sélection en une opération",
    },
    CommandDescriptor {
        id: "clip.removeRange",
        label: "Retirer la sélection audio",
        shortcut: "",
        category: "Montage",
        explanation: "Retirer cette plage sans déplacer les parties restantes",
    },
    CommandDescriptor {
        id: "clip.crossfade",
        label: "Enchaîner deux clips…",
        shortcut: "",
        category: "Montage",
        explanation: "Placer un clip après un autre avec un fondu en secondes ou utiliser leur chevauchement actuel",
    },
    CommandDescriptor {
        id: "automation.editor",
        label: "Automation de piste",
        shortcut: "",
        category: "Édition",
        explanation: "Courbes Read de volume/panoramique, base conservée",
    },
    CommandDescriptor {
        id: "automation.set",
        label: "Appliquer la courbe",
        shortcut: "",
        category: "Automation",
        explanation: "Remplacer une courbe dans une seule édition annulable",
    },
    CommandDescriptor {
        id: "automation.remove",
        label: "Supprimer la courbe",
        shortcut: "",
        category: "Automation",
        explanation: "Retrouver la valeur de base sans modifier les médias",
    },
    CommandDescriptor {
        id: "project.portableCopy",
        label: "Préparer une copie autonome…",
        shortcut: "",
        category: "Projet",
        explanation: "Copier la révision figée et vérifier tous ses médias dans un dossier nouveau",
    },
    CommandDescriptor {
        id: "project.mastering",
        label: "Mastering automatique…",
        shortcut: "F7",
        category: "Mixage",
        explanation: "Analyser les sources, comparer le master au mix et exporter en WAV",
    },
    CommandDescriptor {
        id: "project.exportConfigured",
        label: "Exporter en WAV…",
        shortcut: "Ctrl+E",
        category: "Projet",
        explanation: "Qualité, fréquence et résolution, dither, plage du mix ou pistes séparées",
    },
    CommandDescriptor {
        id: "view.zoomIn",
        label: "Zoomer le temps",
        shortcut: "PgUp",
        category: "Navigation",
        explanation: "Agrandir la vue temporelle autour du centre visible",
    },
    CommandDescriptor {
        id: "view.zoomOut",
        label: "Dézoomer le temps",
        shortcut: "PgDown",
        category: "Navigation",
        explanation: "Réduire la vue temporelle sans modifier les clips",
    },
    CommandDescriptor {
        id: "view.fitContent",
        label: "Voir tout le contenu",
        shortcut: "Ctrl+Home",
        category: "Navigation",
        explanation: "Ajuster la vue au contenu musical",
    },
    CommandDescriptor {
        id: "view.fitSelection",
        label: "Voir la sélection",
        shortcut: "Shift+5",
        category: "Navigation",
        explanation: "Ajuster la vue au clip ou aux notes sélectionnées",
    },
    CommandDescriptor {
        id: "view.scrollLeft",
        label: "Défiler vers la gauche",
        shortcut: "Left",
        category: "Navigation",
        explanation: "Déplacer uniquement la vue",
    },
    CommandDescriptor {
        id: "view.scrollRight",
        label: "Défiler vers la droite",
        shortcut: "Right",
        category: "Navigation",
        explanation: "Déplacer uniquement la vue",
    },
    CommandDescriptor {
        id: "view.scrollUp",
        label: "Défiler vers le haut",
        shortcut: "Up",
        category: "Navigation",
        explanation: "Déplacer uniquement la vue",
    },
    CommandDescriptor {
        id: "view.scrollDown",
        label: "Défiler vers le bas",
        shortcut: "Down",
        category: "Navigation",
        explanation: "Déplacer uniquement la vue",
    },
    CommandDescriptor {
        id: "view.navigationHelp",
        label: "Aide à la navigation",
        shortcut: "F1",
        category: "Navigation",
        explanation: "Gestes souris, zoom, défilement et raccourcis",
    },
    CommandDescriptor {
        id: "transport.meter",
        label: "Modifier la métrique",
        shortcut: "",
        category: "Transport",
        explanation: "Modifier les temps par mesure sans déplacer notes ou clips ; édition annulable",
    },
    CommandDescriptor {
        id: "transport.metronome",
        label: "Activer / couper le métronome",
        shortcut: "",
        category: "Transport",
        explanation: "Clic d'écoute vers les sorties actives, séparé de la prise et de l'export",
    },
    CommandDescriptor {
        id: "transport.metronome_level",
        label: "Régler le niveau du métronome",
        shortcut: "",
        category: "Transport",
        explanation: "Niveau d'écoute de 0 à 100 % ; application confirmée par le moteur",
    },
    CommandDescriptor {
        id: "take.create",
        label: "Créer un jeu de prises",
        shortcut: "",
        category: "Prises",
        explanation: "Transformer le clip audio choisi sans changer son son, son trim ou le média original",
    },
    CommandDescriptor {
        id: "take.add",
        label: "Ajouter une prise WAV",
        shortcut: "",
        category: "Prises",
        explanation: "Ajouter un WAV à ce jeu avec alignement explicite ; conserver la sélection audible",
    },
    CommandDescriptor {
        id: "comp.split",
        label: "Découper la région de comp",
        shortcut: "",
        category: "Prises",
        explanation: "Créer une frontière au sample dans le jeu partagé ; annoncer toutes les instances affectées",
    },
    CommandDescriptor {
        id: "comp.select",
        label: "Choisir la prise de la région",
        shortcut: "",
        category: "Prises",
        explanation: "Choisir une prise ou un silence explicite pour cette région et toutes ses copies liées",
    },
    CommandDescriptor {
        id: "comp.crossfade",
        label: "Régler le fondu entre prises",
        shortcut: "",
        category: "Prises",
        explanation: "Régler le crossfade de cette instance uniquement ; vérifier les poignées des deux prises",
    },
    CommandDescriptor {
        id: "clip.duplicateLinked",
        label: "Dupliquer le clip en liant",
        shortcut: "",
        category: "Clip",
        explanation: "Partager explicitement le pattern de notes ou les choix du comp ; conserver position, gain et transformations de chaque instance",
    },
    CommandDescriptor {
        id: "clip.makeIndependent",
        label: "Rendre le clip indépendant",
        shortcut: "",
        category: "Clip",
        explanation: "Détacher le pattern de notes ou les choix du comp avec de nouvelles identités, sans changer le son ni les médias",
    },
    CommandDescriptor {
        id: "capture.panel",
        label: "Configurer la prise audio",
        shortcut: "",
        category: "Enregistrement",
        explanation: "Choisir une entrée JACK et une piste Audio, puis capturer explicitement une prise",
    },
    CommandDescriptor {
        id: "capture.discover",
        label: "Actualiser les entrées audio",
        shortcut: "",
        category: "Enregistrement",
        explanation: "Découvrir les ports audio JACK hors interface, sans connexion automatique",
    },
    CommandDescriptor {
        id: "capture.start",
        label: "Enregistrer une prise audio",
        shortcut: "",
        category: "Enregistrement",
        explanation: "Capture brute sur la piste choisie pendant la lecture, boucle désactivée",
    },
    CommandDescriptor {
        id: "capture.stop",
        label: "Terminer la prise audio",
        shortcut: "",
        category: "Enregistrement",
        explanation: "Arrêter la capture puis synchroniser, conserver et placer la portion valide",
    },
    CommandDescriptor {
        id: "capture.monitor",
        label: "Activer le monitoring audio",
        shortcut: "",
        category: "Enregistrement",
        explanation: "Publier la source explicite avant les inserts de la piste, indépendamment de la sélection",
    },
    CommandDescriptor {
        id: "capture.disable",
        label: "Couper le monitoring audio",
        shortcut: "",
        category: "Enregistrement",
        explanation: "Retirer la route d'entrée audio sans supprimer de prise ni modifier le projet",
    },
    CommandDescriptor {
        id: "track.create_group",
        label: "Regrouper les pistes choisies",
        shortcut: "",
        category: "Pistes",
        explanation: "Créer une hiérarchie explicite, conserver le routage ou changer les principales en une seule édition",
    },
    CommandDescriptor {
        id: "track.group_parent",
        label: "Changer le groupe de la piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Déplacer le sous-arbre visuel sans modifier de connexion audio",
    },
    CommandDescriptor {
        id: "track.dissolve_group",
        label: "Dissoudre le groupe en bus",
        shortcut: "",
        category: "Pistes",
        explanation: "Conserver identité, inserts et routage sonore ; promouvoir les membres, mute et solo propres doivent être désactivés",
    },
    CommandDescriptor {
        id: "track.create_bus",
        label: "Ajouter un bus stéréo",
        shortcut: "",
        category: "Routage",
        explanation: "Créer un bus pour sommer et traiter des pistes ou des sends, sans entrée micro",
    },
    CommandDescriptor {
        id: "routing.output",
        label: "Changer la sortie principale",
        shortcut: "",
        category: "Routage",
        explanation: "Router la piste après son fader vers Master ou un bus ; refuser les cycles",
    },
    CommandDescriptor {
        id: "routing.add_send",
        label: "Ajouter un send",
        shortcut: "",
        category: "Routage",
        explanation: "Envoyer une copie du signal après inserts vers un bus, avant ou après le fader",
    },
    CommandDescriptor {
        id: "routing.set_send",
        label: "Régler un send",
        shortcut: "",
        category: "Routage",
        explanation: "Valider gain et tap pré/post-fader en une édition annulable",
    },
    CommandDescriptor {
        id: "routing.remove_send",
        label: "Supprimer un send",
        shortcut: "",
        category: "Routage",
        explanation: "Retirer seulement cette connexion, avec undo et conservation du bus",
    },
    CommandDescriptor {
        id: "effect.sidechain",
        label: "Choisir le détecteur du compresseur",
        shortcut: "",
        category: "Routage",
        explanation: "Pour le compresseur existant d’une piste : choisir une source externe pré/post-fader ou rétablir le détecteur interne ; refuser les cycles",
    },
    CommandDescriptor {
        id: "track.select",
        label: "Sélectionner une piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Choisir la piste inspectée sans armer une entrée ni modifier le routage",
    },
    CommandDescriptor {
        id: "project.monitor",
        label: "Moniteur du master · spectre et niveaux",
        shortcut: "F9",
        category: "Pistes",
        explanation: "Mesurer la sonie, les crêtes et la compatibilité mono pendant la lecture",
    },
    CommandDescriptor {
        id: "track.manager",
        label: "Table de mixage · Pistes et effets",
        shortcut: "F8",
        category: "Pistes",
        explanation: "Afficher les pistes, leur contenu, leur mix et leurs inserts",
    },
    CommandDescriptor {
        id: "track.create_audio",
        label: "Ajouter une piste audio",
        shortcut: "",
        category: "Pistes",
        explanation: "Créer une piste vide sans activer une entrée audio",
    },
    CommandDescriptor {
        id: "track.create_instrument",
        label: "Ajouter une piste instrument",
        shortcut: "",
        category: "Pistes",
        explanation: "Créer un synthétiseur indépendant sans armer le MIDI",
    },
    CommandDescriptor {
        id: "instrument.addClip",
        label: "Ajouter un pattern à la piste",
        shortcut: "",
        category: "Composition",
        explanation: "Créer un clip de notes indépendant sur la piste instrument choisie",
    },
    CommandDescriptor {
        id: "track.rename",
        label: "Nom et couleur de piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Modifier l’identité affichée sans changer les identifiants ni le son",
    },
    CommandDescriptor {
        id: "track.solo",
        label: "Solo de piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Écouter cette piste avec les autres solos, sans modifier leurs mutes",
    },
    CommandDescriptor {
        id: "track.move",
        label: "Réordonner la piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Changer l’ordre visuel sans modifier les clips ni leurs positions",
    },
    CommandDescriptor {
        id: "track.duplicate",
        label: "Dupliquer la piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Copier clips, notes et devices indépendamment, partager seulement les médias immuables",
    },
    CommandDescriptor {
        id: "track.remove",
        label: "Supprimer la piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Retirer piste et contenu de l’arrangement avec undo ; conserver les médias",
    },
    CommandDescriptor {
        id: "clip.moveTrack",
        label: "Changer le clip de piste",
        shortcut: "",
        category: "Clip",
        explanation: "Déplacer le clip vers une piste compatible ; les traitements de destination s’appliquent",
    },
    CommandDescriptor {
        id: "clip.isolate",
        label: "Isoler le sample sur une piste",
        shortcut: "",
        category: "Clip",
        explanation: "Créer une piste dédiée avec copie indépendante du mix et des effets, conserver l’instance et sa position",
    },
    CommandDescriptor {
        id: "track.importAudio",
        label: "Importer WAV / MP3 / FLAC sur la piste",
        shortcut: "",
        category: "Pistes",
        explanation: "Ajouter un clip sur la piste audio choisie sans modifier les fichiers source",
    },
    CommandDescriptor {
        id: "scene.launch",
        label: "Lancer la scène",
        shortcut: "",
        category: "Lanceur",
        explanation: "Engager tous les clips et Stop de cette scène au même sample ; cellules vides inchangées",
    },
    CommandDescriptor {
        id: "launcher.resumeAll",
        label: "Reprendre tout l'arrangement",
        shortcut: "",
        category: "Lanceur",
        explanation: "Rendre atomiquement les pistes séquencées à l'arrangement ; monitoring et prises indépendants",
    },
    CommandDescriptor {
        id: "launcher.stopAll",
        label: "Arrêter tous les clips",
        shortcut: "",
        category: "Lanceur",
        explanation: "Arrêter les sources séquencées ensemble sans arrêter le transport ni le MIDI live",
    },
    CommandDescriptor {
        id: "launcher.cancelPending",
        label: "Annuler les lancements en attente",
        shortcut: "",
        category: "Lanceur",
        explanation: "Annuler les demandes encore en attente sans changer transport, sources actives, effets ni projet",
    },
    CommandDescriptor {
        id: "scene.create",
        label: "Créer une scène",
        shortcut: "",
        category: "Lanceur",
        explanation: "Créer une ligne de slots avec une quantification explicite",
    },
    CommandDescriptor {
        id: "scene.identity",
        label: "Renommer et quantifier la scène",
        shortcut: "",
        category: "Lanceur",
        explanation: "Modifier le nom et la frontière musicale sans lancer ses clips",
    },
    CommandDescriptor {
        id: "scene.remove",
        label: "Supprimer la scène et ses clips",
        shortcut: "",
        category: "Lanceur",
        explanation: "Retirer les instances de cette scène en une édition annulable ; médias originaux conservés",
    },
    CommandDescriptor {
        id: "launcher.move",
        label: "Déplacer dans le lanceur",
        shortcut: "",
        category: "Lanceur",
        explanation: "Changer le contexte de cette instance sans copier ses traitements",
    },
    CommandDescriptor {
        id: "launcher.copy",
        label: "Copier dans le lanceur",
        shortcut: "",
        category: "Lanceur",
        explanation: "Créer un contenu indépendant ; les inserts restent communs à la piste cible",
    },
    CommandDescriptor {
        id: "launcher.arrange",
        label: "Déplacer dans l’arrangement",
        shortcut: "",
        category: "Lanceur",
        explanation: "Placer cette instance au beat numérique choisi",
    },
    CommandDescriptor {
        id: "launcher.stopSlot",
        label: "Créer un slot Stop",
        shortcut: "",
        category: "Lanceur",
        explanation: "Un slot Stop arrête sa piste ; une cellule vide ne change rien",
    },
    CommandDescriptor {
        id: "launcher.clear",
        label: "Vider le slot",
        shortcut: "",
        category: "Lanceur",
        explanation: "Retirer ce contenu en une édition annulable, média original préservé",
    },
    CommandDescriptor {
        id: "launcher.launch",
        label: "Lancer le slot",
        shortcut: "",
        category: "Lanceur",
        explanation: "Demander une frontière quantifiée ; l’état actif attend le reçu audio réel",
    },
    CommandDescriptor {
        id: "launcher.stop",
        label: "Arrêter le clip de la piste",
        shortcut: "",
        category: "Lanceur",
        explanation: "Conserver l’autorité du lanceur, silencieuse ; monitoring et prises indépendants",
    },
    CommandDescriptor {
        id: "launcher.resume",
        label: "Reprendre l’arrangement",
        shortcut: "",
        category: "Lanceur",
        explanation: "Restituer l’autorité de lecture normale à l’arrangement",
    },
    CommandDescriptor {
        id: "effect.add",
        label: "Ajouter un effet",
        shortcut: "",
        category: "Effets",
        explanation: "Ajouter un insert à toute la piste ; quatre effets maximum",
    },
    CommandDescriptor {
        id: "effect.editor",
        label: "Régler les effets de la piste…",
        shortcut: "F5",
        category: "Effets",
        explanation: "Ouvrir les potentiomètres, les préréglages et la comparaison A/B",
    },
    CommandDescriptor {
        id: "effect.appendChain",
        label: "Ajouter une chaîne d’effets…",
        shortcut: "F6",
        category: "Effets",
        explanation: "Ajouter un préréglage ou une copie indépendante à la suite des effets de la piste",
    },
    CommandDescriptor {
        id: "effect.bypassAll",
        label: "Activer ou désactiver les effets de la piste",
        shortcut: "",
        category: "Effets",
        explanation: "Basculer tous les inserts de cette piste en une seule opération annulable",
    },
    CommandDescriptor {
        id: "effect.set",
        label: "Appliquer les paramètres d’effet",
        shortcut: "",
        category: "Effets",
        explanation: "Valider les paramètres de l’effet identifié en une édition annulable",
    },
    CommandDescriptor {
        id: "effect.bypass",
        label: "Contourner l’effet",
        shortcut: "",
        category: "Effets",
        explanation: "Activer ou contourner cet insert sans le supprimer",
    },
    CommandDescriptor {
        id: "effect.move",
        label: "Réordonner les effets",
        shortcut: "",
        category: "Effets",
        explanation: "Changer l’ordre de traitement dans la chaîne de cette piste",
    },
    CommandDescriptor {
        id: "effect.remove",
        label: "Supprimer l’effet",
        shortcut: "",
        category: "Effets",
        explanation: "Retirer cet insert avec possibilité d’annuler",
    },
    CommandDescriptor {
        id: "midi.live",
        label: "Configurer le MIDI live",
        shortcut: "",
        category: "MIDI live",
        explanation: "Choisir explicitement une entrée ALSA et une piste instrument destinataire",
    },
    CommandDescriptor {
        id: "midi.record_start",
        label: "Enregistrer le MIDI",
        shortcut: "",
        category: "Prises",
        explanation: "Enregistrer la source et le device du monitoring actif en notes éditables indépendantes",
    },
    CommandDescriptor {
        id: "midi.record_stop",
        label: "Terminer la prise MIDI",
        shortcut: "",
        category: "Prises",
        explanation: "Finaliser et importer les notes sans couper le monitoring MIDI",
    },
    CommandDescriptor {
        id: "midi.discover",
        label: "Actualiser les entrées MIDI",
        shortcut: "",
        category: "MIDI live",
        explanation: "Découvrir les sources locales hors du thread interface, sans souscription automatique",
    },
    CommandDescriptor {
        id: "midi.activate",
        label: "Activer une entrée MIDI",
        shortcut: "",
        category: "MIDI live",
        explanation: "Souscrire la source choisie vers une cible stable, puis attendre la confirmation du moteur",
    },
    CommandDescriptor {
        id: "midi.disable",
        label: "Couper le monitoring MIDI",
        shortcut: "",
        category: "MIDI live",
        explanation: "Couper les voix live et désactiver la source sans modifier le projet ni le séquenceur",
    },
    CommandDescriptor {
        id: "midi.panic",
        label: "Panique des voix MIDI live",
        shortcut: "Ctrl+Alt+P",
        category: "MIDI live",
        explanation: "Inhiber immédiatement le flux live, même si son propriétaire natif ne répond plus",
    },
    CommandDescriptor {
        id: "project.importMidi",
        label: "Importer des notes MIDI",
        shortcut: "",
        category: "Projet",
        explanation: "Créer des pistes et patterns indépendants en une édition, au tempo et à la métrique du projet",
    },
    CommandDescriptor {
        id: "clip.exportMidi",
        label: "Exporter le clip en MIDI",
        shortcut: "",
        category: "Clip",
        explanation: "Exporter les notes du clip choisi depuis zéro, avec précision explicite et sans modifier le projet",
    },
    CommandDescriptor {
        id: "instrument.sampler",
        label: "Créer un sampler",
        shortcut: "",
        category: "Composition",
        explanation: "Créer une piste instrument et son pattern depuis un WAV immuable",
    },
    CommandDescriptor {
        id: "instrument.drumrack",
        label: "Créer un drum rack",
        shortcut: "",
        category: "Composition",
        explanation: "Créer une piste et son pattern commun pour 1 à 16 pads",
    },
    CommandDescriptor {
        id: "device.sampler",
        label: "Modifier le sampler",
        shortcut: "",
        category: "Device",
        explanation: "Modifier le sampler pour toute sa piste et tous ses clips, source conservée",
    },
    CommandDescriptor {
        id: "device.drumpad",
        label: "Modifier un pad",
        shortcut: "",
        category: "Device",
        explanation: "Modifier le pad identifié dans tous les clips de sa piste, mapping et notes conservés",
    },
    CommandDescriptor {
        id: "instrument.create",
        label: "Créer un instrument",
        shortcut: "",
        category: "Composition",
        explanation: "Créer une piste et son pattern canonique",
    },
    CommandDescriptor {
        id: "device.synth",
        label: "Modifier le synthétiseur",
        shortcut: "",
        category: "Device",
        explanation: "Modifier le synthétiseur identifié pour toute sa piste et tous ses clips",
    },
    CommandDescriptor {
        id: "note.add",
        label: "Ajouter une note",
        shortcut: "",
        category: "Notes",
        explanation: "Ajouter un événement au pattern du clip sélectionné",
    },
    CommandDescriptor {
        id: "note.set",
        label: "Modifier une note",
        shortcut: "",
        category: "Notes",
        explanation: "Modifier hauteur, début, durée et vélocité par identité",
    },
    CommandDescriptor {
        id: "note.remove",
        label: "Supprimer une note",
        shortcut: "",
        category: "Notes",
        explanation: "Supprimer la note identifiée dans ce clip",
    },
    CommandDescriptor {
        id: "note.quantize",
        label: "Quantifier les notes",
        shortcut: "",
        category: "Notes",
        explanation: "Arrondir les débuts à la grille avec swing, conserver durées et identités",
    },
    CommandDescriptor {
        id: "project.close",
        label: "Fermer le projet",
        shortcut: "Ctrl+Q",
        category: "Projet",
        explanation: "Propose la sauvegarde et attend les opérations admises avant de quitter",
    },
    CommandDescriptor {
        id: "clip.trim",
        label: "Rogner le clip",
        shortcut: "",
        category: "Clip",
        explanation: "Retire des bords sur l'instance sans modifier le WAV original",
    },
    CommandDescriptor {
        id: "clip.rename",
        label: "Renommer le clip…",
        shortcut: "F2",
        category: "Clip",
        explanation: "Nom propre à cette instance ; piste, contenu musical et média inchangés",
    },
    CommandDescriptor {
        id: "clip.remove",
        label: "Supprimer le clip",
        shortcut: "Delete",
        category: "Clip",
        explanation: "Retire cette instance ; médias et piste conservés. Annuler restaure le clip",
    },
    CommandDescriptor {
        id: "clip.duplicate",
        label: "Dupliquer le clip sur cette piste",
        shortcut: "Ctrl+D",
        category: "Clip",
        explanation: "Contenu et propriétés du clip indépendants ; effets de cette piste communs. Isoler pour des traitements indépendants",
    },
    CommandDescriptor {
        id: "clip.properties",
        label: "Gain et sens du clip",
        shortcut: "",
        category: "Clip",
        explanation: "Transformations locales du clip sélectionné",
    },
    CommandDescriptor {
        id: "project.cancelExport",
        label: "Annuler l'export",
        shortcut: "",
        category: "Projet",
        explanation: "Annule le rendu avant publication ; sources conservées",
    },
    CommandDescriptor {
        id: "project.new",
        label: "Nouveau projet…",
        shortcut: "Ctrl+N",
        category: "Projet",
        explanation: "Créer un projet vide dans un nouveau dossier local",
    },
    CommandDescriptor {
        id: "project.bookmarks",
        label: "Projets favoris…",
        shortcut: "Ctrl+Shift+O",
        category: "Projet",
        explanation: "Épingler le dossier actif ou ouvrir un projet favori sur cet ordinateur",
    },
    CommandDescriptor {
        id: "project.open",
        label: "Ouvrir un projet",
        shortcut: "Ctrl+O",
        category: "Projet",
        explanation: "Ouvrir un dossier conservant médias et identités",
    },
    CommandDescriptor {
        id: "clip.move",
        label: "Déplacer le clip",
        shortcut: "",
        category: "Clip",
        explanation: "Valider la position numérique du clip sélectionné",
    },
    CommandDescriptor {
        id: "clip.fades",
        label: "Appliquer les fondus",
        shortcut: "",
        category: "Clip",
        explanation: "Fondus locaux du clip sélectionné",
    },
    CommandDescriptor {
        id: "transport.loop",
        label: "Boucle du projet",
        shortcut: "L",
        category: "Transport",
        explanation: "Boucle de zéro à la fin du projet",
    },
    CommandDescriptor {
        id: "transport.space",
        label: "Lecture / Retour au point de départ",
        shortcut: "Space",
        category: "Transport",
        explanation: "Lancer au curseur ou arrêter et revenir au début de cette écoute",
    },
    CommandDescriptor {
        id: "transport.toggle",
        label: "Lire / Pause",
        shortcut: "",
        category: "Transport",
        explanation: "Met en pause sans modifier le projet",
    },
    CommandDescriptor {
        id: "transport.stop",
        label: "Arrêter et revenir au début",
        shortcut: "Home",
        category: "Transport",
        explanation: "Arrête et replace le transport",
    },
    CommandDescriptor {
        id: "project.import",
        label: "Importer WAV / MP3 / FLAC",
        shortcut: "Ctrl+I",
        category: "Projet",
        explanation: "Copie immuable dans le dossier projet",
    },
    CommandDescriptor {
        id: "project.save",
        label: "Sauvegarder",
        shortcut: "Ctrl+S",
        category: "Projet",
        explanation: "Attend l'acquittement durable",
    },
    CommandDescriptor {
        id: "project.export",
        label: "Export rapide WAV · 48 kHz / 16 bits…",
        shortcut: "",
        category: "Projet",
        explanation: "Mix stéréo complet en PCM 16 bits à 48 kHz, sans dither",
    },
    CommandDescriptor {
        id: "edit.undo",
        label: "Annuler",
        shortcut: "Ctrl+Z",
        category: "Édition",
        explanation: "Nouvelle révision restaurant l'état précédent",
    },
    CommandDescriptor {
        id: "edit.redo",
        label: "Rétablir",
        shortcut: "Ctrl+Shift+Z",
        category: "Édition",
        explanation: "Nouvelle révision rejouant l'état suivant",
    },
    CommandDescriptor {
        id: "clip.split",
        label: "Découper",
        shortcut: "Ctrl+K",
        category: "Clip",
        explanation: "Découpe à la position numérique relative au clip",
    },
];
#[cfg(test)]
mod tests {
    use super::*;
    use studio_domain::AssetId;
    use studio_realtime_contracts::{SourceFrame, TICKS_PER_BEAT};
    fn asset() -> MediaAsset {
        MediaAsset::new(
            AssetId::new(0),
            "b".repeat(64),
            format!("media/{}.wav", "b".repeat(64)),
            48000,
            2,
            SourceFrame(48000),
        )
        .unwrap()
    }
    #[test]
    fn undone_identifiers_are_never_reassigned() {
        let mut c = ProjectController::new(ProjectDocument::new("IDs")).unwrap();
        c.execute(EditCommand::ImportAudio {
            asset: asset(),
            name: "A".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
        let original = c.snapshot.document.clips()[0].id();
        assert!(c.undo());
        c.execute(EditCommand::ImportAudio {
            asset: asset(),
            name: "B".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
        assert!(c.snapshot.document.clips()[0].id().get() > original.get());
        assert!(!c.can_redo());
    }
    #[test]
    fn explicit_project_identity_is_reserved_from_entity_allocator() {
        let document = ProjectDocument::with_id("ID2", ProjectId::new(2)).unwrap();
        let mut controller = ProjectController::new(document).unwrap();
        controller
            .execute(EditCommand::ImportAudio {
                asset: asset(),
                name: "Track".into(),
                start: BeatTime::ZERO,
            })
            .unwrap();
        controller.snapshot().document.validate().unwrap();
        assert_eq!(controller.snapshot().document.id().get(), 2);
        assert!(
            controller
                .snapshot()
                .document
                .assets()
                .iter()
                .all(|a| a.id().get() != 2)
        );
        assert!(ProjectDocument::with_id("Null", ProjectId::new(0)).is_err());
    }
    #[test]
    fn duplicate_edits_are_independent_and_undo_keeps_original_media() {
        let mut c = ProjectController::new(ProjectDocument::new("Copies")).unwrap();
        c.execute(EditCommand::ImportAudio {
            asset: asset(),
            name: "Original".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
        let original = c.snapshot().document.clips()[0].id();
        let source = c.snapshot().document.assets()[0].clone();
        c.execute(EditCommand::DuplicateClip {
            clip: original,
            start: BeatTime::from_ticks(3 * TICKS_PER_BEAT),
        })
        .unwrap();
        let copy = c.snapshot().document.clips()[1].id();
        assert_ne!(copy, original);
        c.execute(EditCommand::SetClipProperties {
            clip: copy,
            gain: 0.25,
            reverse: false,
        })
        .unwrap();
        c.execute(EditCommand::TrimClip {
            clip: copy,
            left: BeatTime::from_ticks(TICKS_PER_BEAT / 2),
            right: BeatTime::from_ticks(TICKS_PER_BEAT / 4),
        })
        .unwrap();
        assert_eq!(
            c.snapshot()
                .document
                .clip(original)
                .unwrap()
                .source_offset()
                .unwrap(),
            SourceFrame(0)
        );
        assert_eq!(c.snapshot().document.clip(original).unwrap().gain(), 1.0);
        assert_eq!(
            c.snapshot()
                .document
                .clip(copy)
                .unwrap()
                .source_offset()
                .unwrap(),
            SourceFrame(12000)
        );
        assert_eq!(
            c.snapshot().document.assets(),
            std::slice::from_ref(&source)
        );
        assert!(c.undo());
        assert!(c.undo());
        assert!(c.undo());
        assert_eq!(c.snapshot().document.clips().len(), 1);
        assert_eq!(c.snapshot().document.assets(), &[source]);
        assert!(c.redo());
        assert!(c.redo());
        assert!(c.redo());
        assert_eq!(c.snapshot().document.clip(copy).unwrap().gain(), 0.25);
    }
    #[test]
    fn invalid_trim_is_atomic_and_does_not_rewrite_fade_envelope() {
        let mut c = ProjectController::new(ProjectDocument::new("Trim validation")).unwrap();
        c.execute(EditCommand::ImportAudio {
            asset: asset(),
            name: "Audio".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
        let clip = c.snapshot().document.clips()[0].id();
        c.execute(EditCommand::SetFades {
            clip,
            fade_in: BeatTime::from_ticks(TICKS_PER_BEAT / 2),
            fade_out: BeatTime::ZERO,
        })
        .unwrap();
        for left in [
            BeatTime::from_ticks(-1),
            BeatTime::from_ticks(TICKS_PER_BEAT / 4),
            BeatTime::from_ticks(4 * TICKS_PER_BEAT),
        ] {
            let before = c.snapshot().clone();
            assert!(
                c.execute(EditCommand::TrimClip {
                    clip,
                    left,
                    right: BeatTime::ZERO
                })
                .is_err()
            );
            assert_eq!(c.snapshot(), &before);
        }
        c.execute(EditCommand::TrimClip {
            clip,
            left: BeatTime::from_ticks(TICKS_PER_BEAT / 2),
            right: BeatTime::ZERO,
        })
        .unwrap();
        assert_eq!(
            c.snapshot().document.clip(clip).unwrap().fade_in(),
            BeatTime::ZERO
        );
    }
    #[test]
    fn malicious_position_is_rejected_without_panic_or_change() {
        let mut c = ProjectController::new(ProjectDocument::new("Bounds")).unwrap();
        let before = c.snapshot.clone();
        assert!(
            c.execute(EditCommand::ImportAudio {
                asset: asset(),
                name: "A".into(),
                start: BeatTime::from_ticks(i64::MAX)
            })
            .is_err()
        );
        assert_eq!(c.snapshot, before);
    }
    #[test]
    fn tempo_changes_preserve_source_duration_and_round_trip() {
        let mut c = ProjectController::new(ProjectDocument::new("Tempo")).unwrap();
        c.execute(EditCommand::ImportAudio {
            asset: asset(),
            name: "Audio".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
        for tempo in [240000, 60000, 137125, 120000] {
            c.execute(EditCommand::SetTempo { milli_bpm: tempo })
                .unwrap();
            let clip = &c.snapshot.document.clips()[0];
            assert_eq!(clip.length().to_frames(48000, tempo), 48000);
            assert_eq!(clip.source_length().unwrap().0, 48000);
        }
    }
    #[test]
    fn failed_transaction_is_atomic_and_undo_revision_is_monotone() {
        let mut c = ProjectController::new(ProjectDocument::new("Test")).unwrap();
        let a = MediaAsset::new(
            AssetId::new(0),
            "a".repeat(64),
            format!("media/{}.wav", "a".repeat(64)),
            48000,
            2,
            SourceFrame(48000),
        )
        .unwrap();
        c.execute(EditCommand::ImportAudio {
            asset: a,
            name: "Son".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
        let imported = c.snapshot.document.clone();
        let id = imported.clips()[0].id();
        assert!(
            c.execute(EditCommand::MoveClip {
                clip: id,
                start: BeatTime::from_ticks(-1)
            })
            .is_err()
        );
        assert_eq!(c.snapshot.document, imported);
        c.execute(EditCommand::SplitClip {
            clip: id,
            at: BeatTime::from_ticks(TICKS_PER_BEAT),
        })
        .unwrap();
        assert_eq!(c.snapshot.document.clips().len(), 2);
        assert!(c.undo());
        let mut expected = imported.clone();
        expected.retain_identifier_high_water(&c.snapshot.document);
        assert_eq!(c.snapshot.document, expected);
        assert_eq!(c.snapshot.revision.0, 3);
        assert!(c.redo());
        assert_eq!(c.snapshot.revision.0, 4);
        assert_eq!(c.snapshot.document.clips().len(), 2);
    }
}

#[cfg(test)]
mod composition_tests {
    use super::*;
    use studio_realtime_contracts::TICKS_PER_BEAT;
    fn beats(n: i64) -> BeatTime {
        BeatTime::from_ticks(n * TICKS_PER_BEAT)
    }
    #[test]
    fn note_command_undo_redo_and_new_note_never_reuse_ids() {
        let mut controller = ProjectController::new(ProjectDocument::new("Composition")).unwrap();
        controller
            .execute(EditCommand::CreateInstrumentClip {
                name: "Synth".into(),
                start: BeatTime::ZERO,
                length: beats(4),
                params: SynthParameters::default(),
            })
            .unwrap();
        let clip = controller.snapshot().document.clips()[0].id();
        controller
            .execute(EditCommand::AddNote {
                clip,
                key: 60,
                velocity: 90,
                start: BeatTime::from_ticks(137),
                length: beats(1),
            })
            .unwrap();
        let original_note = controller
            .snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .notes()[0]
            .id();
        controller
            .execute(EditCommand::QuantizeNotes {
                clip,
                grid: beats(1),
                swing: 0.5,
            })
            .unwrap();
        assert_eq!(
            controller
                .snapshot()
                .document
                .pattern_for_clip(clip)
                .unwrap()
                .notes()[0]
                .start(),
            BeatTime::ZERO
        );
        assert!(controller.undo());
        assert_eq!(
            controller
                .snapshot()
                .document
                .pattern_for_clip(clip)
                .unwrap()
                .notes()[0]
                .start()
                .ticks(),
            137
        );
        assert!(controller.redo());
        assert_eq!(controller.snapshot().revision.0, 5);
        controller
            .execute(EditCommand::RemoveNote {
                clip,
                note: original_note,
            })
            .unwrap();
        assert!(controller.undo());
        assert_eq!(
            controller
                .snapshot()
                .document
                .pattern_for_clip(clip)
                .unwrap()
                .notes()[0]
                .id(),
            original_note
        );
        assert!(controller.undo());
        assert!(controller.undo());
        controller
            .execute(EditCommand::AddNote {
                clip,
                key: 62,
                velocity: 40,
                start: beats(1),
                length: beats(1),
            })
            .unwrap();
        let fresh = controller
            .snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .notes()[0]
            .id();
        assert!(fresh.get() > original_note.get());
        assert!(!controller.can_redo());
    }
    #[test]
    fn invalid_new_command_keeps_revision_redo_and_pattern_content() {
        let mut controller = ProjectController::new(ProjectDocument::new("Atomic")).unwrap();
        controller
            .execute(EditCommand::CreateInstrumentClip {
                name: "Synth".into(),
                start: BeatTime::ZERO,
                length: beats(4),
                params: SynthParameters::default(),
            })
            .unwrap();
        let clip = controller.snapshot().document.clips()[0].id();
        controller
            .execute(EditCommand::AddNote {
                clip,
                key: 60,
                velocity: 90,
                start: beats(1),
                length: beats(1),
            })
            .unwrap();
        assert!(controller.undo());
        let before = controller.snapshot().clone();
        assert!(
            controller
                .execute(EditCommand::AddNote {
                    clip,
                    key: 128,
                    velocity: 90,
                    start: BeatTime::ZERO,
                    length: beats(1)
                })
                .is_err()
        );
        assert_eq!(controller.snapshot(), &before);
        assert!(controller.can_redo());
        assert!(controller.redo());
    }
}

#[cfg(test)]
mod synth_program_tests {
    use super::*;
    use studio_domain::{DeviceKind, SynthWaveform};
    use studio_realtime_contracts::TICKS_PER_BEAT;

    fn controller() -> (ProjectController, DeviceId) {
        let mut document = ProjectDocument::new("Program commands");
        let clip = document
            .create_instrument_clip(
                "Synth".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(4 * TICKS_PER_BEAT),
                SynthParameters::default(),
            )
            .unwrap();
        document
            .add_note(
                clip,
                60,
                93,
                BeatTime::from_ticks(137),
                BeatTime::from_ticks(TICKS_PER_BEAT),
            )
            .unwrap();
        document
            .duplicate_clip(clip, BeatTime::from_ticks(8 * TICKS_PER_BEAT))
            .unwrap();
        document
            .create_instrument_clip(
                "Other synth".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(4 * TICKS_PER_BEAT),
                SynthParameters::default(),
            )
            .unwrap();
        let device = document.tracks()[0].device().unwrap();
        (ProjectController::new(document).unwrap(), device)
    }
    fn program() -> SynthParameters {
        SynthParameters {
            waveform: SynthWaveform::Sine,
            attack_ms: 31.125,
            decay_ms: 278.375,
            sustain: -0.0,
            release_ms: 733.75,
            cutoff_hz: 4872.5,
            gain: f32::from_bits(1),
        }
    }
    fn bits(params: &SynthParameters) -> [u32; 6] {
        [
            params.attack_ms.to_bits(),
            params.decay_ms.to_bits(),
            params.sustain.to_bits(),
            params.release_ms.to_bits(),
            params.cutoff_hz.to_bits(),
            params.gain.to_bits(),
        ]
    }
    #[test]
    fn synth_program_command_undo_redo_is_exact_and_invalid_edits_keep_redo() {
        let (mut controller, device) = controller();
        let original = controller.snapshot().clone();
        let params = program();
        controller
            .execute(EditCommand::SetSynthParameters { device, params })
            .unwrap();
        let changed = controller.snapshot().clone();
        assert_eq!(changed.revision.0, original.revision.0 + 1);
        assert_eq!(changed.document.patterns(), original.document.patterns());
        assert_eq!(changed.document.clips(), original.document.clips());
        assert_eq!(
            changed.document.devices()[1],
            original.document.devices()[1]
        );
        let DeviceKind::SubtractiveSynth(actual) = changed.document.device(device).unwrap().kind()
        else {
            panic!("Expected synth device");
        };
        assert_eq!(bits(actual), bits(&params));
        assert!(controller.undo());
        assert_eq!(controller.snapshot().document, original.document);
        assert_eq!(controller.snapshot().revision.0, changed.revision.0 + 1);
        let undone = controller.snapshot().clone();
        for command in [
            EditCommand::SetSynthParameters {
                device: DeviceId::new(0),
                params,
            },
            EditCommand::SetSynthParameters {
                device,
                params: SynthParameters {
                    cutoff_hz: f32::NAN,
                    ..params
                },
            },
            EditCommand::SetSynthParameters {
                device,
                params: SynthParameters {
                    release_ms: 0.0,
                    ..params
                },
            },
        ] {
            assert!(controller.execute(command).is_err());
            assert_eq!(controller.snapshot(), &undone);
            assert!(!controller.can_undo());
            assert!(controller.can_redo());
        }
        assert!(controller.redo());
        assert_eq!(controller.snapshot().document, changed.document);
        assert_eq!(controller.snapshot().revision.0, undone.revision.0 + 1);
        let DeviceKind::SubtractiveSynth(actual) = controller
            .snapshot()
            .document
            .device(device)
            .unwrap()
            .kind()
        else {
            panic!("Expected synth device");
        };
        assert_eq!(bits(actual), bits(&params));
    }
    #[test]
    fn synth_program_revision_exhaustion_keeps_state_and_both_history_branches() {
        let (mut controller, device) = controller();
        controller
            .execute(EditCommand::SetSynthParameters {
                device,
                params: program(),
            })
            .unwrap();
        controller
            .execute(EditCommand::SetSynthParameters {
                device,
                params: SynthParameters::default(),
            })
            .unwrap();
        assert!(controller.undo());
        controller.snapshot.revision = ProjectRevision(u64::MAX);
        let before = controller.snapshot().clone();
        assert!(
            controller
                .execute(EditCommand::SetSynthParameters {
                    device,
                    params: SynthParameters::default(),
                })
                .is_err()
        );
        assert!(!controller.undo());
        assert!(!controller.redo());
        assert_eq!(controller.snapshot(), &before);
        assert!(controller.can_undo());
        assert!(controller.can_redo());
    }
}

#[cfg(test)]
mod midi_tests;
#[cfg(test)]
mod sample_tests;

#[cfg(test)]
mod comp_tests;
#[cfg(test)]
mod meter_tests;
#[cfg(test)]
mod recording_tests;
#[cfg(test)]
mod routing_tests;
#[cfg(test)]
mod sidechain_tests;
#[cfg(test)]
mod track_tests;

#[cfg(test)]
mod punch_tests;

#[cfg(test)]
mod automation_tests;
#[cfg(test)]
mod note_links_tests;
