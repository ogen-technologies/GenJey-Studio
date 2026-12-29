//! Real disk tests for autonomous frozen project copies; no Qt or audio device.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::{AssetId, MediaAsset, ProjectDocument, ProjectSnapshot, SampleParameters};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, SourceFrame, TICKS_PER_BEAT};

thread_local! {
    static OBSERVE: Cell<bool> = const { Cell::new(false) };
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}
struct ObservedAllocator;
fn observed(size: usize) {
    OBSERVE.with(|scope| {
        if scope.get() {
            LARGEST.with(|largest| largest.set(largest.get().max(size)));
        }
    });
}
// SAFETY: Test-only hooks forward the allocation and original layout to System.
unsafe impl GlobalAlloc for ObservedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        observed(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        observed(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        observed(size);
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: ObservedAllocator = ObservedAllocator;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "studio-portable-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn beats(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn fixture(temp: &Temp, frames: usize) -> (DirectoryRepository, ProjectController) {
    let source = temp.path("original.wav");
    let samples: Vec<_> = (0..frames)
        .map(|n| [if n % 137 == 0 { 0.4 } else { 0.0 }, -0.125])
        .collect();
    studio_media::write_wav(&source, 48000, &samples).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&temp.path("source"), &source).unwrap();
    let mut document = ProjectDocument::new("Son autonome");
    document
        .import_audio(asset, "Original".into(), BeatTime::ZERO)
        .unwrap();
    let controller = ProjectController::new(document).unwrap();
    repo.save(&temp.path("source"), controller.snapshot())
        .unwrap();
    (repo, controller)
}
fn copy(repo: &DirectoryRepository, temp: &Temp, snapshot: &ProjectSnapshot) {
    repo.prepare_portable_copy(
        &temp.path("source"),
        snapshot,
        &temp.path("copy"),
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap();
}
fn media_path(root: &Path, snapshot: &ProjectSnapshot) -> PathBuf {
    root.join(snapshot.document.assets()[0].relative_path())
}

#[test]
fn frozen_revision_media_and_effects_reopen_after_source_move_without_historical_journal() {
    let temp = Temp::new();
    let (repo, mut controller) = fixture(&temp, 4800);
    let track = controller.snapshot().document.tracks()[0].id();
    for program in [
        EffectProgram::Delay {
            time_ms: 137.0,
            feedback: 0.4,
            mix: 0.35,
        },
        EffectProgram::Reverb {
            room_size: 0.6,
            damping: 0.4,
            mix: 0.25,
        },
    ] {
        controller
            .execute(EditCommand::AddEffect { track, program })
            .unwrap();
    }
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::DuplicateClip {
            clip,
            start: beats(4),
        })
        .unwrap();
    repo.append_snapshot(&temp.path("source"), controller.snapshot())
        .unwrap();
    let original_manifest = fs::read(temp.path("source/project.json")).unwrap();
    let original_media = fs::read(media_path(&temp.path("source"), controller.snapshot())).unwrap();
    let mut progress = Vec::new();
    let receipt = repo
        .prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |copied, total| progress.push((copied, total)),
        )
        .unwrap();
    assert_eq!(receipt.revision, controller.snapshot().revision);
    assert_eq!(receipt.destination, temp.path("copy"));
    assert_eq!(receipt.media_files, 1);
    assert_eq!(receipt.media_bytes, original_media.len() as u64);
    assert_eq!(progress.first(), Some(&(0, receipt.media_bytes)));
    assert_eq!(
        progress.last(),
        Some(&(receipt.media_bytes, receipt.media_bytes))
    );
    assert!(
        progress
            .windows(2)
            .all(|p| p[0].0 <= p[1].0 && p[0].1 == p[1].1)
    );
    assert_eq!(
        fs::read(temp.path("source/project.json")).unwrap(),
        original_manifest
    );
    assert_eq!(
        fs::read(media_path(&temp.path("source"), controller.snapshot())).unwrap(),
        original_media
    );
    let entries: Vec<_> = fs::read_dir(temp.path("copy"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries.len(), 2);
    assert!(entries.contains(&"media".into()));
    assert!(entries.contains(&"project.json".into()));
    let before =
        studio_media::decode_wav(&media_path(&temp.path("source"), controller.snapshot())).unwrap();
    fs::rename(temp.path("source"), temp.path("source-moved")).unwrap();
    fs::remove_file(temp.path("original.wav")).unwrap();
    let recovered = repo.recover(&temp.path("copy")).unwrap();
    assert_eq!(recovered.snapshot, *controller.snapshot());
    assert_eq!(recovered.sequence, 0);
    assert!(!recovered.recovered);
    assert!(
        repo.missing_media(&temp.path("copy"), &recovered.snapshot)
            .unwrap()
            .is_empty()
    );
    let after =
        studio_media::decode_wav(&media_path(&temp.path("copy"), &recovered.snapshot)).unwrap();
    assert_eq!(before.frames, after.frames);
}

