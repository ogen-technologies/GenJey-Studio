//! Exercise an isolated reverb on the last audio clip, without a delay,
//! additional source or filler clip that could conceal truncation.
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_audio_engine::AudioEngine;
use studio_domain::ProjectDocument;
use studio_graph_compiler::{RenderOptions, RenderTail, compile, render_with_options};
use studio_media::{WavEncoding, decode_wav, write_wav};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EffectProgram, EngineEpoch, TransportPosition};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const END: usize = 48 * BLOCK; // 256 ms, exactly on a hardware block boundary
const FRAMES_PER_MS: usize = RATE as usize / 1000;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn play(engine: &mut AudioEngine, frames: usize) -> Vec<[f32; 2]> {
    let mut output = Vec::with_capacity(frames);
    let mut left = [0.; BLOCK];
    let mut right = [0.; BLOCK];
    while output.len() < frames {
        let n = (frames - output.len()).min(BLOCK);
        engine.process(&mut left[..n], &mut right[..n]);
        output.extend((0..n).map(|i| [left[i], right[i]]));
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    assert_eq!(engine.metrics().missing_frames, 0);
    output
}

fn levels(frames: &[[f32; 2]]) -> (f64, f64) {
    let mut energy = 0.0;
    let mut peak = 0.0_f64;
    for &sample in frames.iter().flatten() {
        assert!(sample.is_finite());
        peak = peak.max(f64::from(sample.abs()));
        energy += f64::from(sample).powi(2);
    }
    let mean_square = energy / (2 * frames.len()) as f64;
    (20. * peak.log10(), 10. * mean_square.log10())
}

#[test]
fn isolated_reverb_continues_after_final_clip_in_playback_and_natural_wav() {
    let root = std::env::temp_dir().join(format!("studio-reverb-tail-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let f = Fixture(root);
    // Silence, then 100 ms of 440 Hz at half scale ending exactly at the
    // clip boundary. The silent lead-in also exposes tails across loop wraps.
    let mut input = vec![[0.0; 2]; END];
    for (i, frame) in input[END - 100 * FRAMES_PER_MS..].iter_mut().enumerate() {
        let phase = std::f64::consts::TAU * 440.0 * i as f64 / f64::from(RATE);
        *frame = [(phase.sin() * 0.5) as f32; 2];
    }
    let source = f.0.join("burst.wav");
    write_wav(&source, RATE, &input).unwrap();
    let mut c = ProjectController::new(ProjectDocument::new("Résonance")).unwrap();
    c.execute(EditCommand::ImportAudio {
        asset: DirectoryRepository::new()
            .import_wav(&f.0, &source)
            .unwrap(),
        name: "Signal de test".into(),
        start: BeatTime::ZERO,
    })
    .unwrap();
    let track = c.snapshot().document.tracks()[0].id();
    c.execute(EditCommand::SetTrackMix {
        track,
        gain: 1.,
        pan: 0.,
        muted: false,
    })
    .unwrap();
    let mut dry_engine =
        AudioEngine::new(compile(c.snapshot(), &f.0, RATE, EngineEpoch(1)).unwrap());
    dry_engine.play(true);
    let dry = play(&mut dry_engine, END);
    let mut previous_duration = 0;
    let mut previous_late_rms = f64::NEG_INFINITY;
    for (label, room_size, damping, mix) in [
        ("reference", 0.5, 1.0, 0.25),
        ("large", 0.85, 0.25, 0.45),
        ("reverb2", 1.0, 0.0, 0.5),
    ] {
        c.execute(EditCommand::AddEffect {
            track,
            program: if label == "reverb2" {
                EffectProgram::Reverb2(studio_realtime_contracts::ReverbSettings {
                    room_size,
                    damping,
                    mix,
                    decay_s: 20.0,
                    mod_depth: 0.0,
                    early: 0.1,
                    ..Default::default()
                })
            } else {
                EffectProgram::Reverb {
                    room_size,
                    damping,
                    mix,
                }
            },
        })
        .unwrap();
        let snapshot = c.snapshot();
        let plan = compile(snapshot, &f.0, RATE, EngineEpoch(1)).unwrap();
        assert_eq!(plan.musical_end_frame(), END as i64);
        let end = plan.end_frame() as usize;
        assert!(end >= END + 600 * FRAMES_PER_MS && end > previous_duration);
        previous_duration = end;
        let mut engine = AudioEngine::new(plan);
        engine.play(true);
        let live = play(&mut engine, end);
        let tail = &live[END..];
        println!(
            "room={room_size} damping={damping} mix={mix} natural release={} ms",
            tail.len() / FRAMES_PER_MS
        );
        for (start, stop) in [(0, 100), (100, 300), (300, 600)] {
            let (peak, rms) = levels(&tail[start * FRAMES_PER_MS..stop * FRAMES_PER_MS]);
            println!("  {start}–{stop} ms    peak {peak:.2} dBFS    RMS {rms:.2} dBFS");
            assert!(
                peak.is_finite() && rms.is_finite(),
                "tail cut at {start} ms"
            );
            if start == 300 {
                assert!(rms > previous_late_rms);
                previous_late_rms = rms;
            }
        }
        if label == "reverb2" {
            assert_eq!(snapshot.document.version(), 14);
            assert_eq!(tail.len(), 25_374 * FRAMES_PER_MS);
            for second in [4, 10, 16, 20] {
                let (_, rms) = levels(
                    &tail[second * RATE as usize..second * RATE as usize + RATE as usize / 4],
                );
                println!("  {second} s    RMS {rms:.2} dBFS");
                assert!(rms > -100.0, "reverb truncated after {second}s");
            }
            assert_eq!(tail.last(), Some(&[0.0; 2]));
        }
        // Fixed zero is a deliberate cut. Natural must match every frame
        // produced by the engine, including the last partial block.
        for (target, release, expected) in [
            ("natural", RenderTail::Natural, live.as_slice()),
            ("cut", RenderTail::FixedFrames(0), &live[..END]),
        ] {
            let wav = f.0.join(format!("{label}-{target}.wav"));
            let receipt = render_with_options(
                snapshot,
                &f.0,
                &wav,
                &RenderOptions {
                    sample_rate: RATE,
                    encoding: WavEncoding::Float32,
                    tail: release,
                    ..RenderOptions::default()
                },
                &AtomicBool::new(false),
                |_, _| {},
            )
            .unwrap();
            assert_eq!(receipt.frames, expected.len());
            assert!(decode_wav(&wav).unwrap().frames == expected);
        }
        engine.seek(TransportPosition(0));
        engine.set_loop(Some((0, END as i64)));
        let after_wrap = 12 * BLOCK;
        let looped = play(&mut engine, END + after_wrap);
        assert_eq!(engine.position(), TransportPosition(after_wrap as i64));
        assert!(looped == live[..END + after_wrap]);
        engine.play(false);
        let paused = play(&mut engine, after_wrap);
        assert_eq!(engine.position(), TransportPosition(after_wrap as i64));
        assert!(paused == tail[after_wrap..2 * after_wrap]);
        // Stop explicitly seeks to zero, unlike pausing on the current beat.
        engine.seek(TransportPosition(0));
        assert!(play(&mut engine, after_wrap).iter().all(|v| *v == [0.; 2]));
        // Moving the existing device to a unity send/return must preserve its
        // wet signal and restore the whole direct signal. Test the actual audio
        // across the boundary, then reopen the saved bus with the same IDs.
        let device = snapshot.document.tracks()[0].effects()[0];
        let before = snapshot.document.clone();
        c.execute(EditCommand::MoveReverbToReturn { track, device })
            .unwrap();
        let storage = DirectoryRepository::new();
        storage.save(&f.0, c.snapshot()).unwrap();
        let reopened = storage.load(&f.0).unwrap();
        assert_eq!(&reopened, c.snapshot());
        let return_plan = compile(&reopened, &f.0, RATE, EngineEpoch(2)).unwrap();
        assert_eq!(return_plan.end_frame() as usize, end);
        let mut bus_engine = AudioEngine::new(return_plan);
        bus_engine.play(true);
        let routed = play(&mut bus_engine, end);
        for (frame, (actual, original)) in routed.iter().zip(&live).enumerate() {
            for channel in 0..2 {
                let direct = dry.get(frame).map_or(0.0, |f| f[channel]);
                let wet = (original[channel] - (1.0 - mix) * direct) / mix;
                assert!((actual[channel] - (direct + wet)).abs() < 1e-6);
            }
        }
        let (_, wet_level) = levels(&routed[END..END + 100 * FRAMES_PER_MS]);
        let (_, insert_level) = levels(&tail[..100 * FRAMES_PER_MS]);
        assert!(((wet_level - insert_level) + 20.0 * f64::from(mix).log10()).abs() < 1e-4);
        println!(
            "  dedicated unity return adds {:.2} dB to the tail",
            wet_level - insert_level
        );
        assert!(c.undo());
        // Undo restores the content while keeping the ID allocator monotonic.
        let restored = &c.snapshot().document;
        assert_eq!(restored.tracks(), before.tracks());
        assert_eq!(restored.devices(), before.devices());
        assert_eq!(restored.routing(), before.routing());
        let plan = compile(c.snapshot(), &f.0, RATE, EngineEpoch(3)).unwrap();
        let mut restored_engine = AudioEngine::new(plan);
        restored_engine.play(true);
        assert!(play(&mut restored_engine, end) == live[..end]);
        assert!(c.undo());
        assert!(c.snapshot().document.tracks()[0].effects().is_empty());
    }
}
