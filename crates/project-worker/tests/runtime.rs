use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use studio_application::{JournalReceipt, SaveReceipt};
use studio_domain::{ProjectDocument, ProjectSnapshot};
use studio_project_worker::*;
use studio_realtime_contracts::{EngineEpoch, ProjectRevision};

fn tag(revision: u64) -> JobTag {
    JobTag {
        session: 1,
        revision: ProjectRevision(revision),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
    }
}
fn snapshot(revision: u64) -> ProjectSnapshot {
    ProjectSnapshot {
        revision: ProjectRevision(revision),
        document: ProjectDocument::new("Fixture"),
    }
}
fn save(revision: u64) -> Task {
    Task::Save {
        dir: PathBuf::from("fixture"),
        snapshot: snapshot(revision),
    }
}
fn receive(worker: &mut ProjectWorker) -> JobResult {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(r) = worker.try_recv() {
            return r;
        }
        assert!(Instant::now() < deadline, "worker timeout");
        std::thread::yield_now();
    }
}
struct Gate {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    calls: Arc<AtomicUsize>,
}
impl WorkerServices for Gate {
    fn execute(&mut self, task: Task, _: &JobContext) -> Result<JobOutput, String> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.entered.send(()).unwrap();
            self.release.recv().unwrap();
        }
        let Task::Save { snapshot, .. } = task else {
            return Err("unexpected".into());
        };
        Ok(JobOutput::Saved(SaveReceipt {
            revision: snapshot.revision,
            manifest_path: PathBuf::from("manifest"),
            durable: true,
        }))
    }
}
#[test]
fn admission_includes_running_and_unconsumed_results_without_gui_wait() {
    let (entered, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut worker = ProjectWorker::with_services(Gate {
        entered,
        release: gate,
        calls,
    })
    .unwrap();
    for i in 0..JOB_CAPACITY {
        let a = worker.reserve().unwrap();
        worker.submit(a, tag(i as u64), save(i as u64)).unwrap();
    }
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(worker.try_recv().is_none());
    assert!(worker.reserve().is_err());
    assert_eq!(worker.outstanding(), 8);
    release.send(()).unwrap();
    for _ in 0..8 {
        let _ = receive(&mut worker);
    }
    assert_eq!(worker.outstanding(), 0);
    let unused = worker.reserve().unwrap();
    assert_eq!(worker.outstanding(), 1);
    drop(unused);
    assert_eq!(worker.outstanding(), 0);
}
struct Immediate;
impl WorkerServices for Immediate {
    fn execute(&mut self, task: Task, _: &JobContext) -> Result<JobOutput, String> {
        let Task::Save { snapshot, .. } = task else {
            return Err("unexpected".into());
        };
        Ok(JobOutput::Saved(SaveReceipt {
            revision: snapshot.revision,
            manifest_path: PathBuf::from("manifest"),
            durable: true,
        }))
    }
}
#[test]
fn exact_tags_and_foreign_admission_rejection() {
    let mut a = ProjectWorker::with_services(Immediate).unwrap();
    let b = ProjectWorker::with_services(Immediate).unwrap();
    assert!(a.submit(b.reserve().unwrap(), tag(1), save(1)).is_err());
    assert_eq!(b.outstanding(), 0);
    let expected = JobTag {
        session: 7,
        revision: ProjectRevision(19),
        epoch: EngineEpoch(4),
        sample_rate: 44100,
    };
    a.submit(a.reserve().unwrap(), expected, save(19)).unwrap();
    let result = receive(&mut a);
    assert_eq!(result.tag, expected);
    for changed in [
        JobTag {
            session: 8,
            ..expected
        },
        JobTag {
            revision: ProjectRevision(20),
            ..expected
        },
        JobTag {
            epoch: EngineEpoch(5),
            ..expected
        },
        JobTag {
            sample_rate: 48000,
            ..expected
        },
    ] {
        assert!(!expected.matches(changed));
    }
}
struct CancelledRender {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}
impl WorkerServices for CancelledRender {
    fn execute(&mut self, _: Task, ctx: &JobContext) -> Result<JobOutput, String> {
        ctx.report_progress(137, 1000);
        self.started.send(()).unwrap();
        self.release.recv().unwrap();
        assert!(ctx.is_cancelled());
        Err("Opération annulée".into())
    }
}
#[test]
fn cancellation_and_progress_are_atomic_and_shutdown_does_not_join() {
    let (started, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut worker = ProjectWorker::with_services(CancelledRender {
        started,
        release: gate,
    })
    .unwrap();
    let h = worker
        .submit(worker.reserve().unwrap(), tag(1), save(1))
        .unwrap();
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(h.progress(), (137, 1000));
    assert_eq!(h.fraction(), 0.137);
    h.cancel();
    release.send(()).unwrap();
    assert!(receive(&mut worker).output.is_err());
    let (started, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut worker = ProjectWorker::with_services(CancelledRender {
        started,
        release: gate,
    })
    .unwrap();
    worker
        .submit(worker.reserve().unwrap(), tag(1), save(1))
        .unwrap();
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(worker); // The fake service is still waiting: a join here would deadlock.
    release.send(()).unwrap();
}
struct Updates {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    revisions: mpsc::Sender<(u64, bool)>,
}
impl WorkerServices for Updates {
    fn execute(&mut self, task: Task, ctx: &JobContext) -> Result<JobOutput, String> {
        let Task::Update { snapshot, .. } = task else {
            return Err("unexpected".into());
        };
        if snapshot.revision.0 == 1 {
            self.started.send(()).unwrap();
            self.release.recv().unwrap();
        }
        let obsolete = ctx.preparation_cancellation().load(Ordering::Acquire);
        self.revisions
            .send((snapshot.revision.0, obsolete))
            .unwrap();
        Ok(JobOutput::Updated {
            journal: Ok(JournalReceipt {
                revision: snapshot.revision,
                sequence: snapshot.revision.0,
                durable: true,
            }),
            plan: None,
        })
    }
}
#[test]
fn superseded_preparation_preserves_every_journal_request() {
    let (started, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (revisions, observed) = mpsc::channel();
    let mut worker = ProjectWorker::with_services(Updates {
        started,
        release: gate,
        revisions,
    })
    .unwrap();
    for revision in 1..=3 {
        worker
            .submit(
                worker.reserve().unwrap(),
                tag(revision),
                Task::Update {
                    dir: "fixture".into(),
                    snapshot: snapshot(revision),
                    rate: Some(48000),
                    cursor: 0,
                    epoch: EngineEpoch(1),
                },
            )
            .unwrap();
        if revision == 1 {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
    release.send(()).unwrap();
    for _ in 0..3 {
        assert!(receive(&mut worker).output.is_ok());
    }
    assert_eq!(observed.recv().unwrap(), (1, true));
    assert_eq!(observed.recv().unwrap(), (2, true));
    assert_eq!(observed.recv().unwrap(), (3, false));
}
