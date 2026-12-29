use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::ProjectDocument;
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::BeatTime;
thread_local! {
    static OBSERVE: Cell<bool> = const { Cell::new(false) };
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}
struct ObservedAllocator;
fn observed(size: usize) {
    OBSERVE.with(|scope| {
        if scope.get() {
            LARGEST.with(|n| n.set(n.get().max(size)));
        }
    });
}
// SAFETY: These test-only hooks forward every operation and original layout to System.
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
        let p = std::env::temp_dir().join(format!(
            "studio-publish-capture-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn wav(path: &Path, channels: u16, samples: &[f32]) {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    let mut writer = hound::WavWriter::new(
        file,
        hound::WavSpec {
            channels,
            sample_rate: 48000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .unwrap();
    for sample in samples {
        writer.write_sample(*sample).unwrap();
    }
    writer.finalize().unwrap();
}
#[test]
fn recorded_media_publication_undo_and_save_keep_original_take() {
    let temp = Temp::new();
    let source = temp.0.join("original.wav");
    wav(&source, 2, &[0.25, -0.5, 0.2, -0.4]);
    let original = fs::read(&source).unwrap();
    let root = temp.0.join("project");
    let repo = DirectoryRepository::new();
    let asset = repo.publish_recorded_wav(&root, &source).unwrap();
    let mut controller = ProjectController::new(ProjectDocument::new("Prise")).unwrap();
    controller
        .execute(EditCommand::ImportAudio {
            asset: asset.clone(),
            name: "Prise".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    repo.save(&root, controller.snapshot()).unwrap();
    assert_eq!(repo.load(&root).unwrap(), *controller.snapshot());
    assert!(controller.undo());
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(
        fs::read(root.join(asset.relative_path())).unwrap(),
        original
    );
    let second = repo.publish_recorded_wav(&root, &source).unwrap();
    assert_eq!(second, asset);
}
#[test]
fn recorded_publication_rejects_nan_partial_and_malformed_riff_without_media() {
    for case in 0..5 {
        let temp = Temp::new();
        let source = temp.0.join("source.wav");
        wav(
            &source,
            1,
            if case == 0 { &[f32::NAN] } else { &[0.25, 0.5] },
        );
        match case {
            1 => {
                let bytes = fs::read(&source).unwrap();
                fs::write(&source, &bytes[..bytes.len() - 1]).unwrap();
            }
            2 => {
                fs::OpenOptions::new().append(true).open(&source).unwrap();
                use std::io::Write;
                fs::OpenOptions::new()
                    .append(true)
                    .open(&source)
                    .unwrap()
                    .write_all(&[0])
                    .unwrap();
            }
            3 => {
                let mut bytes = fs::read(&source).unwrap();
                bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
                fs::write(&source, bytes).unwrap();
            }
            4 => {
                let mut writer = hound::WavWriter::create(
                    temp.0.join("integer.wav"),
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: 48000,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )
                .unwrap();
                writer.write_sample(200_i16).unwrap();
                writer.finalize().unwrap();
                fs::rename(temp.0.join("integer.wav"), &source).unwrap();
            }
            _ => {}
        }
        let original = fs::read(&source).unwrap();
        let root = temp.0.join("project");
        assert!(
            DirectoryRepository::new()
                .publish_recorded_wav(&root, &source)
                .is_err()
        );
        assert_eq!(fs::read(source).unwrap(), original);
        assert!(fs::read_dir(root.join("media")).unwrap().next().is_none());
    }
}
#[test]
fn recorded_publication_refuses_symlink_parents_sources_and_hash_collision() {
    let temp = Temp::new();
    let source = temp.0.join("source.wav");
    wav(&source, 1, &[0.5]);
    std::os::unix::fs::symlink(&source, temp.0.join("link.wav")).unwrap();
    let repo = DirectoryRepository::new();
    assert!(
        repo.publish_recorded_wav(&temp.0.join("project"), &temp.0.join("link.wav"))
            .is_err()
    );
    std::os::unix::fs::symlink(&temp.0, temp.0.join("alias")).unwrap();
    assert!(
        repo.publish_recorded_wav(&temp.0.join("project"), &temp.0.join("alias/source.wav"))
            .is_err()
    );
    assert!(
        repo.publish_recorded_wav(&temp.0.join("alias/project"), &source)
            .is_err()
    );
    let asset = repo
        .publish_recorded_wav(&temp.0.join("project"), &source)
        .unwrap();
    let target = temp.0.join("project").join(asset.relative_path());
    fs::write(&target, b"altered immutable media").unwrap();
    assert!(
        repo.publish_recorded_wav(&temp.0.join("project"), &source)
            .is_err()
    );
    assert_eq!(fs::read(target).unwrap(), b"altered immutable media");
}
#[test]
fn recorded_publication_refuses_fifo_without_blocking_and_unsafe_destination() {
    let temp = Temp::new();
    let fifo = temp.0.join("pipe.wav");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let begin = std::time::Instant::now();
    assert!(
        DirectoryRepository::new()
            .publish_recorded_wav(&temp.0.join("project"), &fifo)
            .is_err()
    );
    assert!(begin.elapsed() < std::time::Duration::from_secs(1));
    let source = temp.0.join("source.wav");
    wav(&source, 2, &[0.1, 0.2]);
    let root = temp.0.join("unsafe");
    fs::create_dir(&root).unwrap();
    std::os::unix::fs::symlink(&temp.0, root.join("media")).unwrap();
    assert!(
        DirectoryRepository::new()
            .publish_recorded_wav(&root, &source)
            .is_err()
    );
}
#[test]
fn recorded_publication_refuses_future_project_and_empty_wav() {
    let temp = Temp::new();
    let source = temp.0.join("source.wav");
    wav(&source, 1, &[0.5]);
    let root = temp.0.join("project");
    fs::create_dir(&root).unwrap();
    let controller = ProjectController::new(ProjectDocument::new("future")).unwrap();
    let mut document = serde_json::to_value(controller.snapshot()).unwrap();
    document["document"]["version"] = serde_json::json!(u32::MAX);
    fs::write(
        root.join("project.json"),
        serde_json::to_vec(&document).unwrap(),
    )
    .unwrap();
    assert!(
        DirectoryRepository::new()
            .publish_recorded_wav(&root, &source)
            .is_err()
    );
    assert!(!root.join("media").exists());
    let empty = temp.0.join("empty.wav");
    wav(&empty, 1, &[]);
    assert!(
        DirectoryRepository::new()
            .publish_recorded_wav(&temp.0.join("empty-project"), &empty)
            .is_err()
    );
}

#[test]
fn recorded_publication_memory_is_bounded_for_eight_mib_take() {
    let temp = Temp::new();
    let source = temp.0.join("long.wav");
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
    for n in 0..1_048_576 {
        let sample = (n as f32 * 0.013).sin() * 0.25;
        writer.write_sample(sample).unwrap();
        writer.write_sample(-sample).unwrap();
    }
    writer.finalize().unwrap();
    LARGEST.with(|n| n.set(0));
    OBSERVE.with(|scope| scope.set(true));
    let result = DirectoryRepository::new().publish_recorded_wav(&temp.0.join("project"), &source);
    OBSERVE.with(|scope| scope.set(false));
    let largest = LARGEST.with(Cell::get);
    assert!(
        largest <= 65_536,
        "largest Rust allocation was {largest} bytes"
    );
    let asset = result.unwrap();
    assert_eq!(asset.frames().0, 1_048_576);
    assert_eq!(asset.channels(), 2);
    assert_eq!(studio_media::content_hash(&source).unwrap(), asset.hash());
}
