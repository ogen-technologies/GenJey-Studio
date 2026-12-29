use super::*;
use studio_audio_engine::{PreparedAutomationLane, PreparedAutomationPoint};
use studio_realtime_contracts::{
    AutomationInterpolation, MAX_TRACKS, MeterSnapshot, MetronomeControl, TrackControlParameter,
};

fn peak(snapshot: &MeterSnapshot, id: u64) -> [f32; 2] {
    snapshot
        .tracks
        .iter()
        .flatten()
        .find(|t| t.track == id)
        .unwrap()
        .peak
}

fn stereo(id: u64, sample: [f32; 2]) -> PreparedClip {
    PreparedClip {
        track_id: id,
        samples: vec![sample].into(),
        ..clip(id, 0, &[0.0])
    }
}

#[test]
fn compressor_meters_follow_the_real_sidechain_before_makeup_and_parallel_mix() {
    use studio_audio_engine::PreparedSidechain;
    use studio_realtime_contracts::CompressorMeter;

    let compressor = |mix, makeup_db| EffectProgram::Compressor {
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 1.0,
        release_ms: 10.0,
        makeup_db,
        lookahead_ms: 0.0,
        mix,
    };
    let mut target = track(
        1,
        vec![
            effect(101, compressor(0.0, 0.0), false),
            effect(102, compressor(1.0, 24.0), true),
            effect(103, compressor(0.25, 6.0), false),
        ],
    );
    target.gain = 0.5;
    let mut key = track(2, vec![]);
    key.gain = 0.0;
    let detector = PreparedClip {
        track_id: 2,
        samples: vec![[0.0, -1.0]; 1600].into(),
        ..clip(2, 0, &[0.0; 1600])
    };
    let sidechain = |device_id| PreparedSidechain {
        id: device_id + 200,
        source: 2,
        device_id,
        gain: 1.0,
        tap: RoutingTap::PreFader,
    };
    let prepared = effect_plan(
        1,
        vec![clip(1, 0, &[0.25; 1600]), detector],
        vec![target, key],
    )
    .with_routing(PreparedRouting {
        bus_tracks: vec![],
        connections: vec![route_main(1, None), route_main(2, None)],
        sidechains: vec![sidechain(101), sidechain(103)],
    })
    .unwrap();
    let (mut owner, mut engine) = engine_pair(prepared);
    let mut l = [0.0; 1600];
    let mut r = l;
    engine.play(true);
    rt_scope(|| engine.process(&mut l, &mut r));

    // At 0 dBFS a 4:1 compression above -20 dB removes 15 dB on both inserts.
    let reading = owner.try_meters().unwrap();
    assert_eq!(peak(&reading, 2), [0.0; 2]);
    assert_eq!(reading.tracks[0].unwrap().track, 1);
    let [dry, bypassed, parallel, unused] = reading.compressors[0];
    assert_eq!((dry.device, parallel.device), (101, 103));
    assert_eq!(bypassed, CompressorMeter::EMPTY);
    assert_eq!(unused, CompressorMeter::EMPTY);
    for meter in [dry, parallel] {
        assert!((meter.detector - 1.0).abs() < 1e-6);
        assert!((meter.gain - 10_f32.powf(-15.0 / 20.0)).abs() < 1e-6);
    }
    assert!(engine.compressor_peaks().eq([dry, parallel]));
    let output = 0.125 * (0.75 + 0.25 * 10_f32.powf((-15.0 + 6.0) / 20.0));
    assert!((l[1599] - output).abs() < 1e-6);
    assert_eq!(l[1599], r[1599]);
}