#[test]
fn assets_only_referenced_by_take_lanes_and_sample_devices_are_preserved() {
    let temp = Temp::new();
    let (repo, mut controller) = fixture(&temp, 480);
    let original = controller.snapshot().document.assets()[0].clone();
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::CreateTakeSet { clip })
        .unwrap();
    let set = controller
        .snapshot()
        .document
        .clip(clip)
        .unwrap()
        .take_set()
        .unwrap();
    for (name, level) in [("second", 0.375), ("device", -0.5)] {
        let path = temp.path(&format!("{name}.wav"));
        studio_media::write_wav(&path, 48000, &[[level, level]; 480]).unwrap();
        let asset = repo.import_wav(&temp.path("source"), &path).unwrap();
        if name == "second" {
            controller
                .execute(EditCommand::AddTakeLane {
                    take_set: set,
                    asset,
                    name: "Prise conservée".into(),
                    source_offset: SourceFrame(0),
                    source_length: SourceFrame(480),
                    destination_start: SourceFrame(0),
                })
                .unwrap();
        } else {
            controller
                .execute(EditCommand::CreateSamplerClip {
                    asset,
                    name: "Sampler autonome".into(),
                    start: BeatTime::ZERO,
                    length: beats(4),
                    params: SampleParameters::default(),
                })
                .unwrap();
        }
    }
    assert_eq!(controller.snapshot().document.assets().len(), 3);
    copy(&repo, &temp, controller.snapshot());
    fs::rename(temp.path("source"), temp.path("source-moved")).unwrap();
    let reopened = repo.load(&temp.path("copy")).unwrap();
    assert_eq!(reopened, *controller.snapshot());
    assert_eq!(fs::read_dir(temp.path("copy/media")).unwrap().count(), 3);
    assert!(
        reopened
            .document
            .assets()
            .iter()
            .any(|asset| asset.hash() == original.hash())
    );
    for asset in reopened.document.assets() {
        assert_eq!(
            studio_media::content_hash(&temp.path("copy").join(asset.relative_path())).unwrap(),
            asset.hash()
        );
        assert_eq!(
            studio_media::decode_wav(&temp.path("copy").join(asset.relative_path()))
                .unwrap()
                .frames
                .len(),
            480
        );
    }
}

#[test]
fn existing_destination_even_empty_and_nested_source_destination_are_refused() {
    let temp = Temp::new();
    let (repo, controller) = fixture(&temp, 480);
    fs::create_dir(temp.path("copy")).unwrap();
    for destination in [
        temp.path("copy"),
        temp.path("source"),
        temp.path("source/nested"),
    ] {
        assert!(
            repo.prepare_portable_copy(
                &temp.path("source"),
                controller.snapshot(),
                &destination,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
    }
    assert!(fs::read_dir(temp.path("copy")).unwrap().next().is_none());
    fs::write(temp.path("copy/user.txt"), b"preserve me").unwrap();
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .is_err()
    );
    assert_eq!(
        fs::read(temp.path("copy/user.txt")).unwrap(),
        b"preserve me"
    );
    assert!(!temp.path("source/nested").exists());
}

#[test]
fn cancelled_before_start_or_during_chunk_copy_publishes_no_manifest_and_cleans_owned_files() {
    let temp = Temp::new();
    let (repo, controller) = fixture(&temp, 96_000);
    let cancel = AtomicBool::new(true);
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &cancel,
            |_, _| {}
        )
        .is_err()
    );
    assert!(!temp.path("copy").exists());
    cancel.store(false, Ordering::Relaxed);
    let mut copied_before_cancel = 0;
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &cancel,
            |copied, total| {
                if copied > 0 {
                    assert!(copied < total);
                    copied_before_cancel = copied;
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        )
        .is_err()
    );
    assert!(copied_before_cancel > 0 && copied_before_cancel <= 65_536);
    assert!(!temp.path("copy").exists());
    cancel.store(false, Ordering::Relaxed);
    copy(&repo, &temp, controller.snapshot());
    assert_eq!(
        repo.load(&temp.path("copy")).unwrap(),
        *controller.snapshot()
    );
}

