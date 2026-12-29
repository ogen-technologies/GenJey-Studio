//! Publish validated effect edits during playback through the real monitor path.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    path::Path,
};
use studio_application::{EditCommand, ProjectController};
use studio_audio_engine::{
    AudioEngine, ControlTarget, EngineController, Gesture, GesturePort, RenderPlan, engine_pair,
};
use studio_domain::{DeviceId, ProjectDocument};
use studio_graph_compiler::compile;
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, EffectProgram, EngineEpoch, InputMonitorRoute,
};

const RATE: u32 = 16_000;

// Count Rust heap traffic on the calling thread only. GlobalAlloc's default
// realloc and alloc_zeroed go through these methods too.
thread_local! { static HEAP_CALLS: Cell<u64> = const { Cell::new(0) }; }
struct Observer;
#[global_allocator]
static ALLOCATOR: Observer = Observer;
unsafe impl GlobalAlloc for Observer {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HEAP_CALLS.with(|n| n.set(n.get().wrapping_add(1)));
        // SAFETY: forward the original layout unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HEAP_CALLS.with(|n| n.set(n.get().wrapping_add(1)));
        // SAFETY: forward the pointer with the matching original layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn plan(project: &ProjectController) -> RenderPlan {
    compile(project.snapshot(), Path::new("."), RATE, EngineEpoch(1)).unwrap()
}

fn project(chain: &[EffectProgram]) -> ProjectController {
    let mut project = ProjectController::new(ProjectDocument::new("Live FX")).unwrap();
    project
        .execute(EditCommand::CreateAudioTrack {
            name: "Monitor".into(),
        })
        .unwrap();
    let track = project.snapshot().document.tracks()[0].id();
    for &program in chain {
        project
            .execute(EditCommand::AddEffect { track, program })
            .unwrap();
    }
    project
}

fn monitor(project: &ProjectController, initial: RenderPlan) -> (EngineController, AudioEngine) {
    let track = project.snapshot().document.tracks()[0].id();
    let (control, mut engine) = engine_pair(initial);
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: track.get(),
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    engine.play(true);
    (control, engine)
}

fn start(chain: &[EffectProgram]) -> (ProjectController, EngineController, AudioEngine) {
    let project = project(chain);
    let (control, engine) = monitor(&project, plan(&project));
    (project, control, engine)
}

fn live(project: &ProjectController) -> (EngineController, AudioEngine, GesturePort) {
    let mut initial = plan(project);
    let port = initial.gesture_port();
    let (control, engine) = monitor(project, initial);
    (control, engine, port)
}

fn edit(project: &mut ProjectController, device: DeviceId, program: EffectProgram) -> RenderPlan {
    project
        .execute(EditCommand::SetEffect {
            device,
            program,
            bypassed: false,
        })
        .unwrap();
    plan(project)
}

fn block<const N: usize>(engine: &mut AudioEngine, input: [f32; N]) -> [[f32; 2]; N] {
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let before = HEAP_CALLS.with(Cell::get);
    // Same adoption boundary and monitored rendering as a native callback.
    engine.process(&mut [], &mut []);
    engine.process_input_current(
        &mut left,
        &mut right,
        Some(AudioInput {
            left: &input,
            right: &input,
        }),
    );
    assert_eq!(HEAP_CALLS.with(Cell::get), before);
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    std::array::from_fn(|i| [left[i], right[i]])
}

fn ping_pong(time_ms: f32, mix: f32) -> EffectProgram {
    EffectProgram::PingPong {
        time_ms,
        feedback: 0.5,
        damping: 0.0,
        spread: 1.0,
        mix,
    }
}

