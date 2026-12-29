//! Control-thread validation and immutable scheduling with exclusively owned DSP.

use crate::instruments::InstrumentUnit;
use crate::tracks::TrackPipeline;
use std::collections::BTreeSet;

use studio_dsp::pan_coefficients;
use studio_realtime_contracts::{
    EngineEpoch, MAX_CLIPS, MAX_EFFECT_MEMORY_BYTES, MAX_PROJECT_NOTES, MAX_PROJECT_SECONDS,
    MAX_TRACK_EFFECTS, MAX_TRACKS, ProjectRevision,
};
/// Fixed prepared note times in engine frames, exclusive end; stable handle
/// combines a persistent clip and note identity, never a vector index.
#[derive(Clone, Copy, Debug)]
pub struct PreparedNote {
    pub id: studio_realtime_contracts::RtNoteHandle,
    pub key: u8,
    pub velocity: u8,
    pub gain: f32,
    pub start: i64,
    pub end: i64,
}
/// Bounded exact program words, prepared and ultimately destroyed off RT.
/// Source identity includes the complete persisted content hash; no additional
/// hash summarizes mutable parameters or drum mappings for state compatibility.
#[derive(Debug, PartialEq, Eq)]
pub struct ProgramKey(Box<[u32]>);
impl ProgramKey {
    pub const MAX_WORDS: usize = 512;
    /// Control thread only: allocates the immutable key.
    pub fn new(words: Vec<u32>) -> Result<Self, String> {
        if words.is_empty() || words.len() > Self::MAX_WORDS {
            return Err("Clé de programme vide ou dépassant 512 mots".into());
        }
        Ok(Self(words.into_boxed_slice()))
    }
    /// Control thread only: the existing synth representation has eight words.
    pub fn synth(words: [u32; 8]) -> Self {
        Self(Box::new(words))
    }
}
pub struct PreparedInstrument {
    pub track_id: u64,
    pub device_id: u64,
    pub program_key: ProgramKey,
    pub gain: f32,
    pub pan: f32,
    pub muted: bool,
    pub notes: Vec<PreparedNote>,
    pub processor: Box<dyn studio_realtime_contracts::RtProcessor>,
    pub end_frame: i64,
}
/// Control-prepared insert; the callback owns the processor exclusively.
pub struct PreparedEffect {
    pub device_id: u64,
    pub program_key: ProgramKey,
    pub bypassed: bool,
    pub accepts_sidechain: bool,
    pub memory_bytes: usize,
    pub tail_frames: u64,
    /// Algorithmic processing latency, retained even while bypassed. This is
    /// unrelated to a musical delay's time parameter or hardware round trip.
    pub latency_frames: u32,
    pub processor: Box<dyn studio_realtime_contracts::RtProcessor>,
}
impl std::fmt::Debug for PreparedEffect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedEffect")
            .field("device_id", &self.device_id)
            .field("bypassed", &self.bypassed)
            .finish()
    }
}
/// Raw track sum -> ordered inserts -> gain/pan/mute -> stereo master.
/// Sources used with this contract must have neutral track controls baked in.
#[derive(Debug)]
pub struct PreparedTrack {
    pub track_id: u64,
    /// Control-derived Audio-track capability, independent of selection/arming.
    pub accepts_audio_input: bool,
    pub gain: f32,
    pub pan: f32,
    pub muted: bool,
    pub effects: Vec<PreparedEffect>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutingConnectionId {
    Main(u64),
    Send(u64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutingTap {
    PreFader,
    PostFader,
}
#[derive(Clone, Copy, Debug)]
pub struct PreparedConnection {
    pub id: RoutingConnectionId,
    pub source: u64,
    /// None is the stereo master sink, Some is a prepared bus input.
    pub destination: Option<u64>,
    pub gain: f32,
    pub tap: RoutingTap,
    /// Control-derived solo gate. Explicit track mute applies to both taps.
    pub enabled: bool,
}
#[derive(Debug)]
pub struct PreparedRouting {
    pub bus_tracks: Vec<u64>,
    pub connections: Vec<PreparedConnection>,
    pub sidechains: Vec<PreparedSidechain>,
}
/// One detector owner per compressor. Target track is derived from its device.
#[derive(Clone, Copy, Debug)]
pub struct PreparedSidechain {
    pub id: u64,
    pub source: u64,
    pub device_id: u64,
    pub gain: f32,
    pub tap: RoutingTap,
}
impl std::fmt::Debug for PreparedInstrument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedInstrument")
            .field("track_id", &self.track_id)
            .field("device_id", &self.device_id)
            .field("note_count", &self.notes.len())
            .finish()
    }
}

/// Samples and offsets are already converted to the engine sample rate before
/// construction. `[start_frame, start_frame + length_frames)` is half-open.
#[derive(Debug)]
pub struct PreparedClip {
    pub id: u64,
    pub track_id: u64,
    pub start_frame: i64,
    pub source_offset: u64,
    pub length_frames: u64,
    pub fade_in_frames: u64,
    pub fade_out_frames: u64,
    pub power_in: bool,
    pub power_out: bool,
    pub gain: f32,
    pub pan: f32,
    pub muted: bool,
    pub reverse: bool,
    /// Shared within a plan. Created, cloned and retired exclusively outside RT.
    pub samples: crate::PreparedSource,
}

impl PreparedClip {
    #[inline]
    pub(crate) fn fade_at(&self, local: u64) -> f32 {
        studio_dsp::shaped_fade_gain(
            local,
            self.length_frames,
            self.fade_in_frames,
            self.fade_out_frames,
            self.power_in,
            self.power_out,
        )
    }
}

#[derive(Debug)]
pub(crate) struct ClipUnit {
    pub(crate) curves: Option<Box<crate::gestures::ClipCurves>>,
    pub clip: PreparedClip,
    pub end: i64,
    pub channel_gain: [f32; 2],
    pub track_index: Option<usize>,
}

/// Balanced interval tree. Subtrees ending before the render window are skipped;
/// nodes starting after it skip their right subtree. Depth is <= 11 for M1.
#[derive(Debug)]
pub(crate) struct IntervalNode {
    pub clip: usize,
    pub max_end: i64,
    pub left: Option<usize>,
    pub right: Option<usize>,
}

/// Prepared outside the callback. Moving a plan transfers exclusive ownership;
/// it does not clone sample buffers. Dropping a plan must occur outside RT.
#[derive(Debug)]
pub(crate) struct PlaybackMetadata {
    pub(crate) external: Option<Box<crate::external::Outlet>>,
    pub(crate) performance: crate::performance::Performance,
    pub(crate) performance_capture: Option<Box<crate::performance_capture::PerformanceCapture>>,
    pub(crate) gestures: Option<Box<crate::gestures::Gestures>>,
    pub(crate) pages: Option<Box<crate::pages::PageBank>>,
    metronome_program: studio_realtime_contracts::MetronomeProgram,
    musical_end: i64,
    generation: u64,
    pub(crate) source_tracks: [u64; MAX_TRACKS],
    pub(crate) launcher: Vec<crate::launcher_sources::LauncherUnit>,
    launcher_prepared: bool,
}
#[derive(Debug)]
pub struct RenderPlan {
    pub(crate) playback: Box<PlaybackMetadata>,
    pub(crate) revision: ProjectRevision,
    pub(crate) epoch: EngineEpoch,
    pub(crate) sample_rate: u32,
    pub(crate) clips: Vec<ClipUnit>,
    pub(crate) nodes: Vec<IntervalNode>,
    pub(crate) root: Option<std::num::NonZeroU32>,
    pub(crate) end_frame: i64,
    pub(crate) instruments: Vec<InstrumentUnit>,
    pub(crate) tracks: Option<Box<TrackPipeline>>,
}

impl RenderPlan {
    /// Control thread only: schedule handles are scoped by this nonzero generation.
    pub fn with_playback_generation(mut self, generation: u64) -> Result<Self, String> {
        if generation == 0 {
            return Err("Playback generation must be nonzero".into());
        }
        self.playback.generation = generation;
        Ok(self)
    }
    pub fn playback_scope(&self) -> studio_realtime_contracts::PlaybackScope {
        studio_realtime_contracts::PlaybackScope {
            revision: self.revision,
            epoch: self.epoch,
            generation: self.playback.generation,
            rate: self.sample_rate,
            clock: self.metronome_program(),
        }
    }
    /// Last control preparation step; sources share track processors, not state.
    pub fn with_launcher_sources(
        mut self,
        generation: u64,
        sources: Vec<crate::PreparedLauncherSource>,
    ) -> Result<Self, String> {
        use crate::PreparedLauncherContent;
        use crate::launcher_sources::{BeatSchedule, LauncherContent, LauncherUnit, audio_unit};
        if generation == 0 || self.playback.launcher_prepared || sources.len() > MAX_CLIPS {
            return Err("Invalid/already prepared launcher generation".into());
        }
        let mut clip_ids: BTreeSet<u64> = self
            .clips
            .iter()
            .map(|unit| unit.clip.id)
            .chain(
                self.instruments
                    .iter()
                    .flat_map(|unit| unit.prepared.notes.iter().map(|note| note.id.clip)),
            )
            .collect();
        let mut slots = BTreeSet::new();
        let mut note_count: usize = self
            .instruments
            .iter()
            .map(|unit| unit.prepared.notes.len())
            .sum();
        let mut allocated = BTreeSet::new();
        let mut memory = self
            .clips
            .iter()
            .filter(|unit| allocated.insert(unit.clip.samples.identity()))
            .map(|unit| unit.clip.samples.bytes())
            .sum::<usize>()
            + self
                .instruments
                .iter()
                .map(|unit| unit.memory_bytes())
                .sum::<usize>()
            + self
                .tracks
                .as_ref()
                .map_or(0, |tracks| tracks.memory_bytes())
            + self.nodes.capacity() * std::mem::size_of::<IntervalNode>()
            + sources.capacity() * std::mem::size_of::<crate::PreparedLauncherSource>()
            + sources.len() * std::mem::size_of::<LauncherUnit>();
        let mut track_ids: BTreeSet<_> = self
            .playback
            .source_tracks
            .iter()
            .copied()
            .filter(|id| *id != 0)
            .collect();
        let mut units = Vec::with_capacity(sources.len());
        for source in sources {
            let track = source.track_id();
            let clip = source.clip_id();
            if source.slot_id == 0
                || track == 0
                || clip == 0
                || !slots.insert(source.slot_id)
                || !clip_ids.insert(clip)
                || clip_ids.len() > MAX_CLIPS
            {
                return Err("Invalid/shared launcher identity or combined clip capacity".into());
            }
            track_ids.insert(track);
            if track_ids.len() > MAX_TRACKS {
                return Err(format!(
                    "Combined launcher track capacity exceeds {MAX_TRACKS}"
                ));
            }
            let track_index = if let Some(tracks) = &self.tracks {
                Some(
                    tracks
                        .tracks
                        .binary_search_by_key(&track, |unit| unit.id)
                        .map_err(|_| "Launcher source has no prepared track")?,
                )
            } else {
                None
            };
            let content = match source.content {
                PreparedLauncherContent::Audio(audio) => {
                    if self
                        .instruments
                        .iter()
                        .any(|unit| unit.prepared.track_id == track)
                        || self.tracks.as_ref().is_some_and(|tracks| {
                            !tracks.tracks[track_index.unwrap_or(0)].accepts_audio_input
                        })
                    {
                        return Err("Launcher audio requires an Audio track".into());
                    }
                    if allocated.insert(audio.samples.identity()) {
                        memory = memory
                            .checked_add(audio.samples.bytes())
                            .ok_or("Launcher memory overflows")?;
                    }
                    LauncherContent::Audio(audio_unit(audio, track_index, self.sample_rate)?)
                }
                PreparedLauncherContent::Notes { length, notes, .. } => {
                    if !self
                        .instruments
                        .iter()
                        .any(|unit| unit.prepared.track_id == track)
                    {
                        return Err("Launcher notes require a prepared instrument".into());
                    }
                    note_count = note_count
                        .checked_add(notes.len())
                        .ok_or("Launcher note capacity overflows")?;
                    let schedule = BeatSchedule::prepare(
                        clip,
                        length,
                        notes,
                        self.sample_rate,
                        self.metronome_program().tempo_milli_bpm(),
                    )?;
                    memory = memory
                        .checked_add(schedule.memory_bytes())
                        .ok_or("Launcher memory overflows")?;
                    LauncherContent::Notes(schedule)
                }
            };
            if note_count > MAX_PROJECT_NOTES || memory > 512 * 1024 * 1024 {
                return Err("Combined launcher notes/memory exceed 100000/512 MiB".into());
            }
            units.push(LauncherUnit {
                slot: source.slot_id,
                track,
                clip,
                content,
            });
        }
        if memory > 512 * 1024 * 1024 {
            return Err("Combined prepared launcher memory exceeds 512 MiB".into());
        }
        units.sort_by_key(|unit| (unit.track, unit.slot, unit.clip));
        self.playback.launcher = units;
        self.playback.launcher_prepared = true;
        self.playback.source_tracks = [0; MAX_TRACKS];
        for (index, track) in track_ids.into_iter().enumerate() {
            self.playback.source_tracks[index] = track;
        }
        self.playback.generation = generation;
        Ok(self)
    }
    /// Control-thread only: canonical tempo/meter become a prepared clock.
    pub fn with_metronome_program(
        mut self,
        program: studio_realtime_contracts::MetronomeProgram,
    ) -> Result<Self, String> {
        if self.playback.launcher_prepared {
            return Err("Prepare tempo/meter before final launcher sources".into());
        }
        self.playback.metronome_program = program;
        Ok(self)
    }
    pub fn metronome_program(&self) -> studio_realtime_contracts::MetronomeProgram {
        self.playback.metronome_program
    }
    pub fn new(
        revision: ProjectRevision,
        epoch: EngineEpoch,
        sample_rate: u32,
        clips: Vec<PreparedClip>,
    ) -> Result<Self, String> {
        Self::with_instruments(revision, epoch, sample_rate, clips, Vec::new())
    }

