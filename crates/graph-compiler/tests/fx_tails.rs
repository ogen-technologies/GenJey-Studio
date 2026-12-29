//! A final burst with no trailing silence exposes a cut on the last WAV sample.
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};
use studio_application::{EditCommand, ProjectController};
use studio_audio_engine::AudioEngine;
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, EffectControlParameter, ParameterAddress,
    ProjectDocument,
};
use studio_graph_compiler::{RenderOptions, RenderTail, compile, render_with_options};
use studio_media::{WavEncoding, decode_wav, write_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch};

const RATE: u32 = 16_000;
const END: usize = RATE as usize / 10;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check_playback(mut engine: AudioEngine, rendered: &[[f32; 2]]) {
    engine.play(true);
    let mut left = [0.0; 137];
    let mut right = left;
    for block in rendered.chunks(left.len()) {
        engine.process(&mut left[..block.len()], &mut right[..block.len()]);
        for (i, &frame) in block.iter().enumerate() {
            assert_eq!(frame, [left[i], right[i]]);
        }
    }
    assert_eq!(engine.metrics().effect_failures, 0);
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().missing_frames, 0);
}

#[test]
fn dry_inserts_extend_only_automated_renders_and_finish_quietly_in_playback_and_wav() {
    let root = std::env::temp_dir().join(format!("studio-fx-tails-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let fixture = Fixture(root);
    let dir = &fixture.0;
    let source = dir.join("burst.wav");
    write_wav(&source, RATE, &[[0.5; 2]; END]).unwrap();
    let mut base = ProjectController::new(ProjectDocument::new("Résonance")).unwrap();
    base.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new().import_wav(dir, &source).unwrap(),
        name: "Signal".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let track = base.snapshot().document.tracks()[0].id();
    for (name, program) in [
        (
            "ping",
            EffectProgram::PingPong {
                time_ms: 1_000.0,
                feedback: 0.85,
                spread: 1.0,
                damping: 0.0,
                mix: 0.0,
            },
        ),
        (
            "space",
            EffectProgram::Space {
                room_size: 1.0,
                damping: 1.0,
                predelay_ms: 200.0,
                width: 1.0,
                low_cut_hz: 20.0,
                mix: 0.0,
            },
        ),
    ] {
        let mut c = ProjectController::from_snapshot(base.snapshot().clone()).unwrap();
        c.execute(EditCommand::AddEffect { track, program })
            .unwrap();
        let dry = compile(c.snapshot(), dir, RATE, EngineEpoch(1)).unwrap();
        assert_eq!(dry.end_frame(), END as i64);

        let device = c.snapshot().document.tracks()[0].effects()[0];
        let tempo = c.snapshot().document.tempo_milli_bpm();
        for enabled in [false, true] {
            c.execute(EditCommand::SetAutomation {
                address: ParameterAddress::EffectControl {
                    track,
                    device,
                    parameter: EffectControlParameter::Mix,
                },
                enabled,
                interpolation: AutomationInterpolation::Linear,
                points: [(0, 0.0), (END as i64 - 1, 1.0)]
                    .into_iter()
                    .map(|(frame, value)| AutomationPointInput {
                        id: None,
                        position: BeatTime::from_frames(frame, RATE, tempo),
                        value,
                    })
                    .collect(),
            })
            .unwrap();
            if !enabled {
                let disabled = compile(c.snapshot(), dir, RATE, EngineEpoch(2)).unwrap();
                assert_eq!(disabled.end_frame(), END as i64);
            }
        }
        let plan = compile(c.snapshot(), dir, RATE, EngineEpoch(3)).unwrap();
        assert_eq!(plan.musical_end_frame(), END as i64);
        let wav = dir.join(format!("{name}.wav"));
        let receipt = render_with_options(
            c.snapshot(),
            dir,
            &wav,
            &RenderOptions {
                sample_rate: RATE,
                encoding: WavEncoding::Float32,
                tail: RenderTail::Natural,
                ..RenderOptions::default()
            },
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let rendered = decode_wav(&wav).unwrap().frames;
        assert_eq!(receipt.frames, plan.end_frame() as usize);
        assert_eq!(rendered.len(), receipt.frames);
        let tail = &rendered[END..];
        assert!(tail.iter().flatten().any(|s| s.abs() > 0.001));
        assert!(
            tail[tail.len() - 16..]
                .iter()
                .flatten()
                .all(|s| s.abs() < 1e-5)
        );
        if matches!(program, EffectProgram::PingPong { .. }) {
            assert_eq!(tail.len(), 8 * RATE as usize);
            assert!(tail[7 * RATE as usize - 1][0].abs() > 0.01);
            assert_eq!(tail.last(), Some(&[0.0; 2]));
        }
        check_playback(AudioEngine::new(plan), &rendered);
    }
}
