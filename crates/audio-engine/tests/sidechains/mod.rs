//! Detector routing uses controlled processors to isolate PDC from compressor math.
use super::*;
use studio_audio_engine::PreparedSidechain;
use studio_realtime_contracts::SidechainBlock;
struct DetectorProduct;
impl RtProcessor for DetectorProduct {
    fn process(
        &mut self,
        _: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _: &[Event],
    ) -> ProcessStatus {
        audio.left.fill(0.0);
        audio.right.fill(0.0);
        ProcessStatus::InvalidBlock
    }
    fn process_with_sidechain(
        &mut self,
        _: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _: &[Event],
        detector: Option<SidechainBlock<'_>>,
    ) -> ProcessStatus {
        let Some(d) = detector else {
            return ProcessStatus::InvalidBlock;
        };
        for n in 0..audio.left.len() {
            audio.left[n] *= d.left[n];
            audio.right[n] *= d.right[n];
        }
        ProcessStatus::Ok
    }
}
fn detector_effect(id: u64) -> PreparedEffect {
    PreparedEffect {
        device_id: id,
        program_key: ProgramKey::new(vec![77]).unwrap(),
        bypassed: false,
        accepts_sidechain: true,
        memory_bytes: std::mem::size_of::<DetectorProduct>(),
        tail_frames: 0,
        latency_frames: 0,
        processor: Box::new(DetectorProduct),
    }
}
fn make(
    revision: u64,
    tap: RoutingTap,
    gain: f32,
    source_gain: f32,
    muted: bool,
    prefix: u32,
) -> RenderPlan {
    let mut source = clip(2, 0, &[0.6]);
    source.track_id = 2;
    let mut detector_track = track(2, vec![latency_effect(201, 137, false, 1.0)]);
    detector_track.gain = source_gain;
    detector_track.muted = muted;
    let mut target_effects = vec![];
    if prefix != 0 {
        target_effects.push(latency_effect(100, prefix, false, 1.0));
    }
    target_effects.push(detector_effect(101));
    let mut source_main = route_main(2, None);
    source_main.enabled = false;
    effect_plan(
        revision,
        vec![clip(1, 0, &[0.4]), source],
        vec![track(1, target_effects), detector_track],
    )
    .with_routing(PreparedRouting {
        bus_tracks: vec![],
        connections: vec![route_main(1, None), source_main],
        sidechains: vec![PreparedSidechain {
            id: 301,
            source: 2,
            device_id: 101,
            gain,
            tap,
        }],
    })
    .unwrap()
}
#[test]
fn sidechain_137_sample_source_and_insert_prefix_align_with_signal_at_every_block_size_no_heap() {
    let p = make(1, RoutingTap::PreFader, 1.0, 1.0, false, 17);
    assert_eq!(p.track_latency_frames(1), Some((137, 154)));
    assert_eq!(p.track_latency_frames(2), Some((0, 137)));
    assert_eq!(p.master_latency_frames(), 154);
    assert_eq!(p.end_frame(), 155);
    let expected = render(AudioEngine::new(p), 1, 512);
    assert!((expected[154][0] - 0.24).abs() < 1e-6);
    assert!(
        expected
            .iter()
            .enumerate()
            .all(|(n, v)| n == 154 || *v == [0.0; 2])
    );
    for q in [7, 37, 128, 256, 4096] {
        assert_eq!(
            render(
                AudioEngine::new(make(1, RoutingTap::PreFader, 1.0, 1.0, false, 17)),
                q,
                512
            ),
            expected
        );
    }
}
#[test]
fn sidechain_taps_mute_and_solo_gate_are_independent_from_audio_mix() {
    for (tap, gain, muted, expected) in [
        (RoutingTap::PreFader, 2.0, false, 0.48),
        (RoutingTap::PostFader, 2.0, false, 0.12),
        (RoutingTap::PreFader, 2.0, true, 0.0),
    ] {
        let signal = render(
            AudioEngine::new(make(1, tap, gain, 0.25, muted, 0)),
            256,
            512,
        );
        assert!((signal[137][0] - expected).abs() < 1e-6);
        assert!(
            signal
                .iter()
                .enumerate()
                .all(|(n, v)| n == 137 || *v == [0.0; 2])
        );
    }
}
#[test]
fn sidechain_prepare_rejects_cycles_missing_unsupported_targets_duplicate_ids_and_owners() {
    let prepare = |sidechains| {
        effect_plan(
            1,
            vec![],
            vec![
                track(1, vec![detector_effect(101)]),
                track(2, vec![detector_effect(201)]),
                track(3, vec![latency_effect(401, 1, false, 1.0)]),
            ],
        )
        .with_routing(PreparedRouting {
            bus_tracks: vec![],
            connections: vec![
                route_main(1, None),
                route_main(2, None),
                route_main(3, None),
            ],
            sidechains,
        })
    };
    let one = PreparedSidechain {
        id: 301,
        source: 2,
        device_id: 101,
        gain: 1.0,
        tap: RoutingTap::PreFader,
    };
    for bad in [
        PreparedSidechain { source: 1, ..one },
        PreparedSidechain { source: 99, ..one },
        PreparedSidechain {
            device_id: 999,
            ..one
        },
        PreparedSidechain {
            device_id: 401,
            ..one
        },
        PreparedSidechain { id: 0, ..one },
        PreparedSidechain {
            gain: f32::NAN,
            ..one
        },
        PreparedSidechain { gain: 2.1, ..one },
    ] {
        assert!(prepare(vec![bad]).is_err());
    }
    assert!(prepare(vec![one, PreparedSidechain { id: 302, ..one }]).is_err());
    assert!(
        prepare(vec![
            one,
            PreparedSidechain {
                id: 301,
                source: 1,
                device_id: 201,
                ..one
            }
        ])
        .is_err()
    );
    let error = prepare(vec![
        one,
        PreparedSidechain {
            id: 302,
            source: 1,
            device_id: 201,
            ..one
        },
    ])
    .unwrap_err();
    assert!(error.contains("cycle") && error.contains("301") && error.contains("302"));
}
#[test]
fn sidechain_ring_and_source_alignment_survive_compatible_plan_gain_edit_without_rt_drop() {
    let (mut control, mut engine) = engine_pair(make(1, RoutingTap::PreFader, 1.0, 1.0, false, 17));
    engine.play(true);
    let mut l = [0.0; 200];
    let mut r = [0.0; 200];
    rt_scope(|| {
        engine.process(&mut l[..37], &mut r[..37]);
    });
    assert!(l[..37].iter().all(|v| *v == 0.0));
    control
        .publish(make(2, RoutingTap::PreFader, 0.5, 1.0, false, 17))
        .unwrap();
    rt_scope(|| {
        engine.process(&mut l[37..], &mut r[37..]);
    });
    assert!((l[154] - 0.12).abs() < 1e-6);
    assert_eq!(engine.metrics().invalid_blocks, 0);
    control.collect_retired();
}
#[test]
fn sidechain_seek_invalidates_and_pause_drains_delayed_signal_with_no_heap() {
    let mut engine = AudioEngine::new(make(1, RoutingTap::PreFader, 1.0, 1.0, false, 17));
    engine.play(true);
    let mut l = [0.0; 200];
    let mut r = l;
    rt_scope(|| {
        engine.process(&mut l[..37], &mut r[..37]);
        engine.seek(TransportPosition(1000));
        engine.process(&mut l, &mut r);
    });
    assert!(l.iter().all(|v| *v == 0.0));
    rt_scope(|| {
        engine.seek(TransportPosition(0));
        engine.process(&mut l[..37], &mut r[..37]);
        engine.play(false);
        engine.process(&mut l, &mut r);
    });
    assert!((l[117] - 0.24).abs() < 1e-6);
    assert!(l.iter().enumerate().all(|(n, v)| n == 117 || *v == 0.0));
    rt_scope(|| {
        engine.process(&mut l, &mut r);
    });
    assert!(l.iter().all(|v| *v == 0.0));
}