#[test]
fn opening_a_dry_insert_matches_an_uninterrupted_wet_reference() {
    let programs = |mix| {
        [
            EffectProgram::Drive { amount: 2.0, mix },
            EffectProgram::Delay {
                time_ms: 3.0,
                feedback: 0.5,
                mix,
            },
            EffectProgram::Reverb {
                room_size: 0.45,
                damping: 0.4,
                mix,
            },
            EffectProgram::Chorus {
                rate_hz: 2.0,
                depth: 0.8,
                width: 0.6,
                mix,
            },
            EffectProgram::Phaser {
                rate_hz: 1.0,
                depth: 0.7,
                feedback: -0.5,
                mix,
            },
            ping_pong(5.0, mix),
            EffectProgram::Reverb2(studio_realtime_contracts::ReverbSettings {
                mix,
                ..Default::default()
            }),
            EffectProgram::Space {
                room_size: 0.45,
                damping: 0.4,
                predelay_ms: 5.0,
                width: 0.8,
                low_cut_hz: 180.0,
                mix,
            },
        ]
    };
    let input: [f32; 521] = std::array::from_fn(|i| (i % 31) as f32 / 32.0 - 0.5);
    for (dry, wet) in programs(0.0).into_iter().zip(programs(1.0)) {
        assert_ne!(dry.key_words(), wet.key_words());
        let (mut project, mut control, mut engine) = start(&[dry]);
        let (_, _, mut reference) = start(&[wet]);
        let device = project.snapshot().document.tracks()[0].effects()[0];
        let clean = block(&mut engine, input);
        assert_eq!(clean, input.map(|v| [v; 2]));
        block(&mut reference, input);
        control.publish(edit(&mut project, device, wet)).unwrap();
        let expected = block(&mut reference, input);
        assert!(expected != clean, "{wet:?}");
        assert!(block(&mut engine, input) == expected, "{wet:?}");
        assert!(project.undo());
        control.publish(plan(&project)).unwrap();
        assert!(block(&mut engine, input) == clean, "{dry:?}");
        assert_eq!(control.collect_retired(), 2);
    }
}

#[test]
fn mix_between_echoes_survives_readoption_and_gesture_release_but_time_resets_the_ring() {
    // At 16 kHz each 4 ms repeat lands in the next 64-frame block.
    let (mut project, mut control, mut engine) = start(&[ping_pong(4.0, 0.25)]);
    let track = project.snapshot().document.tracks()[0].id();
    let device = project.snapshot().document.tracks()[0].effects()[0];
    let mut impulse = [0.0; 64];
    impulse[3] = 1.0;
    assert_eq!(block(&mut engine, impulse)[3], [0.75; 2]);
    assert_eq!(block(&mut engine, [0.0; 64])[3], [0.25, 0.0]);

    control
        .publish(edit(&mut project, device, ping_pong(4.0, 0.75)))
        .unwrap();
    assert_eq!(block(&mut engine, [0.0; 64])[3], [0.0, 0.5 * 0.75]);
    assert_eq!(control.collect_retired(), 1);

    project
        .execute(EditCommand::SetTrackIdentity {
            track,
            name: "Echo".into(),
            color: "#337799".into(),
        })
        .unwrap();
    let mut next = plan(&project);
    let mut port = next.gesture_port();
    control.publish(next).unwrap();
    assert_eq!(block(&mut engine, [0.0; 64])[3], [0.25 * 0.75, 0.0]);
    assert_eq!(control.collect_retired(), 1);

    let gesture = Gesture {
        target: ControlTarget::Insert(device.get()),
        value: Some(0.0),
        token: 1,
    };
    port.send(gesture).unwrap();
    assert_eq!(block(&mut engine, [0.0; 64]), [[0.0; 2]; 64]);
    assert!(port.take().unwrap().accepted);
    port.send(Gesture {
        value: None,
        ..gesture
    })
    .unwrap();
    assert_eq!(block(&mut engine, [0.0; 64])[3], [0.0625 * 0.75, 0.0]);
    assert!(port.take().unwrap().accepted);

    control
        .publish(edit(&mut project, device, ping_pong(6.0, 0.75)))
        .unwrap();
    assert_eq!(block(&mut engine, [0.0; 137]), [[0.0; 2]; 137]);
    assert_eq!(engine.revision(), project.snapshot().revision);
    assert_eq!(control.collect_retired(), 1);
}

