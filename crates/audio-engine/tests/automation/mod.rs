use super::*;
use studio_audio_engine::{
    ControlTarget, Gesture, PreparedAutomationLane, PreparedAutomationPoint,
};
use studio_realtime_contracts::{AutomationInterpolation, TrackControlParameter};
fn lane(
    track: u64,
    parameter: TrackControlParameter,
    points: &[(i64, f32)],
) -> PreparedAutomationLane {
    PreparedAutomationLane {
        track,
        parameter,
        interpolation: AutomationInterpolation::Linear,
        points: points
            .iter()
            .map(|&(frame, value)| PreparedAutomationPoint { frame, value })
            .collect(),
    }
}
pub(super) fn gain(frame: usize) -> f32 {
    match frame {
        0..=63 => frame as f32 / 64.0,
        64..=127 => (128 - frame) as f32 / 64.0,
        _ => 0.0,
    }
}
fn automated(latency: bool) -> RenderPlan {
    let mut clips = vec![clip(1, 0, &vec![0.25; 1024])];
    let mut tracks = vec![track(1, vec![])];
    let mut connections = vec![route_main(1, None)];
    let mut curves = vec![lane(
        1,
        TrackControlParameter::Gain,
        &[(0, 0.0), (64, 1.0), (128, 0.0)],
    )];
    if latency {
        let mut source = clip(2, 0, &vec![0.25; 1024]);
        source.track_id = 2;
        clips.push(source);
        tracks.push(track(2, vec![latency_effect(201, 137, false, 1.0)]));
        connections.push(route_main(2, None));
        curves.push(lane(
            2,
            TrackControlParameter::Gain,
            &[(0, 0.0), (64, 1.0), (128, 0.0)],
        ));
    }
    routing_plan(1, clips, tracks, vec![], connections)
        .with_automation(curves)
        .unwrap()
}
#[test]
fn rise_and_fall_in_one_block_survive_all_quanta_and_rt_heap_observer() {
    for quantum in [1, 64, 137, 257, 4096] {
        let signal = render(AudioEngine::new(automated(false)), quantum, 1024);
        for (i, frame) in signal.iter().enumerate() {
            let expected = 0.25 * gain(i);
            assert!((frame[0] - expected).abs() < 2e-7, "q{quantum}, frame{i}");
            assert_eq!(frame[0], frame[1]);
        }
        assert!(signal[64][0] > 0.24);
        assert_eq!(signal[0], signal[128]);
    }
}
#[test]
fn automated_zero_and_137_sample_paths_align_sample_by_sample() {
    for quantum in [1, 64, 137, 257, 4096] {
        let signal = render(AudioEngine::new(automated(true)), quantum, 1200);
        for (i, frame) in signal.iter().enumerate() {
            let expected = if (137..1161).contains(&i) {
                0.5 * gain(i - 137)
            } else {
                0.0
            };
            assert!(
                (frame[0] - expected).abs() < 2e-7,
                "q{quantum}, frame{i}, {} != {expected}",
                frame[0]
            );
        }
    }
}
#[test]
fn pan_step_endpoints_and_same_sample_points_have_stable_last_point_ownership() {
    let mut curve = lane(
        1,
        TrackControlParameter::Pan,
        &[(0, -1.0), (64, 0.0), (64, 1.0)],
    );
    curve.interpolation = AutomationInterpolation::Step;
    let plan = effect_plan(
        1,
        vec![clip(1, 0, &vec![0.25; 128])],
        vec![track(1, vec![])],
    )
    .with_automation(vec![curve])
    .unwrap();
    let signal = render(AudioEngine::new(plan), 137, 128);
    assert_eq!(signal[0], [0.25 * std::f32::consts::SQRT_2, 0.0]);
    assert_eq!(signal[63], [0.25 * std::f32::consts::SQRT_2, 0.0]);
    assert_eq!(signal[64], [0.0, 0.25 * std::f32::consts::SQRT_2]);
    assert_eq!(signal[127], [0.0, 0.25 * std::f32::consts::SQRT_2]);
}
#[test]
fn loop_seek_pause_and_revision_adoption_keep_the_envelope_clock_and_retire_off_rt() {
    let mut engine = AudioEngine::new(automated(false));
    engine.set_loop(Some((0, 128)));
    engine.play(true);
    let mut left = [0.0; 257];
    let mut right = left;
    rt_scope(|| engine.process(&mut left, &mut right));
    for (i, &v) in left.iter().enumerate() {
        assert!((v - 0.25 * gain(i % 128)).abs() < 2e-7);
    }
    engine.seek(TransportPosition(64));
    rt_scope(|| engine.process(&mut left[..1], &mut right[..1]));
    assert_eq!(left[0], 0.25);
    engine.play(false);
    let position = engine.position();
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(engine.position(), position);
    assert!(left.iter().all(|v| *v == 0.0));
    let (mut publisher, mut callback) = engine_pair(automated(false));
    let curves = || vec![lane(1, TrackControlParameter::Gain, &[(0, 0.5)])];
    let make = |revision| {
        effect_plan(
            revision,
            vec![clip(1, 0, &[0.25; 512])],
            vec![track(1, vec![])],
        )
        .with_automation(curves())
        .unwrap()
    };
    publisher.publish(make(3)).unwrap();
    publisher.publish(make(2)).unwrap();
    rt_scope(|| callback.process(&mut left, &mut right));
    assert_eq!(callback.revision(), ProjectRevision(3));
    assert_eq!(callback.metrics().rejected_plans, 1);
    publisher.collect_retired();
}
#[test]
fn prepared_targets_duplicate_owners_and_values_are_validated_before_rt() {
    for curves in [
        vec![lane(999, TrackControlParameter::Gain, &[(0, 1.0)])],
        vec![lane(1, TrackControlParameter::Gain, &[(0, f32::NAN)])],
        vec![
            lane(1, TrackControlParameter::Gain, &[(0, 1.0)]),
            lane(1, TrackControlParameter::Gain, &[(0, 1.0)]),
        ],
    ] {
        assert!(
            effect_plan(1, vec![], vec![track(1, vec![])])
                .with_automation(curves)
                .is_err()
        );
    }
}

