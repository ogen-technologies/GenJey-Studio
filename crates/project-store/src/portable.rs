//! Exclusive publication of new projects and portable frozen snapshots. Runs on the repository's control/I/O worker.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::{BufReader, Seek, SeekFrom},
    os::unix::fs::DirBuilderExt,
    sync::atomic::AtomicBool,
};
use studio_realtime_contracts::ProjectRevision;

/// Confirms that all media, the frozen manifest and their directory entries have
/// been synced. No historical journal, caches or third-party binaries are copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableCopyReceipt {
    pub revision: ProjectRevision,
    pub destination: PathBuf,
    pub media_files: usize,
    pub media_bytes: u64,
}

fn cancelled(cancel: &AtomicBool) -> Result<(), StorageError> {
    if cancel.load(Ordering::Relaxed) {
        Err(StorageError("Opération annulée".into()))
    } else {
        Ok(())
    }
}

fn child(directory: &Directory, name: &OsStr) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", directory.file.as_raw_fd())).join(name)
}

/// Only entries exclusively created by this operation are eligible for cleanup.
/// Held directory descriptors prevent an ancestor replacement redirecting I/O.
/// As with the repository, simultaneous writers into this directory are not
/// supported; observed replacements are preserved and reported, never followed.
struct CopyDirectory {
    parent: Directory,
    name: OsString,
    root: std::sync::Arc<Directory>,
    media: Option<Directory>,
    files: Vec<(OsString, File)>,
    manifest: Vec<(OsString, File)>,
    committed: bool,
    remove_root_on_failure: bool,
}

impl CopyDirectory {
    fn create(parent: Directory, name: OsString) -> Result<Self, StorageError> {
        let path = child(&parent, &name);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| err("Dossier de destination déjà présent ou inaccessible", e))?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_DIRECTORY | O_NOFOLLOW)
            .open(&path)
            .map_err(|e| err("Ouverture du dossier de destination", e))?;
        if !identity_matches(&path, &file) {
            return Err(StorageError("Dossier de destination remplacé".into()));
        }
        // Protect the directory before any files are written. A simultaneous
        // desktop open cannot mistake it for an empty working directory.
        ProjectLease::lock_file(&file)?;
        let root = std::sync::Arc::new(Directory {
            file,
            location: parent.location.join(&name),
        });
        Ok(Self {
            parent,
            name,
            root,
            media: None,
            files: Vec::new(),
            manifest: Vec::new(),
            committed: false,
            remove_root_on_failure: true,
        })
    }

    fn create_media(&mut self) -> Result<(), StorageError> {
        let path = self.root.path("media");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| err("Création des médias autonomes", e))?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_DIRECTORY | O_NOFOLLOW)
            .open(&path)
            .map_err(|e| err("Ouverture des médias autonomes", e))?;
        if !identity_matches(&path, &file) {
            return Err(StorageError("Dossier des médias autonomes remplacé".into()));
        }
        self.media = Some(Directory {
            file,
            location: self.root.location.join("media"),
        });
        Ok(())
    }

    fn validate_ownership(&self) -> Result<(), StorageError> {
        if !identity_matches(&child(&self.parent, &self.name), &self.root.file) {
            return Err(StorageError(
                "Dossier de destination déplacé ou remplacé".into(),
            ));
        }
        if let Some(media) = &self.media
            && (!identity_matches(&self.root.path("media"), &media.file)
                || self
                    .files
                    .iter()
                    .any(|(name, file)| !identity_matches(&child(media, name), file)))
        {
            return Err(StorageError("Média autonome déplacé ou remplacé".into()));
        }
        if self
            .manifest
            .iter()
            .any(|(name, file)| !identity_matches(&child(&self.root, name), file))
        {
            return Err(StorageError(
                "Manifeste autonome déplacé ou remplacé".into(),
            ));
        }
        Ok(())
    }
}