    /// Control-thread preparation: validate notes and reserve all DSP scratch.
    pub fn with_instruments(
        revision: ProjectRevision,
        epoch: EngineEpoch,
        sample_rate: u32,
        clips: Vec<PreparedClip>,
        instruments: Vec<PreparedInstrument>,
    ) -> Result<Self, String> {
        if !(8_000..=384_000).contains(&sample_rate) {
            return Err("engine sample rate must be between 8000 and 384000 Hz".into());
        }
        if clips.len() > MAX_CLIPS {
            return Err(format!("project exceeds {MAX_CLIPS} clips"));
        }
        let duration_limit = (MAX_PROJECT_SECONDS * u64::from(sample_rate)) as i64;
        let mut ids = BTreeSet::new();
        let mut tracks = BTreeSet::new();
        let mut decoded_bytes = 0_usize;
        let mut allocated = BTreeSet::new();
        let mut units = Vec::with_capacity(clips.len());
        let mut end_frame = 0;
        for clip in clips {
            if !ids.insert(clip.id) {
                return Err(format!("duplicate clip identity {}", clip.id));
            }
            tracks.insert(clip.track_id);
            if tracks.len() > MAX_TRACKS {
                return Err(format!("project exceeds {MAX_TRACKS} audible tracks"));
            }
            if !clip.gain.is_finite() || !(0.0..=16.0).contains(&clip.gain) {
                return Err(format!("clip {} has invalid gain", clip.id));
            }
            if !clip.pan.is_finite() || !(-1.0..=1.0).contains(&clip.pan) {
                return Err(format!("clip {} has invalid pan", clip.id));
            }
            let length = i64::try_from(clip.length_frames)
                .map_err(|_| format!("clip {} length overflows transport", clip.id))?;
            let end = clip
                .start_frame
                .checked_add(length)
                .ok_or_else(|| format!("clip {} end overflows transport", clip.id))?;
            if clip.start_frame < 0 || length == 0 || end > duration_limit {
                return Err(format!(
                    "clip {} must have positive length within the 1-hour project",
                    clip.id
                ));
            }
            let source_end = clip
                .source_offset
                .checked_add(clip.length_frames)
                .ok_or_else(|| format!("clip {} source range overflows", clip.id))?;
            if source_end > clip.samples.frames() as u64 {
                return Err(format!(
                    "clip {} extends outside its decoded source",
                    clip.id
                ));
            }
            if clip.fade_in_frames > clip.length_frames || clip.fade_out_frames > clip.length_frames
            {
                return Err(format!("clip {} fade exceeds instance length", clip.id));
            }
            if allocated.insert(clip.samples.identity()) {
                decoded_bytes = decoded_bytes
                    .checked_add(clip.samples.bytes())
                    .ok_or_else(|| "decoded sample memory overflows".to_string())?;
                if decoded_bytes > 512 * 1024 * 1024 {
                    return Err("decoded samples exceed the 512 MiB M1 budget".into());
                }
                if clip
                    .samples
                    .resident()
                    .iter()
                    .flatten()
                    .any(|sample| !sample.is_finite() || sample.abs() > 16.0)
                {
                    return Err(format!(
                        "clip {} contains non-finite samples or amplitude above 16",
                        clip.id
                    ));
                }
            }
            let channel_gain = pan_coefficients(clip.pan).map(|gain| gain * clip.gain);
            end_frame = end_frame.max(end);
            units.push(ClipUnit {
                curves: None,
                clip,
                end,
                channel_gain,
                track_index: None,
            });
        }
        // This order makes floating-point summation deterministic across blocks
        // and source vector order: (start, id) is a stable tie-breaker.
        units.sort_by_key(|unit| (unit.clip.start_frame, unit.clip.id));
        let mut nodes = Vec::with_capacity(units.len());
        let root = build_tree(&units, &mut nodes, 0, units.len());
        if !instruments.is_empty() && sample_rate > 192_000 {
            return Err("instrument sample rate exceeds 192000 Hz".into());
        }
        if instruments.len() > MAX_TRACKS {
            return Err(format!("project exceeds {MAX_TRACKS} instruments"));
        }
        let mut device_ids = BTreeSet::new();
        let mut note_ids = BTreeSet::new();
        let mut note_clips = std::collections::BTreeMap::new();
        let mut note_count = 0usize;
        let mut instrument_units = Vec::with_capacity(instruments.len());
        for instrument in instruments {
            if !tracks.insert(instrument.track_id) || !device_ids.insert(instrument.device_id) {
                return Err(
                    "instrument track/device identity repeated or shared with audio".into(),
                );
            }
            if tracks.len() > MAX_TRACKS {
                return Err(format!("project exceeds {MAX_TRACKS} audible tracks"));
            }
            note_count = note_count.saturating_add(instrument.notes.len());
            if note_count > MAX_PROJECT_NOTES {
                return Err(format!("project exceeds {MAX_PROJECT_NOTES} notes"));
            }
            for note in &instrument.notes {
                if !note_ids.insert(note.id) || ids.contains(&note.id.clip) {
                    return Err("note identity repeated or note clip reused by audio".into());
                }
                if note_clips
                    .insert(note.id.clip, instrument.track_id)
                    .is_some_and(|old| old != instrument.track_id)
                {
                    return Err("note clip belongs to multiple instrument tracks".into());
                }
            }
            end_frame = end_frame.max(instrument.end_frame);
            instrument_units.push(InstrumentUnit::prepare(
                instrument,
                duration_limit,
                duration_limit + i64::from(sample_rate) * 10 + 2,
            )?);
        }
        if ids.len() + note_clips.len() > MAX_CLIPS {
            return Err(format!("project exceeds {MAX_CLIPS} audio/note clips"));
        }
        instrument_units.sort_by_key(|unit| unit.prepared.track_id);
        Ok(Self {
            playback: Box::new(PlaybackMetadata {
                external: None,
                performance: Default::default(),
                performance_capture: None,
                gestures: None,
                pages: None,
                metronome_program: studio_realtime_contracts::MetronomeProgram::default(),
                musical_end: end_frame,
                generation: 1,
                source_tracks: {
                    let mut ids = [0; MAX_TRACKS];
                    for (index, track) in tracks.into_iter().enumerate() {
                        ids[index] = track;
                    }
                    ids
                },
                launcher: Vec::new(),
                launcher_prepared: false,
            }),
            revision,
            epoch,
            sample_rate,
            clips: units,
            nodes,
            // One-based index preserves a compact Option; MAX_CLIPS <= 2000.
            root: root.and_then(|index| std::num::NonZeroU32::new(index as u32 + 1)),
            end_frame,
            instruments: instrument_units,
            tracks: None,
        })
    }