#[test]
fn effective_mains_bus_and_master_are_measured_without_changing_a_sample() {
    let make = || {
        let mut first = track(1, vec![]);
        first.gain = 0.5;
        let mut muted = track(4, vec![]);
        muted.muted = true;
        // A soloed return can leave the pre-fader send enabled while its
        // source's main is closed. Meter the actual connection gates.
        let mut disabled = route_main(2, None);
        disabled.enabled = false;
        routing_plan(
            1,
            vec![
                stereo(1, [-0.5, 0.25]),
                stereo(2, [1.0, -0.75]),
                stereo(4, [4.0, 4.0]),
                stereo(5, [-1.25, 1.0]),
            ],
            vec![
                muted,
                track(5, vec![]),
                track(3, vec![latency_effect(31, 0, false, 6.0)]),
                track(2, vec![]),
                first,
            ],
            vec![3],
            vec![
                route_main(1, Some(3)),
                disabled,
                route_send(11, 2, 3, 0.5, RoutingTap::PreFader),
                route_main(3, None),
                route_main(4, None),
                route_main(5, None),
            ],
        )
    };
    let reference = render(AudioEngine::new(make()), 137, 4096);
    let (mut owner, callback) = engine_pair(make());
    let actual = render(callback, 4096, 4096);
    assert_eq!(actual, reference);
    assert_eq!(actual[0], [0.25, -0.5]);
    let m = owner.try_meters().unwrap();
    assert_eq!(m.engine_frame, EngineFrame(4096));
    assert_eq!(m.tracks.iter().flatten().count(), 5);
    assert_eq!(peak(&m, 1), [0.25, 0.125]);
    assert_eq!(peak(&m, 2), [0.0; 2]);
    assert_eq!(peak(&m, 3), [1.5; 2]);
    assert_eq!(peak(&m, 4), [0.0; 2]);
    assert_eq!(peak(&m, 5), [1.25, 1.0]);
    assert_eq!(m.master, [0.25, 0.5]);
    assert!(owner.try_meters().is_none());
}

#[test]
fn delayed_automation_and_pan_reach_the_meter_on_the_same_frame_as_the_output() {
    let prepared = effect_plan(
        1,
        vec![clip(1, 0, &[1.0])],
        vec![
            track(1, vec![]),
            track(2, vec![latency_effect(21, 137, false, 1.0)]),
        ],
    )
    .with_automation(vec![
        PreparedAutomationLane {
            track: 1,
            parameter: TrackControlParameter::Gain,
            interpolation: AutomationInterpolation::Step,
            points: vec![
                PreparedAutomationPoint {
                    frame: 0,
                    value: 0.5,
                },
                PreparedAutomationPoint {
                    frame: 1,
                    value: 0.0,
                },
            ],
        },
        PreparedAutomationLane {
            track: 1,
            parameter: TrackControlParameter::Pan,
            interpolation: AutomationInterpolation::Step,
            points: vec![PreparedAutomationPoint {
                frame: 0,
                value: -1.0,
            }],
        },
    ])
    .unwrap();
    let (mut owner, mut engine) = engine_pair(prepared);
    let mut l = [0.0; 1600];
    let mut r = l;
    engine.play(true);
    rt_scope(|| engine.process(&mut l[..137], &mut r[..137]));
    let first = owner.try_meters().unwrap();
    assert_eq!(peak(&first, 1), [0.0; 2]);
    assert_eq!(first.master, [0.0; 2]);
    rt_scope(|| engine.process(&mut l, &mut r));
    let next = owner.try_meters().unwrap();
    assert_eq!([l[0], r[0]], [std::f32::consts::SQRT_2 * 0.5, 0.0]);
    assert_eq!(peak(&next, 1), [l[0], r[0]]);
    assert_eq!(next.master, [l[0], r[0]]);
}

