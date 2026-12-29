//! Durable scene takes. A region borrows its clip from a launcher cell, so
//! trimming or deleting the overlay never consumes the underlying arrangement.
use super::*;
use std::collections::HashMap;

mod freeze;
pub use freeze::FrozenTrack;

pub const MAX_PERFORMANCE_REGIONS: usize = 4096;

/// Half-open project interval [start, end). A null clip masks the track with
/// silence. Gaps between enabled regions return control to the arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceRegionInput {
    pub track: TrackId,
    pub start: BeatTime,
    pub end: BeatTime,
    #[serde(deserialize_with = "required_nullable")]
    pub clip: Option<ClipId>,
    /// Elapsed musical time in the launch at the left edge, before loop wrap.
    pub phase: BeatTime,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceRegion {
    id: PerformanceRegionId,
    track: TrackId,
    start: BeatTime,
    end: BeatTime,
    #[serde(deserialize_with = "required_nullable")]
    clip: Option<ClipId>,
    phase: BeatTime,
    enabled: bool,
}
impl PerformanceRegion {
    fn new(id: PerformanceRegionId, input: PerformanceRegionInput) -> Self {
        Self {
            id,
            track: input.track,
            start: input.start,
            end: input.end,
            clip: input.clip,
            phase: input.phase,
            enabled: input.enabled,
        }
    }
    pub fn id(&self) -> PerformanceRegionId {
        self.id
    }
    pub fn track(&self) -> TrackId {
        self.track
    }
    pub fn start(&self) -> BeatTime {
        self.start
    }
    pub fn end(&self) -> BeatTime {
        self.end
    }
    pub fn phase(&self) -> BeatTime {
        self.phase
    }
    pub fn clip(&self) -> Option<ClipId> {
        self.clip
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn input(&self) -> PerformanceRegionInput {
        PerformanceRegionInput {
            track: self.track,
            start: self.start,
            end: self.end,
            clip: self.clip,
            phase: self.phase,
            enabled: self.enabled,
        }
    }
}

impl ProjectDocument {
    pub fn performance_regions(&self) -> &[PerformanceRegion] {
        &self.performance_regions
    }

    /// Append the entire take or leave the document and its identifiers intact.
    pub fn commit_performance(
        &mut self,
        regions: Vec<PerformanceRegionInput>,
    ) -> Result<(), DomainError> {
        if regions.is_empty()
            || self.performance_regions.len().saturating_add(regions.len())
                > MAX_PERFORMANCE_REGIONS
        {
            return Err(DomainError(
                "Prise de scènes vide ou trop de régions".into(),
            ));
        }
        self.edit_tracks(|next| {
            next.reserve_ids(regions.len())?;
            for input in regions {
                let id = PerformanceRegionId::new(next.next());
                next.performance_regions
                    .push(PerformanceRegion::new(id, input));
            }
            Ok(())
        })
    }

    /// A duplicated track starts unfrozen and uses its own launcher instances.
    pub(super) fn copy_performance(
        &mut self,
        source: TrackId,
        target: TrackId,
    ) -> Result<(), DomainError> {
        let mut regions = Vec::new();
        for r in self
            .performance_regions
            .iter()
            .filter(|r| r.track == source)
        {
            let mut input = r.input();
            input.track = target;
            if let Some(clip) = input.clip {
                let Some(ClipContext::Launcher { scene, .. }) = self.clip_context(clip) else {
                    return Err(DomainError("Source de la prise absente".into()));
                };
                input.clip = Some(
                    self.slot_at(target, scene)
                        .and_then(LauncherSlot::clip)
                        .ok_or_else(|| DomainError("Copie du clip de la prise absente".into()))?,
                );
            }
            regions.push(input);
        }
        if regions.is_empty() {
            return Ok(());
        }
        self.commit_performance(regions)
    }

    /// A replacement keeps the original identity. None removes only this region.
    pub fn edit_performance(
        &mut self,
        id: PerformanceRegionId,
        region: Option<PerformanceRegionInput>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next
                .performance_regions
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| DomainError("Région de performance absente".into()))?;
            if let Some(input) = region {
                next.performance_regions[index] = PerformanceRegion::new(id, input);
            } else {
                next.performance_regions.remove(index);
            }
            Ok(())
        })
    }

    pub fn set_performance_enabled(&mut self, enabled: bool) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            if next.performance_regions.is_empty() {
                return Err(DomainError("Aucune prise de scènes".into()));
            }
            for region in &mut next.performance_regions {
                region.enabled = enabled;
            }
            Ok(())
        })
    }

    pub(super) fn validate_performance(&self) -> Result<(), DomainError> {
        self.validate_frozen_tracks()?;
        if self.performance_regions.is_empty() {
            return Ok(());
        }
        if self.performance_regions.len() > MAX_PERFORMANCE_REGIONS {
            return Err(DomainError("Trop de régions de performance".into()));
        }
        let owners: HashMap<_, _> = self
            .launcher_slots
            .iter()
            .filter_map(|s| Some((s.clip()?, s.track())))
            .collect();
        let limit = i64::from(self.tempo_milli_bpm) * 57_600;
        let mut intervals = Vec::with_capacity(self.performance_regions.len());
        for r in &self.performance_regions {
            if !matches!(
                self.track(r.track).map(Track::kind),
                Some(TrackKind::Audio | TrackKind::Instrument)
            ) {
                return Err(DomainError(
                    "Piste audio ou instrument de la prise absente".into(),
                ));
            }
            if r.start.ticks() < 0
                || r.end <= r.start
                || r.end.ticks() > limit
                || !(0..=limit).contains(&r.phase.ticks())
                || (r.clip.is_none() && r.phase != BeatTime::ZERO)
            {
                return Err(DomainError(
                    "Intervalle ou phase de performance invalide".into(),
                ));
            }
            if r.clip
                .is_some_and(|clip| owners.get(&clip) != Some(&r.track))
            {
                return Err(DomainError(
                    "La prise exige son clip de lanceur sur la même piste".into(),
                ));
            }
            intervals.push((r.track.get(), r.start.ticks(), r.end.ticks()));
        }
        // Disabled regions retain their interval so reactivation stays unambiguous.
        intervals.sort_unstable();
        if intervals
            .windows(2)
            .any(|p| p[0].0 == p[1].0 && p[0].2 > p[1].1)
        {
            return Err(DomainError(
                "Chevauchement de régions sur une même piste".into(),
            ));
        }
        Ok(())
    }
}
