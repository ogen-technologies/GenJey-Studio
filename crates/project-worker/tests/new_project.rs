use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};
use studio_application::{EditCommand, ProjectController, ProjectIdentitySource, StorageError};
use studio_domain::{ProjectId, ProjectSnapshot};
use studio_project_worker::{JobOutput, JobTag, ProjectWorker, Task};
use studio_realtime_contracts::{EngineEpoch, ProjectRevision};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "studio-new-project-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct TestIdentity(thread::ThreadId, u64);
impl ProjectIdentitySource for TestIdentity {
    fn fresh_id(&self) -> Result<ProjectId, StorageError> {
        assert_ne!(thread::current().id(), self.0);
        if self.1 == 0 {
            return Err(StorageError("Entropie indisponible".into()));
        }
        Ok(ProjectId::new(self.1))
    }
}
fn create(parent: &Path, name: &str, id: u64) -> Task {
    Task::CreateProject {
        parent: parent.to_owned(),
        name: name.into(),
        previous_id: ProjectId::new(1),
        identity: Box::new(TestIdentity(thread::current().id(), id)),
    }
}

fn run(worker: &mut ProjectWorker, task: Task) -> Result<JobOutput, String> {
    let tag = JobTag {
        session: 8,
        revision: ProjectRevision(0),
        epoch: EngineEpoch(2),
        sample_rate: 48_000,
    };
    let handle = worker.submit(worker.reserve().unwrap(), tag, task).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = worker.try_recv() {
            assert_eq!(result.id, handle.id());
            assert_eq!(result.tag, tag);
            return result.output;
        }
        assert!(Instant::now() < deadline, "worker timeout");
        thread::sleep(Duration::from_millis(1));
    }
}

fn reopen(worker: &mut ProjectWorker, dir: &Path, expected: &ProjectSnapshot) {
    let JobOutput::Opened {
        recovery: Some(recovery),
        waveforms,
    } = run(
        worker,
        Task::Open {
            dir: dir.to_owned(),
            allow_missing: false,
        },
    )
    .unwrap()
    else {
        panic!("missing project")
    };
    assert!(waveforms.is_empty() && !recovery.recovered);
    assert_eq!(&recovery.snapshot, expected);
}

#[test]
fn new_project_reopens_with_fresh_identity_and_accepts_subsequent_saves() {
    let parent = Fixture::new();
    let mut worker = ProjectWorker::new().unwrap();
    for (name, id) in [("Morceau d’été", 77), ("Autre mix", 78)] {
        let dir = parent.0.join(name);
        let JobOutput::ProjectCreated { snapshot, receipt } =
            run(&mut worker, create(&parent.0, name, id)).unwrap()
        else {
            panic!("missing durable project")
        };
        assert_eq!(snapshot.revision, ProjectRevision(0));
        assert_eq!(snapshot.document.id(), ProjectId::new(id));
        assert_eq!(snapshot.document.name(), name);
        assert!(snapshot.document.assets().is_empty() && snapshot.document.tracks().is_empty());
        assert_eq!(receipt.manifest_path, dir.join("project.json"));
        assert_eq!(receipt.revision, snapshot.revision);
        assert!(receipt.durable);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        reopen(&mut worker, &dir, &snapshot);

        let mut controller = ProjectController::from_snapshot(*snapshot).unwrap();
        controller
            .execute(EditCommand::SetTempo { milli_bpm: 133_000 })
            .unwrap();
        let JobOutput::Saved(saved) = run(
            &mut worker,
            Task::Save {
                dir: dir.clone(),
                snapshot: controller.snapshot().clone(),
            },
        )
        .unwrap() else {
            panic!("missing save receipt")
        };
        assert!(saved.durable && saved.revision == ProjectRevision(1));
        reopen(&mut worker, &dir, controller.snapshot());

        let bytes = fs::read(&receipt.manifest_path).unwrap();
        assert!(run(&mut worker, create(&parent.0, name, id + 100)).is_err());
        assert_eq!(fs::read(&receipt.manifest_path).unwrap(), bytes);
    }
}

#[test]
fn new_project_rejects_traversal_links_and_existing_entries_without_altering_them() {
    let parent = Fixture::new();
    let mut worker = ProjectWorker::new().unwrap();
    let empty = parent.0.join("empty");
    fs::create_dir(&empty).unwrap();
    fs::write(parent.0.join("file"), b"keep").unwrap();
    symlink(&empty, parent.0.join("link")).unwrap();
    for name in [
        "empty",
        "file",
        "link",
        "empty/child",
        ".",
        "..",
        "  ",
        "bad\\name",
    ] {
        assert!(run(&mut worker, create(&parent.0, name, 12)).is_err());
    }
    for path in ["link", "empty/..", "missing"] {
        assert!(run(&mut worker, create(&parent.0.join(path), "project", 12)).is_err());
    }
    assert!(run(&mut worker, create(&empty, "../project", 12)).is_err());
    assert!(run(&mut worker, create(&empty, "project", 0)).is_err());
    assert!(run(&mut worker, create(&empty, "project", 1)).is_err());
    assert_eq!(fs::read_dir(&parent.0).unwrap().count(), 3);
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    assert_eq!(fs::read(parent.0.join("file")).unwrap(), b"keep");
    assert_eq!(fs::read_link(parent.0.join("link")).unwrap(), empty);
}
