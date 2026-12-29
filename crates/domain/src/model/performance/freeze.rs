//! A frozen stem replaces only the source and inserts. Track mix, sends and
//! track automation still run live. The original objects stay editable on thaw.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenTrack {
    track: TrackId,
    asset: AssetId,
}
impl FrozenTrack {
    pub fn track(&self) -> TrackId {
        self.track
    }
    pub fn asset(&self) -> AssetId {
        self.asset
    }
}

impl ProjectDocument {
    pub fn frozen_tracks(&self) -> &[FrozenTrack] {
        &self.frozen_tracks
    }
    pub fn frozen_track(&self, track: TrackId) -> Option<&FrozenTrack> {
        self.frozen_tracks.iter().find(|f| f.track == track)
    }

    /// Private playback instance. All original instances on this track are
    /// absent from the compiled plan, so reusing one ID cannot alias a source.
    pub fn frozen_source(&self, track: TrackId) -> Option<ClipInstance> {
        let a = self.asset(self.frozen_track(track)?.asset)?;
        let clip = self
            .placements
            .iter()
            .find(|p| p.track == track)
            .map(|p| p.clip)
            .or_else(|| {
                self.performance_regions.iter().find_map(|r| {
                    if r.track() == track && r.enabled() {
                        r.clip()
                    } else {
                        None
                    }
                })
            })?;
        let length = audio_source_time(
            a.frames.0 as i64,
            a.sample_rate,
            self.tempo_milli_bpm,
            NOMINAL_STRETCH_PPM,
        );
        Some(ClipInstance::new(
            clip,
            None,
            ClipContent::Audio {
                asset: a.id,
                source_offset: SourceFrame(0),
                source_length: a.frames,
            },
            length,
        ))
    }

    fn validate_freeze_source(&self, track: TrackId) -> Result<(), DomainError> {
        let source = self
            .track(track)
            .filter(|t| matches!(t.kind, TrackKind::Audio | TrackKind::Instrument))
            .ok_or_else(|| DomainError("Gel réservé aux pistes audio et instrument".into()))?;
        if self.routing.sidechains().iter().any(|c| {
            matches!(c.destination(), crate::PortId::SidechainInput(d) if source.effects.contains(&d))
        }) {
            return Err(DomainError("Désactiver le détecteur externe avant le gel".into()));
        }
        if !self.placements.iter().any(|p| p.track == track)
            && !self
                .performance_regions
                .iter()
                .any(|r| r.track == track && r.enabled && r.clip.is_some())
        {
            return Err(DomainError("Aucun contenu à geler sur cette piste".into()));
        }
        Ok(())
    }

    /// Check the source before rendering. The importer verifies the actual
    /// float WAV and its content hash outside this durable model.
    pub fn validate_freeze(&self, track: TrackId) -> Result<(), DomainError> {
        if self.frozen_track(track).is_some() {
            return Err(DomainError("Piste déjà gelée".into()));
        }
        self.validate_freeze_source(track)
    }

    fn matching_stem(&self, asset: &MediaAsset) -> Result<Option<AssetId>, DomainError> {
        if asset.channels != 2 {
            return Err(DomainError("Le gel exige un média stéréo".into()));
        }
        let mut existing = None;
        for a in self.assets.iter().filter(|a| a.hash == asset.hash) {
            if !Self::same_media_metadata(a, asset) {
                return Err(DomainError(
                    "Métadonnées du rendu de gel contradictoires".into(),
                ));
            }
            existing = Some(a.id);
        }
        Ok(existing)
    }

    pub fn freeze_track(&mut self, track: TrackId, asset: MediaAsset) -> Result<(), DomainError> {
        self.validate_freeze(track)?;
        asset.validate()?;
        self.edit_tracks(|next| {
            let asset = match next.matching_stem(&asset)? {
                Some(id) => id,
                None => {
                    next.reserve_ids(1)?;
                    let id = AssetId::new(next.next());
                    next.assets.push(asset.with_id(id));
                    id
                }
            };
            next.frozen_tracks.push(FrozenTrack { track, asset });
            Ok(())
        })
    }

    pub fn unfreeze_track(&mut self, track: TrackId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next
                .frozen_tracks
                .iter()
                .position(|f| f.track == track)
                .ok_or_else(|| DomainError("Cette piste n’est pas gelée".into()))?;
            next.frozen_tracks.remove(index);
            Ok(())
        })
    }

    pub(super) fn validate_frozen_tracks(&self) -> Result<(), DomainError> {
        if self.frozen_tracks.len() > self.tracks.len() {
            return Err(DomainError("Trop de pistes gelées".into()));
        }
        let mut frozen = HashSet::new();
        for f in &self.frozen_tracks {
            self.validate_freeze_source(f.track)?;
            if !frozen.insert(f.track) {
                return Err(DomainError("Piste gelée en double".into()));
            }
            let stem = self
                .asset(f.asset)
                .ok_or_else(|| DomainError("Média de gel absent".into()))?;
            self.matching_stem(stem)?;
        }
        Ok(())
    }

    /// Called on validated candidates, including edits that mutate a pattern
    /// indirectly through another linked instance. Undo/redo restore the whole
    /// matching snapshot and do not need to infer which commands touched it.
    pub fn validate_frozen_edits(&self, before: &Self) -> Result<(), DomainError> {
        for frozen in &before.frozen_tracks {
            if let Some(after) = self.frozen_track(frozen.track)
                && (frozen != after || !self.same_render_inputs(before, frozen.track))
            {
                return Err(DomainError(
                    "Dégeler la piste avant de modifier sa source ou ses effets".into(),
                ));
            }
        }
        Ok(())
    }

    fn same_render_inputs(&self, before: &Self, track: TrackId) -> bool {
        let (Some(a), Some(b)) = (self.track(track), before.track(track)) else {
            return false;
        };
        if self.tempo_milli_bpm != before.tempo_milli_bpm
            || a.kind != b.kind
            || a.device != b.device
            || a.effects != b.effects
            || a.device
                .iter()
                .chain(&a.effects)
                .any(|&id| self.device(id) != before.device(id))
        {
            return false;
        }
        let on_track = |p: &&ArrangementPlacement| p.track == track;
        let active = |r: &&PerformanceRegion| r.track == track && r.enabled;
        if !self
            .placements
            .iter()
            .filter(on_track)
            .eq(before.placements.iter().filter(on_track))
            || !self
                .performance_regions
                .iter()
                .filter(active)
                .eq(before.performance_regions.iter().filter(active))
        {
            return false;
        }
        let clips: HashSet<_> = self
            .placements
            .iter()
            .filter(on_track)
            .map(|p| p.clip)
            .chain(
                self.performance_regions
                    .iter()
                    .filter(active)
                    .filter_map(|r| r.clip),
            )
            .collect();
        let upstream = |lane: &&AutomationLane| match lane.address() {
            ParameterAddress::TrackControl { .. } => false,
            ParameterAddress::ClipControl { clip, .. } => clips.contains(&clip),
            ParameterAddress::EffectControl { track: owner, .. } => owner == track,
        };
        self.automation
            .iter()
            .filter(upstream)
            .eq(before.automation.iter().filter(upstream))
            && clips.iter().all(|&id| {
                let Some(clip) = self.clip(id) else {
                    return false;
                };
                Some(clip) == before.clip(id)
                    && self.pattern_for_clip(id) == before.pattern_for_clip(id)
                    && clip
                        .take_set()
                        .is_none_or(|set| self.take_set(set) == before.take_set(set))
            })
    }
}
