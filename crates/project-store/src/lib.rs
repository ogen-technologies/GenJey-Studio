//! Linux directory projects: immutable WAV assets and atomic, synced manifests.
//! All methods belong to a control/I/O thread. There is no audio-thread I/O here.
//! A receipt confirms manifest and directory sync; unjournaled GUI edits are not
//! acknowledged durable. A checksummed autonomous snapshot journal supports recovery.
mod audio_import;
pub use audio_import::{ImportBudget, ImportEstimate, ImportedAudio};
mod capture;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use studio_application::{
    JournalReceipt, ProjectRepository, RecoveryReceipt, SaveReceipt, StorageError,
};
mod journal;
mod lease;
mod migration;
mod portable;
pub use lease::ProjectLease;
pub use portable::PortableCopyReceipt;
use studio_domain::{AssetId, MediaAsset, ProjectSnapshot};
#[cfg(test)]
use studio_media::decode_wav;
use studio_media::{MAX_DECODED_BYTES, MAX_WAV_BYTES, content_hash};
use studio_realtime_contracts::SourceFrame;

// Schema 2 compact JSON fits below 29,187,072 bytes at the domain maxima:
// 100k notes (160 bytes each), 2k pattern headers (4096), 128 tracks (4096),
// 2k clips/assets (512 each), 2k placements (128), root (4096),
// 128 devices (512 overhead + 16 pads x 1024 each, including 6x name64 escaping).
// This includes 6x escaping of 512-byte names and 64-byte track colors, 20-byte
// integers and 24-byte finite f32 values. Keep the compact fallback below.
const MAX_MANIFEST_BYTES: u64 = 32 * 1024 * 1024;
const O_NOFOLLOW: i32 = 0x20000;
const O_DIRECTORY: i32 = 0x10000;
const O_NONBLOCK: i32 = 0x800;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn err(context: &str, e: impl std::fmt::Display) -> StorageError {
    StorageError(format!("{context} : {e}"))
}

/// An open directory anchors every child operation to its inode. The Linux
/// /proc/self/fd path avoids following a replaced ancestor; O_NOFOLLOW protects
/// each child we open. No process-global chdir or unsafe/native handles needed.
struct Directory {
    file: File,
    location: PathBuf,
}
enum MissingDirectory {
    Reject,
    Create,
    UseExistingParent,
}
impl Directory {
    fn path(&self, name: &str) -> PathBuf {
        debug_assert!(!name.is_empty() && !name.contains('/') && name != "." && name != "..");
        PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd())).join(name)
    }
    fn sync(&self) -> Result<(), StorageError> {
        self.file
            .sync_all()
            .map_err(|e| err("Synchronisation du répertoire projet", e))
    }
    fn open(location: &Path, create: bool) -> Result<Self, StorageError> {
        Self::walk(
            location,
            if create {
                MissingDirectory::Create
            } else {
                MissingDirectory::Reject
            },
        )
    }
    fn walk(location: &Path, missing: MissingDirectory) -> Result<Self, StorageError> {
        let absolute = if location.is_absolute() {
            location.to_owned()
        } else {
            std::env::current_dir()
                .map_err(|e| err("Répertoire courant", e))?
                .join(location)
        };
        if absolute
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(StorageError(
                "Traversée parent du dossier projet refusée".into(),
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_DIRECTORY | O_NOFOLLOW)
            .open("/")
            .map_err(|e| err("Ouverture racine Linux", e))?;
        let mut directory = Self {
            file,
            location: PathBuf::from("/"),
        };
        for component in absolute.components() {
            if let Component::Normal(name) = component {
                // OsStr may not be UTF-8. This path is a local directory location,
                // never serialized into the project or used as a media identity.
                let path = PathBuf::from(format!("/proc/self/fd/{}", directory.file.as_raw_fd()))
                    .join(name);
                let mut options = OpenOptions::new();
                options.read(true).custom_flags(O_DIRECTORY | O_NOFOLLOW);
                let file = match options.open(&path) {
                    Ok(file) => file,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        match missing {
                            MissingDirectory::Reject => {
                                return Err(err("Dossier projet absent", e));
                            }
                            MissingDirectory::UseExistingParent => return Ok(directory),
                            MissingDirectory::Create => {}
                        }
                        match fs::create_dir(&path) {
                            Ok(()) => directory.sync()?,
                            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                            Err(e) => return Err(err("Création du dossier projet", e)),
                        }
                        options
                            .open(&path)
                            .map_err(|e| err("Dossier projet créé", e))?
                    }
                    Err(e) => {
                        return Err(err(
                            "Dossier projet absent, non régulier ou lien symbolique",
                            e,
                        ));
                    }
                };
                directory = Self {
                    file,
                    location: directory.location.join(name),
                };
            }
        }
        Ok(directory)
    }
    fn media(&self, create: bool) -> Result<Option<Self>, StorageError> {
        let path = self.path("media");
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(O_DIRECTORY | O_NOFOLLOW);
        let file = match options.open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                match fs::create_dir(&path) {
                    Ok(()) => self.sync()?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(err("Création du dossier médias", e)),
                }
                options
                    .open(&path)
                    .map_err(|e| err("Dossier médias créé", e))?
            }
            Err(e) => return Err(err("Dossier médias non régulier ou lien symbolique", e)),
        };
        Ok(Some(Self {
            file,
            location: self.location.join("media"),
        }))
    }
    fn regular_exists(&self, name: &str) -> Result<bool, StorageError> {
        match fs::symlink_metadata(self.path(name)) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => Ok(true),
            Ok(_) => Err(StorageError(format!(
                "Entrée projet non régulière ou lien symbolique : {name}"
            ))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(err("Inspection d'une entrée projet", e)),
        }
    }
    fn open_regular(&self, name: &str) -> Result<File, StorageError> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(self.path(name))
            .map_err(|e| err("Ouverture d'une entrée projet", e))?;
        if !file
            .metadata()
            .map_err(|e| err("Dimensions d'une entrée projet", e))?
            .is_file()
        {
            return Err(StorageError("Entrée projet non régulière".into()));
        }
        Ok(file)
    }
}