#[test]
fn enabling_and_removing_read_preserves_raw_route_history_and_has_no_latent_gap() {
    for source_latency in [0, 137] {
        let make = |revision, automation: Option<f32>| {
            let plan = routing_plan(
                revision,
                vec![clip(1, 0, &vec![0.25; 8192])],
                vec![
                    {
                        let mut t = track(1, vec![latency_effect(101, source_latency, false, 1.0)]);
                        t.gain = 0.5;
                        t
                    },
                    track(2, vec![latency_effect(201, 137, false, 1.0)]),
                ],
                vec![],
                vec![route_main(1, None), route_main(2, None)],
            );
            plan.with_automation(
                automation
                    .into_iter()
                    .map(|value| lane(1, TrackControlParameter::Gain, &[(0, value)]))
                    .collect(),
            )
            .unwrap()
        };
        for (before, after, expected) in [
            (None, Some(0.5), 0.125),
            (Some(0.5), None, 0.125),
            (Some(0.25), None, 0.125),
            (Some(0.5), Some(0.5), 0.125),
        ] {
            let (mut control, mut engine) = engine_pair(make(1, before));
            engine.play(true);
            let mut l = [0.0; 1024];
            let mut r = l;
            rt_scope(|| engine.process(&mut l, &mut r));
            control.publish(make(2, after)).unwrap();
            rt_scope(|| engine.process(&mut l, &mut r));
            for (i, &v) in l.iter().enumerate() {
                assert_eq!(
                    v, expected,
                    "source latency {source_latency}, {before:?}→{after:?}, sample{i}"
                );
            }
            assert_eq!(control.collect_retired(), 1);
        }
    }
}
#[test]
fn prefader_send_ignores_curve_and_postfader_send_keeps_delayed_curve() {
    for tap in [RoutingTap::PreFader, RoutingTap::PostFader] {
        let plan = routing_plan(
            1,
            vec![clip(1, 0, &vec![0.25; 1024])],
            vec![
                track(1, vec![]),
                track(2, vec![latency_effect(201, 137, false, 1.0)]),
                track(3, vec![]),
            ],
            vec![3],
            vec![
                {
                    let mut r = route_main(1, None);
                    r.enabled = false;
                    r
                },
                route_main(2, Some(3)),
                route_send(500, 1, 3, 0.5, tap),
                route_main(3, None),
            ],
        )
        .with_automation(vec![lane(
            1,
            TrackControlParameter::Gain,
            &[(0, 0.0), (64, 1.0), (128, 0.0)],
        )])
        .unwrap();
        for quantum in [1, 137, 4096] {
            let make = || {
                routing_plan(
                    1,
                    vec![clip(1, 0, &vec![0.25; 1024])],
                    vec![
                        track(1, vec![]),
                        track(2, vec![latency_effect(201, 137, false, 1.0)]),
                        track(3, vec![]),
                    ],
                    vec![3],
                    vec![
                        {
                            let mut r = route_main(1, None);
                            r.enabled = false;
                            r
                        },
                        route_main(2, Some(3)),
                        route_send(500, 1, 3, 0.5, tap),
                        route_main(3, None),
                    ],
                )
                .with_automation(vec![lane(
                    1,
                    TrackControlParameter::Gain,
                    &[(0, 0.0), (64, 1.0), (128, 0.0)],
                )])
                .unwrap()
            };
            let signal = render(AudioEngine::new(make()), quantum, 1200);
            for (i, frame) in signal.iter().enumerate() {
                let v = if (137..1161).contains(&i) {
                    0.125
                        * if tap == RoutingTap::PreFader {
                            1.0
                        } else {
                            gain(i - 137)
                        }
                } else {
                    0.0
                };
                assert!((frame[0] - v).abs() < 2e-7, "{tap:?} q{quantum} frame{i}");
            }
        }
        assert!(plan.routing_memory_bytes() > 0);
    }
}
#[test]
fn short_loops_with_pdc_delay_keep_the_original_coefficient_phase_for_every_quantum() {
    for quantum in [1, 64, 137, 257, 4096] {
        let mut engine = AudioEngine::new(automated(true));
        engine.set_loop(Some((0, 128)));
        let signal = render(engine, quantum, 1024);
        for (i, frame) in signal.iter().enumerate() {
            let expected = if i < 137 {
                0.0
            } else {
                0.5 * gain((i - 137) % 128)
            };
            assert!((frame[0] - expected).abs() < 2e-7, "q{quantum} frame{i}");
        }
    }
}

