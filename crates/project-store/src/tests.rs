use super::*;
use std::os::unix::fs::symlink;
use studio_application::{EditCommand, ProjectController};
use studio_domain::ProjectDocument;
use studio_realtime_contracts::{BeatTime, ProjectRevision};

pub(super) struct TestDir(PathBuf);
impl TestDir {
    pub(super) fn new() -> Self {
        let n = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("studio-store-test-{}-{n}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    pub(super) fn fixture(&self) -> PathBuf {
        let path = self.path("source.wav");
        studio_media::write_wav(&path, 48_000, &[[0.25, -0.5]; 480]).unwrap();
        path
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(super) fn import_project(
    repository: &DirectoryRepository,
    root: &Path,
    source: &Path,
) -> ProjectSnapshot {
    let asset = repository.import_wav(root, source).unwrap();
    assert_eq!(asset.id(), AssetId::new(0));
    let mut controller = ProjectController::new(ProjectDocument::new("Projet test")).unwrap();
    controller
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Signal".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    controller.snapshot().clone()
}
pub(super) fn next_snapshot(snapshot: &ProjectSnapshot) -> ProjectSnapshot {
    let mut controller = ProjectController::from_snapshot(snapshot.clone()).unwrap();
    let id = snapshot.document.tracks()[0].id();
    controller
        .execute(EditCommand::SetTrackMix {
            track: id,
            gain: 0.5,
            pan: 0.2,
            muted: false,
        })
        .unwrap();
    controller.snapshot().clone()
}
fn raw_manifest(root: &Path, value: &serde_json::Value) {
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("project.json"),
        serde_json::to_vec(value).unwrap(),
    )
    .unwrap();
}

#[test]
fn immutable_import_roundtrip_receipt_previous_and_portable_copy() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let source = dir.fixture();
    let original = fs::read(&source).unwrap();
    let repo = DirectoryRepository::new();
    let first = import_project(&repo, &root, &source);
    let asset = &first.document.assets()[0];
    let media = root.join(asset.relative_path());
    assert_eq!(fs::read(&media).unwrap(), original);
    assert_eq!(asset.hash(), content_hash(&source).unwrap());
    repo.import_wav(&root, &source).unwrap();
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    let receipt = repo.save(&root, &first).unwrap();
    assert!(receipt.durable);
    assert_eq!(receipt.revision, first.revision);
    assert_eq!(receipt.manifest_path, root.join("project.json"));
    assert_eq!(repo.load(&root).unwrap(), first);
    assert!(repo.missing_media(&root, &first).unwrap().is_empty());
    let old_bytes = fs::read(root.join("project.json")).unwrap();
    let second = next_snapshot(&first);
    repo.save(&root, &second).unwrap();
    assert_eq!(fs::read(root.join("previous.json")).unwrap(), old_bytes);
    assert_eq!(repo.load(&root).unwrap(), second);
    repo.save(&root, &second).unwrap();
    assert_eq!(fs::read(root.join("previous.json")).unwrap(), old_bytes);
    fs::write(&source, b"changed external source").unwrap();
    assert_eq!(fs::read(&media).unwrap(), original);
    let relocated = dir.path("relocated");
    fs::rename(&root, &relocated).unwrap();
    fs::remove_file(source).unwrap();
    assert_eq!(repo.load(&relocated).unwrap(), second);
}

#[test]
fn missing_media_preserves_document_clips_and_can_be_saved() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let snapshot = import_project(&repo, &root, &dir.fixture());
    repo.save(&root, &snapshot).unwrap();
    let relative = snapshot.document.assets()[0].relative_path();
    fs::remove_file(root.join(relative)).unwrap();
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    assert_eq!(repo.missing_media(&root, &snapshot).unwrap(), [relative]);
    let edited = next_snapshot(&snapshot);
    repo.save(&root, &edited).unwrap();
    assert_eq!(repo.load(&root).unwrap(), edited);
    fs::remove_dir(root.join("media")).unwrap();
    assert_eq!(repo.load(&root).unwrap(), edited);
    assert_eq!(repo.missing_media(&root, &edited).unwrap(), [relative]);
}