fn identity_matches(path: &Path, file: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(actual) = fs::symlink_metadata(path) else {
        return false;
    };
    let Ok(expected) = file.metadata() else {
        return false;
    };
    !actual.file_type().is_symlink()
        && actual.dev() == expected.dev()
        && actual.ino() == expected.ino()
}

struct Temporary {
    path: PathBuf,
    file: File,
    published: bool,
}
impl Temporary {
    fn new(directory: &Directory, role: &str) -> Result<Self, StorageError> {
        for _ in 0..64 {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = directory.path(&format!(
                ".studio-{role}-{}-{sequence}.tmp",
                std::process::id()
            ));
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .custom_flags(O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file,
                        published: false,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(err("Création du temporaire projet", e)),
            }
        }
        Err(StorageError(
            "Trop de collisions de fichiers temporaires".into(),
        ))
    }
    fn write_synced(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.file
            .write_all(bytes)
            .map_err(|e| err("Écriture du manifeste", e))?;
        self.file
            .sync_all()
            .map_err(|e| err("Synchronisation du manifeste", e))
    }
    fn publish(mut self, destination: &Path) -> Result<(), StorageError> {
        fs::rename(&self.path, destination)
            .map_err(|e| err("Publication atomique du manifeste", e))?;
        self.published = true;
        Ok(())
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.published && identity_matches(&self.path, &self.file) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SaveStage {
    NewManifestSynced,
    PreviousSynced,
    PreviousPublished,
    ManifestPublished,
    DirectorySynced,
}
fn interrupted(stage: SaveStage, fault: Option<SaveStage>) -> Result<(), StorageError> {
    if fault == Some(stage) {
        Err(StorageError(format!("Interruption de test à {stage:?}")))
    } else {
        Ok(())
    }
}

/// Serializes operations from this repository instance, including journal
/// preparation, manifest publication and compaction. A project has one writer;
/// all its operations must use the same instance (as the project worker does).
/// The desktop editor also holds a ProjectLease across operations. Other
/// writers must cooperate with that advisory lock or serialize externally.
#[derive(Default)]
pub struct DirectoryRepository {
    gate: Mutex<()>,
}
/// Validated once during an operation; original bytes remain available for the
/// exact previous generation and migration backup. Never cached across saves.
struct LoadedManifest {
    snapshot: ProjectSnapshot,
    bytes: Vec<u8>,
    legacy: bool,
}
impl DirectoryRepository {
    pub const fn new() -> Self {
        Self {
            gate: Mutex::new(()),
        }
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, ()>, StorageError> {
        self.gate
            .lock()
            .map_err(|_| StorageError("Verrou de stockage empoisonné ; réouvrir le projet".into()))
    }
    fn validate(snapshot: &ProjectSnapshot) -> Result<(), StorageError> {
        snapshot
            .document
            .validate()
            .map_err(|e| err("Projet invalide", e))?;
        let total = snapshot
            .document
            .assets()
            .iter()
            .try_fold(0_u64, |sum, a| {
                sum.checked_add(a.frames().0.checked_mul(8)?)
            })
            .ok_or_else(|| StorageError("Dimensions médias débordantes".into()))?;
        if total > studio_domain::MAX_PROJECT_DECODED_BYTES {
            return Err(StorageError(
                "Budget cumulé des médias du projet dépassé".into(),
            ));
        }
        Ok(())
    }
    fn serialize_bounded(
        snapshot: &ProjectSnapshot,
        pretty: bool,
        limit: u64,
    ) -> Result<Vec<u8>, StorageError> {
        struct BoundedJson {
            bytes: Vec<u8>,
            limit: usize,
        }
        impl Write for BoundedJson {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
                    return Err(std::io::Error::other(
                        "Snapshot dépassant la limite de sérialisation",
                    ));
                }
                let needed = self.bytes.len() + bytes.len();
                if needed > self.bytes.capacity() {
                    let target = self
                        .bytes
                        .capacity()
                        .max(256)
                        .saturating_mul(2)
                        .min(self.limit)
                        .max(needed);
                    self.bytes
                        .try_reserve_exact(target - self.bytes.len())
                        .map_err(std::io::Error::other)?;
                }
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut writer = BoundedJson {
            bytes: Vec::new(),
            limit: limit as usize,
        };
        if pretty {
            serde_json::to_writer_pretty(&mut writer, snapshot)
        } else {
            serde_json::to_writer(&mut writer, snapshot)
        }
        .map_err(|e| err("Sérialisation snapshot bornée", e))?;
        Ok(writer.bytes)
    }
    fn read_manifest(
        directory: &Directory,
        name: &str,
    ) -> Result<(ProjectSnapshot, Vec<u8>), StorageError> {
        let manifest = Self::read_manifest_data(directory, name)?;
        Ok((manifest.snapshot, manifest.bytes))
    }
    fn read_manifest_data(
        directory: &Directory,
        name: &str,
    ) -> Result<LoadedManifest, StorageError> {
        let file = directory.open_regular(name)?;
        let size = file
            .metadata()
            .map_err(|e| err("Taille manifeste", e))?
            .len();
        if size > MAX_MANIFEST_BYTES {
            return Err(StorageError("Manifeste dépassant 32 MiB".into()));
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size as usize)
            .map_err(|e| err("Mémoire manifeste", e))?;
        file.take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| err("Lecture manifeste", e))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(StorageError("Manifeste agrandi au-delà de 32 MiB".into()));
        }
        let decoded = migration::decode_snapshot(&bytes)
            .map_err(|e| err("Format manifeste non supporté", e))?;
        Self::validate(&decoded.snapshot)?;
        Ok(LoadedManifest {
            snapshot: decoded.snapshot,
            bytes,
            legacy: decoded.legacy,
        })
    }
    fn verify_media(
        directory: &Directory,
        snapshot: &ProjectSnapshot,
        verify_contents: bool,
    ) -> Result<Vec<String>, StorageError> {
        let mut missing = Vec::new();
        let media = directory.media(false)?;
        for asset in snapshot.document.assets() {
            // Domain validation requires exactly media/<64 hex digits>.wav.
            let name = format!("{}.wav", asset.hash());
            let Some(ref media) = media else {
                missing.push(asset.relative_path().to_owned());
                continue;
            };
            if !media.regular_exists(&name)? {
                missing.push(asset.relative_path().to_owned());
                continue;
            }
            if verify_contents {
                let mut file = media.open_regular(&name)?;
                let checked = studio_media::inspect_import_wav(&mut file, 0, &|| false)
                    .map_err(|e| err("Vérification média", e))?;
                if checked.hash != asset.hash() {
                    return Err(StorageError(format!(
                        "Empreinte média différente : {}",
                        asset.relative_path()
                    )));
                }
                if checked.dimensions.sample_rate != asset.sample_rate()
                    || checked.dimensions.channels != asset.channels()
                    || checked.dimensions.frames != asset.frames().0
                {
                    return Err(StorageError(format!(
                        "Métadonnées média différentes : {}",
                        asset.relative_path()
                    )));
                }
            }
        }
        Ok(missing)
    }
    fn sync_available_media(
        directory: &Directory,
        snapshot: &ProjectSnapshot,
    ) -> Result<(), StorageError> {
        if let Some(media) = directory.media(false)? {
            for asset in snapshot.document.assets() {
                let name = format!("{}.wav", asset.hash());
                if media.regular_exists(&name)? {
                    media
                        .open_regular(&name)?
                        .sync_all()
                        .map_err(|e| err("Synchronisation dépendance média", e))?;
                }
            }
            media.sync()?;
        }
        Ok(())
    }
    /// Missing media remain in the canonical snapshot. UI can report these exact
    /// relative references without dropping clips or remapping ambiguous filenames.
    pub fn missing_media(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
    ) -> Result<Vec<String>, StorageError> {
        let _guard = self.lock()?;
        Self::validate(snapshot)?;
        let directory = Directory::open(location, false)?;
        Self::verify_media(&directory, snapshot, false)
    }
    fn save_impl(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
        fault: Option<SaveStage>,
    ) -> Result<SaveReceipt, StorageError> {
        Self::validate(snapshot)?;
        let bytes = match Self::serialize_bounded(snapshot, true, MAX_MANIFEST_BYTES) {
            Ok(bytes) => bytes,
            Err(e)
                if e.0
                    .contains("Snapshot dépassant la limite de sérialisation") =>
            {
                // Dense note projects keep the same schema within the fixed
                // 32 MiB cap; whitespace must not make valid music unsavable.
                Self::serialize_bounded(snapshot, false, MAX_MANIFEST_BYTES)
                    .map_err(|e| err("Manifeste dépassant la limite de 32 MiB", e))?
            }
            Err(e) => return Err(e),
        };
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(StorageError("Manifeste dépassant 32 MiB".into()));
        }
        let directory = Directory::open(location, true)?;
        let preparation = Self::prepare_save_journal(&directory, snapshot)?;
        // Reject symlinks even for a destination that rename would replace safely.
        directory.regular_exists("previous.json")?;
        let previous = if let Some(manifest) = preparation.manifest {
            let old = manifest.snapshot;
            let bytes = manifest.bytes;
            Self::verify_media(&directory, &old, true)?;
            if old.document.id() != snapshot.document.id()
                || old.revision.0 > snapshot.revision.0
                || (old.revision == snapshot.revision && old != *snapshot)
            {
                return Err(StorageError(
                    "Refus d'écraser un autre projet ou une révision plus récente/conflictuelle"
                        .into(),
                ));
            }
            if old == *snapshot && !manifest.legacy {
                // Repeated Save must retain the preceding distinct generation.
                directory
                    .open_regular("project.json")?
                    .sync_all()
                    .map_err(|e| err("Synchronisation manifeste inchangé", e))?;
                directory.sync()?;
                Self::finish_save_journal(&directory, preparation.journal)?;
                return Ok(SaveReceipt {
                    revision: snapshot.revision,
                    manifest_path: directory.location.join("project.json"),
                    durable: true,
                });
            }
            Self::sync_available_media(&directory, &old)?;
            Some(bytes)
        } else {
            None
        };
        let mut next = Temporary::new(&directory, "manifest")?;
        next.write_synced(&bytes)?;
        interrupted(SaveStage::NewManifestSynced, fault)?;
        if let Some(bytes) = previous {
            let mut previous = Temporary::new(&directory, "previous")?;
            previous.write_synced(&bytes)?;
            interrupted(SaveStage::PreviousSynced, fault)?;
            previous.publish(&directory.path("previous.json"))?;
            directory.sync()?;
            interrupted(SaveStage::PreviousPublished, fault)?;
        }
        next.publish(&directory.path("project.json"))?;
        interrupted(SaveStage::ManifestPublished, fault)?;
        directory.sync()?;
        interrupted(SaveStage::DirectorySynced, fault)?;
        Self::finish_save_journal(&directory, preparation.journal)?;
        Ok(SaveReceipt {
            revision: snapshot.revision,
            manifest_path: directory.location.join("project.json"),
            durable: true,
        })
    }
}
impl ProjectRepository for DirectoryRepository {
    fn load(&self, location: &Path) -> Result<ProjectSnapshot, StorageError> {
        let _guard = self.lock()?;
        Ok(self.recover_locked(location)?.snapshot)
    }
    fn save(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
    ) -> Result<SaveReceipt, StorageError> {
        let _guard = self.lock()?;
        self.save_impl(location, snapshot, None)
    }
    fn append_snapshot(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
    ) -> Result<JournalReceipt, StorageError> {
        let _guard = self.lock()?;
        self.append_locked(location, snapshot)
    }
    fn recover(&self, location: &Path) -> Result<RecoveryReceipt, StorageError> {
        let _guard = self.lock()?;
        self.recover_locked(location)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sample_tests;
