//! Validate an entire batch in private files before linking any new media.
//! No public name is removed, including during cancellation or rollback.
use super::*;
use std::{collections::HashSet, io::Seek, os::unix::fs::MetadataExt};
use studio_media::{AudioImportFormat, CompressedAudioDecoder, CompressedFormat, FfmpegDecoder};
mod estimate;
pub use estimate::ImportEstimate;
use estimate::{Plan, Source};

#[derive(Clone, Debug)]
pub struct ImportedAudio {
    pub asset: MediaAsset,
    pub waveform: Vec<(f32, f32)>,
}

/// New tracks have a media entry per item. Existing tracks and instruments
/// reuse entries by the content hash of the canonical WAV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportBudget<'a> {
    PerItem(u64),
    ExistingTrack {
        existing: u64,
        known: &'a HashSet<String>,
    },
    SharedSamples,
}

struct Batch<'a> {
    decoder: &'a dyn CompressedAudioDecoder,
    cancelled: &'a dyn Fn() -> bool,
    validate: &'a dyn Fn(&ImportedAudio) -> Result<(), String>,
    budget: ImportBudget<'a>,
    bins: usize,
    forced: Option<AudioImportFormat>,
}

fn checkpoint(cancelled: &dyn Fn() -> bool) -> Result<(), StorageError> {
    if cancelled() {
        return Err(StorageError("Import audio annulé".into()));
    }
    Ok(())
}

fn check_budget(current: u64, additional: u64) -> Result<u64, StorageError> {
    current
        .checked_add(additional)
        .filter(|&n| n <= studio_domain::MAX_PROJECT_DECODED_BYTES)
        .ok_or_else(|| StorageError("Budget cumulé des médias du projet dépassé".into()))
}

impl DirectoryRepository {
    /// Preserve the original WAV byte for byte, regardless of its filename.
    pub fn import_wav(
        &self,
        project_dir: &Path,
        source: &Path,
    ) -> Result<MediaAsset, StorageError> {
        self.import_one(
            project_dir,
            source,
            &|| false,
            Some(AudioImportFormat::Wav),
            &FfmpegDecoder::default(),
        )
    }

    pub fn import_audio(
        &self,
        project_dir: &Path,
        source: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<MediaAsset, StorageError> {
        self.import_one(
            project_dir,
            source,
            cancelled,
            None,
            &FfmpegDecoder::default(),
        )
    }

    fn import_one(
        &self,
        project_dir: &Path,
        source: &Path,
        cancelled: &dyn Fn() -> bool,
        forced: Option<AudioImportFormat>,
        decoder: &dyn CompressedAudioDecoder,
    ) -> Result<MediaAsset, StorageError> {
        let options = Batch {
            decoder,
            cancelled,
            forced,
            bins: 0,
            budget: ImportBudget::PerItem(0),
            validate: &|_| Ok(()),
        };
        let mut files = self.import_files(project_dir, &[source.to_owned()], options)?;
        Ok(files.remove(0).asset)
    }

    /// The caller can impose sample-specific constraints before publication.
    /// Returned assets have placeholder IDs and belong to one controller edit.
    pub fn import_audio_batch(
        &self,
        project_dir: &Path,
        sources: &[PathBuf],
        budget: ImportBudget<'_>,
        bins: usize,
        cancelled: &dyn Fn() -> bool,
        validate: &dyn Fn(&ImportedAudio) -> Result<(), String>,
    ) -> Result<Vec<ImportedAudio>, StorageError> {
        self.import_files(
            project_dir,
            sources,
            Batch {
                decoder: &FfmpegDecoder::default(),
                cancelled,
                validate,
                bins,
                budget,
                forced: None,
            },
        )
    }

    fn import_files(
        &self,
        project_dir: &Path,
        sources: &[PathBuf],
        batch: Batch<'_>,
    ) -> Result<Vec<ImportedAudio>, StorageError> {
        checkpoint(batch.cancelled)?;
        let _guard = self.lock()?;
        let directory = Directory::open(project_dir, true)?;
        let media = directory
            .media(true)?
            .ok_or_else(|| StorageError("Dossier médias absent".into()))?;
        let mut plan = Plan::probe(&media.file, sources, batch.forced, batch.cancelled)?;
        let mut decoded = match batch.budget {
            ImportBudget::PerItem(existing) => {
                check_budget(existing, plan.estimate.decoded_bytes)?;
                existing
            }
            ImportBudget::ExistingTrack { existing, .. } => check_budget(existing, 0)?,
            ImportBudget::SharedSamples => 0,
        };
        let reserve = plan
            .estimate
            .include_migration(&directory, &media.file, batch.cancelled)?;
        plan.estimate.check_disk()?;

        let mut results: Vec<ImportedAudio> = Vec::with_capacity(sources.len());
        let mut pending = Vec::new();
        for input in plan.inputs {
            checkpoint(batch.cancelled)?;
            let (result, file) = if let Some(index) = input.duplicate {
                (results[index].clone(), None)
            } else {
                let (result, file) = input.prepare(&media, &batch)?;
                (result, Some(file))
            };
            let duplicate = results
                .iter()
                .any(|r| r.asset.hash() == result.asset.hash());
            let charge = match batch.budget {
                ImportBudget::PerItem(_) => true,
                ImportBudget::ExistingTrack { known, .. } => {
                    !duplicate && !known.contains(result.asset.hash())
                }
                ImportBudget::SharedSamples => !duplicate,
            };
            if charge {
                decoded = check_budget(decoded, result.asset.frames().0 * 8)?;
            }
            if let Some(file) = file {
                if duplicate {
                    discard(file)?;
                } else {
                    pending.push((format!("{}.wav", result.asset.hash()), file));
                }
            }
            (batch.validate)(&result).map_err(StorageError)?;
            results.push(result);
        }
        publish(&media, pending, batch.cancelled, &directory, reserve)?;
        Ok(results)
    }
}

impl Source {
    fn prepare(
        mut self,
        media: &Directory,
        batch: &Batch<'_>,
    ) -> Result<(ImportedAudio, Temporary), StorageError> {
        studio_media::check_storage(&media.file, self.meta.len()).map_err(StorageError)?;
        let mut input = Temporary::new(media, "audio-source")?;
        self.copy_into(&mut input.file, batch.cancelled)?;
        let mut file = match self.format {
            AudioImportFormat::Wav => input,
            AudioImportFormat::Compressed(format) => {
                let output = Temporary::new(media, "audio-decoded")?;
                match format {
                    CompressedFormat::Mp3 => {
                        batch
                            .decoder
                            .decode_mp3(&input.file, &output.file, batch.cancelled)
                    }
                    CompressedFormat::Flac => {
                        batch
                            .decoder
                            .decode_flac(&input.file, &output.file, batch.cancelled)
                    }
                }
                .map_err(StorageError)?;
                // At most one compressed snapshot coexists with the staged WAVs.
                discard(input)?;
                output
            }
        };
        checkpoint(batch.cancelled)?;
        let scan = studio_media::inspect_import_wav(&mut file.file, batch.bins, batch.cancelled)
            .map_err(StorageError)?;
        let info = scan.dimensions;
        if self.dimensions.is_some_and(|expected| expected != info) {
            return Err(StorageError(
                "Dimensions audio modifiées pendant l’import".into(),
            ));
        }
        let asset = MediaAsset::new(
            AssetId::new(0),
            scan.hash.clone(),
            format!("media/{}.wav", scan.hash),
            info.sample_rate,
            info.channels,
            SourceFrame(info.frames),
        )
        .map_err(|e| err("Média audio importé invalide", e))?;
        file.file
            .sync_all()
            .map_err(|e| err("Synchronisation du WAV importé", e))?;
        Ok((
            ImportedAudio {
                asset,
                waveform: scan.waveform,
            },
            file,
        ))
    }

