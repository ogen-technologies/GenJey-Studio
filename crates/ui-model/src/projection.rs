//! Cached presentation of one canonical revision. All work is non-real-time.
mod previews;

use crate::{PresentationContext, Presenter, ProjectionStats, SourcePeaks};
use previews::{PeakIndex, note_preview};
use serde_json::{Value, json};
use std::collections::HashMap;
use studio_domain::{
    AssetId, ClipContent, ClipId, ConnectionId, DeviceId, DeviceKind, ParameterAddress, PatternId,
    PortId, ProjectDocument, ProjectSnapshot, SamplerProgram,
};
use studio_realtime_contracts::TICKS_PER_BEAT;

#[derive(Clone, Copy, PartialEq, Eq)]
struct DocumentKey {
    project: u64,
    revision: u64,
    generation: u64,
}
impl DocumentKey {
    fn new(snapshot: &ProjectSnapshot, context: &PresentationContext<'_>) -> Self {
        Self {
            project: snapshot.document.id().get(),
            revision: snapshot.revision.0,
            generation: context.generation,
        }
    }
}
struct ProjectKey {
    document: DocumentKey,
    media: u64,
    dir: String,
    undo: bool,
    redo: bool,
    commands: Value,
}
impl ProjectKey {
    fn matches(&self, document: DocumentKey, context: &PresentationContext<'_>) -> bool {
        self.document == document
            && self.media == context.media_generation
            && self.dir == context.project_dir
            && self.undo == context.can_undo
            && self.redo == context.can_redo
            && &self.commands == context.commands
    }
    fn new(document: DocumentKey, context: &PresentationContext<'_>) -> Self {
        Self {
            document,
            media: context.media_generation,
            dir: context.project_dir.into(),
            undo: context.can_undo,
            redo: context.can_redo,
            commands: context.commands.clone(),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct SelectedKey {
    document: DocumentKey,
    media: u64,
    clip: Option<ClipId>,
}
#[derive(Clone, Copy)]
struct Location {
    clip: usize,
    context: LocationContext,
    track: usize,
}
#[derive(Clone, Copy)]
enum LocationContext {
    Arrangement(usize),
    Launcher(usize),
}
#[derive(Default)]
struct DocumentIndex {
    clips: HashMap<ClipId, Location>,
    assets: HashMap<AssetId, usize>,
    devices: HashMap<DeviceId, usize>,
    patterns: HashMap<PatternId, usize>,
    pattern_instances: HashMap<PatternId, Vec<ClipId>>,
    lanes: Vec<Vec<ClipId>>,
    ordered: Vec<ClipId>,
    end: i64,
}
impl DocumentIndex {
    fn new(document: &ProjectDocument) -> Self {
        let tracks: HashMap<_, _> = document
            .tracks()
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id(), i))
            .collect();
        let clip_indices: HashMap<_, _> = document
            .clips()
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id(), i))
            .collect();
        let mut index = Self {
            assets: document
                .assets()
                .iter()
                .enumerate()
                .map(|(i, a)| (a.id(), i))
                .collect(),
            devices: document
                .devices()
                .iter()
                .enumerate()
                .map(|(i, d)| (d.id(), i))
                .collect(),
            patterns: document
                .patterns()
                .iter()
                .enumerate()
                .map(|(i, p)| (p.id(), i))
                .collect(),
            lanes: vec![Vec::new(); document.tracks().len()],
            ..Self::default()
        };
        for clip in document.clips() {
            if let ClipContent::Notes { pattern, .. } = clip.content() {
                index
                    .pattern_instances
                    .entry(*pattern)
                    .or_default()
                    .push(clip.id());
            }
        }
        for (placement, p) in document.placements().iter().enumerate() {
            let (Some(&clip), Some(&track)) = (clip_indices.get(&p.clip()), tracks.get(&p.track()))
            else {
                continue;
            };
            index.clips.insert(
                p.clip(),
                Location {
                    clip,
                    context: LocationContext::Arrangement(placement),
                    track,
                },
            );
            index.lanes[track].push(p.clip());
            index.ordered.push(p.clip());
            index.end = index.end.max(
                p.start()
                    .ticks()
                    .saturating_add(document.clips()[clip].length().ticks()),
            );
        }
        index.ordered.sort_by_key(|id| {
            let location = index.clips[id];
            (
                location.track,
                match location.context {
                    LocationContext::Arrangement(i) => document.placements()[i].start().ticks(),
                    LocationContext::Launcher(_) => 0,
                },
                id.get(),
            )
        });
        let mut slots: Vec<_> = document.launcher_slots().iter().enumerate().collect();
        slots.sort_by_key(|(_, s)| {
            (
                document
                    .scenes()
                    .iter()
                    .position(|scene| scene.id() == s.scene()),
                tracks.get(&s.track()).copied(),
                s.id().get(),
            )
        });
        for (slot_index, slot) in slots {
            let Some(id) = slot.clip() else {
                continue;
            };
            let (Some(&clip), Some(&track)) = (clip_indices.get(&id), tracks.get(&slot.track()))
            else {
                continue;
            };
            index.clips.insert(
                id,
                Location {
                    clip,
                    context: LocationContext::Launcher(slot_index),
                    track,
                },
            );
            index.ordered.push(id);
        }
        index
    }
}

