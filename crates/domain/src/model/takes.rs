//! Immutable-media takes and a sample-domain comp. Editing remains control-only.
use super::*;
pub const MAX_TAKE_SETS: usize = 256;
pub const MAX_TAKE_LANES: usize = 64;
pub const MAX_COMP_REGIONS: usize = 512;
pub const MAX_PROJECT_TAKE_LANES: usize = 2048;
pub const MAX_PROJECT_COMP_REGIONS: usize = 8192;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TakeSet {
    pub(super) id: TakeSetId,
    pub(super) sample_rate: u32,
    pub(super) length: SourceFrame,
    pub(super) lanes: Vec<TakeLane>,
    pub(super) regions: Vec<CompRegion>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TakeLane {
    pub(super) id: TakeLaneId,
    pub(super) name: String,
    pub(super) asset: AssetId,
    pub(super) source_offset: SourceFrame,
    pub(super) source_length: SourceFrame,
    pub(super) destination_start: SourceFrame,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompRegion {
    pub(super) id: CompRegionId,
    pub(super) start: SourceFrame,
    pub(super) length: SourceFrame,
    pub(super) lane: Option<TakeLaneId>,
}
/// Local to the clip instance. `frames` is the full centred window width;
/// the right region's start is the boundary, floor(width/2) is on the left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompCrossfade {
    pub(super) right_region: CompRegionId,
    pub(super) frames: SourceFrame,
}
impl TakeSet {
    pub fn id(&self) -> TakeSetId {
        self.id
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn length(&self) -> SourceFrame {
        self.length
    }
    pub fn lanes(&self) -> &[TakeLane] {
        &self.lanes
    }
    pub fn regions(&self) -> &[CompRegion] {
        &self.regions
    }
    pub fn lane(&self, id: TakeLaneId) -> Option<&TakeLane> {
        self.lanes.iter().find(|l| l.id == id)
    }
    pub fn region(&self, id: CompRegionId) -> Option<&CompRegion> {
        self.regions.iter().find(|r| r.id == id)
    }
    pub(super) fn validate(&self, d: &ProjectDocument) -> Result<(), DomainError> {
        if !(8000..=192000).contains(&self.sample_rate)
            || self.length.0 == 0
            || self.length.0 > u64::from(self.sample_rate) * 3600
            || self.lanes.is_empty()
            || self.lanes.len() > MAX_TAKE_LANES
            || self.regions.is_empty()
            || self.regions.len() > MAX_COMP_REGIONS
        {
            return Err(DomainError("Dimensions du jeu de prises invalides".into()));
        }
        for lane in &self.lanes {
            let a = d
                .asset(lane.asset)
                .ok_or_else(|| DomainError("Média de prise absent du manifeste".into()))?;
            if lane.name.trim().is_empty()
                || lane.name.len() > 512
                || lane.source_length.0 == 0
                || a.sample_rate() != self.sample_rate
                || lane
                    .source_offset
                    .0
                    .checked_add(lane.source_length.0)
                    .is_none_or(|end| end > a.frames().0)
                || lane
                    .destination_start
                    .0
                    .checked_add(lane.source_length.0)
                    .is_none_or(|end| end > self.length.0)
            {
                return Err(DomainError(
                    "Couverture ou fréquence de prise invalide".into(),
                ));
            }
        }
        let mut end = 0;
        for r in &self.regions {
            if r.start.0 != end || r.length.0 == 0 {
                return Err(DomainError(
                    "Le comp doit partitionner les frames sans chevauchement ni trou implicite"
                        .into(),
                ));
            }
            end = r
                .start
                .0
                .checked_add(r.length.0)
                .ok_or_else(|| DomainError("Région débordante".into()))?;
            self.validate_coverage(r.lane, r.start.0, end)?;
        }
        if end != self.length.0 {
            return Err(DomainError("Durée du comp incohérente".into()));
        }
        Ok(())
    }
    pub(super) fn validate_coverage(
        &self,
        lane: Option<TakeLaneId>,
        start: u64,
        end: u64,
    ) -> Result<(), DomainError> {
        if start >= end || end > self.length.0 {
            return Err(DomainError("Plage de comp invalide".into()));
        }
        if let Some(id) = lane {
            let l = self
                .lane(id)
                .ok_or_else(|| DomainError("Prise sélectionnée absente".into()))?;
            if start < l.destination_start.0
                || l.destination_start
                    .0
                    .checked_add(l.source_length.0)
                    .is_none_or(|limit| end > limit)
            {
                return Err(DomainError(
                    "La prise ne couvre pas cette région ou ses poignées de fondu".into(),
                ));
            }
        }
        Ok(())
    }
}
impl TakeLane {
    pub fn id(&self) -> TakeLaneId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn asset(&self) -> AssetId {
        self.asset
    }
    pub fn source_offset(&self) -> SourceFrame {
        self.source_offset
    }
    pub fn source_length(&self) -> SourceFrame {
        self.source_length
    }
    pub fn destination_start(&self) -> SourceFrame {
        self.destination_start
    }
}
impl CompRegion {
    pub fn id(&self) -> CompRegionId {
        self.id
    }
    pub fn start(&self) -> SourceFrame {
        self.start
    }
    pub fn length(&self) -> SourceFrame {
        self.length
    }
    pub fn lane(&self) -> Option<TakeLaneId> {
        self.lane
    }
}
impl CompCrossfade {
    pub fn right_region(&self) -> CompRegionId {
        self.right_region
    }
    pub fn frames(&self) -> SourceFrame {
        self.frames
    }
}
impl ProjectDocument {
    pub(super) fn validate_comp_clip(&self, clip: &ClipInstance) -> Result<(), DomainError> {
        let ClipContent::CompAudio {
            take_set,
            source_offset,
            source_length,
        } = clip.content
        else {
            return if clip.comp_crossfades.is_empty() {
                Ok(())
            } else {
                Err(DomainError(
                    "Fondus de comp sur un contenu incompatible".into(),
                ))
            };
        };
        let t = self
            .take_set(take_set)
            .ok_or_else(|| DomainError("Jeu de prises absent".into()))?;
        let end = source_offset
            .0
            .checked_add(source_length.0)
            .ok_or_else(|| DomainError("Frontière de comp débordante".into()))?;
        if source_length.0 == 0
            || end > t.length.0
            || clip.length.ticks()
                != BeatTime::from_frames(end as i64, t.sample_rate, self.tempo_milli_bpm).ticks()
                    - BeatTime::from_frames(
                        source_offset.0 as i64,
                        t.sample_rate,
                        self.tempo_milli_bpm,
                    )
                    .ticks()
        {
            return Err(DomainError(
                "Durée physique ou plage de comp incohérente".into(),
            ));
        }
        if clip.comp_crossfades.len() > t.regions.len().saturating_sub(1) {
            return Err(DomainError(
                "Trop de fondus pour les frontières de ce comp".into(),
            ));
        }
        let mut windows = Vec::with_capacity(clip.comp_crossfades.len());
        let mut seen = std::collections::HashSet::new();
        for x in &clip.comp_crossfades {
            let i = t
                .regions
                .iter()
                .position(|r| r.id == x.right_region)
                .ok_or_else(|| DomainError("Frontière de fondu absente".into()))?;
            if i == 0 || x.frames.0 < 2 || !seen.insert(x.right_region) {
                return Err(DomainError(
                    "Frontière de fondu invalide ou dupliquée".into(),
                ));
            }
            let right = &t.regions[i];
            let left = &t.regions[i - 1];
            let start = right
                .start
                .0
                .checked_sub(x.frames.0 / 2)
                .ok_or_else(|| DomainError("Fondu avant le comp".into()))?;
            let stop = start
                .checked_add(x.frames.0)
                .ok_or_else(|| DomainError("Fondu débordant".into()))?;
            if start < left.start.0 || stop > right.start.0 + right.length.0 {
                return Err(DomainError("Fondu au-delà des régions voisines".into()));
            }
            t.validate_coverage(left.lane, start, stop)?;
            t.validate_coverage(right.lane, start, stop)?;
            windows.push((start, stop));
        }
        windows.sort_unstable();
        if windows.windows(2).any(|w| w[0].1 > w[1].0) {
            return Err(DomainError("Fenêtres de fondus de comp superposées".into()));
        }
        Ok(())
    }
}