#[test]
fn base_mix_follows_audio_in_flight_and_survives_a_change_of_upstream_latency() {
    let compressor = |lookahead_ms| EffectProgram::Compressor {
        threshold_db: -12.0,
        ratio: 1.0,
        attack_ms: 1.0,
        release_ms: 100.0,
        makeup_db: 0.0,
        lookahead_ms,
        mix: 1.0,
    };
    let delay = |mix| EffectProgram::Delay {
        time_ms: 1.0,
        feedback: 0.5,
        mix,
    };
    let (mut project, mut control, mut engine) = start(&[compressor(2.0), delay(0.0)]);
    let effects = project.snapshot().document.tracks()[0].effects();
    let (first, second) = (effects[0], effects[1]);
    let mut impulse = [0.0; 16];
    impulse[0] = 1.0;
    assert_eq!(block(&mut engine, impulse), [[0.0; 2]; 16]);

    let next = edit(&mut project, second, delay(1.0));
    assert_eq!(next.master_latency_frames(), 32);
    control.publish(next).unwrap();
    assert_eq!(block(&mut engine, [0.0; 16]), [[0.0; 2]; 16]);
    // The dry impulse was already in the compressor. The first repeat
    // reaches the output just as the wet mix takes effect.
    assert_eq!(block(&mut engine, [0.0; 16])[0], [1.0; 2]);
    assert_eq!(block(&mut engine, [0.0; 16])[0], [1.0; 2]);
    let next = edit(&mut project, first, compressor(0.0));
    assert_eq!(next.master_latency_frames(), 0);
    control.publish(next).unwrap();
    assert_eq!(block(&mut engine, [0.0; 16])[0], [0.5; 2]);
    assert_eq!(control.collect_retired(), 2);
}

#[test]
fn compressor_mix_is_part_of_its_program_as_its_control_is_threshold() {
    let compressor = |mix| EffectProgram::Compressor {
        threshold_db: -12.0,
        ratio: 1.0,
        attack_ms: 1.0,
        release_ms: 100.0,
        makeup_db: 6.0,
        lookahead_ms: 0.0,
        mix,
    };
    let (mut project, mut control, mut engine) = start(&[compressor(0.0)]);
    let device = project.snapshot().document.tracks()[0].effects()[0];
    assert_eq!(block(&mut engine, [0.25]), [[0.25; 2]]);
    control
        .publish(edit(&mut project, device, compressor(1.0)))
        .unwrap();
    let gain = 10.0_f64.powf(6.0 / 20.0);
    assert_eq!(block(&mut engine, [0.25]), [[(0.25 * gain) as f32; 2]]);
    assert_eq!(control.collect_retired(), 1);
}

