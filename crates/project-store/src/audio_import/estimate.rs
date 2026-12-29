//! An estimate opens the sources but never creates a project, decodes a stream
//! or reserves disk capacity. Actual imports repeat it on their own handles.
use super::*;
use studio_media::WavExpectation;

/// Additional bytes, before content-based deduplication. Repeated occurrences
/// of one open inode share its physical copy but count as separate clip inputs.
/// Unknown output lengths contribute only their compressed snapshot to peak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportEstimate {
    pub files: usize,
    pub unknown_durations: usize,
    pub permanent_bytes: u64,
    pub peak_bytes: u64,
    pub decoded_bytes: u64,
    /// Compressed sources cannot be matched to canonical WAV hashes yet.
    pub decoded_upper_bound: bool,
    pub available_bytes: Option<u64>,
}

pub(super) struct Source {
    pub file: File,
    pub meta: fs::Metadata,
    pub format: AudioImportFormat,
    pub dimensions: Option<WavExpectation>,
    pub duplicate: Option<usize>,
}

pub(super) struct Plan {
    pub inputs: Vec<Source>,
    pub estimate: ImportEstimate,
}

impl Plan {
    pub fn probe(
        destination: &File,
        sources: &[PathBuf],
        forced: Option<AudioImportFormat>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, StorageError> {
        if !(1..=16).contains(&sources.len()) {
            return Err(StorageError(
                "Choisir de un à seize fichiers WAV, MP3 ou FLAC".into(),
            ));
        }
        let mut inputs: Vec<Source> = Vec::with_capacity(sources.len());
        let mut estimate = ImportEstimate {
            files: sources.len(),
            available_bytes: studio_media::available_bytes(destination),
            ..ImportEstimate::default()
        };
        for source in sources {
            checkpoint(cancelled)?;
            let format = forced
                .or_else(|| AudioImportFormat::from_path(source))
                .ok_or_else(|| StorageError("Choisir un fichier WAV, MP3 ou FLAC".into()))?;
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(O_NOFOLLOW | O_NONBLOCK)
                .open(source)
                .map_err(|e| err("Ouverture de la source audio", e))?;
            let meta = file
                .metadata()
                .map_err(|e| err("Métadonnées de la source audio", e))?;
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_WAV_BYTES {
                return Err(StorageError(
                    "Source audio vide, non régulière ou trop grande".into(),
                ));
            }
            let duplicate = inputs.iter().position(|earlier| {
                earlier.format == format
                    && earlier.meta.dev() == meta.dev()
                    && earlier.meta.ino() == meta.ino()
            });
            let dimensions = match duplicate {
                Some(index) => inputs[index].dimensions,
                None => studio_media::import_dimensions(&mut file, format, cancelled)
                    .map_err(StorageError)?,
            };
            let input = Source {
                file,
                meta,
                format,
                dimensions,
                duplicate,
            };
            estimate.add(&input);
            inputs.push(input);
        }
        Ok(Self { inputs, estimate })
    }

    /// Existing-track estimates can identify WAV copies without decoding. A
    /// compressed item is charged provisionally until its decoded hash exists.
    fn estimate_track(
        &mut self,
        known: &HashSet<String>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), StorageError> {
        use sha2::{Digest, Sha256};
        self.estimate.decoded_bytes = 0;
        let mut seen = HashSet::new();
        let mut block = [0; 65_536];
        for source in &mut self.inputs {
            checkpoint(cancelled)?;
            if source.duplicate.is_some() {
                continue;
            }
            let Some(info) = source.dimensions else {
                continue;
            };
            if source.format == AudioImportFormat::Wav {
                source.file.rewind().map_err(|e| err("Position WAV", e))?;
                let mut digest = Sha256::new();
                let mut remaining = source.meta.len();
                while remaining > 0 {
                    checkpoint(cancelled)?;
                    let n = remaining.min(block.len() as u64) as usize;
                    source
                        .file
                        .read_exact(&mut block[..n])
                        .map_err(|e| err("Lecture WAV", e))?;
                    digest.update(&block[..n]);
                    remaining -= n as u64;
                }
                let hash = format!("{:x}", digest.finalize());
                if known.contains(&hash) || !seen.insert(hash) {
                    continue;
                }
            } else {
                self.estimate.decoded_upper_bound = true;
            }
            self.estimate.decoded_bytes += info.frames * 8;
        }
        Ok(())
    }
}

impl ImportEstimate {
    pub(super) fn include_migration(
        &mut self,
        project: &Directory,
        media: &File,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u64, StorageError> {
        let reserve = journal::migration_backup_bytes(project, cancelled)?;
        if reserve != 0 {
            let device = |file: &File| {
                file.metadata()
                    .map(|m| m.dev())
                    .map_err(|e| err("Volume du projet", e))
            };
            if device(&project.file)? == device(media)? {
                // The compressed snapshot is gone when the journal is written.
                self.peak_bytes = self.peak_bytes.max(self.permanent_bytes + reserve);
            } else {
                studio_media::check_storage(&project.file, reserve).map_err(StorageError)?;
            }
        }
        Ok(reserve)
    }

    fn add(&mut self, input: &Source) {
        // At most sixteen sources, each bounded to MAX_WAV_BYTES and
        // MAX_DECODED_BYTES by import_dimensions before arithmetic.
        if let Some(info) = input.dimensions {
            self.decoded_bytes += info.frames * 8;
        } else {
            self.unknown_durations += 1;
        }
        if input.duplicate.is_some() {
            return;
        }
        let snapshot = match input.format {
            AudioImportFormat::Wav => {
                // The private WAV itself becomes the permanent file by link.
                self.permanent_bytes += input.meta.len();
                0
            }
            AudioImportFormat::Compressed(_) => {
                if let Some(info) = input.dimensions {
                    // Local FFmpeg float32 WAV header including its encoder tag.
                    // Actual length and writes remain authoritative.
                    self.permanent_bytes += 92 + info.frames * u64::from(info.channels) * 4;
                }
                input.meta.len()
            }
        };
        self.peak_bytes = self.peak_bytes.max(self.permanent_bytes + snapshot);
    }

    pub(crate) fn check_disk(&self) -> Result<(), StorageError> {
        if let Some(free) = self.available_bytes
            && self.peak_bytes > free
        {
            return Err(StorageError(format!(
                "Espace disque insuffisant pour le lot. Pic estimé de {} Mio pour {} Mio disponibles.",
                self.peak_bytes.div_ceil(1 << 20),
                free >> 20
            )));
        }
        Ok(())
    }
}

impl DirectoryRepository {
    pub fn estimate_audio_import(
        &self,
        project_dir: &Path,
        sources: &[PathBuf],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ImportEstimate, StorageError> {
        self.estimate_batch(project_dir, sources, None, cancelled)
    }

    pub fn estimate_track_audio_import(
        &self,
        project_dir: &Path,
        sources: &[PathBuf],
        known: &HashSet<String>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ImportEstimate, StorageError> {
        self.estimate_batch(project_dir, sources, Some(known), cancelled)
    }

    fn estimate_batch(
        &self,
        project_dir: &Path,
        sources: &[PathBuf],
        known: Option<&HashSet<String>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ImportEstimate, StorageError> {
        checkpoint(cancelled)?;
        let _guard = self.lock()?;
        let project = Directory::walk(project_dir, MissingDirectory::UseExistingParent)?;
        let exists = project.location
            == std::path::absolute(project_dir).map_err(|e| err("Chemin projet", e))?;
        let media = if exists { project.media(false)? } else { None };
        let destination = media.as_ref().unwrap_or(&project);
        let mut plan = Plan::probe(&destination.file, sources, None, cancelled)?;
        if exists {
            plan.estimate
                .include_migration(&project, &destination.file, cancelled)?;
        }
        if let Some(known) = known {
            plan.estimate_track(known, cancelled)?;
        }
        Ok(plan.estimate)
    }
}
