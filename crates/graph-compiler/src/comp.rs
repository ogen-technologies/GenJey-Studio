//! Control-worker-only composition on the complete virtual source grid.
//! Each comp becomes one ordinary PreparedClip; no comp DSP or I/O enters RT.
use std::{collections::BTreeMap, path::Path, sync::atomic::AtomicBool};
use studio_domain::{ClipInstance, CompCrossfade, MediaAsset, ProjectDocument, TakeLane, TakeSet};
use studio_media::DecodedAudio;

pub(super) enum Source<'a> {
    Audio(&'a MediaAsset),
    Comp {
        set: &'a TakeSet,
        clip: &'a ClipInstance,
    },
}
impl Source<'_> {
    pub(super) fn sample_rate(&self) -> u32 {
        match self {
            Self::Audio(asset) => asset.sample_rate(),
            Self::Comp { set, .. } => set.sample_rate(),
        }
    }
    fn frames(&self) -> u64 {
        match self {
            Self::Audio(asset) => asset.frames().0,
            Self::Comp { set, .. } => set.length().0,
        }
    }
    /// Conservative simultaneous payload admission, before decoding anything.
    /// Trim bytes are already charged by the caller. Source caches are destroyed
    /// off RT before resampling, but including them here also bounds composition.
    pub(super) fn transient_bytes(
        &self,
        document: &ProjectDocument,
        rate: u32,
    ) -> Result<usize, String> {
        let decoded = match self {
            Self::Audio(asset) => frame_bytes(asset.frames().0)?,
            Self::Comp { set, .. } => selected_assets(document, set)?
                .values()
                .try_fold(0usize, |bytes, asset| {
                    bytes
                        .checked_add(frame_bytes(asset.frames().0)?)
                        .ok_or_else(|| "Budget des prises dépassé".to_string())
                })?
                .checked_add(frame_bytes(set.length().0)?)
                .ok_or("Budget de composition dépassé")?,
        };
        let resampled = (u128::from(self.frames()) * u128::from(rate)
            + u128::from(self.sample_rate() / 2))
            / u128::from(self.sample_rate());
        let resampled = u64::try_from(resampled)
            .map_err(|_| "Durée resamplée hors limites")?
            .checked_add(2)
            .ok_or("Durée resamplée débordante")?;
        decoded
            .checked_add(frame_bytes(resampled)?)
            .ok_or_else(|| "Budget source et resampling dépassé".into())
    }
    pub(super) fn decode(
        &self,
        document: &ProjectDocument,
        directory: &Path,
        cancel: &AtomicBool,
    ) -> Result<DecodedAudio, String> {
        match self {
            Self::Audio(asset) => decode_asset(directory, asset, cancel),
            Self::Comp { set, clip } => compose_source(document, set, clip, directory, cancel),
        }
    }
}
fn frame_bytes(frames: u64) -> Result<usize, String> {
    usize::try_from(frames)
        .map_err(|_| "Dimensions source hors limites")?
        .checked_mul(8)
        .ok_or_else(|| "Dimensions audio débordantes".into())
}
fn selected_assets<'a>(
    document: &'a ProjectDocument,
    set: &TakeSet,
) -> Result<BTreeMap<u64, &'a MediaAsset>, String> {
    let mut selected = BTreeMap::new();
    for region in set.regions() {
        if let Some(id) = region.lane() {
            let lane = set.lane(id).ok_or("Prise sélectionnée absente")?;
            let asset = document
                .asset(lane.asset())
                .ok_or("Référence média de prise absente")?;
            selected.insert(asset.id().get(), asset);
        }
    }
    Ok(selected)
}
pub fn checked_path(directory: &Path, asset: &MediaAsset) -> Result<std::path::PathBuf, String> {
    let path = directory.join(asset.relative_path());
    for part in [directory.join("media"), path.clone()] {
        let meta = std::fs::symlink_metadata(&part).map_err(|e| {
            format!(
                "Média sélectionné manquant : {} ({e}) ; référence conservée",
                asset.relative_path()
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err("Lien symbolique média refusé".into());
        }
    }
    Ok(path)
}

fn decode_asset(
    directory: &Path,
    asset: &MediaAsset,
    cancel: &AtomicBool,
) -> Result<DecodedAudio, String> {
    super::cancelled(cancel)?;
    let path = checked_path(directory, asset)?;
    if studio_media::content_hash(&path)? != asset.hash() {
        return Err(format!(
            "Empreinte média sélectionnée modifiée : {}",
            asset.relative_path()
        ));
    }
    super::cancelled(cancel)?;
    let audio = studio_media::decode_wav_expected(
        &path,
        studio_media::WavExpectation {
            sample_rate: asset.sample_rate(),
            channels: asset.channels(),
            frames: asset.frames().0,
        },
    )?;
    super::cancelled(cancel)?;
    Ok(audio)
}
fn compose_source(
    document: &ProjectDocument,
    set: &TakeSet,
    clip: &ClipInstance,
    directory: &Path,
    cancel: &AtomicBool,
) -> Result<DecodedAudio, String> {
    let mut sources = BTreeMap::new();
    // Only selected lanes cause disk access. Inactive missing originals retain
    // their descriptors and become usable again when re-associated.
    for (id, asset) in selected_assets(document, set)? {
        sources.insert(id, decode_asset(directory, asset, cancel)?);
    }
    let frames = compose_frames(set, clip.comp_crossfades(), &sources, || {
        super::cancelled(cancel)
    })?;
    Ok(DecodedAudio {
        sample_rate: set.sample_rate(),
        channels: 2,
        frames,
    })
}
// A synchronous worker checkpoint keeps composition/zeroing interruptible and
// permits deterministic cancellation tests without timers or another runtime.
fn compose_frames(
    set: &TakeSet,
    crossfades: &[CompCrossfade],
    sources: &BTreeMap<u64, DecodedAudio>,
    mut checkpoint: impl FnMut() -> Result<(), String>,
) -> Result<Vec<[f32; 2]>, String> {
    checkpoint()?;
    let count = usize::try_from(set.length().0).map_err(|_| "Comp trop grand")?;
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(count)
        .map_err(|_| "Mémoire de composition indisponible")?;
    for end in (0..count).step_by(studio_realtime_contracts::MAX_BLOCK_FRAMES) {
        checkpoint()?;
        frames.resize(
            (end + studio_realtime_contracts::MAX_BLOCK_FRAMES).min(count),
            [0.0; 2],
        );
    }
    for region in set.regions() {
        checkpoint()?;
        if let Some(lane_id) = region.lane() {
            let lane = set.lane(lane_id).ok_or("Prise absente")?;
            let source = sources
                .get(&lane.asset().get())
                .ok_or("Source sélectionnée non préparée")?;
            let start = usize::try_from(region.start().0).map_err(|_| "Région hors limites")?;
            let length = usize::try_from(region.length().0).map_err(|_| "Région hors limites")?;
            let source_start = source_index(lane, region.start().0)?;
            for offset in (0..length).step_by(studio_realtime_contracts::MAX_BLOCK_FRAMES) {
                checkpoint()?;
                let n = (length - offset).min(studio_realtime_contracts::MAX_BLOCK_FRAMES);
                frames
                    .get_mut(start + offset..start + offset + n)
                    .ok_or("Région hors comp")?
                    .copy_from_slice(
                        source
                            .frames
                            .get(source_start + offset..source_start + offset + n)
                            .ok_or("Région hors prise originale")?,
                    );
            }
        }
    }
    for fade in crossfades {
        checkpoint()?;
        let index = set
            .regions()
            .iter()
            .position(|r| r.id() == fade.right_region())
            .ok_or("Frontière de fondu absente")?;
        let left = index
            .checked_sub(1)
            .and_then(|i| set.regions().get(i))
            .ok_or("Fondu sans région gauche")?;
        let right = &set.regions()[index];
        let width = fade.frames().0;
        let start = right
            .start()
            .0
            .checked_sub(width / 2)
            .ok_or("Fondu avant le comp")?;
        let divisor = width
            .checked_sub(1)
            .filter(|n| *n > 0)
            .ok_or("Fondu trop court")? as f64;
        let left_lane = left
            .lane()
            .map(|id| set.lane(id).ok_or("Prise gauche absente"))
            .transpose()?;
        let right_lane = right
            .lane()
            .map(|id| set.lane(id).ok_or("Prise droite absente"))
            .transpose()?;
        for offset in 0..width {
            if offset % studio_realtime_contracts::MAX_BLOCK_FRAMES as u64 == 0 {
                checkpoint()?;
            }
            let x = start.checked_add(offset).ok_or("Fondu débordant")?;
            let l = lane_sample(left_lane, x, sources)?;
            let r = lane_sample(right_lane, x, sources)?;
            let weight = offset as f64 / divisor;
            let sample = frames
                .get_mut(usize::try_from(x).map_err(|_| "Fondu hors limites")?)
                .ok_or("Fondu hors comp")?;
            for channel in 0..2 {
                let left = f64::from(l[channel]);
                // Identical lane samples stay bit-identical, including a
                // crossfade between distinct IDs that reference the same bytes.
                sample[channel] = if offset == 0 || l[channel].to_bits() == r[channel].to_bits() {
                    l[channel]
                } else if offset == width - 1 {
                    r[channel]
                } else {
                    (left + weight * (f64::from(r[channel]) - left)) as f32
                };
            }
        }
    }
    checkpoint()?;
    Ok(frames)
}
fn source_index(lane: &TakeLane, virtual_frame: u64) -> Result<usize, String> {
    let local = virtual_frame
        .checked_sub(lane.destination_start().0)
        .ok_or("Frame avant la couverture de prise")?;
    if local >= lane.source_length().0 {
        return Err("Frame au-delà de la couverture de prise".into());
    }
    let source = lane
        .source_offset()
        .0
        .checked_add(local)
        .ok_or("Offset de prise débordant")?;
    usize::try_from(source).map_err(|_| "Offset de prise hors limites".into())
}
fn lane_sample(
    lane: Option<&TakeLane>,
    x: u64,
    sources: &BTreeMap<u64, DecodedAudio>,
) -> Result<[f32; 2], String> {
    let Some(lane) = lane else {
        return Ok([0.0; 2]);
    };
    sources
        .get(&lane.asset().get())
        .and_then(|audio| audio.frames.get(source_index(lane, x).ok()?))
        .copied()
        .ok_or_else(|| "Poignée de prise hors source préparée".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cancellation_during_zeroing_copy_and_crossfade_keeps_sources_immutable() {
        let set: TakeSet = serde_json::from_value(json!({
            "id":1,"sample_rate":44100,"length":12000,
            "lanes":[{"id":2,"name":"Original","asset":9,"source_offset":0,"source_length":12000,"destination_start":0}],
            "regions":[{"id":3,"start":0,"length":6000,"lane":2},{"id":4,"start":6000,"length":6000,"lane":2}]
        })).unwrap();
        let fades: Vec<CompCrossfade> =
            serde_json::from_value(json!([{"right_region":4,"frames":5000}])).unwrap();
        let original = DecodedAudio {
            sample_rate: 44100,
            channels: 2,
            frames: vec![[0.2, -0.3]; 12000],
        };
        let sources = BTreeMap::from([(9, original.clone())]);
        // Checkpoints in allocation/zeroing, region copy and the crossfade loop.
        for cut_at in [2, 7, 13] {
            let mut checkpoints = 0;
            let error = compose_frames(&set, &fades, &sources, || {
                checkpoints += 1;
                if checkpoints == cut_at {
                    Err("Opération annulée".into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert!(error.contains("annulée"));
            assert_eq!(checkpoints, cut_at);
            assert_eq!(sources[&9], original);
        }
    }
}