#[test]
fn committing_cutoff_eq_and_threshold_matches_continuous_preview_across_the_adoption() {
    let compressor = |threshold_db, ratio, lookahead_ms| EffectProgram::Compressor {
        threshold_db,
        ratio,
        attack_ms: 5.,
        release_ms: 100.,
        makeup_db: 0.,
        lookahead_ms,
        mix: 1.,
    };
    let eq = |gain_db| EffectProgram::ParametricEq {
        frequency_hz: 430.,
        q: 4.,
        gain_db,
    };
    let input: [f32; 193] = std::array::from_fn(|i| (i % 23) as f32 / 16. - 0.6);
    for (from, to) in [
        (
            EffectProgram::LowPass { cutoff_hz: 7200. },
            EffectProgram::LowPass { cutoff_hz: 20. },
        ),
        (eq(-12.), eq(12.)),
        (compressor(0., 8., 2.), compressor(-30., 8., 2.)),
    ] {
        for prefix in [0., 2.] {
            for in_flight in [true, false] {
                let mut project = project(&[compressor(0., 1., prefix), from]);
                let device = project.snapshot().document.tracks()[0].effects()[1];
                let (mut control, mut audio, mut port) = live(&project);
                let (_reference_control, mut continuous, mut reference_port) = live(&project);
                assert_eq!(block(&mut audio, input), block(&mut continuous, input));
                let gesture = Gesture {
                    target: ControlTarget::Insert(device.get()),
                    value: Some(to.automation_value()),
                    token: 1,
                };
                port.send_preview(gesture).unwrap();
                reference_port.send_preview(gesture).unwrap();
                // At 16 kHz, 17 samples is partway through the 48-sample
                // ramp, and shorter than either 32-sample lookahead.
                assert_eq!(
                    block(&mut audio, [0.4; 17]),
                    block(&mut continuous, [0.4; 17])
                );
                assert!(port.take().unwrap().accepted && reference_port.take().unwrap().accepted);
                if !in_flight {
                    assert_eq!(block(&mut audio, input), block(&mut continuous, input));
                }
                let mut replacement = edit(&mut project, device, to);
                replacement.continue_preview(gesture.target, from.automation_value());
                control.publish(replacement).unwrap();
                let actual = block(&mut audio, input);
                let reference = block(&mut continuous, input);
                assert!(reference.iter().flatten().any(|v| v.abs() > 0.001));
                for (i, (a, b)) in actual.iter().zip(reference).enumerate() {
                    assert!(
                        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6,
                        "{to:?}, prefix {prefix}, in flight {in_flight}, frame {i}: {a:?} vs {b:?}"
                    );
                }
                assert_eq!(control.collect_retired(), 1);
            }
        }
    }
}

#[test]
fn a_fresh_offline_plan_never_inherits_a_live_mix_preview() {
    let dry = ping_pong(100., 0.);
    let project = project(&[dry]);
    let device = project.snapshot().document.tracks()[0].effects()[0];
    let (_control, mut audio, mut port) = live(&project);
    port.send_preview(Gesture {
        target: ControlTarget::Insert(device.get()),
        value: Some(1.),
        token: 1,
    })
    .unwrap();
    let wet = block(&mut audio, [0.5; 64]);
    assert!(port.take().unwrap().accepted);
    assert!(wet[0][0] > wet[46][0] && wet[46][0] > 0.);
    assert_eq!(wet[47], [0.; 2]);
    let (_offline_control, mut offline) = monitor(&project, plan(&project));
    assert_eq!(block(&mut offline, [0.5; 64]), [[0.5; 2]; 64]);
    assert_eq!(block(&mut audio, [0.5; 64]), [[0.; 2]; 64]);
}

#[test]
fn extending_decay_preserves_the_audible_tail_and_adopts_new_coefficients_without_allocation() {
    use studio_realtime_contracts::ReverbSettings;
    let original = ReverbSettings {
        decay_s: 0.6,
        mix: 1.0,
        predelay_ms: 0.0,
        ..Default::default()
    };
    let (mut project, mut control, mut engine) = start(&[EffectProgram::Reverb2(original)]);
    let device = project.snapshot().document.tracks()[0].effects()[0];
    let mut impulse = [0.0; 2048];
    impulse[0] = 1.0;
    block(&mut engine, impulse);
    let next = ReverbSettings {
        decay_s: 12.0,
        mix: 0.8,
        ..original
    };
    control
        .publish(edit(&mut project, device, EffectProgram::Reverb2(next)))
        .unwrap();
    // Beyond the initial release window, with no possible new excitation.
    for _ in 0..14 {
        let ringing = block(&mut engine, [0.0; 2048]);
        assert!(ringing.iter().flatten().any(|v| v.abs() > 1.0e-5));
    }
    assert_eq!(control.collect_retired(), 1);
    control
        .publish(edit(
            &mut project,
            device,
            EffectProgram::Reverb2(ReverbSettings {
                predelay_ms: 100.0,
                ..next
            }),
        ))
        .unwrap();
    assert_eq!(block(&mut engine, [0.0; 512]), [[0.0; 2]; 512]);
}
