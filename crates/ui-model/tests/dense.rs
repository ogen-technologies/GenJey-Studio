#[path = "../../../tests/fixtures/dense.rs"]
mod fixture;
use serde_json::{Value, json};
use studio_domain::{ProjectDocument, ProjectId, ProjectSnapshot};
use studio_realtime_contracts::ProjectRevision;
use studio_ui_model::{
    PresentationContext, Presenter, SourcePeaks, projection::CanonicalPresenter,
};

#[test]
fn actual_dense_document_has_complete_bounded_projections_and_round_trips() {
    let document = fixture::dense_document(ProjectId::new(u64::MAX - 1)).unwrap();
    let bytes = serde_json::to_vec(&document).unwrap();
    // Exercise a real regular file and the canonical serializer; repository
    // journal/recovery and the desktop are separate integration suites.
    let path = std::env::temp_dir().join(format!("studio-ui-corpus-{}.json", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut file, &bytes).unwrap();
    file.sync_all().unwrap();
    drop(file);
    let read = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let restored: ProjectDocument = serde_json::from_slice(&read).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored, document);
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(u64::MAX - 2),
        document: restored,
    };
    let commands = json!([]);
    let ctx = PresentationContext {
        generation: u64::MAX,
        project_dir: "/dense",
        can_undo: true,
        can_redo: false,
        commands: &commands,
        media_generation: 0,
    };
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let project_json = presenter.project(&snapshot, &peaks, &ctx).to_owned();
    let project: Value = serde_json::from_str(&project_json).unwrap();
    assert_eq!(project["tracks"].as_array().unwrap().len(), 64);
    assert_eq!(project["clipList"].as_array().unwrap().len(), 2000);
    let mut notes = 0_u64;
    let mut bands = 0;
    for (track_index, track) in project["tracks"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            track["id"],
            snapshot.document.tracks()[track_index]
                .id()
                .get()
                .to_string()
        );
        for clip in track["clips"].as_array().unwrap() {
            notes += clip["noteCount"].as_u64().unwrap();
            let preview = clip["notePreview"].as_array().unwrap();
            assert!(preview.len() <= 64);
            bands += preview.len();
            assert!(clip.get("notes").is_none());
            assert!(clip.get("synth").is_none());
            for band in preview {
                let b = band.as_array().unwrap();
                assert_eq!(b.len(), 4);
                let x0 = b[0].as_f64().unwrap();
                let x1 = b[1].as_f64().unwrap();
                assert!(0.0 <= x0 && x0 < x1 && x1 <= 1.0);
                assert!(b[2].as_f64().unwrap() <= b[3].as_f64().unwrap());
            }
        }
    }
    assert_eq!(notes, 100000);
    let first = snapshot.document.clips()[0].id();
    let last = snapshot.document.clips().last().unwrap().id();
    let first_json = presenter
        .selected(&snapshot, Some(first), &peaks, &ctx)
        .to_owned();
    let last_json = presenter
        .selected(&snapshot, Some(last), &peaks, &ctx)
        .to_owned();
    let detail: Value = serde_json::from_str(&last_json).unwrap();
    assert_eq!(detail["id"], last.get().to_string());
    assert_eq!(detail["notes"].as_array().unwrap().len(), 50);
    assert_eq!(presenter.stats().project_builds, 1);
    assert_eq!(presenter.stats().selected_builds, 2);
    for _ in 0..100 {
        assert_eq!(presenter.project(&snapshot, &peaks, &ctx), project_json);
        assert_eq!(
            presenter.selected(&snapshot, Some(last), &peaks, &ctx),
            last_json
        );
    }
    assert_eq!(presenter.stats().project_builds, 1);
    assert_eq!(presenter.stats().selected_builds, 2);
    println!(
        "canonical_tracks=64 clips=2000 notes=100000 manifest_bytes={} project_bytes={} preview_bands={} first_selected_bytes={} last_selected_bytes={}",
        bytes.len(),
        project_json.len(),
        bands,
        first_json.len(),
        last_json.len()
    );
}