impl Drop for CopyDirectory {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for (name, file) in &self.manifest {
            let path = child(&self.root, name);
            if identity_matches(&path, file) {
                let _ = fs::remove_file(path);
            }
        }
        if let Some(media) = &self.media {
            for (name, file) in &self.files {
                let path = child(media, name);
                if identity_matches(&path, file) {
                    let _ = fs::remove_file(path);
                }
            }
            let _ = media.sync();
            if identity_matches(&self.root.path("media"), &media.file) {
                // remove_dir refuses foreign files, unlike remove_dir_all.
                let _ = fs::remove_dir(self.root.path("media"));
            }
        }
        let _ = self.root.sync();
        let path = child(&self.parent, &self.name);
        if self.remove_root_on_failure && identity_matches(&path, &self.root.file) {
            let _ = fs::remove_dir(path);
        }
        let _ = self.parent.sync();
    }
}

fn publish_manifest(
    copy: &mut CopyDirectory,
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Result<(), StorageError> {
    cancelled(cancel)?;
    copy.validate_ownership()?;
    let temporary_name = OsString::from(format!(
        ".studio-portable-manifest-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let manifest = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(child(&copy.root, &temporary_name))
        .map_err(|e| err("Création du manifeste temporaire", e))?;
    copy.manifest.push((temporary_name.clone(), manifest));
    let manifest = &mut copy.manifest.last_mut().expect("just inserted").1;
    manifest
        .write_all(bytes)
        .map_err(|e| err("Écriture du manifeste", e))?;
    manifest
        .sync_all()
        .map_err(|e| err("Synchronisation du manifeste", e))?;
    let published_handle = manifest
        .try_clone()
        .map_err(|e| err("Référence du manifeste", e))?;
    cancelled(cancel)?;
    copy.validate_ownership()?;
    // hard_link publishes a complete manifest exclusively; unlike rename it
    // cannot replace a foreign project.json appearing during the operation.
    fs::hard_link(
        child(&copy.root, &temporary_name),
        copy.root.path("project.json"),
    )
    .map_err(|e| err("Publication exclusive du manifeste", e))?;
    copy.manifest
        .push((OsString::from("project.json"), published_handle));
    fs::remove_file(child(&copy.root, &temporary_name))
        .map_err(|e| err("Nettoyage du manifeste temporaire", e))?;
    copy.manifest.remove(0);
    copy.validate_ownership()?;
    copy.root.sync()?;
    copy.parent.sync()?;
    copy.committed = true;
    Ok(())
}

impl DirectoryRepository {
    /// Pure validation shared by the desktop and the worker. The caller passes
    /// a decoded absolute local path, never a URL or an encoded file name.
    pub fn new_project_destination(parent: &Path, name: &str) -> Result<PathBuf, StorageError> {
        if !parent.is_absolute()
            || parent
                .to_str()
                .is_none_or(|p| p.starts_with("//") || p.chars().any(char::is_control))
            || parent
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(StorageError(
                "Dossier parent local absolu sans traversée requis".into(),
            ));
        }
        if name.trim().is_empty()
            || matches!(name, "." | "..")
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
            || name.len() > 255
        {
            return Err(StorageError(
                "Nom de dossier invalide (255 octets maximum, sans séparateur)".into(),
            ));
        }
        let destination = parent.join(name);
        if destination.join("project.json").as_os_str().len() >= 4096 {
            return Err(StorageError("Chemin de projet trop long".into()));
        }
        Ok(destination)
    }

    /// The initial revision must be the empty document produced by the
    /// application. Never reuse an existing project or save over its manifest.
    /// On failure only our own manifest files may be removed, never a folder.
    pub fn create_empty_project(
        &self,
        parent: &Path,
        snapshot: &ProjectSnapshot,
        cancel: &AtomicBool,
    ) -> Result<SaveReceipt, StorageError> {
        self.create_empty_project_leased(parent, snapshot, cancel)
            .map(|(receipt, _)| receipt)
    }

    /// Transfer the original lock to the editor without an unlock/relock gap.
    pub fn create_empty_project_leased(
        &self,
        parent: &Path,
        snapshot: &ProjectSnapshot,
        cancel: &AtomicBool,
    ) -> Result<(SaveReceipt, ProjectLease), StorageError> {
        let _guard = self.lock()?;
        cancelled(cancel)?;
        let name = snapshot.document.name();
        let destination = Self::new_project_destination(parent, name)?;
        let empty = studio_domain::ProjectDocument::with_id(name, snapshot.document.id())
            .map_err(|e| err("Nouveau projet invalide", e))?;
        if snapshot.revision != ProjectRevision(0) || snapshot.document != empty {
            return Err(StorageError(
                "Une révision initiale vide est requise".into(),
            ));
        }
        let bytes = Self::serialize_bounded(snapshot, false, MAX_MANIFEST_BYTES)?;
        let parent = Directory::open(parent, false)?;
        cancelled(cancel)?;
        let mut copy = CopyDirectory::create(parent, OsString::from(name))?;
        copy.remove_root_on_failure = false;
        publish_manifest(&mut copy, &bytes, cancel)?;
        Ok((
            SaveReceipt {
                revision: snapshot.revision,
                manifest_path: destination.join("project.json"),
                durable: true,
            },
            ProjectLease(copy.root.clone()),
        ))
    }

    /// Copies every asset of a frozen revision into a new project directory.
    /// Progress counts unique encoded media bytes copied, not decoded samples;
    /// validation and final durable publication follow the last byte. The parent
    /// must already exist. Existing destinations, links and parent traversals
    /// are refused. A successful receipt wins cancellation after publication.
    pub fn prepare_portable_copy(
        &self,
        source: &Path,
        snapshot: &ProjectSnapshot,
        destination: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<PortableCopyReceipt, StorageError> {
        let _guard = self.lock()?;
        cancelled(cancel)?;
        Self::validate(snapshot)?;
        let bytes = Self::serialize_bounded(snapshot, false, MAX_MANIFEST_BYTES)?;
        let source = Directory::open(source, false)?;
        if destination
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return Err(StorageError(
                "Traversée parent de la copie autonome refusée".into(),
            ));
        }
        let absolute = if destination.is_absolute() {
            destination.to_owned()
        } else {
            std::env::current_dir()
                .map_err(|e| err("Répertoire courant", e))?
                .join(destination)
        };
        let name = absolute
            .file_name()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| StorageError("Nom du nouveau dossier autonome requis".into()))?
            .to_owned();
        let parent = Directory::open(
            absolute
                .parent()
                .ok_or_else(|| StorageError("Parent de la copie autonome requis".into()))?,
            false,
        )?;
        if parent.location.starts_with(&source.location) {
            return Err(StorageError(
                "La copie autonome doit être hors du projet source".into(),
            ));
        }

        // Include the whole canonical asset table, not just arrangement clips:
        // takes, launcher content and sample devices can be its sole consumers.
        let source_media = source.media(false)?;
        let mut assets: BTreeMap<String, (&MediaAsset, u64)> = BTreeMap::new();
        let mut total = 0_u64;
        for asset in snapshot.document.assets() {
            cancelled(cancel)?;
            let name = format!("{}.wav", asset.hash());
            if let Some((previous, _)) = assets.get(&name) {
                if previous.sample_rate() != asset.sample_rate()
                    || previous.channels() != asset.channels()
                    || previous.frames() != asset.frames()
                {
                    return Err(StorageError(
                        "Métadonnées contradictoires pour le même média".into(),
                    ));
                }
                continue;
            }
            let media = source_media
                .as_ref()
                .ok_or_else(|| StorageError(format!("Média absent : {}", asset.relative_path())))?;
            let file = media.open_regular(&name)?;
            let size = file
                .metadata()
                .map_err(|e| err("Dimensions du média autonome", e))?
                .len();
            if size == 0 || size > MAX_WAV_BYTES {
                return Err(StorageError(format!(
                    "Média vide ou trop grand : {}",
                    asset.relative_path()
                )));
            }
            total = total
                .checked_add(size)
                .ok_or_else(|| StorageError("Volume de copie autonome débordant".into()))?;
            assets.insert(name, (asset, size));
        }
        studio_media::check_storage(&parent.file, total.saturating_add(bytes.len() as u64))
            .map_err(StorageError)?;
        progress(0, total);
        cancelled(cancel)?;
        let mut copy = CopyDirectory::create(parent, name)?;
        if !assets.is_empty() {
            copy.create_media()?;
        }
        let mut copied = 0_u64;
        let mut block = [0_u8; 65_536];
        for (name, (asset, size)) in &assets {
            cancelled(cancel)?;
            let source_media = source_media
                .as_ref()
                .ok_or_else(|| StorageError("Dossier médias source absent".into()))?;
            let mut input = source_media.open_regular(name)?;
            if input
                .metadata()
                .map_err(|e| err("Dimensions du média source", e))?
                .len()
                != *size
            {
                return Err(StorageError(
                    "Média source modifié pendant la préparation".into(),
                ));
            }
            let media = copy
                .media
                .as_ref()
                .ok_or_else(|| StorageError("Dossier médias autonome absent".into()))?;
            let output = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(O_NOFOLLOW)
                .open(media.path(name))
                .map_err(|e| err("Création du média autonome", e))?;
            copy.files.push((OsString::from(name), output));
            let output = &mut copy.files.last_mut().expect("just inserted").1;
            let mut hasher = Sha256::new();
            let mut count = 0_u64;
            loop {
                cancelled(cancel)?;
                let read = input
                    .read(&mut block)
                    .map_err(|e| err("Lecture du média source", e))?;
                if read == 0 {
                    break;
                }
                count += read as u64;
                if count > *size {
                    return Err(StorageError("Média source agrandi pendant la copie".into()));
                }
                output
                    .write_all(&block[..read])
                    .map_err(|e| err("Écriture du média autonome", e))?;
                hasher.update(&block[..read]);
                copied += read as u64;
                progress(copied, total);
            }
            if count != *size || format!("{:x}", hasher.finalize()) != asset.hash() {
                return Err(StorageError(format!(
                    "Empreinte/dimensions média différentes : {}",
                    asset.relative_path()
                )));
            }
            validate_wav(output, asset, cancel)?;
            output
                .sync_all()
                .map_err(|e| err("Synchronisation du média autonome", e))?;
        }
        if let Some(media) = &copy.media {
            media.sync()?;
        }
        publish_manifest(&mut copy, &bytes, cancel)?;
        Ok(PortableCopyReceipt {
            revision: snapshot.revision,
            destination: copy.root.location.clone(),
            media_files: assets.len(),
            media_bytes: total,
        })
    }
}

/// Checks dimensions and every sample with bounded memory. No decoded project-
/// sized Vec is needed just to make an autonomous copy.
fn validate_wav(
    file: &mut File,
    asset: &MediaAsset,
    cancel: &AtomicBool,
) -> Result<(), StorageError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|e| err("Début du WAV autonome", e))?;
    let mut reader = hound::WavReader::new(BufReader::with_capacity(65_536, file))
        .map_err(|e| err("Format WAV autonome", e))?;
    let spec = reader.spec();
    let expected = asset.frames().0 * u64::from(asset.channels());
    if spec.sample_rate != asset.sample_rate()
        || spec.channels != asset.channels()
        || u64::from(reader.len()) != expected
        || u64::from(reader.duration()) != asset.frames().0
        || !matches!(
            (spec.sample_format, spec.bits_per_sample),
            (hound::SampleFormat::Int, 8 | 16 | 24 | 32) | (hound::SampleFormat::Float, 32)
        )
    {
        return Err(StorageError(format!(
            "Métadonnées WAV différentes : {}",
            asset.relative_path()
        )));
    }
    let mut count = 0_u64;
    match spec.sample_format {
        hound::SampleFormat::Int => {
            for sample in reader.samples::<i32>() {
                if count.is_multiple_of(4096) {
                    cancelled(cancel)?;
                }
                sample.map_err(|e| err("Échantillon PCM autonome incomplet", e))?;
                count += 1;
            }
        }
        hound::SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                if count.is_multiple_of(4096) {
                    cancelled(cancel)?;
                }
                if !sample
                    .map_err(|e| err("Échantillon float autonome incomplet", e))?
                    .is_finite()
                {
                    return Err(StorageError("Échantillon WAV autonome non fini".into()));
                }
                count += 1;
            }
        }
    }
    if count != expected {
        return Err(StorageError(
            "WAV autonome tronqué ou canaux incomplets".into(),
        ));
    }
    cancelled(cancel)
}