    /// Control thread only, before `with_tracks`: the compiler supplies the
    /// complete musical clip span, including MIDI clips whose pattern is empty
    /// or whose final note ends before the clip. Direct legacy constructors use
    /// their existing end frame until this explicit override is provided.
    pub fn with_musical_end(mut self, end_frame: i64) -> Result<Self, String> {
        let source_end = self
            .clips
            .iter()
            .map(|clip| clip.end)
            .chain(
                self.instruments
                    .iter()
                    .flat_map(|instrument| instrument.prepared.notes.iter().map(|note| note.end)),
            )
            .max()
            .unwrap_or(0);
        if self.tracks.is_some()
            || self.playback.launcher_prepared
            || end_frame < source_end
            || end_frame < 0
            || end_frame > (u64::from(self.sample_rate) * MAX_PROJECT_SECONDS) as i64
        {
            return Err("Invalid musical end or track pipeline already prepared".into());
        }
        self.playback.musical_end = end_frame;
        Ok(self)
    }

    /// Control thread only. Source track controls must be neutral: this method
    /// applies the track gain/pan/mute after its summed clips and ordered inserts.
    /// Legacy constructors without this method continue mixing sources directly.
    pub fn with_tracks(mut self, mut tracks: Vec<PreparedTrack>) -> Result<Self, String> {
        if tracks.len() > MAX_TRACKS || self.tracks.is_some() || self.playback.launcher_prepared {
            return Err(format!(
                "Track pipeline exceeds {MAX_TRACKS} tracks or was already prepared"
            ));
        }
        tracks.sort_by_key(|track| track.track_id);
        let mut ids = BTreeSet::new();
        let mut device_ids: BTreeSet<_> = self
            .instruments
            .iter()
            .map(|unit| unit.prepared.device_id)
            .collect();
        let mut memory = 0usize;
        for track in &tracks {
            if track.track_id == 0
                || !ids.insert(track.track_id)
                || !track.gain.is_finite()
                || !(0.0..=16.0).contains(&track.gain)
                || !track.pan.is_finite()
                || !(-1.0..=1.0).contains(&track.pan)
                || track.effects.len() > MAX_TRACK_EFFECTS
            {
                return Err("Invalid track identity, mix or insert capacity".into());
            }
            for effect in &track.effects {
                if effect.device_id == 0
                    || !device_ids.insert(effect.device_id)
                    || effect.tail_frames
                        > u64::from(self.sample_rate)
                            * u64::from(if effect.processor.extended_release() {
                                studio_realtime_contracts::MAX_RELEASE_SECONDS
                            } else {
                                8
                            })
                {
                    return Err("Invalid/shared effect identity or tail above eight seconds".into());
                }
                memory = memory
                    .checked_add(effect.memory_bytes)
                    .ok_or("Effect memory overflows")?;
                if memory > MAX_EFFECT_MEMORY_BYTES {
                    return Err("Effect memory exceeds 64 MiB".into());
                }
            }
        }
        for clip in &mut self.clips {
            clip.track_index = Some(
                tracks
                    .binary_search_by_key(&clip.clip.track_id, |t| t.track_id)
                    .map_err(|_| "Audio source has no prepared track")?,
            );
            if clip.clip.pan != 0.0 || clip.clip.muted {
                return Err("Track pipeline requires neutral audio source pan/mute".into());
            }
        }
        for instrument in &mut self.instruments {
            instrument.track_index = Some(
                tracks
                    .binary_search_by_key(&instrument.prepared.track_id, |t| t.track_id)
                    .map_err(|_| "Instrument has no prepared track")?,
            );
            if instrument.prepared.gain != 1.0
                || instrument.prepared.pan != 0.0
                || instrument.prepared.muted
            {
                return Err("Track pipeline requires neutral instrument mix".into());
            }
        }
        let pipeline = TrackPipeline::prepare(
            tracks,
            self.end_frame.max(self.playback.musical_end),
            self.playback.musical_end,
            self.sample_rate,
        )?;
        self.end_frame = pipeline.end_frame();
        let ids: BTreeSet<_> = self
            .playback
            .source_tracks
            .iter()
            .copied()
            .filter(|id| *id != 0)
            .chain(
                pipeline
                    .tracks
                    .iter()
                    .filter(|track| track.accepts_audio_input)
                    .map(|track| track.id),
            )
            .collect();
        self.playback.source_tracks = [0; MAX_TRACKS];
        for (index, track) in ids.into_iter().enumerate() {
            self.playback.source_tracks[index] = track;
        }
        self.tracks = Some(Box::new(pipeline));
        Ok(self)
    }