    fn copy_into(
        &mut self,
        destination: &mut File,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), StorageError> {
        self.file
            .rewind()
            .map_err(|e| err("Position source audio", e))?;
        let mut remaining = self.meta.len();
        let mut block = [0; 65_536];
        while remaining != 0 {
            checkpoint(cancelled)?;
            let n = remaining.min(block.len() as u64) as usize;
            self.file
                .read_exact(&mut block[..n])
                .map_err(|e| err("Lecture de la source audio", e))?;
            destination
                .write_all(&block[..n])
                .map_err(|e| err("Copie de la source audio", e))?;
            remaining -= n as u64;
        }
        let after = self
            .file
            .metadata()
            .map_err(|e| err("Dimensions de la source audio", e))?;
        if after.len() != self.meta.len()
            || after.ctime() != self.meta.ctime()
            || after.ctime_nsec() != self.meta.ctime_nsec()
        {
            return Err(StorageError(
                "Source audio modifiée pendant la copie".into(),
            ));
        }
        destination
            .rewind()
            .map_err(|e| err("Position de la copie audio", e))
    }
}

fn discard(mut file: Temporary) -> Result<(), StorageError> {
    if !identity_matches(&file.path, &file.file) {
        return Err(StorageError(
            "Le fichier temporaire audio a été remplacé".into(),
        ));
    }
    fs::remove_file(&file.path).map_err(|e| err("Retrait du temporaire audio", e))?;
    file.published = true;
    Ok(())
}

fn publish(
    media: &Directory,
    pending: Vec<(String, Temporary)>,
    cancelled: &dyn Fn() -> bool,
    project: &Directory,
    migration_bytes: u64,
) -> Result<(), StorageError> {
    // Check *all* existing content addresses before the first link, including
    // a corrupt final entry that would otherwise leave earlier files orphaned.
    let mut new_files = Vec::new();
    for (name, file) in pending {
        checkpoint(cancelled)?;
        if !identity_matches(&file.path, &file.file) {
            return Err(StorageError(
                "Le fichier temporaire audio a été remplacé".into(),
            ));
        }
        if media.regular_exists(&name)? {
            let hash =
                content_hash(&media.path(&name)).map_err(|e| err("Média déjà importé", e))?;
            if name != format!("{hash}.wav") {
                return Err(StorageError(
                    "Média adressé par contenu altéré, aucun remplacement effectué".into(),
                ));
            }
            media
                .open_regular(&name)?
                .sync_all()
                .map_err(|e| err("Synchronisation média existant", e))?;
            discard(file)?;
        } else {
            new_files.push((name, file));
        }
    }
    // A late cancellation cannot retract a published immutable name, which
    // may also be referenced by a previous document or its undo history.
    checkpoint(cancelled)?;
    // Unknown durations are now resolved, duplicate staging files released.
    // Fail while every new WAV is still private if backups no longer fit.
    studio_media::check_storage(&project.file, migration_bytes).map_err(StorageError)?;
    for (name, file) in &new_files {
        fs::hard_link(&file.path, media.path(name))
            .map_err(|e| err("Publication du média audio immuable", e))?;
    }
    media.sync()?;
    for (_, file) in new_files {
        discard(file)?;
    }
    media.sync()
}

#[cfg(test)]
mod tests;
