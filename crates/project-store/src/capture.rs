//! Streaming validation/publication for finalized owned recording WAVs.
use super::*;
use std::io::{Seek, SeekFrom};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublicationStage {
    CopySynced,
    Validated,
    MediaPublished,
    MediaDirSynced,
    TemporaryRemoved,
    FinalDirSynced,
}
fn inject(stage: PublicationStage, fault: Option<PublicationStage>) -> Result<(), StorageError> {
    if Some(stage) == fault {
        Err(StorageError(format!(
            "Faute I/O de publication injectée à {stage:?}"
        )))
    } else {
        Ok(())
    }
}
impl DirectoryRepository {
    pub fn publish_recorded_wav(
        &self,
        root: &Path,
        source: &Path,
    ) -> Result<MediaAsset, StorageError> {
        self.publish_recorded_wav_impl(root, source, None)
    }
    fn publish_recorded_wav_impl(
        &self,
        root: &Path,
        source: &Path,
        fault: Option<PublicationStage>,
    ) -> Result<MediaAsset, StorageError> {
        let _guard = self.lock()?;
        let directory = Directory::open(root, true)?;
        if directory.regular_exists("project.json")? {
            // In particular, never publish into a newer/incompatible project.
            Self::read_manifest_data(&directory, "project.json")?;
        }
        let parent = Directory::open(
            source
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
            false,
        )?;
        let filename = source
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| StorageError("Nom du WAV enregistré invalide".into()))?;
        let source_file = parent.open_regular(filename)?;
        let source_len = source_file
            .metadata()
            .map_err(|e| err("Dimensions de prise", e))?
            .len();
        if source_len > MAX_WAV_BYTES {
            return Err(StorageError("WAV enregistré trop grand".into()));
        }
        let media = directory
            .media(true)?
            .ok_or_else(|| StorageError("Médias absents".into()))?;
        let mut temporary = Temporary::new(&media, "capture")?;
        let count = std::io::copy(
            &mut source_file.take(MAX_WAV_BYTES + 1),
            &mut temporary.file,
        )
        .map_err(|e| err("Copie de prise", e))?;
        if count != source_len || count > MAX_WAV_BYTES {
            return Err(StorageError("Prise modifiée/agrandie pendant copie".into()));
        }
        temporary
            .file
            .sync_all()
            .map_err(|e| err("Synchronisation de prise", e))?;
        inject(PublicationStage::CopySynced, fault)?;
        let (sample_rate, channels, frames) = validate_finalized(&mut temporary.file)?;
        let hash = content_hash(&temporary.path).map_err(|e| err("Empreinte de prise", e))?;
        let name = format!("{hash}.wav");
        let asset = MediaAsset::new(
            AssetId::new(0),
            hash.clone(),
            format!("media/{name}"),
            sample_rate,
            channels,
            SourceFrame(frames),
        )
        .map_err(|e| err("Média de prise invalide", e))?;
        inject(PublicationStage::Validated, fault)?;
        match fs::hard_link(&temporary.path, media.path(&name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                media.regular_exists(&name)?;
                if content_hash(&media.path(&name)).map_err(|e| err("Collision de prise", e))?
                    != hash
                {
                    return Err(StorageError(
                        "Média de prise altéré : aucun remplacement effectué".into(),
                    ));
                }
                media
                    .open_regular(&name)?
                    .sync_all()
                    .map_err(|e| err("Synchronisation prise existante", e))?;
            }
            Err(e) => return Err(err("Publication de prise immuable", e)),
        }
        inject(PublicationStage::MediaPublished, fault)?;
        media.sync()?;
        inject(PublicationStage::MediaDirSynced, fault)?;
        fs::remove_file(&temporary.path).map_err(|e| err("Retrait temporaire de prise", e))?;
        temporary.published = true;
        inject(PublicationStage::TemporaryRemoved, fault)?;
        media.sync()?;
        inject(PublicationStage::FinalDirSynced, fault)?;
        Ok(asset)
    }
}