fn real_compressor_plan(revision: u64, source_id: u64, muted: bool, bypass: bool) -> RenderPlan {
    let mut target = clip(1, 0, &vec![0.04; 12000]);
    target.track_id = 1;
    let mut source = clip(2, 0, &vec![0.8; 12000]);
    source.track_id = 2;
    let program = EffectProgram::Compressor {
        threshold_db: -18.0,
        ratio: 8.0,
        attack_ms: 0.1,
        release_ms: 50.0,
        makeup_db: 0.0,
        lookahead_ms: 5.0,
        mix: 1.0,
    };
    let mut two = track(2, vec![latency_effect(201, 137, false, 1.0)]);
    two.muted = muted;
    let mut silent_main = route_main(2, None);
    silent_main.enabled = false;
    let mut unused_main = route_main(3, None);
    unused_main.enabled = false;
    effect_plan(
        revision,
        vec![target, source],
        vec![
            track(1, vec![effect(101, program, bypass)]),
            two,
            track(3, vec![latency_effect(401, 137, false, 1.0)]),
        ],
    )
    .with_routing(PreparedRouting {
        bus_tracks: vec![],
        connections: vec![route_main(1, None), silent_main, unused_main],
        sidechains: vec![PreparedSidechain {
            id: 301,
            source: source_id,
            device_id: 101,
            gain: 1.0,
            tap: RoutingTap::PreFader,
        }],
    })
    .unwrap()
}
#[test]
fn real_compressor_external_ducking_lookahead_bypass_and_muted_detector_use_same_sample_time_no_heap()
 {
    let p = real_compressor_plan(1, 2, false, false);
    assert_eq!(p.master_latency_frames(), 377);
    assert_eq!(p.end_frame(), 12377); // one latency, no double-counted lookahead tail
    let expected = render(AudioEngine::new(p), 1, 14000);
    assert!(expected[..377].iter().all(|v| *v == [0.0; 2]));
    let gain = (0.8_f64 / (10.0_f64.powf(-18.0 / 20.0))).powf(1.0 / 8.0 - 1.0) as f32;
    assert!((expected[3000][0] - 0.04 * gain).abs() < 1e-6);
    for q in [37, 128, 256, 4096] {
        assert_eq!(
            render(
                AudioEngine::new(real_compressor_plan(1, 2, false, false)),
                q,
                14000
            ),
            expected
        );
    }
    for (source, muted, bypass) in [(2, true, false), (3, false, false), (2, false, true)] {
        let dry = render(
            AudioEngine::new(real_compressor_plan(1, source, muted, bypass)),
            256,
            14000,
        );
        assert!(dry[..377].iter().all(|v| *v == [0.0; 2]));
        assert!((dry[3000][0] - 0.04).abs() < 1e-7);
    }
}
#[test]
fn changing_external_source_resets_compressor_envelope_without_rt_destruction() {
    let (mut control, mut engine) = engine_pair(real_compressor_plan(1, 2, false, false));
    engine.play(true);
    let mut l = [0.0; 1024];
    let mut r = l;
    rt_scope(|| {
        engine.process(&mut l, &mut r);
    });
    assert!(l[1023] < 0.02);
    control
        .publish(real_compressor_plan(2, 3, false, false))
        .unwrap();
    rt_scope(|| {
        engine.process(&mut l, &mut r);
    });
    assert!(l[..240].iter().all(|v| *v == 0.0));
    assert!((l[1023] - 0.04).abs() < 1e-7);
    control.collect_retired();
    assert_eq!(engine.metrics().invalid_blocks, 0);
}