/// Indexes reference positions within the supplied revision, never cloned notes
/// or an independently editable document. Media changes must increment the
/// context's `media_generation`; every edit must supply its new revision.
pub struct CanonicalPresenter {
    windowed_audio: bool,
    document_key: Option<DocumentKey>,
    index: DocumentIndex,
    media_key: Option<(u64, u64, u64)>,
    peaks: HashMap<String, Option<PeakIndex>>,
    summaries: HashMap<ClipId, Value>,
    project_key: Option<ProjectKey>,
    project_json: String,
    selected_key: Option<SelectedKey>,
    selected_json: String,
    stats: ProjectionStats,
}
impl Default for CanonicalPresenter {
    fn default() -> Self {
        Self {
            windowed_audio: false,
            document_key: None,
            index: DocumentIndex::default(),
            media_key: None,
            peaks: HashMap::new(),
            summaries: HashMap::new(),
            project_key: None,
            project_json: "{}".into(),
            selected_key: None,
            selected_json: "null".into(),
            stats: ProjectionStats::default(),
        }
    }
}
impl CanonicalPresenter {
    /// Clients that request zoom-dependent source windows already receive the
    /// common overview. Do not copy a redundant fine envelope on every click.
    pub fn with_wave_windows() -> Self {
        Self {
            windowed_audio: true,
            ..Self::default()
        }
    }