/// Scan RIFF structure before the sample iterator: a short data chunk, duplicate
/// data or inconsistent RIFF size must not silently turn a partial take into a media.
fn validate_finalized(file: &mut File) -> Result<(u32, u16, u64), StorageError> {
    let len = file
        .metadata()
        .map_err(|e| err("Dimensions WAV enregistré", e))?
        .len();
    file.seek(SeekFrom::Start(0))
        .map_err(|e| err("Début WAV", e))?;
    let mut riff = [0; 12];
    file.read_exact(&mut riff)
        .map_err(|e| err("En-tête WAV incomplet", e))?;
    if &riff[..4] != b"RIFF"
        || &riff[8..] != b"WAVE"
        || u64::from(u32::from_le_bytes(riff[4..8].try_into().expect("4 bytes"))) + 8 != len
    {
        return Err(StorageError(
            "RIFF enregistré non finalisé ou longueur incohérente".into(),
        ));
    }
    let mut cursor = 12_u64;
    let mut data_bytes = None;
    let mut fmt_found = false;
    let mut chunks = 0;
    while cursor < len {
        chunks += 1;
        if chunks > 4096 || len - cursor < 8 {
            return Err(StorageError("Chunks WAV excessifs/incomplets".into()));
        }
        file.seek(SeekFrom::Start(cursor))
            .map_err(|e| err("Chunk WAV", e))?;
        let mut header = [0; 8];
        file.read_exact(&mut header)
            .map_err(|e| err("En-tête chunk WAV", e))?;
        let size = u64::from(u32::from_le_bytes(header[4..].try_into().expect("4 bytes")));
        let end = cursor
            .checked_add(8)
            .and_then(|n| n.checked_add(size))
            .and_then(|n| n.checked_add(size % 2))
            .filter(|n| *n <= len)
            .ok_or_else(|| StorageError("Chunk WAV dépassant le fichier".into()))?;
        if &header[..4] == b"fmt " {
            if fmt_found || !(16..=128).contains(&size) {
                return Err(StorageError("Format WAV dupliqué/invalide".into()));
            }
            fmt_found = true;
        } else if &header[..4] == b"data" && (data_bytes.replace(size).is_some() || !fmt_found) {
            return Err(StorageError("Audio WAV dupliqué/avant format".into()));
        }
        cursor = end;
    }
    let data_bytes = data_bytes.ok_or_else(|| StorageError("Aucune donnée audio WAV".into()))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|e| err("Scan WAV", e))?;
    let mut reader = hound::WavReader::new(file).map_err(|e| err("Format WAV enregistré", e))?;
    let spec = reader.spec();
    if spec.sample_format != hound::SampleFormat::Float
        || spec.bits_per_sample != 32
        || !(1..=2).contains(&spec.channels)
        || !(8000..=192000).contains(&spec.sample_rate)
        || data_bytes == 0
        || data_bytes % (u64::from(spec.channels) * 4) != 0
    {
        return Err(StorageError(
            "Prise : WAV float32 mono/stéréo 8..192 kHz non vide requis".into(),
        ));
    }
    let frames = data_bytes / (u64::from(spec.channels) * 4);
    if frames > (u64::from(spec.sample_rate) * 3600).min(MAX_DECODED_BYTES / 8)
        || u64::from(reader.len()) != frames * u64::from(spec.channels)
    {
        return Err(StorageError(
            "Prise dépassant 1 h/512 MiB stéréo ou dimensions incohérentes".into(),
        ));
    }
    let mut samples = 0_u64;
    for sample in reader.samples::<f32>() {
        if !sample
            .map_err(|e| err("Samples WAV incomplets", e))?
            .is_finite()
        {
            return Err(StorageError("Sample de prise non fini".into()));
        }
        samples += 1;
    }
    if samples != frames * u64::from(spec.channels) {
        return Err(StorageError("Nombre de samples de prise incomplet".into()));
    }
    Ok((spec.sample_rate, spec.channels, frames))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_faults_never_return_receipt_or_delete_source_and_retry_is_safe() {
        use PublicationStage::*;
        for stage in [
            CopySynced,
            Validated,
            MediaPublished,
            MediaDirSynced,
            TemporaryRemoved,
            FinalDirSynced,
        ] {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "studio-capture-publish-fault-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir(&path).unwrap();
            let source = path.join("original.wav");
            let mut writer = hound::WavWriter::create(
                &source,
                hound::WavSpec {
                    channels: 2,
                    sample_rate: 48000,
                    bits_per_sample: 32,
                    sample_format: hound::SampleFormat::Float,
                },
            )
            .unwrap();
            for sample in [0.25_f32, -0.5, 0.1, -0.2] {
                writer.write_sample(sample).unwrap();
            }
            writer.finalize().unwrap();
            let original = fs::read(&source).unwrap();
            let repo = DirectoryRepository::new();
            let root = path.join("project");
            assert!(
                repo.publish_recorded_wav_impl(&root, &source, Some(stage))
                    .unwrap_err()
                    .0
                    .contains("injectée")
            );
            assert_eq!(fs::read(&source).unwrap(), original);
            let asset = repo.publish_recorded_wav(&root, &source).unwrap();
            assert_eq!(
                fs::read(root.join(asset.relative_path())).unwrap(),
                original
            );
            assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
            fs::remove_dir_all(path).unwrap();
        }
    }
}
