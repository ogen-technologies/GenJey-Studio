//! A stopped transport still feeds inserts for live monitoring and effect tails.
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};
use studio_application::{EditCommand, ProjectController};
use studio_audio_engine::AudioEngine;
use studio_domain::ProjectDocument;
use studio_graph_compiler::{RenderOptions, compile, render_with_options};
use studio_media::{WavEncoding, decode_wav, write_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{
    AudioInput, BeatTime, CaptureChannels, EffectProgram, EngineEpoch, InputMonitorRoute,
    TransportPosition,
};

const RATE: u32 = 16_000;
const FRAMES: usize = 1_600;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check_output(engine: &mut AudioEngine, expected: &[[f32; 2]], input: Option<AudioInput<'_>>) {
    let mut left = [0.; 137];
    let mut right = left;
    for start in (0..expected.len()).step_by(left.len()) {
        let end = (start + left.len()).min(expected.len());
        let n = end - start;
        engine.process_input_current(
            &mut left[..n],
            &mut right[..n],
            input.map(|v| AudioInput {
                left: &v.left[start..end],
                right: &v.right[start..end],
            }),
        );
        for i in 0..n {
            assert_eq!(
                [left[i], right[i]],
                expected[start + i],
                "frame {}",
                start + i
            );
        }
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    assert_eq!(engine.metrics().missing_frames, 0);
}

#[test]
fn modulation_matches_float_wav_after_idle_callbacks_and_during_stopped_monitoring() {
    let root = std::env::temp_dir().join(format!("studio-fx-phase-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let fixture = Fixture(root);
    let dir = &fixture.0;
    // Exactly representable in PCM16. Right-only onset inside a block, then
    // silence between impulses and a final impulse to expose the natural tail.
    let mut samples = [[0.0; 2]; FRAMES];
    samples[19][1] = 0.5;
    samples[713][0] = -0.25;
    samples[FRAMES - 1] = [0.25, -0.5];
    let source = dir.join("impulses.wav");
    write_wav(&source, RATE, &samples).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Phase")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new().import_wav(dir, &source).unwrap(),
        name: "Stereo".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    for program in [
        EffectProgram::Chorus {
            rate_hz: 3.0,
            depth: 0.8,
            width: 0.9,
            mix: 1.0,
        },
        EffectProgram::Phaser {
            rate_hz: 1.8,
            depth: 1.0,
            feedback: -0.5,
            mix: 1.0,
        },
    ] {
        c.execute(EditCommand::AddEffect { track, program })
            .unwrap();
        let snapshot = c.snapshot();
        let wav = dir.join(format!("wet-{}.wav", snapshot.revision.0));
        render_with_options(
            snapshot,
            dir,
            &wav,
            &RenderOptions {
                sample_rate: RATE,
                encoding: WavEncoding::Float32,
                ..RenderOptions::default()
            },
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let expected = decode_wav(&wav).unwrap().frames;
        assert!(expected[..713].iter().any(|frame| frame[1].abs() > 1e-5));
        assert!(expected[FRAMES..].iter().flatten().any(|v| v.abs() > 1e-5));
        let fresh = || {
            let plan = compile(snapshot, dir, RATE, EngineEpoch(1)).unwrap();
            assert_eq!(plan.master_latency_frames(), 0);
            assert_eq!(plan.end_frame() as usize, expected.len());
            AudioEngine::new(plan)
        };
        let mut immediate = fresh();
        immediate.play(true);
        check_output(&mut immediate, &expected, None);

        let mut engine = fresh();
        check_output(&mut engine, &[[0.; 2]; 997], None);
        assert_eq!(engine.position(), TransportPosition(0));
        engine.play(true);
        check_output(&mut engine, &expected[..FRAMES], None);
        engine.play(false);
        check_output(&mut engine, &expected[FRAMES..], None);

        engine.seek(TransportPosition(0));
        engine
            .set_input_monitor(Some(InputMonitorRoute {
                track: track.get(),
                channels: CaptureChannels::Stereo,
            }))
            .unwrap();
        check_output(&mut engine, &[[0.; 2]; 369], None);
        check_output(
            &mut engine,
            &expected[..FRAMES],
            Some(AudioInput {
                left: &samples.map(|v| v[0]),
                right: &samples.map(|v| v[1]),
            }),
        );
        check_output(&mut engine, &expected[FRAMES..], None);
        assert_eq!(engine.position(), TransportPosition(0));
        assert!(c.undo());
    }
}
