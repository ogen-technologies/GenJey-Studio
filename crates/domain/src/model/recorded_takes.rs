//! Shared raw-pass validation and atomic construction for recording imports.
use super::*;
use crate::RecordedTakeInput;

pub(super) fn validate_recorded_source(
    asset: &MediaAsset,
    length: SourceFrame,
    takes: &[RecordedTakeInput],
) -> Result<(), DomainError> {
    asset.validate()?;
    if length.0 == 0
        || length.0 > u64::from(asset.sample_rate) * 3600
        || takes.is_empty()
        || takes.len() > MAX_TAKE_LANES
    {
        return Err(DomainError(
            "Boucle et nombre de prises hors limites".into(),
        ));
    }
    let mut source_end = 0;
    for (index, take) in takes.iter().enumerate() {
        let destination_end = take
            .destination_start
            .0
            .checked_add(take.source_length.0)
            .ok_or_else(|| DomainError("Couverture de prise débordante".into()))?;
        if take.name.trim().is_empty()
            || take.name.len() > 512
            || take.source_length.0 == 0
            || take.source_offset.0 != source_end
            || destination_end > length.0
            || (index > 0 && take.destination_start.0 != 0)
            || (index + 1 < takes.len() && destination_end != length.0)
        {
            return Err(DomainError(
                "Passages de boucle discontinus ou couverture invalide".into(),
            ));
        }
        source_end = source_end
            .checked_add(take.source_length.0)
            .ok_or_else(|| DomainError("Source de prise débordante".into()))?;
    }
    if source_end != asset.frames.0 {
        return Err(DomainError(
            "Les prises doivent couvrir exactement le WAV continu".into(),
        ));
    }
    Ok(())
}
#[derive(Clone, Copy)]
pub(super) struct SelectedRecording {
    pub(super) chosen: usize,
    pub(super) region_start: SourceFrame,
    pub(super) region_end: SourceFrame,
    pub(super) clip_offset: SourceFrame,
    pub(super) clip_length: SourceFrame,
}
impl ProjectDocument {
    pub fn import_recorded_loop(
        &mut self,
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
        length: SourceFrame,
        takes: Vec<RecordedTakeInput>,
    ) -> Result<ClipId, DomainError> {
        validate_recorded_source(&asset, length, &takes)?;
        let chosen = takes
            .iter()
            .rposition(|t| t.destination_start.0 == 0 && t.source_length == length)
            .unwrap_or(takes.len() - 1);
        let selected = &takes[chosen];
        let selection = SelectedRecording {
            chosen,
            region_start: selected.destination_start,
            region_end: SourceFrame(selected.destination_start.0 + selected.source_length.0),
            clip_offset: SourceFrame(0),
            clip_length: length,
        };
        self.build_recorded_take_set(track, asset, start, length, takes, selection)
    }
    pub(super) fn build_recorded_take_set(
        &mut self,
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
        length: SourceFrame,
        takes: Vec<RecordedTakeInput>,
        selection: SelectedRecording,
    ) -> Result<ClipId, DomainError> {
        track_editing::validate_position(start)?;
        self.edit_tracks(|next| {
            if next.track(track).map(|t| t.kind) != Some(TrackKind::Audio) {
                return Err(DomainError(
                    "Capture : piste Audio existante requise".into(),
                ));
            }
            let lane_count: usize = next.take_sets.iter().map(|t| t.lanes.len()).sum();
            let chosen_start = selection.region_start;
            let chosen_end = selection.region_end;
            let region_count =
                1 + usize::from(chosen_start.0 != 0) + usize::from(chosen_end.0 != length.0);
            let current_regions: usize = next.take_sets.iter().map(|t| t.regions.len()).sum();
            if next.clips.len() >= MAX_CLIPS
                || next.take_sets.len() >= MAX_TAKE_SETS
                || lane_count + takes.len() > MAX_PROJECT_TAKE_LANES
                || current_regions + region_count > MAX_PROJECT_COMP_REGIONS
            {
                return Err(DomainError(
                    "Budget clips, prises ou régions de projet dépassé".into(),
                ));
            }
            let duration = BeatTime::from_ticks(
                BeatTime::from_frames(
                    (selection.clip_offset.0 + selection.clip_length.0) as i64,
                    asset.sample_rate,
                    next.tempo_milli_bpm,
                )
                .ticks()
                    - BeatTime::from_frames(
                        selection.clip_offset.0 as i64,
                        asset.sample_rate,
                        next.tempo_milli_bpm,
                    )
                    .ticks(),
            );
            if duration.ticks() <= 0 {
                return Err(DomainError("Boucle trop courte".into()));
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
            // Reserve the complete transaction before allocating any stable identity.
            next.reserve_ids(takes.len() + region_count + 3)?;
            let sample_rate = asset.sample_rate;
            let asset_id = if let Some(known) = next.assets.iter().find(|a| a.hash == asset.hash) {
                known.id
            } else {
                if next.assets.len() >= MAX_CLIPS {
                    return Err(DomainError("Limite de médias atteinte".into()));
                }
                let id = AssetId::new(next.next());
                next.assets.push(asset.with_id(id));
                id
            };
            let set_id = TakeSetId::new(next.next());
            let mut lanes = Vec::with_capacity(takes.len());
            for take in takes {
                lanes.push(TakeLane {
                    id: TakeLaneId::new(next.next()),
                    name: take.name,
                    asset: asset_id,
                    source_offset: take.source_offset,
                    source_length: take.source_length,
                    destination_start: take.destination_start,
                });
            }
            let mut regions = Vec::with_capacity(region_count);
            if chosen_start.0 != 0 {
                regions.push(CompRegion {
                    id: CompRegionId::new(next.next()),
                    start: SourceFrame(0),
                    length: chosen_start,
                    lane: None,
                });
            }
            regions.push(CompRegion {
                id: CompRegionId::new(next.next()),
                start: chosen_start,
                length: SourceFrame(chosen_end.0 - chosen_start.0),
                lane: Some(lanes[selection.chosen].id),
            });
            if chosen_end.0 != length.0 {
                regions.push(CompRegion {
                    id: CompRegionId::new(next.next()),
                    start: chosen_end,
                    length: SourceFrame(length.0 - chosen_end.0),
                    lane: None,
                });
            }
            next.take_sets.push(TakeSet {
                id: set_id,
                sample_rate,
                length,
                lanes,
                regions,
            });
            let clip = ClipId::new(next.next());
            next.clips.push(ClipInstance::new(
                clip,
                None,
                ClipContent::CompAudio {
                    take_set: set_id,
                    source_offset: selection.clip_offset,
                    source_length: selection.clip_length,
                },
                duration,
            ));
            next.placements
                .push(ArrangementPlacement { clip, track, start });
            Ok(clip)
        })
    }
}