    /// Control thread only, once after `with_tracks`. Validates the complete
    /// routing DAG and preallocates convergence and aligned-bypass delays.
    /// Control-only envelopes, configured after routing establishes cumulative latency.
    pub fn with_automation(
        mut self,
        lanes: Vec<crate::PreparedAutomationLane>,
    ) -> Result<Self, String> {
        if self.playback.launcher_prepared {
            return Err("Prepare automation before launcher sources".into());
        }
        self.tracks
            .as_mut()
            .ok_or("Track pipeline required for automation")?
            .configure_automation(lanes)?;
        Ok(self)
    }
    pub fn with_routing(mut self, routing: PreparedRouting) -> Result<Self, String> {
        if self.playback.launcher_prepared {
            return Err("Launcher sources must be prepared after routing".into());
        }
        if self
            .tracks
            .as_ref()
            .is_some_and(|p| p.tracks.iter().any(|t| t.automation.is_some()))
        {
            return Err("Prepare routing before automation".into());
        }
        for bus in &routing.bus_tracks {
            if self.clips.iter().any(|clip| clip.clip.track_id == *bus)
                || self
                    .instruments
                    .iter()
                    .any(|unit| unit.prepared.track_id == *bus)
            {
                return Err("A bus cannot contain audio clips or instruments".into());
            }
        }
        let tracks = self
            .tracks
            .as_mut()
            .ok_or("Routing requires prepared tracks")?;
        tracks.configure_routing(routing)?;
        self.end_frame = tracks.end_frame();
        Ok(self)
    }