#[test]
fn committed_fader_without_read_keeps_both_latency_histories_and_the_unfinished_ramp() {
    for tap in [RoutingTap::PreFader, RoutingTap::PostFader] {
        for latency in [0, 57, 137] {
            let make = |revision, base| {
                let mut source = track(1, vec![latency_effect(101, latency, false, 1.)]);
                source.gain = base;
                let mut silent = route_main(1, None);
                silent.enabled = false;
                routing_plan(
                    revision,
                    vec![clip(1, 0, &[0.25; 1024])],
                    vec![
                        source,
                        track(2, vec![latency_effect(201, 137, false, 1.)]),
                        track(3, vec![]),
                    ],
                    vec![3],
                    vec![
                        silent,
                        route_main(2, Some(3)),
                        route_send(500, 1, 3, 0.5, tap),
                        route_main(3, None),
                    ],
                )
                .with_automation(vec![])
                .unwrap()
            };
            for quantum in [1, 43, 320] {
                let mut plan = make(1, 1.);
                let mut port = plan.gesture_port();
                let (mut control, mut audio) = engine_pair(plan);
                audio.play(true);
                rt_scope(|| audio.process(&mut [0.; 256], &mut [0.; 256]));
                let target = ControlTarget::Track(1, TrackControlParameter::Gain);
                port.send_preview(Gesture {
                    target,
                    value: Some(0.),
                    token: 1,
                })
                .unwrap();
                let mut l = [0.; 320];
                let mut r = l;
                rt_scope(|| audio.process(&mut l[..40], &mut r[..40]));
                assert!(port.take().unwrap().accepted);
                let mut next = make(2, 0.);
                next.continue_preview(target, 1.);
                control.publish(next).unwrap();
                for (left, right) in l[40..].chunks_mut(quantum).zip(r[40..].chunks_mut(quantum)) {
                    rt_scope(|| audio.process(left, right));
                }
                assert_eq!(l, r);
                for (i, sample) in l.iter().enumerate() {
                    let gain = if tap == RoutingTap::PreFader || i < 137 {
                        1.
                    } else {
                        (1. - (i - 137 + 1) as f32 / 144.).max(0.)
                    };
                    assert!(
                        (*sample - 0.125 * gain).abs() < 1e-7,
                        "{tap:?}, latency {latency}, q{quantum}, frame {i}"
                    );
                }
                assert_eq!(control.collect_retired(), 1);
            }
        }
    }
}

