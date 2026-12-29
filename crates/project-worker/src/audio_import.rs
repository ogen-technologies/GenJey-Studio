//! Clip and instrument batches share the same staged WAVs. Sample-specific
//! checks run before any item receives its public content address.
use super::*;
use std::path::Path;
use studio_project_store::{ImportBudget, ImportedAudio};

pub(super) fn clips(
    repository: &DirectoryRepository,
    dir: &Path,
    sources: &[PathBuf],
    budget: ImportBudget<'_>,
    context: &JobContext,
) -> Result<Vec<ImportedSample>, String> {
    let names = names(sources, false)?;
    let files = repository
        .import_audio_batch(
            dir,
            sources,
            budget,
            WAVEFORM_BINS,
            &|| context.is_cancelled(),
            &|_| Ok(()),
        )
        .map_err(|e| e.to_string())?;
    Ok(named(files, names))
}

pub(super) fn samples(
    repository: &DirectoryRepository,
    dir: &Path,
    sources: &[PathBuf],
    context: &JobContext,
) -> Result<Vec<ImportedSample>, String> {
    let names = names(sources, true)?;
    let files = repository
        .import_audio_batch(
            dir,
            sources,
            ImportBudget::SharedSamples,
            512,
            &|| context.is_cancelled(),
            &|audio| {
                let asset = &audio.asset;
                if asset.frames().0 < 2 || asset.frames().0 > u64::from(asset.sample_rate()) * 60 {
                    return Err("Sample attendu de deux trames à soixante secondes".into());
                }
                // Every validated sample contributes to one min/max pair.
                if audio
                    .waveform
                    .iter()
                    .any(|&(low, high)| low < -16.0 || high > 16.0)
                {
                    return Err("Amplitude sample dépassant ±16, import refusé".into());
                }
                Ok(())
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(named(files, names))
}

fn names(sources: &[PathBuf], samples: bool) -> Result<Vec<String>, String> {
    let max = if samples {
        studio_domain::MAX_DRUM_PADS
    } else {
        16
    };
    if sources.is_empty() || sources.len() > max {
        return Err("Choisir de un à seize fichiers WAV, MP3 ou FLAC".into());
    }
    sources
        .iter()
        .map(|source| {
            let stem = source.file_stem().unwrap_or_default().to_string_lossy();
            let mut name = String::new();
            for c in stem.chars().take(64) {
                if samples && name.len() + c.len_utf8() > 64 {
                    break;
                }
                name.push(c);
            }
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                return Err("Nom de fichier audio vide ou invalide".into());
            }
            Ok(name)
        })
        .collect()
}

fn named(files: Vec<ImportedAudio>, names: Vec<String>) -> Vec<ImportedSample> {
    files
        .into_iter()
        .zip(names)
        .map(|(file, name)| ImportedSample {
            asset: file.asset,
            waveform: file.waveform,
            name,
        })
        .collect()
}
