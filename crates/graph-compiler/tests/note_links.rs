//! Real shared-content rendering, including a sample device and durable projects.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::{ProjectDocument, SampleParameters, SynthParameters, SynthWaveform};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EngineEpoch, TICKS_PER_BEAT};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "studio-note-links-{}-{}",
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
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn controller(temp: &Temp, sampler: bool) -> ProjectController {
    let repo = DirectoryRepository::new();
    let mut d = ProjectDocument::new("Rendu partagé");
    let clip = if sampler {
        let source = temp.0.join("original.wav");
        let frames: Vec<_> = (0..480)
            .map(|i| {
                let v = (i as f32 * 0.07).sin() * 0.4;
                [v, -v]
            })
            .collect();
        studio_media::write_wav(&source, 48000, &frames).unwrap();
        let asset = repo.import_wav(&temp.0.join("project"), &source).unwrap();
        d.create_sampler_clip(
            asset,
            "Sampler".into(),
            BeatTime::ZERO,
            beat(4),
            SampleParameters {
                looping: true,
                attack_ms: 0.5,
                release_ms: 5.0,
                ..SampleParameters::default()
            },
        )
        .unwrap()
    } else {
        d.create_instrument_clip(
            "Synthé".into(),
            BeatTime::ZERO,
            beat(4),
            SynthParameters {
                waveform: SynthWaveform::Sine,
                attack_ms: 0.5,
                decay_ms: 0.5,
                sustain: 1.0,
                release_ms: 5.0,
                cutoff_hz: 20000.0,
                gain: 0.2,
            },
        )
        .unwrap()
    };
    d.add_note(
        clip,
        60,
        91,
        BeatTime::from_ticks(137),
        BeatTime::from_ticks(TICKS_PER_BEAT + 421),
    )
    .unwrap();
    d.add_note(
        clip,
        67,
        117,
        BeatTime::from_ticks(TICKS_PER_BEAT / 2 + 211),
        beat(1),
    )
    .unwrap();
    ProjectController::new(d).unwrap()
}
#[test]
fn shared_notes_detach_and_default_duplicate_have_identical_audible_wav_for_synth_and_sampler() {
    for sampler in [false, true] {
        let temp = Temp::new();
        let mut c = controller(&temp, sampler);
        let clip = c.snapshot().document.clips()[0].id();
        c.execute(EditCommand::DuplicateClipLinked {
            clip,
            start: beat(1),
        })
        .unwrap();
        let linked = c.snapshot().document.clips()[1].id();
        c.execute(EditCommand::SetClipProperties {
            clip: linked,
            gain: 0.37,
            reverse: false,
        })
        .unwrap();
        c.execute(EditCommand::SetClipName {
            clip: linked,
            name: Some("Copie locale".into()),
        })
        .unwrap();
        let project = temp.0.join("project");
        let repo = DirectoryRepository::new();
        repo.save(&project, c.snapshot()).unwrap();
        assert_eq!(repo.load(&project).unwrap(), *c.snapshot());
        let before = temp.0.join("linked.wav");
        let receipt =
            studio_graph_compiler::render(c.snapshot(), &project, &before, 48000).unwrap();
        assert!(receipt.peak > 0.01);
        let original = fs::read(&before).unwrap();
        c.execute(EditCommand::MakeClipIndependent { clip: linked })
            .unwrap();
        let after = temp.0.join("detached.wav");
        studio_graph_compiler::render(c.snapshot(), &project, &after, 48000).unwrap();
        assert_eq!(fs::read(after).unwrap(), original);
        assert!(c.undo());
        c.execute(EditCommand::RemoveClip { clip: linked }).unwrap();
        c.execute(EditCommand::DuplicateClip {
            clip,
            start: beat(1),
        })
        .unwrap();
        let copied = c.snapshot().document.clips()[1].id();
        c.execute(EditCommand::SetClipProperties {
            clip: copied,
            gain: 0.37,
            reverse: false,
        })
        .unwrap();
        let ordinary = temp.0.join("independent.wav");
        studio_graph_compiler::render(c.snapshot(), &project, &ordinary, 48000).unwrap();
        assert_eq!(fs::read(ordinary).unwrap(), original);
        assert_ne!(
            c.snapshot().document.pattern_for_clip(clip).unwrap().id(),
            c.snapshot().document.pattern_for_clip(copied).unwrap().id()
        );
    }
}
#[test]
fn editing_linked_note_changes_each_instance_then_detach_prevents_later_edits_crossing() {
    let temp = Temp::new();
    let mut c = controller(&temp, false);
    let clip = c.snapshot().document.clips()[0].id();
    c.execute(EditCommand::DuplicateClipLinked {
        clip,
        start: beat(4),
    })
    .unwrap();
    let linked = c.snapshot().document.clips()[1].id();
    let note = c
        .snapshot()
        .document
        .pattern_for_clip(clip)
        .unwrap()
        .notes()[0]
        .id();
    let first = temp.0.join("before.wav");
    studio_graph_compiler::render(c.snapshot(), &temp.0, &first, 48000).unwrap();
    c.execute(EditCommand::SetNote {
        clip: linked,
        note,
        key: 72,
        velocity: 91,
        start: BeatTime::from_ticks(137),
        length: BeatTime::from_ticks(TICKS_PER_BEAT + 421),
    })
    .unwrap();
    assert_eq!(
        c.snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .notes()[0]
            .key(),
        72
    );
    let second = temp.0.join("edited.wav");
    studio_graph_compiler::render(c.snapshot(), &temp.0, &second, 48000).unwrap();
    let before = studio_media::decode_wav(&first).unwrap();
    let after = studio_media::decode_wav(&second).unwrap();
    assert_ne!(before.frames[..96000], after.frames[..96000]);
    assert_ne!(before.frames[96000..], after.frames[96000..]);
    c.execute(EditCommand::MakeClipIndependent { clip: linked })
        .unwrap();
    c.execute(EditCommand::RemoveNote { clip, note }).unwrap();
    assert_eq!(
        c.snapshot()
            .document
            .pattern_for_clip(clip)
            .unwrap()
            .notes()
            .len(),
        1
    );
    assert_eq!(
        c.snapshot()
            .document
            .pattern_for_clip(linked)
            .unwrap()
            .notes()
            .len(),
        2
    );
}
#[test]
fn oversized_shared_calendar_is_rejected_before_dsp_or_output_creation() {
    let temp = Temp::new();
    let mut c = controller(&temp, false);
    let clip = c.snapshot().document.clips()[0].id();
    let mut value = serde_json::to_value(c.snapshot()).unwrap();
    // Keep only two unique notes, but exceed the limit through many references
    // and 4096 notes in that one pattern, with fresh globally unique IDs.
    let mut next = value["document"]["next_id"].as_u64().unwrap();
    let template = value["document"]["patterns"][0]["notes"][0].clone();
    let mut notes = Vec::new();
    for _ in 0..4096 {
        let mut note = template.clone();
        note["id"] = serde_json::json!(next);
        next += 1;
        notes.push(note);
    }
    value["document"]["patterns"][0]["notes"] = serde_json::json!(notes);
    let template_clip = value["document"]["clips"][0].clone();
    let template_placement = value["document"]["placements"][0].clone();
    for _ in 1..25 {
        let mut copy = template_clip.clone();
        copy["id"] = serde_json::json!(next);
        let mut place = template_placement.clone();
        place["clip"] = serde_json::json!(next);
        next += 1;
        value["document"]["clips"]
            .as_array_mut()
            .unwrap()
            .push(copy);
        value["document"]["placements"]
            .as_array_mut()
            .unwrap()
            .push(place);
    }
    value["document"]["next_id"] = serde_json::json!(next);
    let snapshot = serde_json::from_value(value).unwrap();
    let error = studio_graph_compiler::compile(&snapshot, &temp.0, 48000, EngineEpoch(1))
        .err()
        .unwrap();
    assert!(error.contains("calendrées"), "{error}");
    let output = temp.0.join("never.wav");
    assert!(studio_graph_compiler::render(&snapshot, &temp.0, &output, 48000).is_err());
    assert!(!output.exists());
    // Its source document remains a usable independent project.
    c.execute(EditCommand::DuplicateClip {
        clip,
        start: beat(4),
    })
    .unwrap();
    assert_eq!(c.snapshot().document.clips().len(), 2);
}