    fn ensure_index(&mut self, snapshot: &ProjectSnapshot, context: &PresentationContext<'_>) {
        let key = DocumentKey::new(snapshot, context);
        if self.document_key != Some(key) {
            self.index = DocumentIndex::new(&snapshot.document);
            self.document_key = Some(key);
            self.summaries.clear();
        }
        let media = (key.project, key.generation, context.media_generation);
        if self.media_key != Some(media) {
            self.peaks.clear();
            self.summaries.clear();
            self.media_key = Some(media);
        }
    }
    fn summary(&mut self, document: &ProjectDocument, peaks: &SourcePeaks, id: ClipId) -> Value {
        if let Some(cached) = self.summaries.get(&id) {
            return cached.clone();
        }
        let Some(location) = self.index.clips.get(&id).copied() else {
            return Value::Null;
        };
        let clip = &document.clips()[location.clip];
        let (scope, start, scene, slot) = match location.context {
            LocationContext::Arrangement(i) => (
                "Arrangement",
                Some(beats(document.placements()[i].start().ticks())),
                None,
                None,
            ),
            LocationContext::Launcher(i) => {
                let slot = &document.launcher_slots()[i];
                (
                    "Launcher",
                    None,
                    Some(slot.scene().get().to_string()),
                    Some(slot.id().get().to_string()),
                )
            }
        };
        let track = &document.tracks()[location.track];
        let device = track
            .device()
            .and_then(|id| self.index.devices.get(&id))
            .map(|&i| &document.devices()[i]);
        let (pattern, preview) = match clip.content() {
            ClipContent::Notes { pattern, offset } => {
                let pattern = self
                    .index
                    .patterns
                    .get(pattern)
                    .map(|&i| &document.patterns()[i]);
                let preview = pattern
                    .map(|p| note_preview(p.notes(), offset.ticks(), clip.length().ticks()))
                    .unwrap_or_default();
                (pattern, preview)
            }
            ClipContent::Audio { .. } | ClipContent::CompAudio { .. } => (None, Vec::new()),
        };
        let asset = clip
            .asset()
            .and_then(|id| self.index.assets.get(&id))
            .map(|&i| &document.assets()[i]);
        let waveform = asset
            .and_then(|asset| {
                let index = self
                    .peaks
                    .entry(asset.hash().into())
                    .or_insert_with(|| peaks.get(asset.hash()).and_then(|p| PeakIndex::new(p)));
                index.as_ref().map(|index| {
                    index.waveform(
                        asset.frames().0,
                        clip.source_offset().map(|f| f.0).unwrap_or(0),
                        clip.source_length().map(|f| f.0).unwrap_or(0),
                        clip.reverse(),
                    )
                })
            })
            .unwrap_or_default();
        let mut comp_preview: Vec<Value> = Vec::new();
        if let Some(set) = clip.take_set().and_then(|id| document.take_set(id)) {
            let offset = clip.source_offset().map(|v| v.0).unwrap_or(0);
            let length = clip.source_length().map(|v| v.0).unwrap_or(0);
            for i in 0..64u64 {
                let position = if clip.reverse() { 63 - i } else { i };
                let x = offset + ((u128::from(2 * position + 1) * u128::from(length)) / 128) as u64;
                let at = set
                    .regions()
                    .partition_point(|r| r.start().0 <= x)
                    .saturating_sub(1);
                let Some(region) = set.regions().get(at) else {
                    continue;
                };
                let lane = region.lane().and_then(|id| set.lane(id));
                let identity = lane.map(|l| l.id().get().to_string()).unwrap_or_default();
                if let Some(last) = comp_preview.last_mut()
                    && last["lane"].as_str() == Some(&identity)
                {
                    last["end"] = json!((i + 1) as f64 / 64.0);
                } else {
                    comp_preview.push(json!({"start":i as f64/64.0,"end":(i+1) as f64/64.0,"lane":identity,"name":lane.map(|l|l.name()).unwrap_or("Silence") }));
                }
            }
        }
        let (extend_left, extend_right) = if pattern.is_none() && start.is_some() {
            document.extension_limits(id).unwrap_or_default()
        } else {
            Default::default()
        };
        let cue = clip.cue().and_then(|frame| {
            let rate = asset?.sample_rate();
            let start = clip.source_offset()?.0;
            let end = start + clip.source_length()?.0;
            let tick = |n| {
                studio_domain::audio_source_time(
                    n,
                    rate,
                    document.tempo_milli_bpm(),
                    clip.stretch_ppm(),
                )
                .ticks()
            };
            let time = if clip.reverse() {
                tick(end as i64) - tick(frame.0 as i64 + 1)
            } else {
                tick(frame.0 as i64) - tick(start as i64)
            };
            // The grid keeps its signed origin even when a split or trim
            // hides the cue. Sync requires a downbeat within the source slice.
            let local = local_downbeat(
                frame.0,
                start..end,
                rate,
                clip.source_bpm_milli(),
                document.time_signature(),
            );
            Some((beats(time), local.map(|f| f as f64 / f64::from(rate))))
        });
        let mut value = json!({
            "pitchCents":clip.pitch_cents(),"stretchPpm":clip.stretch_ppm(),"sourceBpm":clip.source_bpm_milli().map(|b|f64::from(b)/1000.),
            "cueBeat":cue.map(|c|c.0),"cueSeconds":cue.and_then(|c|c.1),"powerIn":clip.power_in(),"powerOut":clip.power_out(),
            "extendLeft":beats(extend_left.ticks()),"extendRight":beats(extend_right.ticks()),
            "id":id.get().to_string(),"trackId":track.id().get().to_string(),"trackIndex":location.track,
            "displayName":clip.name().unwrap_or_else(||pattern.map(|p|p.name()).unwrap_or(track.name())),"clipName":clip.name(),
            "kind":match clip.content(){ClipContent::Audio {..}|ClipContent::CompAudio {..}=>"Audio",ClipContent::Notes {..}=>"Notes"},
            "compPreview":comp_preview,"sourceKind":if clip.take_set().is_some(){"CompAudio"}else{if clip.asset().is_some(){"Audio"}else{"Notes"}},"takeSet":clip.take_set().map(|id|id.get().to_string()),
            "device":track.device().map(|id|id.get().to_string()).unwrap_or_default(),"deviceKind":device.map(|d|device_kind(d.kind())).unwrap_or(""),
            "context":scope,"sceneId":scene,"slotId":slot,"start":start,"length":beats(clip.length().ticks()),"fadeIn":beats(clip.fade_in().ticks()),"fadeOut":beats(clip.fade_out().ticks()),"gain":clip.gain(),"reverse":clip.reverse(),"canCut":clip.source_length().is_some() && !(clip.reverse() && clip.take_set().is_some()),
            "linkedCount":pattern.and_then(|p|self.index.pattern_instances.get(&p.id())).map_or(0,Vec::len),
            "asset":asset.map(|a|a.relative_path()).unwrap_or(""),"pattern":pattern.map(|p|p.id().get().to_string()),"patternName":pattern.map(|p|p.name()).unwrap_or(""),"noteCount":pattern.map(|p|p.notes().len()).unwrap_or(0),"waveform":waveform,"notePreview":preview,
        });
        if let Some(source) = asset {
            value["clipFrames"] = json!(clip.source_length().map(|f| f.0));
            value["waveOffset"] = json!(clip.source_offset().map(|f| f.0));
            value["waveChannels"] = json!(source.channels());
            value["waveRate"] = json!(source.sample_rate());
        }
        self.summaries.insert(id, value.clone());
        value
    }
    // summary() has already indexed this asset for the current media generation.
    // Keep fine peaks only in the single selected JSON, never in the clip cache.
    fn detail_waveform(
        &self,
        document: &ProjectDocument,
        clip: &studio_domain::ClipInstance,
    ) -> Option<Value> {
        let &asset_index = self.index.assets.get(&clip.asset()?)?;
        let asset = &document.assets()[asset_index];
        let index = self.peaks.get(asset.hash())?.as_ref()?;
        Some(json!(index.detail_waveform(
            asset.frames().0,
            clip.source_offset()?.0,
            clip.source_length()?.0,
            clip.reverse(),
        )))
    }
    fn comp_detail(
        &mut self,
        document: &ProjectDocument,
        clip: &studio_domain::ClipInstance,
        peaks: &SourcePeaks,
    ) -> Value {
        let Some(id) = clip.take_set() else {
            return Value::Null;
        };
        let Some(t) = document.take_set(id) else {
            return Value::Null;
        };
        let linked: Vec<_> = document
            .clips()
            .iter()
            .filter(|c| c.take_set() == Some(id))
            .map(|c| c.id().get().to_string())
            .collect();
        let lanes:Vec<_>=t.lanes().iter().map(|l| {
            let a=document.asset(l.asset());
            let waveform=a.and_then(|a|{
                let index=self.peaks.entry(a.hash().into()).or_insert_with(||peaks.get(a.hash()).and_then(|p|PeakIndex::new(p)));
                index.as_ref().map(|index|index.waveform(a.frames().0,l.source_offset().0,l.source_length().0,false))
            }).unwrap_or_default();
            json!({"id":l.id().get().to_string(),"name":l.name(),"asset":l.asset().get().to_string(),"path":a.map(|a|a.relative_path()).unwrap_or("référence absente"),"sourceOffset":l.source_offset().0.to_string(),"sourceLength":l.source_length().0.to_string(),"destinationStart":l.destination_start().0.to_string(),"waveform":waveform})
        }).collect();
        let regions:Vec<_>=t.regions().iter().map(|r|{
            let fade=clip.comp_crossfades().iter().find(|x|x.right_region()==r.id());
            json!({"id":r.id().get().to_string(),"start":r.start().0.to_string(),"length":r.length().0.to_string(),"lane":r.lane().map(|l|l.get().to_string()).unwrap_or_default(),"crossfade":fade.map(|f|f.frames().0).unwrap_or(0).to_string()})
        }).collect();
        json!({"id":id.get().to_string(),"sampleRate":t.sample_rate(),"length":t.length().0.to_string(),"lanes":lanes,"regions":regions,"linkedClips":linked})
    }
    fn sample(&self, document: &ProjectDocument, program: &SamplerProgram) -> Value {
        let params = program.params();
        let asset = self
            .index
            .assets
            .get(&program.asset())
            .map(|&i| &document.assets()[i]);
        json!({"asset":program.asset().get().to_string(),"path":asset.map(|a|a.relative_path()).unwrap_or("absente"),"params":params,
            "text":{"attack_ms":params.attack_ms.to_string(),"release_ms":params.release_ms.to_string(),"gain":params.gain.to_string(),"pan":params.pan.to_string()}})
    }
}
/// Project-level fader indicators must refer to the fader alone. Clip and
/// insert owners keep their stable identities, including after a reorder.
fn automation_lanes(
    document: &ProjectDocument,
    track: studio_domain::TrackId,
) -> (Vec<Value>, Vec<Value>) {
    let (mut faders, mut local) = (Vec::new(), Vec::new());
    for lane in document
        .automation()
        .iter()
        .filter(|l| l.address().track() == track)
    {
        let address = lane.address();
        let limit = address
            .clip()
            .and_then(|id| document.clip(id))
            .map(|c| c.length());
        let points = lane.points().iter().filter(|p| {
            p.position().ticks()>=0 && limit.is_none_or(|end|p.position()<=end)
        }).map(|p|{
            let at=beats(p.position().ticks());
            json!({"id":p.id().get().to_string(),"position":at,"positionText":at.to_string(),"value":p.value(),"valueText":p.value().to_string()})
        }).collect::<Vec<_>>();
        let mut row = json!({"id":lane.id().get().to_string(),"enabled":lane.enabled(),"interpolation":lane.interpolation(),
            "hidden":lane.points().len()-points.len(),"points":points});
        match address {
            ParameterAddress::TrackControl { parameter, .. } => {
                row["parameter"] = json!(parameter);
                faders.push(row);
            }
            ParameterAddress::ClipControl {
                clip, parameter, ..
            } => {
                row["clip"] = json!(clip.get().to_string());
                row["parameter"] = json!(parameter);
                local.push(row);
            }
            ParameterAddress::EffectControl {
                device, parameter, ..
            } => {
                row["device"] = json!(device.get().to_string());
                row["parameter"] = json!(parameter);
                local.push(row);
            }
        }
    }
    (faders, local)
}

