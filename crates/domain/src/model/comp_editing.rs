//! Control-thread take selection. Every edit validates all linked instances.
use super::*;
use std::collections::HashMap;

impl ProjectDocument {
    /// Turn an audio clip into a comp without changing the source/resampling origin.
    pub fn create_take_set(&mut self, clip: ClipId) -> Result<TakeSetId, DomainError> {
        self.edit_tracks(|next| {
            let original = next
                .clip(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            let ClipContent::Audio {
                asset,
                source_offset,
                source_length,
            } = original.content
            else {
                return Err(DomainError(
                    "Créer des prises exige un clip audio simple".into(),
                ));
            };
            if original.pitch_cents != 0 {
                return Err(DomainError(
                    "Réinitialiser la transposition avant de créer des prises".into(),
                ));
            }
            if original.has_audio_timing() {
                return Err(DomainError(
                    "Réinitialiser l’étirement, le tempo source et le premier temps avant de créer des prises".into(),
                ));
            }
            if next.take_sets.len() >= MAX_TAKE_SETS {
                return Err(DomainError("Limite de 256 jeux de prises atteinte".into()));
            }
            let media = next
                .asset(asset)
                .ok_or_else(|| DomainError("Média absent".into()))?;
            let sample_rate = media.sample_rate;
            let length = media.frames;
            next.reserve_ids(3)?;
            let id = TakeSetId::new(next.next());
            let lane = TakeLaneId::new(next.next());
            let region = CompRegionId::new(next.next());
            next.take_sets.push(TakeSet {
                id,
                sample_rate,
                length,
                lanes: vec![TakeLane {
                    id: lane,
                    name: "Prise originale".into(),
                    asset,
                    source_offset: SourceFrame(0),
                    source_length: length,
                    destination_start: SourceFrame(0),
                }],
                regions: vec![CompRegion {
                    id: region,
                    start: SourceFrame(0),
                    length,
                    lane: Some(lane),
                }],
            });
            next.clips
                .iter_mut()
                .find(|c| c.id == clip)
                .unwrap()
                .content = ClipContent::CompAudio {
                take_set: id,
                source_offset,
                source_length,
            };
            Ok(id)
        })
    }

    /// The descriptor refers to an already-published immutable media dependency.
    pub fn add_take_lane(
        &mut self,
        take_set: TakeSetId,
        asset: MediaAsset,
        name: String,
        source_offset: SourceFrame,
        source_length: SourceFrame,
        destination_start: SourceFrame,
    ) -> Result<TakeLaneId, DomainError> {
        asset.validate()?;
        self.edit_tracks(|next| {
            let set = next
                .take_set(take_set)
                .ok_or_else(|| DomainError("Jeu de prises absent".into()))?;
            if set.lanes.len() >= MAX_TAKE_LANES {
                return Err(DomainError("Limite de 64 prises par jeu atteinte".into()));
            }
            if name.trim().is_empty()
                || name.len() > 512
                || source_length.0 == 0
                || asset.sample_rate != set.sample_rate
                || source_offset
                    .0
                    .checked_add(source_length.0)
                    .is_none_or(|end| end > asset.frames.0)
                || destination_start
                    .0
                    .checked_add(source_length.0)
                    .is_none_or(|end| end > set.length.0)
            {
                return Err(DomainError(
                    "Nom, couverture ou fréquence de prise invalide".into(),
                ));
            }
            if next
                .assets
                .iter()
                .any(|a| a.hash == asset.hash && !Self::same_media_metadata(a, &asset))
            {
                return Err(DomainError(
                    "Même empreinte média, métadonnées contradictoires".into(),
                ));
            }
            let asset_id = if let Some(known) = next.assets.iter().find(|a| a.hash == asset.hash) {
                known.id
            } else {
                if next.assets.len() >= MAX_CLIPS {
                    return Err(DomainError("Limite de médias atteinte".into()));
                }
                next.reserve_ids(2)?;
                let id = AssetId::new(next.next());
                next.assets.push(asset.with_id(id));
                id
            };
            next.reserve_ids(1)?;
            let id = TakeLaneId::new(next.next());
            next.take_sets
                .iter_mut()
                .find(|t| t.id == take_set)
                .unwrap()
                .lanes
                .push(TakeLane {
                    id,
                    name,
                    asset: asset_id,
                    source_offset,
                    source_length,
                    destination_start,
                });
            Ok(id)
        })
    }

    /// `at` is absolute in the TakeSet, strictly inside the chosen region.
    pub fn split_comp_region(
        &mut self,
        take_set: TakeSetId,
        region: CompRegionId,
        at: SourceFrame,
    ) -> Result<CompRegionId, DomainError> {
        self.edit_tracks(|next| {
            let set = next
                .take_set(take_set)
                .ok_or_else(|| DomainError("Jeu de prises absent".into()))?;
            if set.regions.len() >= MAX_COMP_REGIONS {
                return Err(DomainError(
                    "Limite de 512 régions par comp atteinte".into(),
                ));
            }
            let original = set
                .region(region)
                .ok_or_else(|| DomainError("Région de comp absente".into()))?
                .clone();
            let end = original
                .start
                .0
                .checked_add(original.length.0)
                .ok_or_else(|| DomainError("Région débordante".into()))?;
            if at.0 <= original.start.0 || at.0 >= end {
                return Err(DomainError(
                    "Découpe strictement intérieure à la région requise".into(),
                ));
            }
            next.reserve_ids(1)?;
            let id = CompRegionId::new(next.next());
            let set = next
                .take_sets
                .iter_mut()
                .find(|t| t.id == take_set)
                .unwrap();
            let index = set.regions.iter().position(|r| r.id == region).unwrap();
            set.regions[index].length = SourceFrame(at.0 - original.start.0);
            set.regions.insert(
                index + 1,
                CompRegion {
                    id,
                    start: at,
                    length: SourceFrame(end - at.0),
                    lane: original.lane,
                },
            );
            Ok(id)
        })
    }

    pub fn select_comp_region(
        &mut self,
        take_set: TakeSetId,
        region: CompRegionId,
        lane: Option<TakeLaneId>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let set = next
                .take_sets
                .iter_mut()
                .find(|t| t.id == take_set)
                .ok_or_else(|| DomainError("Jeu de prises absent".into()))?;
            if lane.is_some_and(|id| set.lane(id).is_none()) {
                return Err(DomainError("Prise sélectionnée absente de ce jeu".into()));
            }
            set.regions
                .iter_mut()
                .find(|r| r.id == region)
                .ok_or_else(|| DomainError("Région de comp absente".into()))?
                .lane = lane;
            Ok(())
        })
    }

    /// Zero removes the local transition. Validation also checks every linked view.
    pub fn set_comp_crossfade(
        &mut self,
        clip: ClipId,
        right_region: CompRegionId,
        frames: SourceFrame,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let owner = next
                .clip(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            let set = next
                .take_set(
                    owner
                        .take_set()
                        .ok_or_else(|| DomainError("Le fondu exige un clip comp".into()))?,
                )
                .ok_or_else(|| DomainError("Jeu de prises absent".into()))?;
            if !set.regions.iter().skip(1).any(|r| r.id == right_region) {
                return Err(DomainError("Frontière de fondu absente de ce comp".into()));
            }
            if frames.0 == 1 {
                return Err(DomainError(
                    "Un fondu de comp exige au moins deux frames".into(),
                ));
            }
            let owner = next.clips.iter_mut().find(|c| c.id == clip).unwrap();
            if frames.0 == 0 {
                owner
                    .comp_crossfades
                    .retain(|x| x.right_region != right_region);
            } else if let Some(x) = owner
                .comp_crossfades
                .iter_mut()
                .find(|x| x.right_region == right_region)
            {
                x.frames = frames;
            } else {
                owner.comp_crossfades.push(CompCrossfade {
                    right_region,
                    frames,
                });
            }
            Ok(())
        })
    }

    pub fn duplicate_clip_linked(
        &mut self,
        clip: ClipId,
        start: BeatTime,
    ) -> Result<ClipId, DomainError> {
        self.edit_tracks(|next| {
            let mut copy = next
                .clip(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?
                .clone();
            if let ClipContent::Notes { pattern, .. } = copy.content {
                let notes = next
                    .pattern(pattern)
                    .ok_or_else(|| DomainError("Pattern absent".into()))?
                    .notes
                    .len();
                next.admit_scheduled_notes(notes)?;
            }
            if next.clips.len() >= MAX_CLIPS
                || start.ticks() < 0
                || start.ticks() > TICKS_PER_BEAT * 32_000
                || start
                    .ticks()
                    .checked_add(copy.length.ticks())
                    .is_none_or(|end| end > i64::from(next.tempo_milli_bpm) * 57_600)
            {
                return Err(DomainError("Duplication hors limites".into()));
            }
            let track = next
                .clip_context(clip)
                .ok_or_else(|| DomainError("Contexte du clip absent".into()))?
                .track();
            next.reserve_ids(1)?;
            let id = ClipId::new(next.next());
            copy.id = id;
            next.clips.push(copy);
            next.placements.push(ArrangementPlacement {
                clip: id,
                track,
                start,
            });
            next.copy_clip_automation(clip, id, track, None)?;
            Ok(id)
        })
    }

    pub fn make_clip_independent(&mut self, clip: ClipId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let mut copy = next
                .clip(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?
                .clone();
            match copy.content {
                ClipContent::Notes { pattern, .. } => {
                    if next.pattern_instances(pattern) <= 1 {
                        return Ok(());
                    }
                    next.copy_note_content(&mut copy)?;
                    *next.clips.iter_mut().find(|c| c.id == clip).unwrap() = copy;
                    return Ok(());
                }
                ClipContent::Audio { .. } => return Ok(()),
                ClipContent::CompAudio { take_set, .. } => {
                    if next
                        .clips
                        .iter()
                        .filter(|c| c.take_set() == Some(take_set))
                        .count()
                        <= 1
                    {
                        return Ok(());
                    }
                }
            }
            next.copy_comp_content(&mut copy)?;
            *next.clips.iter_mut().find(|c| c.id == clip).unwrap() = copy;
            Ok(())
        })
    }

    /// Clone editable comp identities; source media and source-coordinate origin stay exact.
    pub(super) fn copy_comp_content(&mut self, clip: &mut ClipInstance) -> Result<(), DomainError> {
        self.copy_comp_content_from(clip, None)
    }
    pub(super) fn copy_comp_content_from(
        &mut self,
        clip: &mut ClipInstance,
        frozen: Option<&Self>,
    ) -> Result<(), DomainError> {
        let ClipContent::CompAudio {
            take_set,
            source_offset,
            source_length,
        } = clip.content
        else {
            return Ok(());
        };
        if self.take_sets.len() >= MAX_TAKE_SETS {
            return Err(DomainError("Limite de 256 jeux de prises atteinte".into()));
        }
        let mut copy = frozen
            .unwrap_or(self)
            .take_set(take_set)
            .ok_or_else(|| DomainError("Jeu de prises absent".into()))?
            .clone();
        self.reserve_ids(1 + copy.lanes.len() + copy.regions.len())?;
        copy.id = TakeSetId::new(self.next());
        let mut lanes = HashMap::with_capacity(copy.lanes.len());
        for lane in &mut copy.lanes {
            let old = lane.id;
            lane.id = TakeLaneId::new(self.next());
            lanes.insert(old, lane.id);
        }
        let mut regions = HashMap::with_capacity(copy.regions.len());
        for region in &mut copy.regions {
            let old = region.id;
            region.id = CompRegionId::new(self.next());
            region.lane = region.lane.map(|id| lanes[&id]);
            regions.insert(old, region.id);
        }
        for x in &mut clip.comp_crossfades {
            x.right_region = regions[&x.right_region];
        }
        clip.content = ClipContent::CompAudio {
            take_set: copy.id,
            source_offset,
            source_length,
        };
        self.take_sets.push(copy);
        Ok(())
    }

    pub(super) fn keep_referenced_take_sets(&mut self) {
        let referenced: std::collections::HashSet<_> = self
            .clips
            .iter()
            .filter_map(ClipInstance::take_set)
            .collect();
        self.take_sets.retain(|t| referenced.contains(&t.id));
    }

    pub(super) fn audio_range(
        &self,
        clip: &ClipInstance,
    ) -> Result<(u32, SourceFrame, SourceFrame), DomainError> {
        let rate = match clip.content {
            ClipContent::Audio { asset, .. } => {
                self.asset(asset)
                    .ok_or_else(|| DomainError("Média absent".into()))?
                    .sample_rate
            }
            ClipContent::CompAudio { take_set, .. } => {
                self.take_set(take_set)
                    .ok_or_else(|| DomainError("Jeu de prises absent".into()))?
                    .sample_rate
            }
            ClipContent::Notes { .. } => {
                return Err(DomainError(
                    "Cette édition exige un clip audio ou comp".into(),
                ));
            }
        };
        Ok((
            rate,
            clip.source_offset().unwrap(),
            clip.source_length().unwrap(),
        ))
    }
}

pub(super) fn audio_content_range(
    content: ClipContent,
    source_offset: SourceFrame,
    source_length: SourceFrame,
) -> Result<ClipContent, DomainError> {
    match content {
        ClipContent::Audio { asset, .. } => Ok(ClipContent::Audio {
            asset,
            source_offset,
            source_length,
        }),
        ClipContent::CompAudio { take_set, .. } => Ok(ClipContent::CompAudio {
            take_set,
            source_offset,
            source_length,
        }),
        ClipContent::Notes { .. } => Err(DomainError(
            "Cette édition exige un clip audio ou comp".into(),
        )),
    }
}