#[test]
fn cancellation_cleanup_preserves_foreign_entries_and_replaced_media() {
    let temp = Temp::new();
    let (repo, controller) = fixture(&temp, 96_000);
    let cancel = AtomicBool::new(false);
    let target = media_path(&temp.path("copy"), controller.snapshot());
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &cancel,
            |copied, _| {
                if copied > 0 && !cancel.swap(true, Ordering::Relaxed) {
                    fs::write(temp.path("copy/user.txt"), b"user work").unwrap();
                    fs::rename(&target, temp.path("copy/moved-owned.wav")).unwrap();
                    fs::write(&target, b"foreign replacement").unwrap();
                }
            }
        )
        .is_err()
    );
    assert!(!temp.path("copy/project.json").exists());
    assert_eq!(fs::read(temp.path("copy/user.txt")).unwrap(), b"user work");
    assert_eq!(fs::read(target).unwrap(), b"foreign replacement");
    assert!(temp.path("copy/moved-owned.wav").exists());
}

#[test]
fn missing_corrupt_and_truncated_media_never_produce_a_successful_copy() {
    for case in 0..3 {
        let temp = Temp::new();
        let (repo, controller) = fixture(&temp, 480);
        let path = media_path(&temp.path("source"), controller.snapshot());
        let original = fs::read(&path).unwrap();
        match case {
            0 => fs::remove_file(&path).unwrap(),
            1 => fs::write(&path, b"corrupt media").unwrap(),
            _ => fs::write(&path, &original[..original.len() - 1]).unwrap(),
        }
        assert!(
            repo.prepare_portable_copy(
                &temp.path("source"),
                controller.snapshot(),
                &temp.path("copy"),
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
        assert!(!temp.path("copy").exists());
        if case != 0 {
            assert_ne!(fs::read(path).unwrap(), original);
        }
    }
}

#[test]
fn hash_valid_wav_with_wrong_declared_dimensions_or_nonfinite_samples_is_refused() {
    for nonfinite in [false, true] {
        let temp = Temp::new();
        let path = temp.path("raw.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        writer
            .write_sample(if nonfinite { f32::NAN } else { 0.5 })
            .unwrap();
        writer.finalize().unwrap();
        let hash = studio_media::content_hash(&path).unwrap();
        let asset = MediaAsset::new(
            AssetId::new(0),
            hash.clone(),
            format!("media/{hash}.wav"),
            48000,
            1,
            SourceFrame(if nonfinite { 1 } else { 2 }),
        )
        .unwrap();
        let mut document = ProjectDocument::new("WAV invalide");
        document
            .import_audio(asset, "Raw".into(), BeatTime::ZERO)
            .unwrap();
        let controller = ProjectController::new(document).unwrap();
        fs::create_dir_all(temp.path("source/media")).unwrap();
        fs::copy(path, temp.path(&format!("source/media/{hash}.wav"))).unwrap();
        assert!(
            DirectoryRepository::new()
                .prepare_portable_copy(
                    &temp.path("source"),
                    controller.snapshot(),
                    &temp.path("copy"),
                    &AtomicBool::new(false),
                    |_, _| {}
                )
                .is_err()
        );
        assert!(!temp.path("copy").exists());
    }
}

#[test]
fn hostile_symlinks_parent_traversal_and_fifo_are_refused_without_following_them() {
    let temp = Temp::new();
    let (repo, controller) = fixture(&temp, 480);
    let symlink = std::os::unix::fs::symlink;
    fs::create_dir(temp.path("outside")).unwrap();
    symlink(temp.path("outside"), temp.path("alias")).unwrap();
    for destination in [
        temp.path("alias/copy"),
        temp.path("source/../copy"),
        temp.path("alias"),
    ] {
        assert!(
            repo.prepare_portable_copy(
                &temp.path("source"),
                controller.snapshot(),
                &destination,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
        );
    }
    symlink(temp.path("source"), temp.path("source-alias")).unwrap();
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source-alias"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .is_err()
    );
    let media = media_path(&temp.path("source"), controller.snapshot());
    fs::rename(&media, temp.path("real.wav")).unwrap();
    symlink(temp.path("real.wav"), media.clone()).unwrap();
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .is_err()
    );
    fs::remove_file(&media).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&media)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        repo.prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .is_err()
    );
    assert!(fs::read_dir(temp.path("outside")).unwrap().next().is_none());
    assert!(!temp.path("copy").exists());
}