#[test]
fn preview_saturation_reserved_release_cancel_and_dropped_producer_are_bounded() {
    let mut plan = effect_plan(1, vec![clip(1, 0, &[0.25; 1024])], vec![track(1, vec![])])
        .with_automation(vec![])
        .unwrap();
    let mut port = plan.gesture_port();
    let mut audio = AudioEngine::new(plan);
    audio.play(true);
    let gesture = Gesture {
        target: ControlTarget::Track(1, TrackControlParameter::Gain),
        value: Some(0.),
        token: 1,
    };
    for _ in 0..255 {
        port.send_preview(gesture).unwrap();
    }
    assert!(port.send_preview(gesture).is_err());
    port.send_preview(Gesture {
        value: None,
        ..gesture
    })
    .unwrap();
    port.cancel();
    let mut left = [0.; 144];
    let mut right = left;
    for _ in 0..256 {
        rt_scope(|| audio.process(&mut left[..1], &mut right[..1]));
        assert_eq!(left[0], 0.25);
        assert!(!port.take().unwrap().accepted);
    }
    port.send_preview(Gesture {
        token: 2,
        ..gesture
    })
    .unwrap();
    rt_scope(|| audio.process(&mut left, &mut right));
    assert!(port.take().unwrap().accepted);
    assert_eq!(left[143], 0.);
    port.send_preview(Gesture {
        value: None,
        ..gesture
    })
    .unwrap();
    rt_scope(|| audio.process(&mut left, &mut right));
    assert!(!port.take().unwrap().accepted);
    assert_eq!(left, [0.; 144]);
    drop(port);
    rt_scope(|| audio.process(&mut left, &mut right));
    assert!(left[0] > 0. && left[0] < left[1]);
    assert_eq!(left[143], 0.25);
}

#[test]
fn preview_revalidates_read_and_transport_while_a_write_pass_stays_sample_exact() {
    let parameter = TrackControlParameter::Gain;
    let mut plan = effect_plan(1, vec![clip(1, 0, &[0.25; 1024])], vec![track(1, vec![])])
        .with_automation(vec![lane(1, parameter, &[(0, 0.5)])])
        .unwrap();
    let mut port = plan.gesture_port();
    let mut audio = AudioEngine::new(plan);
    let gesture = Gesture {
        target: ControlTarget::Track(1, parameter),
        value: Some(1.),
        token: 1,
    };
    let mut left = [0.; 64];
    let mut right = left;
    let pan = ControlTarget::Track(1, TrackControlParameter::Pan);
    port.send_preview(Gesture {
        target: pan,
        ..gesture
    })
    .unwrap();
    rt_scope(|| audio.process(&mut left, &mut right));
    assert!(!port.take().unwrap().accepted);
    audio.play(true);
    for invalid in [
        gesture,
        Gesture {
            target: pan,
            value: Some(f32::NAN),
            ..gesture
        },
        Gesture {
            target: ControlTarget::Clip(1, parameter),
            ..gesture
        },
    ] {
        port.send_preview(invalid).unwrap();
        rt_scope(|| audio.process(&mut left, &mut right));
        assert!(!port.take().unwrap().accepted);
        assert_eq!(left, [0.125; 64]);
    }
    port.send(gesture).unwrap();
    rt_scope(|| audio.process(&mut left, &mut right));
    assert!(port.take().unwrap().accepted);
    assert_eq!(left, [0.25; 64]);
    port.send(Gesture {
        value: None,
        ..gesture
    })
    .unwrap();
    rt_scope(|| audio.process(&mut left, &mut right));
    assert_eq!(left, [0.125; 64]);
}

#[test]
fn post_master_reader_can_stall_or_leave_without_rt_heap_traffic() {
    let mut plan = automated(false);
    let mut port = plan.gesture_port();
    let mut engine = AudioEngine::new(plan);
    let mut reference = AudioEngine::new(automated(false));
    engine.play(true);
    reference.play(true);
    port.monitor_master(1, false, |_, _| unreachable!());
    // Saturate the ring while the ordinary stereo mix continues unchanged.
    let mut l = [0.; 257];
    let mut r = l;
    let mut dry_l = l;
    let mut dry_r = r;
    for _ in 0..80 {
        rt_scope(|| engine.process_current(&mut l, &mut r));
        reference.process_current(&mut dry_l, &mut dry_r);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }
    let mut received = 0;
    port.monitor_master(1, true, |_, frames| received += frames.len());
    assert!(received > 0 && received < 80 * l.len());
    rt_scope(|| engine.process_current(&mut l, &mut r));
    let mut restarted = false;
    port.monitor_master(1, true, |gap, _| restarted |= gap);
    assert!(restarted);
    drop(port);
    rt_scope(|| {
        engine.process_current(&mut l, &mut r);
        engine.play(false);
    });
}