#[test]
fn sidechain_audio_bus_dependency_cycle_is_rejected_before_render() {
    let result = effect_plan(
        1,
        vec![],
        vec![track(1, vec![detector_effect(101)]), track(2, vec![])],
    )
    .with_routing(PreparedRouting {
        bus_tracks: vec![2],
        connections: vec![route_main(1, Some(2)), route_main(2, None)],
        sidechains: vec![PreparedSidechain {
            id: 301,
            source: 2,
            device_id: 101,
            gain: 0.0,
            tap: RoutingTap::PreFader,
        }],
    });
    let error = result.unwrap_err();
    assert!(error.contains("cycle") && error.contains("301") && error.contains("Main(1)"));
}
#[test]
fn sidechain_target_real_instrument_aligns_arrival_and_insert_prefix_without_changing_phase() {
    let baseline = instrument_plan(
        1,
        vec![instrument(1, 10, vec![note(100, 200, 0, 1000, 69)])],
    );
    let dry = render(AudioEngine::new(baseline), 37, 1800);
    for q in [1, 37, 256, 4096] {
        let mut source = clip(2, 0, &vec![0.6; 2000]);
        source.track_id = 2;
        let mut main = route_main(2, None);
        main.enabled = false;
        let p = RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48000,
            vec![source],
            vec![instrument(1, 10, vec![note(100, 200, 0, 1000, 69)])],
        )
        .unwrap()
        .with_tracks(vec![
            track(
                1,
                vec![latency_effect(100, 17, false, 1.0), detector_effect(101)],
            ),
            track(2, vec![latency_effect(201, 137, false, 1.0)]),
        ])
        .unwrap()
        .with_routing(PreparedRouting {
            bus_tracks: vec![],
            connections: vec![route_main(1, None), main],
            sidechains: vec![PreparedSidechain {
                id: 301,
                source: 2,
                device_id: 101,
                gain: 1.0,
                tap: RoutingTap::PreFader,
            }],
        })
        .unwrap();
        let wet = render(AudioEngine::new(p), q, 1800);
        assert!(wet[..154].iter().all(|v| *v == [0.0; 2]));
        for n in 154..1800 {
            assert!((wet[n][0] - dry[n - 154][0] * 0.6).abs() < 1e-7);
        }
    }
}
#[test]
fn read_automation_is_aligned_through_source_and_detector_latency_while_prefader_is_independent() {
    use studio_audio_engine::{PreparedAutomationLane, PreparedAutomationPoint};
    use studio_realtime_contracts::{AutomationInterpolation, TrackControlParameter};
    for tap in [RoutingTap::PreFader, RoutingTap::PostFader] {
        for prefix in [0, 137] {
            for quantum in [1, 137, 257, 4096] {
                let mut source = clip(2, 0, &vec![0.6; 1024]);
                source.track_id = 2;
                let mut fx = vec![];
                if prefix > 0 {
                    fx.push(latency_effect(100, prefix, false, 1.0));
                }
                fx.push(detector_effect(101));
                let mut silent_main = route_main(2, None);
                silent_main.enabled = false;
                let plan = effect_plan(
                    1,
                    vec![clip(1, 0, &vec![0.4; 1024]), source],
                    vec![
                        track(1, fx),
                        track(2, vec![latency_effect(201, 137, false, 1.0)]),
                    ],
                )
                .with_routing(PreparedRouting {
                    bus_tracks: vec![],
                    connections: vec![route_main(1, None), silent_main],
                    sidechains: vec![PreparedSidechain {
                        id: 301,
                        source: 2,
                        device_id: 101,
                        gain: 1.0,
                        tap,
                    }],
                })
                .unwrap()
                .with_automation(vec![PreparedAutomationLane {
                    track: 2,
                    parameter: TrackControlParameter::Gain,
                    interpolation: AutomationInterpolation::Linear,
                    points: [(0, 0.0), (64, 1.0), (128, 0.0)]
                        .into_iter()
                        .map(|(frame, value)| PreparedAutomationPoint { frame, value })
                        .collect(),
                }])
                .unwrap();
                let signal = render(AudioEngine::new(plan), quantum, 1400);
                let latency = 137 + prefix as usize;
                for (i, s) in signal.iter().enumerate() {
                    let value = if (latency..latency + 1024).contains(&i) {
                        0.24 * if tap == RoutingTap::PreFader {
                            1.0
                        } else {
                            super::automation::gain(i - latency)
                        }
                    } else {
                        0.0
                    };
                    assert!(
                        (s[0] - value).abs() < 3e-7,
                        "{tap:?} prefix{prefix} q{quantum} frame{i}"
                    );
                }
            }
        }
    }
}