#[test]
fn empty_project_copies_without_a_media_directory() {
    let temp = Temp::new();
    let repo = DirectoryRepository::new();
    let controller = ProjectController::new(ProjectDocument::new("Sans média")).unwrap();
    repo.save(&temp.path("source"), controller.snapshot())
        .unwrap();
    let receipt = repo
        .prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |copied, total| assert_eq!((copied, total), (0, 0)),
        )
        .unwrap();
    assert_eq!(receipt.media_files, 0);
    assert_eq!(receipt.media_bytes, 0);
    assert_eq!(
        repo.load(&temp.path("copy")).unwrap(),
        *controller.snapshot()
    );
    assert!(!temp.path("copy/media").exists());
}

#[test]
fn repeated_asset_content_is_copied_once_while_all_asset_ids_survive() {
    let temp = Temp::new();
    let (repo, mut controller) = fixture(&temp, 480);
    let asset = controller.snapshot().document.assets()[0].clone();
    controller
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Second reference".into(),
            start: beats(4),
        })
        .unwrap();
    assert_eq!(controller.snapshot().document.assets().len(), 2);
    let receipt = repo
        .prepare_portable_copy(
            &temp.path("source"),
            controller.snapshot(),
            &temp.path("copy"),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
    assert_eq!(receipt.media_files, 1);
    assert_eq!(fs::read_dir(temp.path("copy/media")).unwrap().count(), 1);
    assert_eq!(
        repo.load(&temp.path("copy")).unwrap(),
        *controller.snapshot()
    );
}

#[test]
fn foreign_manifest_or_media_appearing_during_copy_are_never_overwritten_or_deleted() {
    for replace_media in [false, true] {
        let temp = Temp::new();
        let (repo, controller) = fixture(&temp, 96_000);
        let mut injected = false;
        let target = if replace_media {
            media_path(&temp.path("copy"), controller.snapshot())
        } else {
            temp.path("copy/project.json")
        };
        assert!(
            repo.prepare_portable_copy(
                &temp.path("source"),
                controller.snapshot(),
                &temp.path("copy"),
                &AtomicBool::new(false),
                |copied, _| {
                    if copied > 0 && !injected {
                        injected = true;
                        if replace_media {
                            fs::rename(&target, temp.path("copy/original-owned.wav")).unwrap();
                        }
                        fs::write(&target, b"foreign user work").unwrap();
                    }
                }
            )
            .is_err()
        );
        assert!(injected);
        assert_eq!(fs::read(&target).unwrap(), b"foreign user work");
        if replace_media {
            assert!(!temp.path("copy/project.json").exists());
        }
        assert_eq!(
            repo.load(&temp.path("source")).unwrap(),
            *controller.snapshot()
        );
    }
}

#[test]
fn copy_validation_memory_is_bounded_independently_of_decoded_source_length() {
    let temp = Temp::new();
    let (repo, controller) = fixture(&temp, 480_000);
    LARGEST.with(|largest| largest.set(0));
    OBSERVE.with(|observe| observe.set(true));
    let result = repo.prepare_portable_copy(
        &temp.path("source"),
        controller.snapshot(),
        &temp.path("copy"),
        &AtomicBool::new(false),
        |_, _| {},
    );
    OBSERVE.with(|observe| observe.set(false));
    result.unwrap();
    let largest = LARGEST.with(Cell::get);
    assert!(
        largest <= 131_072,
        "largest allocation during copy: {largest}"
    );
}
