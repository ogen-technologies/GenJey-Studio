use super::*;
use studio_project_worker::{JobContext, WorkerServices};

struct FailedIo;
impl WorkerServices for FailedIo {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        Err("controlled I/O failure".into())
    }
}

#[test]
fn session_poll_and_selection_keep_general_projection_cached_but_detail_tracks_revision() {
    let mut session = Session::new(
        "presentation-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    session
        .controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Exact source".into(),
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
            params: studio_domain::SynthParameters::default(),
        })
        .unwrap();
    let clip = session.controller.snapshot().document.clips()[0]
        .id()
        .get()
        .to_string();
    let project = session.projection();
    let parsed: serde_json::Value = serde_json::from_str(&project).unwrap();
    assert!(parsed["tracks"][0]["clips"][0].get("notes").is_none());
    assert_eq!(session.selected_projection(), "null");
    let initial = session.presenter.borrow().stats();
    session.dispatch("select", &clip, 0.0, 0.0).unwrap();
    let detail: serde_json::Value = serde_json::from_str(&session.selected_projection()).unwrap();
    assert_eq!(detail["id"], clip);
    assert_eq!(detail["notes"], serde_json::json!([]));
    assert_eq!(detail["revision"], "1");
    assert_eq!(session.projection(), project);
    let selected = session.presenter.borrow().stats();
    assert_eq!(selected.project_builds, initial.project_builds);
    assert_eq!(selected.selected_builds, initial.selected_builds + 1);
    for _ in 0..100 {
        assert!(!session.poll());
        session.position += 0.25;
        session.peak = 0.1;
        session.projection();
        session.selected_projection();
    }
    assert_eq!(session.presenter.borrow().stats(), selected);
    session
        .controller
        .execute(EditCommand::SetTempo { milli_bpm: 121000 })
        .unwrap();
    let newer: serde_json::Value = serde_json::from_str(&session.selected_projection()).unwrap();
    assert_eq!(newer["revision"], "2");
    assert_eq!(newer["notes"], detail["notes"]);
    let edited = session.presenter.borrow().stats();
    assert_eq!(edited.selected_builds, selected.selected_builds + 1);
    session.dispatch("select", "invalid", 0.0, 0.0).unwrap();
    assert_eq!(session.selected_projection(), "null");
    assert_eq!(session.document_revision(), 2);
}

#[test]
fn sampler_import_restores_an_existing_audio_preview_cached_as_missing() {
    use studio_domain::{AssetId, MediaAsset};
    use studio_realtime_contracts::SourceFrame;
    let mut session = Session::new(
        "missing-preview-fixture".into(),
        ProjectWorker::with_services(FailedIo),
    );
    let hash = "a".repeat(64);
    let asset = MediaAsset::new(
        AssetId::new(99),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        1,
        SourceFrame(48000),
    )
    .unwrap();
    session
        .controller
        .execute(EditCommand::ImportAudio {
            asset: asset.clone(),
            name: "Originally missing".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let audio = session.controller.snapshot().document.clips()[0]
        .id()
        .get()
        .to_string();
    let missing: serde_json::Value = serde_json::from_str(&session.projection()).unwrap();
    assert_eq!(
        missing["tracks"][0]["clips"][0]["waveform"],
        serde_json::json!([])
    );
    let generation = session.media_generation;
    assert!(session.accept_samples(
        false,
        vec![studio_project_worker::ImportedSample {
            asset,
            waveform: vec![(-0.25, 0.5), (-0.75, 0.25)],
            name: "Restored source".into()
        }]
    ));
    assert_eq!(session.media_generation, generation + 1);
    let restored: serde_json::Value = serde_json::from_str(&session.projection()).unwrap();
    assert_eq!(restored["tracks"][0]["clips"][0]["id"], audio);
    assert_eq!(
        restored["tracks"][0]["clips"][0]["waveform"],
        serde_json::json!([[-0.25, 0.5], [-0.75, 0.25]])
    );
    let selected: serde_json::Value = serde_json::from_str(&session.selected_projection()).unwrap();
    assert_eq!(selected["deviceKind"], "Sampler");
    assert_eq!(selected["sample"]["path"], format!("media/{hash}.wav"));
}