#[test]
fn altered_hash_or_metadata_refuses_load_save_and_existing_import_replacement() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let source = dir.fixture();
    let repo = DirectoryRepository::new();
    let snapshot = import_project(&repo, &root, &source);
    repo.save(&root, &snapshot).unwrap();
    let media = root.join(snapshot.document.assets()[0].relative_path());
    let before = fs::read(root.join("project.json")).unwrap();
    let original = fs::read(&media).unwrap();
    fs::write(&media, b"tampered").unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &next_snapshot(&snapshot)).is_err());
    assert!(repo.import_wav(&root, &source).is_err());
    assert_eq!(fs::read(&media).unwrap(), b"tampered");
    assert_eq!(fs::read(root.join("project.json")).unwrap(), before);
    fs::write(&media, original).unwrap();
    let mut json = serde_json::to_value(&snapshot).unwrap();
    json["document"]["assets"][0]["channels"] = serde_json::json!(1);
    raw_manifest(&root, &json);
    assert!(repo.load(&root).is_err());
}

#[test]
fn unknown_versions_fields_traversal_and_oversized_manifest_are_refused_without_overwrite() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let snapshot = import_project(&repo, &root, &dir.fixture());
    let base = serde_json::to_value(&snapshot).unwrap();
    for kind in 0..4 {
        let mut json = base.clone();
        match kind {
            0 => json["document"]["version"] = serde_json::json!(13),
            1 => json["document"]["future_feature"] = serde_json::json!({"important":true}),
            2 => {
                json["document"]["assets"][0]["relative_path"] =
                    serde_json::json!("../../victim.wav")
            }
            _ => json["document"]["assets"][0]["hash"] = serde_json::json!("not-sha256"),
        }
        raw_manifest(&root, &json);
        let original = fs::read(root.join("project.json")).unwrap();
        assert!(repo.load(&root).is_err());
        assert!(repo.save(&root, &snapshot).is_err());
        assert_eq!(fs::read(root.join("project.json")).unwrap(), original);
    }
    File::create(root.join("project.json"))
        .unwrap()
        .set_len(MAX_MANIFEST_BYTES + 1)
        .unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &snapshot).is_err());
    assert!(repo.save(&root.join(".."), &snapshot).is_err());
}

#[test]
fn exact_manifest_byte_limit_is_readable_but_one_extra_byte_is_refused_without_overwrite() {
    let dir = TestDir::new();
    let root = dir.path("manifest-boundary");
    let repo = DirectoryRepository::new();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: ProjectDocument::new("Manifest boundary"),
    };
    repo.save(&root, &snapshot).unwrap();
    let manifest = root.join("project.json");
    let original = fs::read(&manifest).unwrap();
    // Legal trailing whitespace reaches the byte limit without invalidating the
    // small canonical project or relying on unconstrained domain string fields.
    let mut file = OpenOptions::new().append(true).open(&manifest).unwrap();
    file.write_all(&vec![b' '; MAX_MANIFEST_BYTES as usize - original.len()])
        .unwrap();
    assert_eq!(file.metadata().unwrap().len(), MAX_MANIFEST_BYTES);
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    file.write_all(b" ").unwrap();
    assert!(repo.load(&root).unwrap_err().0.contains("32 MiB"));
    assert!(
        repo.save(&root, &snapshot)
            .unwrap_err()
            .0
            .contains("32 MiB")
    );
    assert_eq!(file.metadata().unwrap().len(), MAX_MANIFEST_BYTES + 1);
}

#[test]
fn symlink_media_directory_is_refused_even_when_referenced_file_is_absent() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let snapshot = import_project(&repo, &root, &dir.fixture());
    repo.save(&root, &snapshot).unwrap();
    fs::remove_dir_all(root.join("media")).unwrap();
    symlink(dir.path("nonexistent"), root.join("media")).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &next_snapshot(&snapshot)).is_err());
    assert!(repo.missing_media(&root, &snapshot).is_err());
    assert!(repo.import_wav(&root, &dir.path("source.wav")).is_err());
}

#[test]
fn symlink_root_media_file_manifest_and_previous_are_refused() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let source = dir.fixture();
    let snapshot = import_project(&repo, &root, &source);
    repo.save(&root, &snapshot).unwrap();
    let linked_root = dir.path("linked-root");
    symlink(&root, &linked_root).unwrap();
    assert!(repo.load(&linked_root).is_err());
    assert!(repo.save(&linked_root, &snapshot).is_err());
    assert!(repo.import_wav(&linked_root, &source).is_err());
    // Also an ancestor, while the final project path does not exist.
    assert!(repo.save(&linked_root.join("nested"), &snapshot).is_err());
    let media = root.join(snapshot.document.assets()[0].relative_path());
    let media_bytes = fs::read(&media).unwrap();
    fs::remove_file(&media).unwrap();
    symlink(&source, &media).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &snapshot).is_err());
    fs::remove_file(&media).unwrap();
    fs::write(&media, &media_bytes).unwrap();
    symlink(&source, root.join("previous.json")).unwrap();
    assert!(repo.save(&root, &next_snapshot(&snapshot)).is_err());
    fs::remove_file(root.join("previous.json")).unwrap();
    fs::remove_file(root.join("project.json")).unwrap();
    symlink(&source, root.join("project.json")).unwrap();
    assert!(repo.load(&root).is_err());
    assert!(repo.save(&root, &snapshot).is_err());
    assert_eq!(fs::read(&source).unwrap(), media_bytes);
}