    /// Additional alignment ring bytes, excluding track scratch and processors.
    pub fn routing_memory_bytes(&self) -> usize {
        self.tracks
            .as_ref()
            .map_or(0, |tracks| tracks.routing_memory_bytes())
    }
    /// Declared algorithmic alignment latency at the stereo master, not device
    /// latency or a physical round-trip measurement.
    pub fn master_latency_frames(&self) -> u32 {
        self.tracks
            .as_ref()
            .map_or(0, |tracks| tracks.routing.master_latency)
    }
    /// Declared (input arrival, output arrival) frame latencies for a stable ID.
    pub fn track_latency_frames(&self, id: u64) -> Option<(u32, u32)> {
        let tracks = self.tracks.as_ref()?;
        let index = tracks
            .tracks
            .binary_search_by_key(&id, |track| track.id)
            .ok()?;
        Some((
            tracks.routing.arrivals[index],
            tracks.routing.outputs[index],
        ))
    }

    /// Control-thread projection used to admit explicit audio-input routes.
    pub fn audio_input_tracks(&self) -> impl Iterator<Item = u64> + '_ {
        self.tracks
            .iter()
            .flat_map(|tracks| tracks.tracks.iter())
            .filter(|track| track.accepts_audio_input)
            .map(|track| track.id)
    }
    pub fn revision(&self) -> ProjectRevision {
        self.revision
    }
    pub fn epoch(&self) -> EngineEpoch {
        self.epoch
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    /// End of the musical sources, before release tails and processing latency.
    pub fn musical_end_frame(&self) -> i64 {
        self.playback.musical_end
    }
    pub fn end_frame(&self) -> i64 {
        self.end_frame
    }
    pub fn clip_count(&self) -> usize {
        self.clips.len()
    }
}

fn build_tree(
    units: &[ClipUnit],
    nodes: &mut Vec<IntervalNode>,
    start: usize,
    end: usize,
) -> Option<usize> {
    if start == end {
        return None;
    }
    let middle = start + (end - start) / 2;
    let left = build_tree(units, nodes, start, middle);
    let right = build_tree(units, nodes, middle + 1, end);
    let mut max_end = units[middle].end;
    for child in [left, right].into_iter().flatten() {
        max_end = max_end.max(nodes[child].max_end);
    }
    let index = nodes.len();
    nodes.push(IntervalNode {
        clip: middle,
        max_end,
        left,
        right,
    });
    Some(index)
}
