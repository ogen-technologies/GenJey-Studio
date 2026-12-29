//! Journal v1: bounded autonomous snapshots, never replayed as commands.
//! Little-endian header: magic[8], version:u32, header_bytes:u32.
//! Record: total_bytes:u32, sequence:u64, revision:u64, JSON, SHA256[32].
//! SHA256 covers total_bytes, sequence, revision and the exact JSON bytes.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{Seek, SeekFrom},
    os::unix::fs::MetadataExt,
};
use studio_application::{JournalReceipt, RecoveryReceipt};
use studio_domain::AssetId;

const HEADER: [u8; 16] = *b"STUJNL01\x01\x00\x00\x00\x10\x00\x00\x00";
const RECORD_OVERHEAD: u64 = 4 + 8 + 8 + 32;
// Independent from the manifest limit: includes length, sequence, revision and
// SHA256. The JSON payload is limited to 32 MiB minus these 52 envelope bytes.
const MAX_RECORD_BYTES: u64 = 32 * 1024 * 1024;
const MAX_JOURNAL_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    len: u64,
    links: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
impl FileStamp {
    fn of(file: &File) -> Result<Self, StorageError> {
        let metadata = file.metadata().map_err(|e| err("Identité journal", e))?;
        Ok(Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            len: metadata.len(),
            links: metadata.nlink(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}
pub(super) struct JournalScan {
    file: Option<File>,
    stamp: Option<FileStamp>,
    file_size: u64,
    valid_end: u64,
    latest: Option<ProjectSnapshot>,
    sequence: u64,
    incomplete_tail: bool,
    // Latest record included in the manifest, then all newer records. Retaining
    // an anchor keeps sequence monotone without changing the project schema.
    keep_start: Option<u64>,
    matching_assets: HashSet<AssetId>,
    has_legacy: bool,
    has_current: bool,
}
pub(super) struct SaveJournalPreparation {
    pub(super) manifest: Option<LoadedManifest>,
    pub(super) journal: JournalScan,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum JournalStage {
    DependenciesSynced,
    HeaderWritten,
    RecordWritten,
    JournalSynced,
    DirectorySynced,
    BackupSynced,
    TailTruncated,
    CompactionSynced,
    CompactionPublished,
}
fn fault_at(stage: JournalStage, fault: Option<JournalStage>) -> Result<(), StorageError> {
    if fault == Some(stage) {
        Err(StorageError(format!(
            "Interruption journal de test à {stage:?}"
        )))
    } else {
        Ok(())
    }
}
fn remember_assets(
    source: &ProjectSnapshot,
    candidate: Option<&ProjectSnapshot>,
    matching: &mut HashSet<AssetId>,
) {
    if let Some(candidate) = candidate {
        for asset in source.document.assets() {
            if candidate.document.asset(asset.id()) == Some(asset) {
                matching.insert(asset.id());
            }
        }
    }
}
fn read_exact_record(file: &mut File, bytes: &mut [u8]) -> Result<bool, StorageError> {
    match file.read_exact(bytes) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(err("Lecture record journal", e)),
    }
}
/// Estimate the space used by the same legacy backups as the next append.
/// Even an existing content-addressed backup needs one private file while
/// backup_file verifies it. A mixed journal is never copied again.
pub(super) fn migration_backup_bytes(
    directory: &Directory,
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, StorageError> {
    let load = |name| -> Result<Option<LoadedManifest>, StorageError> {
        if directory.regular_exists(name)? {
            DirectoryRepository::read_manifest_data(directory, name).map(Some)
        } else {
            Ok(None)
        }
    };
    let legacy_bytes = |manifest: Option<&LoadedManifest>| {
        manifest
            .filter(|m| m.legacy)
            .map_or(0, |m| m.bytes.len() as u64)
    };
    let mut bytes = legacy_bytes(load("previous.json")?.as_ref());
    let manifest = load("project.json")?;
    let original = legacy_bytes(manifest.as_ref());
    bytes += original;
    if directory.regular_exists("journal.bin")? {
        let base = manifest.as_ref().map(|m| &m.snapshot);
        let scan = JournalScan::read_with_compaction_base(directory, base, None, base, cancelled)?;
        if !scan.has_current && (original != 0 || scan.has_legacy) {
            bytes += scan.file_size;
        }
    }
    Ok(bytes)
}

impl JournalScan {
    fn read(
        directory: &Directory,
        manifest: Option<&ProjectSnapshot>,
        candidate: Option<&ProjectSnapshot>,
    ) -> Result<Self, StorageError> {
        Self::read_with_compaction_base(directory, manifest, candidate, manifest, &|| false)
    }
    fn read_with_compaction_base(
        directory: &Directory,
        manifest: Option<&ProjectSnapshot>,
        candidate: Option<&ProjectSnapshot>,
        compaction_base: Option<&ProjectSnapshot>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, StorageError> {
        let mut scan = Self {
            file: None,
            stamp: None,
            file_size: 0,
            valid_end: 0,
            latest: None,
            sequence: 0,
            incomplete_tail: false,
            keep_start: None,
            matching_assets: HashSet::new(),
            has_legacy: false,
            has_current: false,
        };
        if let Some(manifest) = manifest {
            remember_assets(manifest, candidate, &mut scan.matching_assets);
        }
        if !directory.regular_exists("journal.bin")? {
            return Ok(scan);
        }
        let mut file = directory.open_regular("journal.bin")?;
        // Capture before parsing, then check the same inode and path afterwards.
        // Reusing this scan never trusts a size/version stamp taken after a
        // concurrent append or same-length rewrite has already happened.
        scan.stamp = Some(FileStamp::of(&file)?);
        let file_size = scan.stamp.as_ref().map_or(0, |stamp| stamp.len);
        if file_size > MAX_JOURNAL_BYTES {
            return Err(StorageError("Journal dépassant 256 MiB".into()));
        }
        scan.file_size = file_size;
        let mut header = [0_u8; 16];
        let header_size = file_size.min(16) as usize;
        if !read_exact_record(&mut file, &mut header[..header_size])? {
            return Err(StorageError(
                "Journal modifié pendant lecture de son header".into(),
            ));
        }
        if header_size < HEADER.len() {
            if manifest.is_some() && header[..header_size] == HEADER[..header_size] {
                scan.incomplete_tail = true;
                scan.file = Some(file);
                scan.ensure_unchanged(directory)?;
                return Ok(scan);
            }
            return Err(StorageError(
                "Header journal incomplet/incompatible sans base durable".into(),
            ));
        }
        if header != HEADER {
            return Err(StorageError(
                "Header/version journal non supporté ; aucun écrasement autorisé".into(),
            ));
        }
        scan.valid_end = HEADER.len() as u64;
        let mut has_newer = false;
        let mut provenance_start = None;
        while scan.valid_end < file_size {
            if cancelled() {
                return Err(StorageError("Lecture du journal annulée".into()));
            }
            let start = scan.valid_end;
            if file_size - start < 4 {
                scan.incomplete_tail = true;
                break;
            }
            let mut size_bytes = [0_u8; 4];
            if !read_exact_record(&mut file, &mut size_bytes)? {
                scan.incomplete_tail = true;
                break;
            }
            let total = u64::from(u32::from_le_bytes(size_bytes));
            if !(RECORD_OVERHEAD..=MAX_RECORD_BYTES).contains(&total) || total > file_size - start {
                scan.incomplete_tail = true;
                break;
            }
            let mut fields = [0_u8; 16];
            if !read_exact_record(&mut file, &mut fields)? {
                scan.incomplete_tail = true;
                break;
            }
            let sequence = u64::from_le_bytes(
                fields[..8]
                    .try_into()
                    .map_err(|e| err("Séquence journal", e))?,
            );
            let revision = u64::from_le_bytes(
                fields[8..]
                    .try_into()
                    .map_err(|e| err("Révision journal", e))?,
            );
            let payload_size = (total - RECORD_OVERHEAD) as usize;
            let mut payload = Vec::new();
            payload
                .try_reserve_exact(payload_size)
                .map_err(|e| err("Mémoire record journal", e))?;
            payload.resize(payload_size, 0);
            let mut expected = [0_u8; 32];
            if !read_exact_record(&mut file, &mut payload)?
                || !read_exact_record(&mut file, &mut expected)?
            {
                scan.incomplete_tail = true;
                break;
            }
            let mut hasher = Sha256::new();
            hasher.update(size_bytes);
            hasher.update(fields);
            hasher.update(&payload);
            let actual: [u8; 32] = hasher.finalize().into();
            if actual != expected || sequence == 0 || sequence <= scan.sequence {
                scan.incomplete_tail = true;
                break;
            }
            let decoded = match migration::decode_snapshot(&payload) {
                Ok(decoded) => decoded,
                Err(migration::DecodeError::Json(e)) if !e.is_data() => {
                    scan.incomplete_tail = true;
                    break;
                }
                Err(e) => {
                    return Err(err(
                        "Schéma/version snapshot journal inconnu ; aucun écrasement",
                        e,
                    ));
                }
            };
            let snapshot = decoded.snapshot;
            if manifest.is_some_and(|base| {
                base.document.id() != snapshot.document.id()
                    || (base.revision == snapshot.revision && base != &snapshot)
            }) {
                return Err(StorageError(
                    "Journal complet d'un autre projet ou révision en conflit avec le manifeste"
                        .into(),
                ));
            }
            if candidate.is_some_and(|requested| {
                requested.document.id() != snapshot.document.id()
                    || (requested.revision == snapshot.revision && requested != &snapshot)
            }) {
                return Err(StorageError(
                    "Snapshot demandé en conflit avec une révision du journal".into(),
                ));
            }
            if snapshot.revision.0 != revision
                || DirectoryRepository::validate(&snapshot).is_err()
                || scan.latest.as_ref().is_some_and(|old| {
                    old.revision.0 >= revision || old.document.id() != snapshot.document.id()
                })
            {
                scan.incomplete_tail = true;
                break;
            }
            scan.has_legacy |= decoded.legacy;
            scan.has_current |= !decoded.legacy;
            remember_assets(&snapshot, candidate, &mut scan.matching_assets);
            if compaction_base.is_some_and(|base| {
                snapshot
                    .document
                    .assets()
                    .iter()
                    .any(|asset| base.document.asset(asset.id()) != Some(asset))
            }) {
                // Undo may restore one of these exact references even after its
                // WAV disappears. Do not compact away its sole durable proof.
                provenance_start.get_or_insert(start);
            }
            if !has_newer {
                if compaction_base.is_some_and(|base| revision <= base.revision.0) {
                    scan.keep_start = Some(start);
                } else {
                    scan.keep_start.get_or_insert(start);
                    has_newer = true;
                }
            }
            scan.valid_end = start + total;
            scan.sequence = sequence;
            scan.latest = Some(snapshot);
        }
        if let Some(provenance) = provenance_start {
            scan.keep_start = Some(
                scan.keep_start
                    .map_or(provenance, |keep| keep.min(provenance)),
            );
        }
        scan.file = Some(file);
        scan.ensure_unchanged(directory)?;
        Ok(scan)
    }
    fn ensure_unchanged(&self, directory: &Directory) -> Result<(), StorageError> {
        let unchanged = match (&self.file, &self.stamp) {
            (None, None) => !directory.regular_exists("journal.bin")?,
            (Some(file), Some(stamp)) => {
                FileStamp::of(file)? == *stamp
                    && directory.regular_exists("journal.bin")?
                    && FileStamp::of(&directory.open_regular("journal.bin")?)? == *stamp
            }
            _ => false,
        };
        if unchanged {
            Ok(())
        } else {
            Err(StorageError(
                "Journal modifié depuis sa validation ; compaction refusée, octets conservés"
                    .into(),
            ))
        }
    }
}
impl DirectoryRepository {
    fn recover_directory(
        directory: &Directory,
        candidate: Option<&ProjectSnapshot>,
    ) -> Result<RecoveryReceipt, StorageError> {
        let manifest = if directory.regular_exists("project.json")? {
            Some(Self::read_manifest(directory, "project.json")?.0)
        } else {
            None
        };
        let journal = JournalScan::read(directory, manifest.as_ref(), candidate)?;
        let (snapshot, recovered) = match (manifest, &journal.latest) {
            (Some(base), Some(latest)) if latest.revision.0 > base.revision.0 => {
                (latest.clone(), true)
            }
            (Some(base), _) => (base, false),
            (None, Some(latest)) => (latest.clone(), true),
            (None, None) => {
                return Err(StorageError(
                    "Projet sans manifeste ni snapshot journal complet récupérable".into(),
                ));
            }
        };
        Self::verify_media(directory, &snapshot, true)?;
        Ok(RecoveryReceipt {
            snapshot,
            sequence: journal.sequence,
            recovered,
            incomplete_tail: journal.incomplete_tail,
        })
    }
    fn verify_new_dependencies(
        directory: &Directory,
        snapshot: &ProjectSnapshot,
        known: &HashSet<AssetId>,
    ) -> Result<(), StorageError> {
        let missing = Self::verify_media(directory, snapshot, true)?;
        for asset in snapshot.document.assets() {
            if missing.iter().any(|path| path == asset.relative_path())
                && !known.contains(&asset.id())
            {
                return Err(StorageError(format!(
                    "Nouveau média absent : {} ; aucune durabilité acquittée",
                    asset.relative_path()
                )));
            }
        }
        Self::sync_available_media(directory, snapshot)
    }
    fn encode_record(snapshot: &ProjectSnapshot, sequence: u64) -> Result<Vec<u8>, StorageError> {
        let payload = Self::serialize_bounded(snapshot, false, MAX_RECORD_BYTES - RECORD_OVERHEAD)
            .map_err(|e| {
                err(
                    "Record journal limité à 32 MiB, enveloppe de 52 octets incluse",
                    e,
                )
            })?;
        let total = payload.len() as u64 + RECORD_OVERHEAD;
        if total > MAX_RECORD_BYTES {
            return Err(StorageError("Record journal dépassant 32 MiB".into()));
        }
        let mut record = Vec::new();
        record
            .try_reserve_exact(total as usize)
            .map_err(|e| err("Mémoire record journal", e))?;
        record.extend_from_slice(&(total as u32).to_le_bytes());
        record.extend_from_slice(&sequence.to_le_bytes());
        record.extend_from_slice(&snapshot.revision.0.to_le_bytes());
        record.extend_from_slice(&payload);
        let hash = Sha256::digest(&record);
        record.extend_from_slice(&hash);
        Ok(record)
    }
    /// Preserve the complete original file before any truncate or replacement.
    /// The archive's unique publication never overwrites an earlier recovery file.
    fn archive_journal(
        directory: &Directory,
        scan: &mut JournalScan,
        fault: Option<JournalStage>,
    ) -> Result<(), StorageError> {
        let source = scan
            .file
            .as_mut()
            .ok_or_else(|| StorageError("Journal à préserver absent".into()))?;
        source
            .seek(SeekFrom::Start(0))
            .map_err(|e| err("Position sauvegarde journal", e))?;
        let mut backup = Temporary::new(directory, "journal-recovery")?;
        let copied = std::io::copy(&mut source.take(scan.file_size), &mut backup.file)
            .map_err(|e| err("Copie du journal endommagé", e))?;
        if copied != scan.file_size {
            return Err(StorageError("Journal modifié pendant préservation".into()));
        }
        backup
            .file
            .sync_all()
            .map_err(|e| err("Synchronisation archive journal", e))?;
        for attempt in 0..64 {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let name = format!("journal-recovery-{}-{sequence}.bin", std::process::id());
            match fs::hard_link(&backup.path, directory.path(&name)) {
                Ok(()) => {
                    directory.sync()?;
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 63 => continue,
                Err(e) => return Err(err("Publication archive journal", e)),
            }
        }
        fault_at(JournalStage::BackupSynced, fault)
    }
    fn journal_writer(
        directory: &Directory,
        scan: &mut JournalScan,
        fault: Option<JournalStage>,
    ) -> Result<(File, bool), StorageError> {
        if scan.file.is_none() {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .custom_flags(O_NOFOLLOW | O_NONBLOCK)
                .open(directory.path("journal.bin"))
                .map_err(|e| err("Création journal", e))?;
            return Ok((file, true));
        }
        let mut writer = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(directory.path("journal.bin"))
            .map_err(|e| err("Ouverture writer journal", e))?;
        let before = scan
            .file
            .as_ref()
            .ok_or_else(|| StorageError("Journal lu absent".into()))?
            .metadata()
            .map_err(|e| err("Identité journal lu", e))?;
        let current = writer
            .metadata()
            .map_err(|e| err("Identité writer journal", e))?;
        if !current.is_file()
            || current.nlink() != 1
            || current.dev() != before.dev()
            || current.ino() != before.ino()
            || current.len() != scan.file_size
        {
            return Err(StorageError(
                "Journal changé par un autre writer ; append refusé".into(),
            ));
        }
        if scan.incomplete_tail {
            Self::archive_journal(directory, scan, fault)?;
            writer
                .set_len(scan.valid_end)
                .map_err(|e| err("Réparation tail journal", e))?;
            writer
                .sync_all()
                .map_err(|e| err("Synchronisation réparation journal", e))?;
            fault_at(JournalStage::TailTruncated, fault)?;
        }
        writer
            .seek(SeekFrom::Start(scan.valid_end))
            .map_err(|e| err("Position append journal", e))?;
        Ok((writer, scan.valid_end == 0))
    }
    pub(super) fn append_impl(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
        fault: Option<JournalStage>,
    ) -> Result<JournalReceipt, StorageError> {
        Self::validate(snapshot)?;
        let directory = Directory::open(location, true)?;
        let manifest = if directory.regular_exists("project.json")? {
            Some(Self::read_manifest(&directory, "project.json")?.0)
        } else {
            None
        };
        let mut scan = JournalScan::read(&directory, manifest.as_ref(), Some(snapshot))?;
        let latest = match (manifest.as_ref(), scan.latest.as_ref()) {
            (Some(base), Some(latest)) if latest.revision.0 > base.revision.0 => Some(latest),
            (Some(base), _) => Some(base),
            (None, latest) => latest,
        };
        if let Some(latest) = latest
            && (latest.document.id() != snapshot.document.id()
                || latest.revision.0 > snapshot.revision.0
                || (latest.revision == snapshot.revision && latest != snapshot))
        {
            return Err(StorageError(
                "Snapshot journal d'un autre projet ou révision périmée/conflictuelle".into(),
            ));
        }
        Self::verify_new_dependencies(&directory, snapshot, &scan.matching_assets)?;
        migration::backup_before_write(&directory, scan.has_legacy, scan.has_current)?;
        fault_at(JournalStage::DependenciesSynced, fault)?;
        if scan.latest.as_ref() == Some(snapshot) {
            let (writer, _) = Self::journal_writer(&directory, &mut scan, fault)?;
            writer
                .sync_all()
                .map_err(|e| err("Synchronisation journal idempotent", e))?;
            fault_at(JournalStage::JournalSynced, fault)?;
            directory.sync()?;
            fault_at(JournalStage::DirectorySynced, fault)?;
            return Ok(JournalReceipt {
                revision: snapshot.revision,
                sequence: scan.sequence,
                durable: true,
            });
        }
        let sequence = scan
            .sequence
            .checked_add(1)
            .ok_or_else(|| StorageError("Séquences journal épuisées".into()))?;
        let record = Self::encode_record(snapshot, sequence)?;
        let start = scan.valid_end.max(HEADER.len() as u64);
        if start + record.len() as u64 > MAX_JOURNAL_BYTES {
            return Err(StorageError(
                "Journal plein (256 MiB) ; sauvegarde du manifeste disponible, nouvelle durabilité journal refusée"
                    .into(),
            ));
        }
        let (mut writer, write_header) = Self::journal_writer(&directory, &mut scan, fault)?;
        if write_header {
            writer
                .write_all(&HEADER)
                .map_err(|e| err("Écriture header journal", e))?;
            fault_at(JournalStage::HeaderWritten, fault)?;
        }
        writer
            .write_all(&record)
            .map_err(|e| err("Écriture record journal", e))?;
        fault_at(JournalStage::RecordWritten, fault)?;
        writer
            .sync_all()
            .map_err(|e| err("Synchronisation journal", e))?;
        fault_at(JournalStage::JournalSynced, fault)?;
        directory.sync()?;
        fault_at(JournalStage::DirectorySynced, fault)?;
        Ok(JournalReceipt {
            revision: snapshot.revision,
            sequence,
            durable: true,
        })
    }
    /// Keeps the latest included record as sequence anchor and all newer records.
    /// Incomplete tails are left untouched; only append repairs them after backup.
    #[cfg(test)]
    fn compact_journal(
        directory: &Directory,
        manifest: &ProjectSnapshot,
        fault: Option<JournalStage>,
    ) -> Result<(), StorageError> {
        let scan = JournalScan::read(directory, Some(manifest), None)?;
        migration::backup_before_write(directory, scan.has_legacy, scan.has_current)?;
        Self::compact_validated_journal(directory, scan, fault)
    }
    /// A save owns the repository gate from preparation through this method.
    /// The scan's anchor/provenance were computed for the requested manifest,
    /// not the older on-disk one. No snapshot is decoded again after publication.
    fn compact_validated_journal(
        directory: &Directory,
        scan: JournalScan,
        fault: Option<JournalStage>,
    ) -> Result<(), StorageError> {
        Self::compact_with_publication_check(directory, scan, fault, || {})
    }
    fn compact_with_publication_check(
        directory: &Directory,
        mut scan: JournalScan,
        fault: Option<JournalStage>,
        before_publication: impl FnOnce(),
    ) -> Result<(), StorageError> {
        scan.ensure_unchanged(directory)?;
        if scan.incomplete_tail {
            return Ok(());
        }
        let Some(keep) = scan.keep_start else {
            return Ok(());
        };
        if keep == HEADER.len() as u64 {
            return Ok(());
        }
        let source = scan
            .file
            .as_mut()
            .ok_or_else(|| StorageError("Journal à compacter absent".into()))?;
        source
            .seek(SeekFrom::Start(keep))
            .map_err(|e| err("Position compaction", e))?;
        let mut compacted = Temporary::new(directory, "journal-compact")?;
        compacted
            .file
            .write_all(&HEADER)
            .map_err(|e| err("Header compaction", e))?;
        let count = std::io::copy(&mut source.take(scan.valid_end - keep), &mut compacted.file)
            .map_err(|e| err("Copie compaction", e))?;
        if count != scan.valid_end - keep {
            return Err(StorageError("Journal modifié pendant compaction".into()));
        }
        compacted
            .file
            .sync_all()
            .map_err(|e| err("Synchronisation compaction", e))?;
        fault_at(JournalStage::CompactionSynced, fault)?;
        before_publication();
        scan.ensure_unchanged(directory)?;
        compacted.publish(&directory.path("journal.bin"))?;
        fault_at(JournalStage::CompactionPublished, fault)?;
        directory.sync()
    }
    pub(super) fn recover_locked(&self, location: &Path) -> Result<RecoveryReceipt, StorageError> {
        let directory = Directory::open(location, false)?;
        Self::recover_directory(&directory, None)
    }
    pub(super) fn append_locked(
        &self,
        location: &Path,
        snapshot: &ProjectSnapshot,
    ) -> Result<JournalReceipt, StorageError> {
        self.append_impl(location, snapshot, None)
    }
    // Save may publish an older requested revision while keeping newer journal
    // records; worker/controller retain dirty state for newer in-memory edits.
    pub(super) fn prepare_save_journal(
        directory: &Directory,
        snapshot: &ProjectSnapshot,
    ) -> Result<SaveJournalPreparation, StorageError> {
        let manifest = if directory.regular_exists("project.json")? {
            Some(Self::read_manifest_data(directory, "project.json")?)
        } else {
            None
        };
        let scan = JournalScan::read_with_compaction_base(
            directory,
            manifest.as_ref().map(|manifest| &manifest.snapshot),
            Some(snapshot),
            Some(snapshot),
            &|| false,
        )?;
        if scan.latest.as_ref().is_some_and(|latest| {
            latest.document.id() != snapshot.document.id()
                || (latest.revision == snapshot.revision && latest != snapshot)
        }) {
            return Err(StorageError(
                "Projet/révision sauvegardé en conflit avec le journal".into(),
            ));
        }
        Self::verify_new_dependencies(directory, snapshot, &scan.matching_assets)?;
        migration::backup_before_save(
            directory,
            scan.has_legacy,
            scan.has_current,
            manifest.as_ref(),
        )?;
        Ok(SaveJournalPreparation {
            manifest,
            journal: scan,
        })
    }
    pub(super) fn finish_save_journal(
        directory: &Directory,
        scan: JournalScan,
    ) -> Result<(), StorageError> {
        Self::compact_validated_journal(directory, scan, None)
    }
}

#[cfg(test)]
mod tests;