#[test]
fn interrupted_save_at_each_stage_keeps_a_complete_generation() {
    for stage in [
        SaveStage::NewManifestSynced,
        SaveStage::PreviousSynced,
        SaveStage::PreviousPublished,
        SaveStage::ManifestPublished,
        SaveStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        let first = import_project(&repo, &root, &dir.fixture());
        repo.save(&root, &first).unwrap();
        let next = next_snapshot(&first);
        let before = fs::read(root.join("project.json")).unwrap();
        assert!(repo.save_impl(&root, &next, Some(stage)).is_err());
        let recovered = repo.load(&root).unwrap();
        let published = matches!(
            stage,
            SaveStage::ManifestPublished | SaveStage::DirectorySynced
        );
        assert_eq!(
            recovered,
            if published {
                next.clone()
            } else {
                first.clone()
            }
        );
        if root.join("previous.json").exists() {
            assert_eq!(fs::read(root.join("previous.json")).unwrap(), before);
        }
        // Simulate leftover uncommitted bytes after abrupt process termination.
        fs::write(
            root.join(".studio-manifest-orphan.tmp"),
            b"partial invalid json",
        )
        .unwrap();
        assert_eq!(repo.load(&root).unwrap(), recovered);
        repo.save(&root, &next).unwrap();
        assert_eq!(repo.load(&root).unwrap(), next);
    }
}

#[test]
fn stale_or_conflicting_revision_cannot_overwrite_newer_project() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let first = import_project(&repo, &root, &dir.fixture());
    let next = next_snapshot(&first);
    repo.save(&root, &next).unwrap();
    assert!(repo.save(&root, &first).is_err());
    let mut conflict = first.clone();
    conflict.revision = next.revision;
    assert!(repo.save(&root, &conflict).is_err());
    assert_eq!(repo.load(&root).unwrap(), next);
}

#[test]
fn empty_project_roundtrip_and_invalid_import_never_publish_media() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(0),
        document: ProjectDocument::new("Vide"),
    };
    repo.save(&root, &snapshot).unwrap();
    assert_eq!(repo.load(&root).unwrap(), snapshot);
    let bad = dir.path("invalid.wav");
    fs::write(&bad, b"invalid WAV").unwrap();
    assert!(repo.import_wav(&root, &bad).is_err());
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
    let link = dir.path("linked.wav");
    symlink(&bad, &link).unwrap();
    assert!(repo.import_wav(&root, &link).is_err());
    File::create(&bad)
        .unwrap()
        .set_len(MAX_WAV_BYTES + 1)
        .unwrap();
    assert!(repo.import_wav(&root, &bad).is_err());
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
}

#[test]
fn fifo_source_and_manifest_are_rejected_without_waiting_for_a_writer() {
    let dir = TestDir::new();
    let root = dir.path("project");
    fs::create_dir(&root).unwrap();
    let source = dir.path("fifo.wav");
    let manifest = root.join("project.json");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&source)
            .arg(&manifest)
            .status()
            .unwrap()
            .success()
    );
    let repo = DirectoryRepository::new();
    assert!(repo.import_wav(&root, &source).is_err());
    assert!(repo.load(&root).is_err());
}

#[test]
fn interrupted_first_save_never_exposes_partial_json() {
    for stage in [
        SaveStage::NewManifestSynced,
        SaveStage::ManifestPublished,
        SaveStage::DirectorySynced,
    ] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let repo = DirectoryRepository::new();
        let snapshot = ProjectSnapshot {
            revision: ProjectRevision(0),
            document: ProjectDocument::new("Premier"),
        };
        assert!(repo.save_impl(&root, &snapshot, Some(stage)).is_err());
        if stage == SaveStage::NewManifestSynced {
            assert!(!root.join("project.json").exists());
            assert!(repo.load(&root).is_err());
        } else {
            assert_eq!(repo.load(&root).unwrap(), snapshot);
        }
        repo.save(&root, &snapshot).unwrap();
        assert_eq!(repo.load(&root).unwrap(), snapshot);
    }
}
