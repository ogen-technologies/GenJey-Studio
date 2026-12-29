use super::*;
use std::time::{Duration, Instant};
use studio_audio_engine::AudioEngine;
use studio_project_worker::{JobContext, WorkerServices};
use studio_realtime_contracts::{LaunchQuantization, PlaybackAction, PlaybackRequest};

struct NoIo;
impl WorkerServices for NoIo {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        Err("test".into())
    }
}
fn until(mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(4));
        std::thread::sleep(Duration::from_millis(5))
    }
}
fn setup(dir: &std::path::Path) -> (Session, TrackId) {
    let mut s = Session::new(dir.into(), ProjectWorker::with_services(NoIo));
    let mut d = ProjectDocument::new("Take");
    let track = d.create_audio_track("Audio".into()).unwrap();
    s.controller = ProjectController::new(d).unwrap();
    (s, track)
}
fn request(s: &Session) -> Value {
    json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string()})
}
#[test]
fn rendered_stop_is_recoverable_discarded_only_after_durable_commit_and_undoable() {
    let path = std::env::temp_dir().join(format!("studio-scene-review-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let (mut original, track) = setup(&path);
    let mut plan = studio_graph_compiler::compile(
        original.controller.snapshot(),
        &path,
        48000,
        EngineEpoch(1),
    )
    .unwrap();
    original.attach_performance(&mut plan);
    let mut engine = AudioEngine::new(plan);
    let context = Context {
        project: original.controller.snapshot().document.id().get(),
        revision: 0,
        tempo: 120000,
        rate: 48000,
    };
    let port = original.performance.port.take().unwrap();
    original
        .launch_take_job(Operation::Capture(Box::new(port), context))
        .unwrap();
    until(|| original.performance.job.as_ref().unwrap().armed());
    engine.play(true);
    engine
        .request_playback(
            PlaybackRequest::new(
                1,
                engine.playback_scope(),
                PlaybackAction::StopClip { track: track.get() },
                LaunchQuantization::Immediate,
            )
            .unwrap(),
        )
        .unwrap();
    engine.process(&mut [0.; 512], &mut [0.; 512]);
    engine.play(false);
    engine.process(&mut [0.; 64], &mut [0.; 64]);
    until(|| {
        original.poll_performance();
        !original.performance_busy()
    });
    let rows = serde_json::from_str::<Value>(&original.performance_projection()).unwrap();
    assert_eq!(rows["review"], true);
    assert_eq!(rows["regions"][0]["end"], 512. / 24000.);
    assert_eq!(original.document_revision(), 0);
    drop(original);
    let (mut s, _) = setup(&path);
    s.dispatch_performance("performance.recover", &request(&s).to_string())
        .unwrap();
    until(|| {
        s.poll_performance();
        !s.performance_busy()
    });
    let mut target = request(&s);
    target["pass"] = json!(0);
    s.dispatch_performance("performance.commit", &target.to_string())
        .unwrap();
    let after = s.controller.snapshot().document.performance_regions();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].clip(), None);
    assert!(
        s.dispatch_performance("performance.commit", &target.to_string())
            .is_err()
    );
    assert_eq!(std::fs::read_dir(&path).unwrap().count(), 1);
    s.journal_revision = Some(ProjectRevision(1));
    s.poll_performance();
    until(|| {
        s.poll_performance();
        !s.performance_busy()
    });
    assert_eq!(std::fs::read_dir(&path).unwrap().count(), 0);
    assert!(s.controller.undo());
    assert!(
        s.controller
            .snapshot()
            .document
            .performance_regions()
            .is_empty()
    );
    std::fs::remove_dir(path).unwrap();
}

#[test]
fn scene_region_edit_preserves_identity_and_refuses_stale_deletion() {
    let (mut s, track) = setup(std::path::Path::new("scene-fixture"));
    s.controller
        .execute(EditCommand::CommitPerformance {
            regions: vec![Region {
                track,
                start: BeatTime::ZERO,
                end: beat(2.).unwrap(),
                phase: BeatTime::ZERO,
                clip: None,
                enabled: true,
            }],
        })
        .unwrap();
    let id = s.controller.snapshot().document.performance_regions()[0].id();
    let mut target = request(&s);
    target["id"] = json!(id.get().to_string());
    target["start"] = json!(1.5);
    target["end"] = json!(2.5);
    target["phase"] = json!(0.);
    target["enabled"] = json!(false);
    s.dispatch_performance("performance.edit", &target.to_string())
        .unwrap();
    let updated = s.controller.snapshot().document.performance_regions()[0];
    assert_eq!(updated.id(), id);
    assert_eq!(updated.start(), beat(1.5).unwrap());
    assert!(!updated.enabled());
    assert!(
        s.dispatch_performance("performance.remove", &target.to_string())
            .is_err()
    );
    target["revision"] = json!(s.document_revision().to_string());
    s.dispatch_performance("performance.remove", &target.to_string())
        .unwrap();
    assert!(
        s.controller
            .snapshot()
            .document
            .performance_regions()
            .is_empty()
    );
}