impl Presenter for CanonicalPresenter {
    fn project(
        &mut self,
        snapshot: &ProjectSnapshot,
        peaks: &SourcePeaks,
        context: &PresentationContext<'_>,
    ) -> &str {
        let key = DocumentKey::new(snapshot, context);
        if self
            .project_key
            .as_ref()
            .is_some_and(|cached| cached.matches(key, context))
        {
            return &self.project_json;
        }
        self.ensure_index(snapshot, context);
        let d = &snapshot.document;
        let gates = d.audible_connections();
        let mut tracks = Vec::with_capacity(d.tracks().len());
        for (i, track) in d.tracks().iter().enumerate() {
            let mut clips = Vec::with_capacity(self.index.lanes[i].len());
            for j in 0..self.index.lanes[i].len() {
                let id = self.index.lanes[i][j];
                clips.push(self.summary(d, peaks, id));
            }
            let effects: Vec<_> = track
                .effects()
                .iter()
                .filter_map(|id| match d.device(*id)?.kind() {
                    DeviceKind::Effect { program, bypassed } => {
                        let text=match program {
                            studio_realtime_contracts::EffectProgram::LowPass{cutoff_hz}=>json!({"first":cutoff_hz.to_string(),"second":"0","third":"0"}),
                            studio_realtime_contracts::EffectProgram::Drive{amount,mix}=>json!({"first":amount.to_string(),"second":"0","third":mix.to_string()}),
                            studio_realtime_contracts::EffectProgram::Delay{time_ms,feedback,mix}=>json!({"first":time_ms.to_string(),"second":feedback.to_string(),"third":mix.to_string()}),
                            studio_realtime_contracts::EffectProgram::MultiEq{bands}=>bands[0].map_or_else(
                                || json!({"first":"1000","second":"1","third":"0"}),
                                |b| json!({"first":b.frequency_hz.to_string(),"second":b.q.to_string(),"third":b.gain_db.to_string()})),
                            studio_realtime_contracts::EffectProgram::ParametricEq{frequency_hz,q,gain_db}=>json!({"first":frequency_hz.to_string(),"second":q.to_string(),"third":gain_db.to_string()}),
                            studio_realtime_contracts::EffectProgram::Compressor{threshold_db,ratio,makeup_db,attack_ms,release_ms,lookahead_ms,mix}=>json!({"first":threshold_db.to_string(),"second":ratio.to_string(),"third":makeup_db.to_string(),"attack":attack_ms.to_string(),"release":release_ms.to_string(),"lookahead":lookahead_ms.to_string(),"mix":mix.to_string()}),
                            studio_realtime_contracts::EffectProgram::Chorus{rate_hz,depth,mix,..}|studio_realtime_contracts::EffectProgram::Phaser{rate_hz,depth,mix,..}=>json!({"first":rate_hz.to_string(),"second":depth.to_string(),"third":mix.to_string()}),
                            studio_realtime_contracts::EffectProgram::PingPong{time_ms,feedback,mix,..}=>json!({"first":time_ms.to_string(),"second":feedback.to_string(),"third":mix.to_string()}),
                            studio_realtime_contracts::EffectProgram::Reverb2(p)=>json!({"first":p.decay_s.to_string(),"second":p.room_size.to_string(),"third":p.mix.to_string()}),
                            studio_realtime_contracts::EffectProgram::Reverb{room_size,damping,mix}|studio_realtime_contracts::EffectProgram::Space{room_size,damping,mix,..}=>json!({"first":room_size.to_string(),"second":damping.to_string(),"third":mix.to_string()}),
                        };
                        let sidechain=d.routing().sidechains().iter().find(|c| c.destination()==PortId::SidechainInput(*id));
                        let source=sidechain.and_then(|c| match c.source() {PortId::TrackOutput(t)=>Some(t.get().to_string()),_=>None}).unwrap_or_default();
                        let control=program.automation_parameter();
                        let (min,max)=control.range();
                        Some(json!({"control":{"parameter":control,"min":min,"max":max,"base":program.automation_value()},"id":id.get().to_string(),"program":program,"programText":text,"bypassed":bypassed,"lookaheadMs":match program { studio_realtime_contracts::EffectProgram::Compressor{lookahead_ms,..}=>*lookahead_ms,_=>0.0},"sidechain":{"source":source,"gain":sidechain.map(|c|c.gain()).unwrap_or(1.0),"gainText":sidechain.map(|c|c.gain()).unwrap_or(1.0).to_string(),"tap":sidechain.map(|c|c.tap()).unwrap_or(studio_domain::SendTap::PreFader)}}))
                    },
                    _ => None,
                })
                .collect();
            let outgoing: Vec<_> = d
                .routing()
                .connections()
                .iter()
                .filter(|c| c.source() == PortId::TrackOutput(track.id()))
                .collect();
            let family_mute = d.effective_track_mute(track.id());
            let direct_output = !family_mute
                && outgoing.iter().any(|c| {
                    matches!(c.id(), ConnectionId::Main(_))
                        && c.destination() == PortId::MasterInput
                        && gates.contains(&c.id())
                });
            let effective_mute = family_mute || !outgoing.iter().any(|c| gates.contains(&c.id()));
            let output = outgoing
                .iter()
                .find(|c| matches!(c.id(), ConnectionId::Main(_)))
                .and_then(|c| match c.destination() {
                    PortId::BusInput(id) => Some(id.get().to_string()),
                    _ => None,
                })
                .unwrap_or_default();
            let sends: Vec<_> = outgoing.iter().filter_map(|c| {
                let (ConnectionId::Send(id), PortId::BusInput(bus))=(c.id(),c.destination()) else{return None;};
                Some(json!({"id":id.to_string(),"destination":bus.get().to_string(),"name":d.track(bus).map(|t|t.name()).unwrap_or("absent"),"gain":c.gain(),"gainText":c.gain().to_string(),"tap":c.tap(),"enabled":gates.contains(&c.id())&&!family_mute}))
            }).collect();
            let mut slots = Vec::new();
            for scene in d.scenes() {
                if let Some(slot) = d.slot_at(track.id(), scene.id()) {
                    let content = slot.clip().map(|id| self.summary(d, peaks, id));
                    slots.push(json!({"id":slot.id().get().to_string(),"sceneId":scene.id().get().to_string(),"trackId":track.id().get().to_string(),"kind":if content.is_some(){"Clip"}else{"Stop"},"clip":content}));
                }
            }
            let (automation, local_automation) = automation_lanes(d, track.id());
            let automation_summary = automation
                .iter()
                .filter(|l| l["enabled"] == true)
                .map(|l| {
                    if l["parameter"] == "Gain" {
                        "volume"
                    } else {
                        "panoramique"
                    }
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let regions: Vec<_> = d
                .performance_regions()
                .iter()
                .filter(|r| r.track() == track.id())
                .map(|r| {
                    json!({
                        "id":r.id().get().to_string(), "start":beats(r.start().ticks()),
                        "end":beats(r.end().ticks()), "phase":beats(r.phase().ticks()),
                        "clip":r.clip().map(|id|id.get().to_string()), "enabled":r.enabled()
                    })
                })
                .collect();
            tracks.push(json!({"regions":regions,"frozen":d.frozen_track(track.id()).is_some(),"automationSummary":automation_summary,"automation":automation,"localAutomation":local_automation,"launcherSlots":slots,"id":track.id().get().to_string(),"name":track.name(),"kind":format!("{:?}",track.kind()),"device":track.device().map(|id|id.get().to_string()),"gain":track.gain(),"pan":track.pan(),"gainText":track.gain().to_string(),"panText":track.pan().to_string(),"muted":track.muted(),"solo":track.solo(),"effectiveMute":effective_mute,"directOutput":direct_output,"familyMute":family_mute,"groupParent":d.track_group_parent(track.id()).map(|id|id.get().to_string()).unwrap_or_default(),"groupDepth":d.track_group_depth(track.id()),"groupMembers":d.track_group_descendants(track.id()).iter().map(|id|id.get().to_string()).collect::<Vec<_>>(),"effects":effects,"color":track.color(),"clips":clips,"output":output,"sends":sends,"soundPath":crate::sound_path(d,track.id()),"lookaheadMs":effects.iter().filter_map(|e|e["lookaheadMs"].as_f64()).sum::<f64>(),"processorLatency":null,"compensationLatency":null}));
        }
        let mut clip_list = Vec::with_capacity(self.index.ordered.len());
        for i in 0..self.index.ordered.len() {
            let id = self.index.ordered[i];
            let track = self.index.clips[&id].track;
            let summary = self.summary(d, peaks, id);
            clip_list.push(json!({"id":summary["id"],"trackId":summary["trackId"],"trackIndex":summary["trackIndex"],"trackName":d.tracks()[track].name(),"displayName":summary["displayName"],"clipName":summary["clipName"],"kind":summary["kind"],"context":summary["context"],"sceneId":summary["sceneId"],"slotId":summary["slotId"],"start":summary["start"],"length":summary["length"],"noteCount":summary["noteCount"],"linkedCount":summary["linkedCount"]}));
        }
        let scenes: Vec<_> = d.scenes().iter().map(|scene| json!({"id":scene.id().get().to_string(),"name":scene.name(),"quantization":scene.quantization()})).collect();
        let markers:Vec<_>=d.markers().iter().map(|m|json!({"id":m.id().get().to_string(),"name":m.name(),"position":beats(m.position().ticks())})).collect();
        self.project_json=json!({"markers":markers,"scenes":scenes,"session":context.generation.to_string(),"revision":snapshot.revision.0.to_string(),"name":d.name(),"dir":context.project_dir,"tempo":d.tempo_milli_bpm() as f64/1000.0,"signature":format!("{}/{}",d.time_signature().0,d.time_signature().1),"end":beats(self.index.end),"canUndo":context.can_undo,"canRedo":context.can_redo,"commands":context.commands,"tracks":tracks,"trackCapacity":studio_realtime_contracts::MAX_TRACKS,"clipList":clip_list}).to_string();
        self.project_key = Some(ProjectKey::new(key, context));
        self.stats.project_builds = self.stats.project_builds.saturating_add(1);
        &self.project_json
    }
    fn selected(
        &mut self,
        snapshot: &ProjectSnapshot,
        clip: Option<ClipId>,
        peaks: &SourcePeaks,
        context: &PresentationContext<'_>,
    ) -> &str {
        let key = SelectedKey {
            document: DocumentKey::new(snapshot, context),
            media: context.media_generation,
            clip,
        };
        if self.selected_key == Some(key) {
            return &self.selected_json;
        }
        self.ensure_index(snapshot, context);
        let d = &snapshot.document;
        let detail=clip.and_then(|id|self.index.clips.get(&id).copied().map(|location|(id,location))).map(|(id,location)|{
            let mut detail=self.summary(d,peaks,id);
            let clip=&d.clips()[location.clip];let track=&d.tracks()[location.track];
            if !matches!(clip.content(), ClipContent::Notes { .. }) {
                detail["clipFrames"] = json!(clip.source_length().map(|x| x.0));
                if !self.windowed_audio {
                    detail["detailWaveform"] = self.detail_waveform(d, clip)
                        .unwrap_or_else(|| detail["waveform"].clone());
                }
            }
            let pattern=match clip.content(){ClipContent::Notes {pattern,..}=>self.index.patterns.get(pattern).map(|&i|&d.patterns()[i]),_=>None};
            let device=track.device().and_then(|id|self.index.devices.get(&id)).map(|&i|&d.devices()[i]);
            let synth=device.and_then(|device|match device.kind(){DeviceKind::SubtractiveSynth(p)=>Some(p),_=>None});
            let (sample,pads)=match device.map(|d|d.kind()){
                Some(DeviceKind::Sampler(p))=>(self.sample(d,p),Vec::new()),
                Some(DeviceKind::DrumRack(pads))=>(Value::Null,pads.iter().map(|p|json!({"id":p.id().get().to_string(),"note":p.note(),"name":p.name(),"sample":self.sample(d,p.program())})).collect()),
                _=>(Value::Null,Vec::new()),
            };
            detail["session"]=json!(context.generation.to_string());detail["revision"]=json!(snapshot.revision.0.to_string());
            detail["notes"]=json!(pattern.map(|p|p.notes().iter().map(|n|json!({"id":n.id().get().to_string(),"key":n.key(),"velocity":n.velocity(),"start":beats(n.start().ticks()),"length":beats(n.length().ticks())})).collect::<Vec<_>>()).unwrap_or_default());
            // Keep the entire CC stream off the arrangement and linked summaries.
            if let Some(p) = pattern {
                detail["channel"]=json!(p.channel()+1);
                detail["patternLength"]=json!(beats(p.length().ticks()));
                detail["controllers"]=json!(p.controllers().iter().map(|event|json!({
                    "id":event.id().get().to_string(),
                    "position":beats(event.position().ticks()),
                    "channel":event.channel()+1,
                    "controller":event.controller(),
                    "value":event.value()
                })).collect::<Vec<_>>());
            }
            detail["displayName"]=json!(clip.name().unwrap_or_else(||pattern.map(|p|p.name()).unwrap_or(track.name())));
            detail["clipName"]=json!(clip.name());
            detail["linkedClips"]=json!(pattern.and_then(|p|self.index.pattern_instances.get(&p.id())).map(|ids|ids.iter().map(|id|id.get().to_string()).collect::<Vec<_>>()).unwrap_or_default());
            detail["sourceMetadata"]=clip.asset().and_then(|id|d.asset(id)).map(|a|json!({"sampleRate":a.sample_rate(),"channels":a.channels(),"frames":a.frames().0.to_string(),"durationSeconds":a.frames().0 as f64/f64::from(a.sample_rate())})).unwrap_or(Value::Null);
            detail["synth"]=json!(synth);
            detail["synthText"]=json!(synth.map(|p|json!({"attack_ms":p.attack_ms.to_string(),"decay_ms":p.decay_ms.to_string(),"sustain":p.sustain.to_string(),"release_ms":p.release_ms.to_string(),"cutoff_hz":p.cutoff_hz.to_string(),"gain":p.gain.to_string()})));
            detail["sample"]=sample;detail["pads"]=json!(pads);detail["comp"]=self.comp_detail(d,clip,peaks);detail
        }).unwrap_or(Value::Null);
        self.selected_json = detail.to_string();
        self.selected_key = Some(key);
        self.stats.selected_builds = self.stats.selected_builds.saturating_add(1);
        &self.selected_json
    }
    fn stats(&self) -> ProjectionStats {
        self.stats
    }
}
fn beats(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_BEAT as f64
}
fn local_downbeat(
    cue: u64,
    window: std::ops::Range<u64>,
    rate: u32,
    bpm_milli: Option<u32>,
    (numerator, denominator): (u8, u8),
) -> Option<u64> {
    if window.contains(&cue) {
        return Some(cue - window.start);
    }
    // Measure length is a rational number of source frames. Translate by a
    // whole number of measures in either direction, rounding only once. The
    // half-frame bias before modulo admits a cue rounding to the first frame.
    let bar = i128::from(rate) * 60_000 * 4 * i128::from(numerator);
    let scale = i128::from(bpm_milli?) * i128::from(denominator);
    let offset = i128::from(cue) - i128::from(window.start);
    let frame = ((offset * scale + scale / 2).rem_euclid(bar) / scale) as u64;
    (frame < window.end - window.start).then_some(frame)
}
fn device_kind(kind: &DeviceKind) -> &'static str {
    match kind {
        DeviceKind::SubtractiveSynth(_) => "SubtractiveSynth",
        DeviceKind::Sampler(_) => "Sampler",
        DeviceKind::DrumRack(_) => "DrumRack",
        DeviceKind::Effect { .. } => "Effect",
    }
}

#[cfg(test)]
mod automation_tests {
    use super::*;
    use studio_domain::{
        AutomationInterpolation, AutomationPointInput, MediaAsset, TrackControlParameter,
    };
    use studio_realtime_contracts::{BeatTime, EffectProgram, SourceFrame};

