//! Canonical slot sources use the same media, DSP and persistence as arrangement.
use std::path::PathBuf;
use studio_application::ProjectRepository;
use studio_audio_engine::{AudioEngine, RenderPlan};
use studio_domain::{ProjectDocument, ProjectSnapshot, SynthParameters};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{
    BeatTime, EffectProgram, EngineEpoch, LaunchQuantization, PlaybackAction, PlaybackRequest,
    ProjectRevision, TICKS_PER_BEAT, TrackPlaybackAuthority,
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture() -> Fixture {
    let root = std::env::temp_dir().join(format!(
        "studio-launcher-compiler-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    Fixture(root)
}
fn snapshot(document: &ProjectDocument) -> ProjectSnapshot {
    ProjectSnapshot {
        revision: ProjectRevision(19),
        document: document.clone(),
    }
}
fn plan(document: &ProjectDocument, dir: &Fixture) -> RenderPlan {
    studio_graph_compiler::compile(&snapshot(document), &dir.0, 48_000, EngineEpoch(3)).unwrap()
}
fn signal(engine: &mut AudioEngine, frames: usize, quantum: usize) -> Vec<[f32; 2]> {
    let mut result = Vec::with_capacity(frames);
    let mut left = vec![0.0; quantum];
    let mut right = vec![0.0; quantum];
    while result.len() < frames {
        let n = quantum.min(frames - result.len());
        engine.process(&mut left[..n], &mut right[..n]);
        result.extend((0..n).map(|i| [left[i], right[i]]));
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    result
}

#[test]
fn launcher_audio_and_comp_preserve_trim_fades_reverse_resampling_and_track_fx_across_quanta() {
    let dir = fixture();
    let source = dir.0.join("source.wav");
    let frames: Vec<_> = (0..5000)
        .map(|i| {
            [
                0.2 * (i as f32 * 0.073).sin(),
                0.1 * (i as f32 * 0.031).cos(),
            ]
        })
        .collect();
    studio_media::write_wav(&source, 44_100, &frames).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_wav(&dir.0, &source).unwrap();
    let mut original = ProjectDocument::new("Sources identiques");
    let clip = original
        .import_audio(asset, "Sample".into(), BeatTime::ZERO)
        .unwrap();
    let track = original.placement(clip).unwrap().track();
    for program in [
        EffectProgram::Delay {
            time_ms: 17.0,
            feedback: 0.3,
            mix: 0.4,
        },
        EffectProgram::Reverb {
            room_size: 0.4,
            damping: 0.5,
            mix: 0.25,
        },
    ] {
        original.add_effect(track, program).unwrap();
    }
    for comp in [false, true] {
        let mut document = original.clone();
        if comp {
            // A transparent comp made from the immutable original exercises the
            // real take renderer, including its source offset and resampling.
            let mut value = serde_json::to_value(&document).unwrap();
            value["next_id"] = serde_json::json!(20_000);
            value["take_sets"] = serde_json::json!([{
                "id":10_000,"sample_rate":44_100,"length":5000,
                "lanes":[{"id":10_001,"name":"Original","asset":document.assets()[0].id().get(),
                    "source_offset":0,"source_length":5000,"destination_start":0}],
                "regions":[{"id":11_000,"start":0,"length":5000,"lane":10_001}]
            }]);
            value["clips"][0]["content"] = serde_json::json!({
                "kind":"CompAudio","take_set":10_000,"source_offset":0,"source_length":5000
            });
            document = serde_json::from_value(value).unwrap();
            document.validate().unwrap();
        }
        let at = |n| BeatTime::from_frames(n, 44_100, document.tempo_milli_bpm());
        let (left, right, fade_in, fade_out) = (at(73), at(137), at(16), at(29));
        document.trim_clip(clip, left, right).unwrap();
        document.move_clip(clip, BeatTime::ZERO).unwrap();
        document.set_fades(clip, fade_in, fade_out).unwrap();
        document.set_clip_properties(clip, 0.65, true).unwrap();
        let scene = document
            .create_scene("Variation".into(), LaunchQuantization::Immediate)
            .unwrap();
        let slot = document
            .duplicate_clip_to_launcher(clip, track, scene)
            .unwrap();
        let launched_clip = document.launcher_slot(slot).unwrap().clip().unwrap();
        document.set_clip_properties(clip, 0.0, true).unwrap();
        let mut saved = snapshot(&document);
        saved.revision = ProjectRevision(if comp { 20 } else { 19 });
        assert!(repo.save(&dir.0, &saved).unwrap().durable);
        assert_eq!(repo.load(&dir.0).unwrap(), saved);
        let mut reference = document.clone();
        reference
            .move_launcher_clip_to_arrangement(slot, BeatTime::ZERO)
            .unwrap();
        let length = reference
            .clip(launched_clip)
            .unwrap()
            .length()
            .to_frames(48_000, reference.tempo_milli_bpm());
        let mut expected = AudioEngine::new(plan(&reference, &dir));
        expected.set_loop(Some((0, length)));
        expected.play(true);
        let expected = signal(&mut expected, length as usize * 3 + 137, 137);
        assert!(expected.iter().flatten().any(|v| v.abs() > 0.01));
        for quantum in [1, 64, 257, 4096] {
            let mut engine = AudioEngine::new(plan(&document, &dir));
            // Arrangement wraps each sample; local launcher playback must keep
            // its own phase and still process the one track effect chain once.
            engine.set_loop(Some((0, 1)));
            engine.play(true);
            engine
                .request_playback(
                    PlaybackRequest::new(
                        71,
                        engine.playback_scope(),
                        PlaybackAction::Launch {
                            track: track.get(),
                            slot: slot.get(),
                            clip: launched_clip.get(),
                        },
                        LaunchQuantization::Immediate,
                    )
                    .unwrap(),
                )
                .unwrap();
            let actual = signal(&mut engine, expected.len(), quantum);
            assert_eq!(actual, expected, "comp={comp}, quantum={quantum}");
            let ack = engine.try_playback_ack().unwrap();
            let applied = ack.result.unwrap();
            assert_eq!(ack.serial, 71);
            assert_eq!(applied.engine_frame.0, 0);
            assert_eq!(
                applied.after,
                TrackPlaybackAuthority::Launcher {
                    slot: slot.get(),
                    clip: launched_clip.get()
                }
            );
            assert!(engine.try_playback_ack().is_none());
        }
        // An uncaptured launcher performance is not silently mixed into export.
        let mut arrangement_only = AudioEngine::new(plan(&document, &dir));
        arrangement_only.play(true);
        assert!(
            signal(&mut arrangement_only, 8000, 257)
                .iter()
                .flatten()
                .all(|v| *v == 0.0)
        );
    }
}

#[test]
fn launcher_notes_use_the_canonical_gain_and_off_grid_endpoints() {
    let dir = fixture();
    let mut document = ProjectDocument::new("Notes locales");
    document.set_tempo(137_125).unwrap();
    let clip = document
        .create_instrument_clip(
            "Synth".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(TICKS_PER_BEAT * 2),
            SynthParameters::default(),
        )
        .unwrap();
    let track = document.placement(clip).unwrap().track();
    for (start, length, key) in [
        (11_337, 131_231, 60),
        (271_111, 47_731, 64),
        (1_731_777, 188_007, 67),
    ] {
        document
            .add_note(
                clip,
                key,
                91,
                BeatTime::from_ticks(start),
                BeatTime::from_ticks(length),
            )
            .unwrap();
    }
    document.set_clip_properties(clip, 0.37, false).unwrap();
    let scene = document
        .create_scene("Notes".into(), LaunchQuantization::Immediate)
        .unwrap();
    let slot = document.move_clip_to_launcher(clip, scene).unwrap();
    let mut reference = document.clone();
    reference
        .move_launcher_clip_to_arrangement(slot, BeatTime::ZERO)
        .unwrap();
    let length = reference
        .clip(clip)
        .unwrap()
        .length()
        .to_frames(48_000, reference.tempo_milli_bpm()) as usize;
    let mut expected = AudioEngine::new(plan(&reference, &dir));
    expected.play(true);
    let expected = signal(&mut expected, length, 137);
    assert!(expected.iter().flatten().any(|v| v.abs() > 0.01));
    for quantum in [1, 64, 257, 4096] {
        let mut engine = AudioEngine::new(plan(&document, &dir));
        engine.play(true);
        engine
            .request_playback(
                PlaybackRequest::new(
                    9,
                    engine.playback_scope(),
                    PlaybackAction::Launch {
                        track: track.get(),
                        slot: slot.get(),
                        clip: clip.get(),
                    },
                    LaunchQuantization::Immediate,
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(
            signal(&mut engine, length, quantum),
            expected,
            "quantum={quantum}"
        );
    }
}