#[test]
fn impulse_survives_queue_saturation_then_silence_resumes() {
    let (mut owner, mut engine) = engine_pair(effect_plan(
        1,
        vec![clip(1, 3300, &[-2.0])],
        vec![track(1, vec![])],
    ));
    engine.play(true);
    let mut l = [0.0; 1600];
    let mut r = l;
    rt_scope(|| {
        engine.process(&mut l[..64], &mut r[..64]);
        for _ in 0..5 {
            engine.process(&mut l, &mut r);
        }
    });
    for frame in [64, 1664] {
        let m = owner.try_meters().unwrap();
        assert_eq!(m.engine_frame, EngineFrame(frame));
        assert_eq!(m.master, [0.0; 2]);
    }
    assert!(owner.try_meters().is_none());
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    let m = owner.try_meters().unwrap();
    assert_eq!(m.master, [2.0; 2]);
    assert_eq!(peak(&m, 1), m.master);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(owner.try_meters().unwrap().master, [0.0; 2]);
}

#[test]
fn activation_and_invalid_blocks_are_not_readings_and_revision_drops_old_peaks() {
    let (mut owner, mut engine) = engine_pair(effect_plan(
        1,
        vec![clip(1, 64, &[1.5])],
        vec![track(1, vec![])],
    ));
    let mut l = [0.0; 64];
    let mut r = l;
    rt_scope(|| {
        engine.process(&mut [], &mut []);
        engine.process(&mut l, &mut r[..1]);
    });
    assert!(owner.try_meters().is_none());
    engine.play(true);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(
        owner.try_meters().unwrap().scope.revision,
        ProjectRevision(1)
    );
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[0], 1.5);
    assert!(owner.try_meters().is_none());
    owner
        .publish(effect_plan(2, vec![], vec![track(99, vec![])]))
        .unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    let fresh = owner.try_meters().unwrap();
    assert_eq!(fresh.scope.revision, ProjectRevision(2));
    assert_eq!(fresh.master, [0.0; 2]);
    assert_eq!(fresh.tracks.iter().flatten().count(), 1);
    assert_eq!(peak(&fresh, 99), [0.0; 2]);
    assert_eq!(owner.collect_retired(), 1);
}

#[test]
fn all_silent_mains_at_track_capacity_report_zero_during_an_audible_click() {
    let tracks = (1..=MAX_TRACKS as u64)
        .rev()
        .map(|id| track(id, vec![]))
        .collect();
    let (mut owner, mut engine) = engine_pair(effect_plan(1, vec![], tracks));
    let mut l = [0.0; 4096];
    let mut r = l;
    engine.play(true);
    assert!(engine.set_metronome(MetronomeControl::new(true, 700).unwrap()));
    rt_scope(|| engine.process(&mut l, &mut r));
    assert!(l.iter().any(|v| v.abs() > 0.6));
    let reading = owner.try_meters().unwrap();
    assert_eq!(reading.master, [0.0; 2]);
    for (i, meter) in reading.tracks.into_iter().enumerate() {
        let meter = meter.unwrap();
        assert_eq!(meter.track, i as u64 + 1);
        assert_eq!(meter.peak, [0.0; 2]);
    }
    drop(owner);
    rt_scope(|| engine.process(&mut l, &mut r));
}

#[test]
fn cadence_uses_engine_frames_while_paused_across_variable_quanta() {
    for rate in [8_000, 44_100, 48_000, 192_000] {
        let plan = RenderPlan::new(ProjectRevision(1), EngineEpoch(1), rate, vec![]).unwrap();
        let (mut owner, mut engine) = engine_pair(plan);
        let mut left = [0.0; 137];
        let mut right = left;
        let mut count = 0;
        let mut rendered = 0_usize;
        while rendered < rate as usize {
            let quantum = if rendered.is_multiple_of(2) { 137 } else { 63 };
            let n = quantum.min(rate as usize - rendered);
            rt_scope(|| engine.process(&mut left[..n], &mut right[..n]));
            rendered += n;
            if let Some(reading) = owner.try_meters() {
                assert_eq!(reading.engine_frame.0, rendered as u64);
                assert_eq!(reading.master, [0.0; 2]);
                count += 1;
            }
        }
        assert_eq!(count, 30, "rate={rate}");
        assert_eq!(engine.position(), TransportPosition(0));
    }
}
