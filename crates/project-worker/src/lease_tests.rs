use super::*;
use std::time::Duration;

struct InFlight {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl WorkerServices for InFlight {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        self.entered.send(()).unwrap();
        self.release.recv_timeout(Duration::from_secs(8)).unwrap();
        Err("fin d’écriture simulée".into())
    }
}

#[test]
fn destroying_the_editor_keeps_its_lock_until_the_running_job_finishes() {
    let path = std::env::temp_dir().join(format!("studio-lease-job-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let (entered, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut worker = ProjectWorker::with_services(InFlight {
        entered,
        release: gate,
    })
    .unwrap();
    worker.adopt_lease(ProjectLease::acquire(&path, false, None).unwrap());
    worker
        .submit(
            worker.reserve().unwrap(),
            JobTag {
                session: 1,
                revision: ProjectRevision(0),
                epoch: EngineEpoch(1),
                sample_rate: 0,
            },
            Task::Save {
                dir: path.clone(),
                snapshot: ProjectSnapshot {
                    document: ProjectDocument::new("Fixture"),
                    revision: ProjectRevision(0),
                },
            },
        )
        .unwrap();
    wait.recv_timeout(Duration::from_secs(8)).unwrap();
    drop(worker);
    assert!(ProjectLease::acquire(&path, false, None).is_err());
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while ProjectLease::acquire(&path, false, None).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "directory still locked"
        );
        thread::sleep(Duration::from_millis(1));
    }
    std::fs::remove_dir(path).unwrap();
}
