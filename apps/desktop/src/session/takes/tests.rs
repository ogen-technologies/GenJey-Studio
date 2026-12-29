use super::*;
use studio_project_worker::{JobContext, WorkerServices};
struct Controlled;
impl WorkerServices for Controlled {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        Err("Controlled session boundary; no disk claim".into())
    }
}
fn media(hash: char) -> MediaAsset {
    let hash = hash.to_string().repeat(64);
    MediaAsset::new(
        studio_domain::AssetId::new(0),
        hash.clone(),
        format!("media/{hash}.wav"),
        48000,
        2,
        SourceFrame(96000),
    )
    .unwrap()
}
fn fixture() -> (Session, ClipId, TakeSetId) {
    let mut s = Session::new(
        "controlled".into(),
        ProjectWorker::with_services(Controlled),
    );
    s.controller
        .execute(EditCommand::ImportAudio {
            asset: media('a'),
            name: "Prise".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let clip = s.controller.snapshot().document.clips()[0].id();
    s.controller
        .execute(EditCommand::CreateTakeSet { clip })
        .unwrap();
    let set = s
        .controller
        .snapshot()
        .document
        .clip(clip)
        .unwrap()
        .take_set()
        .unwrap();
    (s, clip, set)
}
#[test]
fn take_import_retains_clip_set_and_generation_while_selection_changes() {
    let (mut s, clip, set) = fixture();
    s.controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Autre".into(),
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(TICKS_PER_BEAT),
            params: studio_domain::SynthParameters::default(),
        })
        .unwrap();
    s.selected = s
        .controller
        .snapshot()
        .document
        .clips()
        .last()
        .unwrap()
        .id()
        .get()
        .to_string();
    let chosen = s.selected.clone();
    let track_count = s.controller.snapshot().document.tracks().len();
    let tag = s.tag();
    s.jobs.insert(
        91,
        Intent::ImportTake {
            clip,
            take_set: set,
            name: "Deuxième".into(),
            source_offset: 0,
            source_length: None,
            destination_start: 0,
        },
    );
    assert!(s.handle_result(JobResult {
        id: 91,
        tag,
        output: Ok(JobOutput::Imported {
            asset: media('b'),
            waveform: vec![(-0.2, 0.2)]
        })
    }));
    assert_eq!(s.selected, chosen);
    assert_eq!(s.controller.snapshot().document.tracks().len(), track_count);
    assert_eq!(
        s.controller
            .snapshot()
            .document
            .take_set(set)
            .unwrap()
            .lanes()
            .len(),
        2
    );
    assert_eq!(
        s.controller
            .snapshot()
            .document
            .take_set(set)
            .unwrap()
            .regions()[0]
            .lane(),
        Some(
            s.controller
                .snapshot()
                .document
                .take_set(set)
                .unwrap()
                .lanes()[0]
                .id()
        )
    );
    assert!(s.controller.undo());
    assert_eq!(
        s.controller
            .snapshot()
            .document
            .take_set(set)
            .unwrap()
            .lanes()
            .len(),
        1
    );
}
#[test]
fn changed_take_target_and_old_generation_never_apply_an_import_receipt() {
    let (mut s, clip, set) = fixture();
    s.controller
        .execute(EditCommand::DuplicateClipLinked {
            clip,
            start: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
        })
        .unwrap();
    let tag = s.tag();
    s.jobs.insert(
        71,
        Intent::ImportTake {
            clip,
            take_set: set,
            name: "Ancienne cible".into(),
            source_offset: 0,
            source_length: None,
            destination_start: 0,
        },
    );
    s.controller
        .execute(EditCommand::MakeClipIndependent { clip })
        .unwrap();
    let before = s.controller.snapshot().clone();
    assert!(!s.handle_result(JobResult {
        id: 71,
        tag,
        output: Ok(JobOutput::Imported {
            asset: media('c'),
            waveform: vec![]
        })
    }));
    assert_eq!(s.controller.snapshot(), &before);
    assert!(s.status.contains("cible"));
    s.jobs.insert(
        72,
        Intent::ImportTake {
            clip,
            take_set: s
                .controller
                .snapshot()
                .document
                .clip(clip)
                .unwrap()
                .take_set()
                .unwrap(),
            name: "Projet antérieur".into(),
            source_offset: 0,
            source_length: None,
            destination_start: 0,
        },
    );
    let old = s.tag();
    s.generation += 1;
    assert!(!s.handle_result(JobResult {
        id: 72,
        tag: old,
        output: Ok(JobOutput::Imported {
            asset: media('d'),
            waveform: vec![]
        })
    }));
    assert_eq!(s.controller.snapshot(), &before);
}
#[test]
fn stale_comp_forms_invalid_frames_and_wrong_region_are_atomic() {
    let (mut s, clip, set) = fixture();
    let region = s
        .controller
        .snapshot()
        .document
        .take_set(set)
        .unwrap()
        .regions()[0]
        .id();
    for (session, region_id, frame) in [
        ("99".to_owned(), region.get().to_string(), "40000"),
        (s.generation.to_string(), region.get().to_string(), "-1"),
        (s.generation.to_string(), region.get().to_string(), "1.5"),
        (
            s.generation.to_string(),
            region.get().to_string(),
            "18446744073709551616",
        ),
        (s.generation.to_string(), "123456789".into(), "40000"),
    ] {
        let p=serde_json::json!({"session":session,"clip":clip.get().to_string(),"region":region_id,"frame":frame}).to_string();
        let before = s.controller.snapshot().clone();
        assert!(s.dispatch_take("comp.split", &p).is_err());
        assert_eq!(s.controller.snapshot(), &before);
    }
}