    #[test]
    fn local_automation_does_not_replace_the_fader_and_trimmed_points_stay_hidden() {
        let mut document = ProjectDocument::new("Projection");
        let hash = "a".repeat(64);
        let asset = MediaAsset::new(
            AssetId::new(23),
            hash.clone(),
            format!("media/{hash}.wav"),
            48000,
            2,
            SourceFrame(96000),
        )
        .unwrap();
        let clip = document
            .import_audio(asset, "A".into(), BeatTime::ZERO)
            .unwrap();
        let track = document.placement(clip).unwrap().track();
        let program = EffectProgram::LowPass { cutoff_hz: 400.0 };
        let device = document.add_effect(track, program).unwrap();
        for (address, value) in [
            (
                ParameterAddress::TrackControl {
                    track,
                    parameter: TrackControlParameter::Gain,
                },
                0.25,
            ),
            (
                ParameterAddress::ClipControl {
                    track,
                    clip,
                    parameter: TrackControlParameter::Gain,
                },
                0.5,
            ),
            (
                ParameterAddress::EffectControl {
                    track,
                    device,
                    parameter: program.automation_parameter(),
                },
                500.0,
            ),
        ] {
            document
                .set_automation(
                    address,
                    true,
                    AutomationInterpolation::Linear,
                    [0, 3]
                        .map(|beat| AutomationPointInput {
                            id: None,
                            position: BeatTime::from_ticks(beat * TICKS_PER_BEAT),
                            value,
                        })
                        .to_vec(),
                )
                .unwrap();
        }
        document
            .split_clip(clip, BeatTime::from_ticks(TICKS_PER_BEAT))
            .unwrap();
        let (faders, local) = automation_lanes(&document, track);
        assert_eq!(faders.len(), 1);
        assert_eq!(faders[0]["points"][0]["value"], 0.25);
        assert_eq!(local.len(), 3);
        let clip_id = clip.get().to_string();
        let device_id = device.get().to_string();
        let left = local.iter().find(|l| l["clip"] == clip_id).unwrap();
        assert_eq!(left["hidden"], 1);
        assert_eq!(left["points"].as_array().unwrap().len(), 1);
        assert_eq!(left["points"][0]["value"], 0.5);
        let insert = local.iter().find(|l| l["device"] == device_id).unwrap();
        assert_eq!(insert["parameter"], "CutoffHz");
        assert_eq!(insert["points"][0]["value"], 500.);
    }
}

#[cfg(test)]
mod controller_projection {
    use super::*;
    use studio_domain::ControllerInput;
    use studio_realtime_contracts::{BeatTime, ProjectRevision};

