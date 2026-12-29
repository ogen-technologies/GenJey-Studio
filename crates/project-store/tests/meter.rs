//! Actual files validate the schema9 meter through durable snapshots.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::{ProjectDocument, ProjectSnapshot, SynthParameters};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, TICKS_PER_BEAT};
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "studio-meter-store-{}-{}",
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
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn fixture(temp: &TestDir) -> (ProjectController, PathBuf, PathBuf, Vec<u8>) {
    let source = temp.path("original.wav");
    studio_media::write_wav(&source, 44100, &[[0.25, -0.5]; 1024]).unwrap();
    let bytes = fs::read(&source).unwrap();
    let directory = temp.path("project");
    let repository = DirectoryRepository::new();
    let media = repository.import_wav(&directory, &source).unwrap();
    let mut d = ProjectDocument::new("Mesure et médias immuables");
    d.set_tempo(123_456).unwrap();
    let audio = d.import_audio(media, "Original".into(), beat(2)).unwrap();
    d.create_take_set(audio).unwrap();
    let instrument = d
        .create_instrument_clip(
            "Hors grille".into(),
            beat(3),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    d.add_note(
        instrument,
        64,
        101,
        BeatTime::from_ticks(137),
        BeatTime::from_ticks(48001),
    )
    .unwrap();
    (ProjectController::new(d).unwrap(), directory, source, bytes)
}
fn command(numerator: u8, denominator: u8) -> EditCommand {
    EditCommand::SetTimeSignature {
        numerator,
        denominator,
    }
}
fn content(snapshot: &ProjectSnapshot) -> serde_json::Value {
    let mut value = serde_json::to_value(&snapshot.document).unwrap();
    value.as_object_mut().unwrap().remove("numerator");
    value.as_object_mut().unwrap().remove("denominator");
    value
}
fn assert_media(
    c: &ProjectController,
    directory: &std::path::Path,
    source: &std::path::Path,
    bytes: &[u8],
) {
    assert_eq!(fs::read(source).unwrap(), bytes);
    assert_eq!(c.snapshot().document.assets().len(), 1);
    assert_eq!(
        fs::read(directory.join(c.snapshot().document.assets()[0].relative_path())).unwrap(),
        bytes
    );
}
#[test]
fn meter_save_journal_recovery_reopen_use_schema9_without_changing_content_or_media() {
    let temp = TestDir::new();
    let (mut c, directory, source, bytes) = fixture(&temp);
    let repository = DirectoryRepository::new();
    let initial = c.snapshot().clone();
    assert!(repository.save(&directory, &initial).unwrap().durable);
    let manifest = fs::read(directory.join("project.json")).unwrap();
    let encoded = serde_json::to_vec(&command(7, 8)).unwrap();
    c.execute(serde_json::from_slice(&encoded).unwrap())
        .unwrap();
    let ack = repository
        .append_snapshot(&directory, c.snapshot())
        .unwrap();
    assert!(ack.durable);
    assert_eq!(ack.revision, c.snapshot().revision);
    assert_eq!(ack.sequence, 1);
    let recovered = DirectoryRepository::new().recover(&directory).unwrap();
    assert!(recovered.recovered);
    assert_eq!(recovered.snapshot, *c.snapshot());
    assert_eq!(recovered.sequence, 1);
    assert!(!recovered.incomplete_tail);
    assert_eq!(recovered.snapshot.document.time_signature(), (7, 8));
    assert_eq!(recovered.snapshot.document.version(), 12);
    assert_eq!(content(&recovered.snapshot), content(&initial));
    assert_eq!(
        fs::read(directory.join("project.json")).unwrap(),
        manifest,
        "recovery does not replace the last published manifest"
    );
    assert!(repository.save(&directory, c.snapshot()).unwrap().durable);
    assert_eq!(fs::read(directory.join("previous.json")).unwrap(), manifest);
    let reopened = DirectoryRepository::new().load(&directory).unwrap();
    assert_eq!(reopened, *c.snapshot());
    assert_eq!(reopened.document.version(), 12);
    assert_eq!(content(&reopened), content(&initial));
    assert_media(&c, &directory, &source, &bytes);
}
#[test]
fn meter_undo_redo_and_torn_journal_tail_recover_last_acknowledged_measure_exactly() {
    let temp = TestDir::new();
    let (mut c, directory, source, bytes) = fixture(&temp);
    let repository = DirectoryRepository::new();
    let initial = c.snapshot().clone();
    repository.save(&directory, &initial).unwrap();
    c.execute(command(7, 8)).unwrap();
    assert!(
        repository
            .append_snapshot(&directory, c.snapshot())
            .unwrap()
            .durable
    );
    assert!(c.undo());
    let ack = repository
        .append_snapshot(&directory, c.snapshot())
        .unwrap();
    assert_eq!(ack.sequence, 2);
    assert!(ack.durable);
    let recovered = DirectoryRepository::new().recover(&directory).unwrap();
    assert_eq!(recovered.snapshot, *c.snapshot());
    assert_eq!(recovered.snapshot.document.time_signature(), (4, 4));
    assert_eq!(recovered.snapshot.revision.0, 2);
    assert!(c.redo());
    assert!(
        repository
            .append_snapshot(&directory, c.snapshot())
            .unwrap()
            .durable
    );
    c.execute(command(32, 32)).unwrap();
    let ack = repository
        .append_snapshot(&directory, c.snapshot())
        .unwrap();
    assert_eq!(ack.sequence, 4);
    assert!(ack.durable);
    let mut journal = fs::read(directory.join("journal.bin")).unwrap();
    journal.extend_from_slice(b"STJR\x02\x00\x01");
    fs::write(directory.join("journal.bin"), &journal).unwrap();
    let recovered = DirectoryRepository::new().recover(&directory).unwrap();
    assert!(recovered.incomplete_tail);
    assert_eq!(recovered.sequence, 4);
    assert_eq!(recovered.snapshot, *c.snapshot());
    assert_eq!(recovered.snapshot.document.time_signature(), (32, 32));
    assert_eq!(content(&recovered.snapshot), content(&initial));
    assert_eq!(fs::read(directory.join("journal.bin")).unwrap(), journal);
    assert_media(&c, &directory, &source, &bytes);
}
#[test]
fn meter_invalid_snapshots_cannot_overwrite_manifest_journal_or_original_media() {
    let temp = TestDir::new();
    let (mut c, directory, source, bytes) = fixture(&temp);
    let repository = DirectoryRepository::new();
    repository.save(&directory, c.snapshot()).unwrap();
    c.execute(command(7, 8)).unwrap();
    repository
        .append_snapshot(&directory, c.snapshot())
        .unwrap();
    let manifest = fs::read(directory.join("project.json")).unwrap();
    let journal = fs::read(directory.join("journal.bin")).unwrap();
    for (n, d) in [(0, 4), (33, 4), (255, 4), (7, 0), (7, 3), (7, 255)] {
        let mut value = serde_json::to_value(c.snapshot()).unwrap();
        value["document"]["numerator"] = n.into();
        value["document"]["denominator"] = d.into();
        value["revision"] = (c.snapshot().revision.0 + 1).into();
        let invalid: ProjectSnapshot = serde_json::from_value(value).unwrap();
        assert!(repository.save(&directory, &invalid).is_err());
        assert!(repository.append_snapshot(&directory, &invalid).is_err());
        assert_eq!(fs::read(directory.join("project.json")).unwrap(), manifest);
        assert_eq!(fs::read(directory.join("journal.bin")).unwrap(), journal);
        assert_media(&c, &directory, &source, &bytes);
        assert_eq!(
            DirectoryRepository::new().load(&directory).unwrap(),
            *c.snapshot()
        );
    }
}