    #[test]
    fn only_selected_detail_carries_ordered_shared_controllers_and_display_channels() {
        let mut d = ProjectDocument::new("CC partagés");
        let length = BeatTime::from_ticks(4 * TICKS_PER_BEAT);
        let id = d
            .create_instrument_clip(
                "Instrument".into(),
                BeatTime::ZERO,
                length,
                Default::default(),
            )
            .unwrap();
        let other = d.duplicate_clip_linked(id, length).unwrap();
        let mut ids = Vec::new();
        for value in [127, 0] {
            ids.push(
                d.set_controller(
                    id,
                    None,
                    ControllerInput {
                        channel: 15,
                        controller: 64,
                        value,
                        position: length,
                    },
                )
                .unwrap(),
            );
        }
        let context = PresentationContext {
            generation: u64::MAX,
            project_dir: "",
            can_undo: false,
            can_redo: false,
            commands: &Value::Null,
            media_generation: 0,
        };
        let snapshot = ProjectSnapshot {
            document: d,
            revision: ProjectRevision(15),
        };
        let mut presenter = CanonicalPresenter::default();
        let peaks = SourcePeaks::new();
        assert!(
            !presenter
                .project(&snapshot, &peaks, &context)
                .contains("\"controllers\"")
        );
        for clip in [id, other] {
            let detail: Value =
                serde_json::from_str(presenter.selected(&snapshot, Some(clip), &peaks, &context))
                    .unwrap();
            assert_eq!(detail["linkedCount"], 2);
            assert_eq!(detail["session"], u64::MAX.to_string());
            assert_eq!(detail["channel"], 1);
            assert_eq!(detail["patternLength"], 4.);
            assert_eq!(
                detail["controllers"],
                json!([
                    {"id":ids[0].get().to_string(),"position":4.0,"channel":16,"controller":64,"value":127},
                    {"id":ids[1].get().to_string(),"position":4.0,"channel":16,"controller":64,"value":0},
                ])
            );
        }
    }
}
