//! Scene transactions use the real engine and physical DSP path. Every measured
//! RT scope observes Rust allocations and frees; no hardware result is implied.
use super::*;
use studio_realtime_contracts::{
    MAX_PLAYBACK_WORK_BYTES, PlaybackBatchApplied, PlaybackBatchRequest, PlaybackReceipt,
};

fn batch(
    engine: &mut AudioEngine,
    serial: u64,
    actions: &[PlaybackAction],
    quantization: LaunchQuantization,
) {
    let request =
        PlaybackBatchRequest::new(serial, engine.playback_scope(), actions, quantization).unwrap();
    rt_scope(|| assert_eq!(engine.request_playback_batch(request), Ok(())));
}
fn receipt(engine: &mut AudioEngine) -> PlaybackReceipt {
    let mut result = None;
    rt_scope(|| result = engine.try_playback_receipt());
    result.unwrap()
}
fn applied_batch(engine: &mut AudioEngine) -> PlaybackBatchApplied {
    receipt(engine).as_batch().unwrap().result.unwrap()
}
fn sample_tracks(revision: u64, count: u64, clock: MetronomeProgram) -> RenderPlan {
    let clips = (1..=count)
        .map(|track| {
            let mut c = clip(track, 0, &[1. / 128.; 30000]);
            c.track_id = track;
            c
        })
        .collect();
    let sources = (1..=count)
        .map(|track| source(100 + track, 1000 + track, track, &[1. / 64., 1. / 128.]))
        .collect();
    let tracks = (1..=count)
        .map(|id| {
            let mut t = track(id, vec![]);
            t.accepts_audio_input = true;
            t
        })
        .collect();
    plan(revision, clips)
        .with_tracks(tracks)
        .unwrap()
        .with_metronome_program(clock)
        .unwrap()
        .with_launcher_sources(revision, sources)
        .unwrap()
}
fn launch_track(track: u64) -> PlaybackAction {
    PlaybackAction::Launch {
        track,
        slot: 100 + track,
        clip: 1000 + track,
    }
}

#[test]
fn all_128_tracks_launch_stop_and_resume_without_allocations() {
    let mut engine = AudioEngine::new(sample_tracks(1, 128, MetronomeProgram::default()));
    assert!(engine.playback_work_bytes() <= MAX_PLAYBACK_WORK_BYTES);
    engine.play(true);
    let launch: Vec<_> = (1..=128).rev().map(launch_track).collect();
    batch(&mut engine, 1, &launch, LaunchQuantization::Immediate);
    let mut phase = 0u64;
    for quantum in [1, 64, 137, 257, 4096] {
        for sample in block(&mut engine, quantum) {
            assert_eq!(sample, if phase.is_multiple_of(2) { 2.0 } else { 1.0 });
            phase += 1;
        }
    }
    let launched = applied_batch(&mut engine);
    let snapshot = engine.playback_snapshot();
    for (i, request) in launch.iter().enumerate() {
        let track = request.track();
        assert_eq!(launched.transitions[i].unwrap().track, track);
        let state = snapshot.tracks[127 - i].unwrap();
        assert_eq!(state.track, track);
        assert_eq!(state.local_phase_frames, phase);
    }
    let stop: Vec<_> = (1..=128)
        .map(|track| PlaybackAction::StopClip { track })
        .collect();
    batch(&mut engine, 2, &stop, LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(
        applied_batch(&mut engine)
            .transitions
            .iter()
            .flatten()
            .count(),
        128
    );
    let resume: Vec<_> = (1..=128)
        .map(|track| PlaybackAction::ResumeArrangement { track })
        .collect();
    batch(&mut engine, 3, &resume, LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 64), vec![1.0; 64]);
    assert_eq!(
        applied_batch(&mut engine)
            .transitions
            .iter()
            .flatten()
            .count(),
        128
    );
}

#[test]
fn sixty_four_targets_share_one_exact_boundary_and_preserve_request_order_across_quanta() {
    for quantum in [1, 64, 137, 257, 4096] {
        let mut engine = AudioEngine::new(sample_tracks(
            1,
            64,
            MetronomeProgram::new(137125, 7, 8).unwrap(),
        ));
        assert!(engine.playback_work_bytes() <= MAX_PLAYBACK_WORK_BYTES);
        let actions: Vec<_> = (1..=64).rev().map(launch_track).collect();
        engine.seek(TransportPosition(21000));
        engine.play(true);
        batch(&mut engine, 1, &actions, LaunchQuantization::Quarter);
        let mut samples = Vec::new();
        while samples.len() < 1000 {
            samples.extend(block(&mut engine, quantum.min(1000 - samples.len())));
        }
        let expected: Vec<_> = (0..1000)
            .map(|frame| {
                if frame < 3 || (frame - 3) % 2 == 1 {
                    0.5
                } else {
                    1.
                }
            })
            .collect();
        assert_eq!(samples, expected, "quantum{quantum}");
        let applied = applied_batch(&mut engine);
        assert_eq!(applied.engine_frame, EngineFrame(3));
        assert_eq!(applied.transport, TransportPosition(21003));
        assert_eq!(applied.offset, if quantum == 1 { 0 } else { 3 });
        for (index, action) in actions.iter().enumerate() {
            let transition = applied.transitions[index].unwrap();
            assert_eq!(transition.track, action.track());
            assert_eq!(transition.before, TrackPlaybackAuthority::Arrangement);
            assert_eq!(
                transition.after,
                TrackPlaybackAuthority::Launcher {
                    slot: 100 + action.track(),
                    clip: 1000 + action.track(),
                }
            );
            assert_eq!(
                engine.playback_snapshot().tracks[63 - index]
                    .unwrap()
                    .local_phase_frames,
                997
            );
        }
        assert!(engine.try_playback_receipt().is_none());
        let stop: Vec<_> = (1..=64)
            .map(|track| PlaybackAction::StopClip { track })
            .collect();
        batch(&mut engine, 2, &stop, LaunchQuantization::Immediate);
        assert_eq!(block(&mut engine, 13), vec![0.; 13]);
        assert!(
            applied_batch(&mut engine)
                .transitions
                .iter()
                .flatten()
                .all(|t| t.after == TrackPlaybackAuthority::LauncherSilent)
        );
        let resume: Vec<_> = (1..=64)
            .map(|track| PlaybackAction::ResumeArrangement { track })
            .collect();
        batch(&mut engine, 3, &resume, LaunchQuantization::Immediate);
        assert_eq!(block(&mut engine, 13), vec![0.5; 13]);
        assert!(
            applied_batch(&mut engine)
                .transitions
                .iter()
                .flatten()
                .all(|t| t.before == TrackPlaybackAuthority::LauncherSilent
                    && t.after == TrackPlaybackAuthority::Arrangement)
        );
    }
}

#[test]
fn last_member_admission_failure_and_overlap_never_reserve_earlier_targets() {
    let mut engine = AudioEngine::new(sample_tracks(1, 3, MetronomeProgram::default()));
    for (last, reason) in [
        (
            PlaybackAction::StopClip { track: 99 },
            PlaybackRejection::MissingTrack,
        ),
        (
            PlaybackAction::Launch {
                track: 2,
                slot: 999,
                clip: 1002,
            },
            PlaybackRejection::MissingSource,
        ),
    ] {
        let r = PlaybackBatchRequest::new(
            1,
            engine.playback_scope(),
            &[launch_track(1), last],
            LaunchQuantization::Immediate,
        )
        .unwrap();
        rt_scope(|| assert_eq!(engine.request_playback_batch(r), Err(reason)));
        assert!(engine.try_playback_receipt().is_none());
        assert_eq!(
            engine.playback_state(1),
            Some((TrackPlaybackAuthority::Arrangement, None))
        );
        request(
            &mut engine,
            2,
            PlaybackAction::StopClip { track: 1 },
            LaunchQuantization::Immediate,
        );
        rt_scope(|| {
            assert_eq!(
                engine.cancel_playback_requests(PlaybackRejection::BackendStopped),
                1
            )
        });
        assert_eq!(
            receipt(&mut engine).as_single().unwrap().result,
            Err(PlaybackRejection::BackendStopped)
        );
    }
    request(
        &mut engine,
        3,
        PlaybackAction::StopClip { track: 2 },
        LaunchQuantization::Immediate,
    );
    let overlapping = PlaybackBatchRequest::new(
        4,
        engine.playback_scope(),
        &[launch_track(1), launch_track(2)],
        LaunchQuantization::Immediate,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.request_playback_batch(overlapping),
            Err(PlaybackRejection::Busy)
        )
    });
    // The first target of the refused batch remains available.
    request(
        &mut engine,
        5,
        launch_track(1),
        LaunchQuantization::Immediate,
    );
    engine.play(true);
    assert_eq!(block(&mut engine, 1), vec![3. / 128.]);
    assert_eq!(receipt(&mut engine).serial(), 3);
    assert_eq!(receipt(&mut engine).serial(), 5);
    batch(
        &mut engine,
        6,
        &[launch_track(2), launch_track(3)],
        LaunchQuantization::Immediate,
    );
    let single_overlap = PlaybackRequest::new(
        7,
        engine.playback_scope(),
        launch_track(3),
        LaunchQuantization::Immediate,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.request_playback(single_overlap),
            Err(PlaybackRejection::Busy)
        )
    });
    block(&mut engine, 1);
    assert_eq!(
        applied_batch(&mut engine)
            .transitions
            .iter()
            .flatten()
            .count(),
        2
    );
}

#[test]
fn eight_mixed_credits_include_unread_receipts_and_legacy_drain_skips_batch_without_loss() {
    let mut engine = AudioEngine::new(sample_tracks(1, 17, MetronomeProgram::default()));
    for serial in (1..=8).rev() {
        let track = serial * 2 - 1;
        if serial % 2 == 1 {
            batch(
                &mut engine,
                serial,
                &[launch_track(track), launch_track(track + 1)],
                LaunchQuantization::Immediate,
            );
        } else {
            request(
                &mut engine,
                serial,
                launch_track(track),
                LaunchQuantization::Immediate,
            );
        }
    }
    let ninth = PlaybackBatchRequest::new(
        9,
        engine.playback_scope(),
        &[launch_track(17)],
        LaunchQuantization::Immediate,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.request_playback_batch(ninth),
            Err(PlaybackRejection::Busy)
        )
    });
    engine.play(true);
    block(&mut engine, 1);
    rt_scope(|| {
        assert_eq!(
            engine.request_playback_batch(ninth),
            Err(PlaybackRejection::Busy)
        )
    });
    let duplicate = PlaybackBatchRequest::new(
        1,
        engine.playback_scope(),
        &[launch_track(17)],
        LaunchQuantization::Immediate,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.request_playback_batch(duplicate),
            Err(PlaybackRejection::InvalidRequest)
        )
    });
    let mut single = None;
    rt_scope(|| single = engine.try_playback_ack());
    assert_eq!(single.unwrap().serial, 2);
    // One released credit, despite Batch1 still being the oldest receipt.
    rt_scope(|| assert_eq!(engine.request_playback_batch(ninth), Ok(())));
    rt_scope(|| {
        assert_eq!(
            engine.cancel_playback_requests(PlaybackRejection::BackendStopped),
            1
        )
    });
    for serial in [1, 3, 4, 5, 6, 7, 8, 9] {
        let ack = receipt(&mut engine);
        assert_eq!(ack.serial(), serial);
        if serial == 9 {
            assert_eq!(
                ack.as_batch().unwrap().result,
                Err(PlaybackRejection::BackendStopped)
            );
        } else if serial % 2 == 1 {
            assert!(ack.as_batch().unwrap().result.is_ok());
        } else {
            assert!(ack.as_single().unwrap().result.is_ok());
        }
    }
    assert!(engine.try_playback_receipt().is_none());
    assert!(engine.try_playback_ack().is_none());
}

#[test]
fn receipts_sort_by_actual_offset_then_serial_while_actions_keep_input_order() {
    let mut engine = AudioEngine::new(sample_tracks(1, 6, MetronomeProgram::default()));
    engine.seek(TransportPosition(23995));
    engine.play(true);
    batch(
        &mut engine,
        5,
        &[launch_track(2), launch_track(1)],
        LaunchQuantization::Quarter,
    );
    request(
        &mut engine,
        10,
        launch_track(3),
        LaunchQuantization::Immediate,
    );
    batch(
        &mut engine,
        2,
        &[launch_track(4), launch_track(5)],
        LaunchQuantization::Quarter,
    );
    request(
        &mut engine,
        1,
        launch_track(6),
        LaunchQuantization::Immediate,
    );
    block(&mut engine, 13);
    for (serial, offset) in [(1, 0), (10, 0), (2, 5), (5, 5)] {
        let ack = receipt(&mut engine);
        assert_eq!(ack.serial(), serial);
        if let Some(single) = ack.as_single() {
            assert_eq!(single.result.unwrap().offset, offset);
        } else {
            let value = ack.as_batch().unwrap().result.unwrap();
            assert_eq!(value.offset, offset);
            if serial == 5 {
                assert_eq!(value.transitions[0].unwrap().track, 2);
            }
        }
    }
}

fn rollback_plan(revision: u64, calls: Arc<AtomicUsize>) -> RenderPlan {
    let mut first = track(
        1,
        vec![
            effect(101, short_delay(), false),
            effect(
                102,
                EffectProgram::Reverb {
                    room_size: 0.4,
                    damping: 0.3,
                    mix: 0.6,
                },
                false,
            ),
        ],
    );
    first.accepts_audio_input = true;
    let real = live_instrument(0, 2, 200, vec![note(502, 1, 0, 100000, 60)], 1);
    let mut dense = instrument(3, 300, vec![note(503, 1, 0, 100000, 30)]);
    dense.processor = Box::new(Gate {
        sequence: 0.,
        live: 0.,
        calls,
    });
    let mut fourth = clip(4, 0, &[0.1; 30000]);
    fourth.track_id = 4;
    let mut fifth = clip(5, 0, &[0.; 30000]);
    fifth.track_id = 5;
    let mut fourth_track = track(4, vec![]);
    fourth_track.accepts_audio_input = true;
    let mut fifth_track = track(5, vec![]);
    fifth_track.accepts_audio_input = true;
    RenderPlan::with_instruments(
        ProjectRevision(revision),
        EngineEpoch(1),
        48000,
        vec![clip(1, 0, &[1.]), fourth, fifth],
        vec![real, dense],
    )
    .unwrap()
    .with_tracks(vec![
        first,
        track(2, vec![latency_effect(201, 137, false, 1.)]),
        track(3, vec![]),
        fourth_track,
        fifth_track,
    ])
    .unwrap()
    .with_launcher_sources(
        revision,
        vec![
            source(101, 1001, 1, &[0.7; 20]),
            note_source(
                102,
                1002,
                2,
                TICKS_PER_BEAT,
                vec![beat_note(1002, 0, TICKS_PER_BEAT)],
            ),
            note_source(
                103,
                1003,
                3,
                TICKS_PER_BEAT / 24000,
                vec![beat_note(1003, 0, TICKS_PER_BEAT / 24000)],
            ),
            source(104, 1004, 4, &[0.4; 3]),
            source(105, 1005, 5, &[0.01; 3]),
        ],
    )
    .unwrap()
}

#[test]
fn last_instrument_density_failure_rolls_back_audio_and_earlier_notes_with_live_fx_and_other_request_preserved()
 {
    let calls = Arc::new(AtomicUsize::new(0));
    let (_control, mut actual, mut sender, safety) = live_setup(rollback_plan(1, calls.clone()));
    let (_control_ref, mut reference, mut sender_ref, safety_ref) =
        live_setup(rollback_plan(1, Arc::new(AtomicUsize::new(0))));
    activate_live(&mut actual, &mut sender, &safety, 1);
    activate_live(&mut reference, &mut sender_ref, &safety_ref, 1);
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    push_live(&mut sender_ref, &safety_ref, live_route(1), live_on(1));
    actual.play(true);
    reference.play(true);
    assert_eq!(block(&mut actual, 137), block(&mut reference, 137));
    let actions = [launch_track(1), launch_track(2), launch_track(3)];
    batch(&mut actual, 1, &actions, LaunchQuantization::Immediate);
    // A disjoint request must still apply while this entire scene is refused.
    request(
        &mut actual,
        2,
        PlaybackAction::StopClip { track: 4 },
        LaunchQuantization::Immediate,
    );
    request(
        &mut reference,
        2,
        PlaybackAction::StopClip { track: 4 },
        LaunchQuantization::Immediate,
    );
    let old_calls = calls.load(Ordering::Relaxed);
    assert_eq!(block(&mut actual, 4096), block(&mut reference, 4096));
    assert_eq!(calls.load(Ordering::Relaxed) - old_calls, 1);
    assert_eq!(
        receipt(&mut actual).as_batch().unwrap().result,
        Err(PlaybackRejection::EventDensity)
    );
    assert_eq!(receipt(&mut actual).as_single().unwrap().serial, 2);
    for track in 1..=3 {
        assert_eq!(
            actual.playback_state(track),
            Some((TrackPlaybackAuthority::Arrangement, None))
        );
    }
    assert_eq!(actual.metrics().sequence_overflows, 0);
    assert_eq!(
        actual.metrics().live_packets,
        reference.metrics().live_packets
    );
    assert_eq!(safety.active_stream(), 1);
    let mut energy = 0.;
    for quantum in [1, 64, 137, 257, 4096] {
        let output = block(&mut actual, quantum);
        assert_eq!(output, block(&mut reference, quantum));
        energy += output.iter().map(|value| value * value).sum::<f32>();
    }
    assert!(energy > 0.01);
    assert_eq!(actual.metrics().invalid_blocks, 0);
    // Retrying at a legal physical-block budget demonstrates all reservations
    // were released, rather than only the member which failed preflight.
    batch(&mut actual, 3, &actions, LaunchQuantization::Immediate);
    block(&mut actual, 240);
    assert_eq!(
        applied_batch(&mut actual)
            .transitions
            .iter()
            .flatten()
            .count(),
        3
    );
}

#[test]
fn mixed_audio_notes_stop_resume_and_omitted_track_apply_at_one_offset() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut engine = AudioEngine::new(rollback_plan(1, calls));
    engine.play(true);
    batch(
        &mut engine,
        1,
        &[launch_track(4), PlaybackAction::StopClip { track: 1 }],
        LaunchQuantization::Immediate,
    );
    block(&mut engine, 1);
    applied_batch(&mut engine);
    // Launch audio+notes, explicit Stop, and Resume all share the same boundary.
    // No action for track3: its authority is unchanged.
    let actions = [
        launch_track(2),
        PlaybackAction::StopClip { track: 4 },
        PlaybackAction::ResumeArrangement { track: 1 },
        launch_track(5),
    ];
    batch(&mut engine, 2, &actions, LaunchQuantization::Quarter);
    engine.seek(TransportPosition(23995)); // Explicitly cancels this queued batch.
    assert_eq!(
        receipt(&mut engine).as_batch().unwrap().result,
        Err(PlaybackRejection::Seek)
    );
    batch(&mut engine, 3, &actions, LaunchQuantization::Quarter);
    block(&mut engine, 13);
    let value = applied_batch(&mut engine);
    assert_eq!(value.offset, 5);
    assert_eq!(value.engine_frame, EngineFrame(6));
    assert_eq!(value.transport, TransportPosition(24000));
    assert_eq!(
        value
            .transitions
            .iter()
            .flatten()
            .map(|t| t.track)
            .collect::<Vec<_>>(),
        vec![2, 4, 1, 5]
    );
    assert!(value.transitions[4..].iter().all(Option::is_none));
    assert_eq!(
        value.transitions[0].unwrap().after,
        TrackPlaybackAuthority::Launcher {
            slot: 102,
            clip: 1002
        }
    );
    assert_eq!(
        value.transitions[1].unwrap().before,
        TrackPlaybackAuthority::Launcher {
            slot: 104,
            clip: 1004
        }
    );
    assert_eq!(
        value.transitions[1].unwrap().after,
        TrackPlaybackAuthority::LauncherSilent
    );
    assert_eq!(
        value.transitions[2].unwrap().before,
        TrackPlaybackAuthority::LauncherSilent
    );
    assert_eq!(
        value.transitions[2].unwrap().after,
        TrackPlaybackAuthority::Arrangement
    );
    assert_eq!(
        engine.playback_state(3),
        Some((TrackPlaybackAuthority::Arrangement, None))
    );
}

#[test]
fn batch_pdc_137_and_delay_reverb_remain_sample_identical_to_arrangement() {
    let tracks = || {
        let mut a = track(
            1,
            vec![
                effect(101, short_delay(), false),
                effect(
                    102,
                    EffectProgram::Reverb {
                        room_size: 0.4,
                        damping: 0.3,
                        mix: 0.6,
                    },
                    false,
                ),
            ],
        );
        a.accepts_audio_input = true;
        let mut b = track(2, vec![latency_effect(201, 137, false, 1.)]);
        b.accepts_audio_input = true;
        vec![a, b]
    };
    let mut clips = routing_impulses();
    let mut later = routing_impulses();
    later[0].id = 3;
    later[1].id = 4;
    for c in &mut later {
        c.start_frame = 17;
    }
    clips.extend(later);
    let expected = render(AudioEngine::new(effect_plan(1, clips, tracks())), 1, 10000);
    assert!(
        expected[500..]
            .iter()
            .map(|sample| sample[0] * sample[0])
            .sum::<f32>()
            > 0.001
    );
    for quantum in [1, 64, 137, 257, 4096] {
        let mut first = [0.; 128];
        first[0] = 0.4;
        let mut second = [0.; 128];
        second[0] = 0.6;
        let p = effect_plan(1, routing_impulses(), tracks())
            .with_launcher_sources(
                1,
                vec![source(100, 3, 1, &first), source(200, 4, 2, &second)],
            )
            .unwrap();
        assert_eq!(p.master_latency_frames(), 137);
        let mut engine = AudioEngine::new(p);
        engine.play(true);
        let mut actual = Vec::new();
        for end in [17, 40, 10000] {
            if end == 40 {
                batch(
                    &mut engine,
                    1,
                    &[
                        PlaybackAction::Launch {
                            track: 2,
                            slot: 200,
                            clip: 4,
                        },
                        PlaybackAction::Launch {
                            track: 1,
                            slot: 100,
                            clip: 3,
                        },
                    ],
                    LaunchQuantization::Immediate,
                );
            }
            if end == 10000 {
                batch(
                    &mut engine,
                    2,
                    &[
                        PlaybackAction::StopClip { track: 1 },
                        PlaybackAction::StopClip { track: 2 },
                    ],
                    LaunchQuantization::Immediate,
                );
            }
            while actual.len() < end {
                actual.extend(stereo_block(&mut engine, quantum.min(end - actual.len())));
            }
            if end != 17 {
                assert_eq!(
                    applied_batch(&mut engine)
                        .transitions
                        .iter()
                        .flatten()
                        .count(),
                    2
                );
            }
        }
        assert_audio(&actual, &expected, &format!("quantum{quantum}"));
        assert_eq!(engine.metrics().effect_failures, 0);
    }
}

#[test]
fn batches_for_real_synth_sampler_and_rack_match_common_arrangement_for_variable_blocks() {
    for kind in 0..3 {
        let make_instruments = |arrangement: bool| {
            (1..=2)
                .map(|track| {
                    let notes = if arrangement {
                        (0..3)
                            .map(|cycle| PreparedNote {
                                velocity: 127,
                                gain: 1.,
                                ..note(
                                    500 + track,
                                    cycle + 1,
                                    cycle as i64 * 12000 + 1000,
                                    cycle as i64 * 12000 + 10000,
                                    60,
                                )
                            })
                            .collect()
                    } else {
                        vec![]
                    };
                    live_instrument(kind, track, 10 * track, notes, 1)
                })
                .collect()
        };
        let expected = render(
            AudioEngine::new(instrument_plan(1, make_instruments(true))),
            1,
            36000,
        );
        assert!(expected.iter().any(|sample| sample[0].abs() > 0.01));
        for quantum in [1, 64, 137, 257, 4096] {
            let sources = (1..=2)
                .map(|track| {
                    let mut n = beat_note(1000 + track, 40000, 400000);
                    n.key = 60;
                    note_source(100 + track, 1000 + track, track, 480000, vec![n])
                })
                .collect();
            let p = instrument_plan(1, make_instruments(false))
                .with_launcher_sources(1, sources)
                .unwrap();
            let mut engine = AudioEngine::new(p);
            engine.play(true);
            batch(
                &mut engine,
                1,
                &[launch_track(2), launch_track(1)],
                LaunchQuantization::Immediate,
            );
            let mut actual = Vec::new();
            while actual.len() < 36000 {
                actual.extend(
                    block(&mut engine, quantum.min(36000 - actual.len()))
                        .into_iter()
                        .map(|value| [value; 2]),
                );
            }
            assert_audio(&actual, &expected, &format!("kind{kind} quantum{quantum}"));
            assert_eq!(
                applied_batch(&mut engine)
                    .transitions
                    .iter()
                    .flatten()
                    .count(),
                2
            );
            assert_eq!(engine.metrics().sequence_overflows, 0);
        }
    }
}

#[test]
fn paused_batches_countin_and_global_one_frame_loop_keep_local_phases_and_actual_receipts() {
    use studio_realtime_contracts::{
        CaptureChannels, CaptureId, CaptureSpec, MetronomeControl, PreparedRecording,
        RecordingLeadIn,
    };
    let clock = MetronomeProgram::new(300000, 1, 32).unwrap();
    let mut engine = AudioEngine::new(sample_tracks(1, 2, clock));
    let actions = [launch_track(1), launch_track(2)];
    batch(&mut engine, 1, &actions, LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 257), vec![0.; 257]);
    assert!(engine.try_playback_receipt().is_none());
    engine.play(true);
    assert_eq!(block(&mut engine, 2), vec![1. / 32., 1. / 64.]);
    applied_batch(&mut engine);
    engine.play(false);
    let program = PreparedRecording::new(
        CaptureSpec {
            id: CaptureId(77),
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            track: 1,
            channels: CaptureChannels::Stereo,
            loop_range: None,
        },
        ProjectRevision(1),
        clock,
        TransportPosition(7000),
        None,
        RecordingLeadIn::CountIn { bars: 1 },
    )
    .unwrap();
    engine.set_metronome(MetronomeControl::new(false, 0).unwrap());
    rt_scope(|| engine.arm_recording(program).unwrap());
    batch(
        &mut engine,
        2,
        &[PlaybackAction::StopClip { track: 2 }],
        LaunchQuantization::Immediate,
    );
    let samples = block(&mut engine, 1207);
    assert_eq!(&samples[..1200], &[0.; 1200]);
    assert_eq!(
        &samples[1200..],
        &[
            1. / 64.,
            1. / 128.,
            1. / 64.,
            1. / 128.,
            1. / 64.,
            1. / 128.,
            1. / 64.
        ]
    );
    let value = applied_batch(&mut engine);
    assert_eq!(value.offset, 1200);
    assert_eq!(value.engine_frame, EngineFrame(1459));
    assert_eq!(value.transport, TransportPosition(7000));
    engine.set_loop(Some((0, 1)));
    batch(&mut engine, 3, &actions, LaunchQuantization::Immediate);
    assert_eq!(
        block(&mut engine, 4096),
        (0..4096)
            .map(|n| if n % 2 == 0 { 1. / 32. } else { 1. / 64. })
            .collect::<Vec<_>>()
    );
    applied_batch(&mut engine);
    for state in engine.playback_snapshot().tracks.iter().flatten() {
        assert_eq!(state.local_phase_frames, 4096);
    }
    engine.play(false);
    assert_eq!(block(&mut engine, 137), vec![0.; 137]);
    for state in engine.playback_snapshot().tracks.iter().flatten() {
        assert_eq!(state.local_phase_frames, 4096);
    }
    engine.seek(TransportPosition(999));
    engine.play(true);
    assert_eq!(block(&mut engine, 2), vec![1. / 32., 1. / 64.]);
}

#[test]
fn cancellation_releases_all_members_and_keeps_already_applied_batch_receipt() {
    let mut engine = AudioEngine::new(sample_tracks(1, 16, MetronomeProgram::default()));
    engine.play(true);
    batch(
        &mut engine,
        100,
        &[launch_track(1), launch_track(2)],
        LaunchQuantization::Immediate,
    );
    block(&mut engine, 1); // Leave this Applied result unread.
    for serial in 1..=7 {
        batch(
            &mut engine,
            serial,
            &[launch_track(serial * 2 + 1), launch_track(serial * 2 + 2)],
            LaunchQuantization::Bar,
        );
    }
    rt_scope(|| engine.seek(TransportPosition(17)));
    assert!(receipt(&mut engine).as_batch().unwrap().result.is_ok());
    for serial in 1..=7 {
        let ack = receipt(&mut engine).as_batch().unwrap();
        assert_eq!(ack.serial, serial);
        assert_eq!(ack.result, Err(PlaybackRejection::Seek));
    }
    for reason in [
        PlaybackRejection::LoopChanged,
        PlaybackRejection::BackendStopped,
    ] {
        for serial in 1..=8 {
            batch(
                &mut engine,
                serial,
                &[launch_track(serial * 2 - 1), launch_track(serial * 2)],
                LaunchQuantization::Bar,
            );
        }
        rt_scope(|| {
            if reason == PlaybackRejection::LoopChanged {
                engine.set_loop(Some((0, 30000)));
            } else {
                assert_eq!(engine.cancel_playback_requests(reason), 8);
            }
        });
        for serial in 1..=8 {
            let ack = receipt(&mut engine).as_batch().unwrap();
            assert_eq!(ack.serial, serial);
            assert_eq!(ack.result, Err(reason));
        }
    }
    let actions: Vec<_> = (1..=16).map(launch_track).collect();
    batch(&mut engine, 200, &actions, LaunchQuantization::Immediate);
    block(&mut engine, 1);
    assert_eq!(
        applied_batch(&mut engine)
            .transitions
            .iter()
            .flatten()
            .count(),
        16
    );
}

#[test]
fn scope_and_plan_changes_reject_whole_batches_and_retire_outside_rt() {
    let (mut control, mut engine) = engine_pair(sample_tracks(1, 2, MetronomeProgram::default()));
    let actions = [launch_track(1), launch_track(2)];
    for (kind, reason) in [
        (0, PlaybackRejection::StaleRevision),
        (1, PlaybackRejection::StaleEpoch),
        (2, PlaybackRejection::StaleGeneration),
        (3, PlaybackRejection::ClockChanged),
    ] {
        let mut scope = engine.playback_scope();
        match kind {
            0 => scope.revision = ProjectRevision(2),
            1 => scope.epoch = EngineEpoch(2),
            2 => scope.generation = 2,
            _ => scope.clock = MetronomeProgram::new(137125, 4, 4).unwrap(),
        }
        let request =
            PlaybackBatchRequest::new(1, scope, &actions, LaunchQuantization::Immediate).unwrap();
        rt_scope(|| assert_eq!(engine.request_playback_batch(request), Err(reason)));
        assert!(engine.try_playback_receipt().is_none());
    }
    batch(&mut engine, 1, &actions, LaunchQuantization::Bar);
    control
        .publish(sample_tracks(2, 2, MetronomeProgram::default()))
        .unwrap();
    block(&mut engine, 1);
    assert_eq!(
        receipt(&mut engine).as_batch().unwrap().result,
        Err(PlaybackRejection::StaleRevision)
    );
    assert_eq!(control.collect_retired(), 1);
    batch(&mut engine, 2, &actions, LaunchQuantization::Bar);
    control
        .publish(sample_tracks(
            3,
            2,
            MetronomeProgram::new(137125, 7, 8).unwrap(),
        ))
        .unwrap();
    block(&mut engine, 1);
    assert_eq!(
        receipt(&mut engine).as_batch().unwrap().result,
        Err(PlaybackRejection::ClockChanged)
    );
    assert_eq!(control.collect_retired(), 1);
    engine.set_loop(Some((1, 2)));
    let request = PlaybackBatchRequest::new(
        3,
        engine.playback_scope(),
        &actions,
        LaunchQuantization::Quarter,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.request_playback_batch(request),
            Err(PlaybackRejection::NoLoopBoundary)
        )
    });
    assert!(engine.try_playback_receipt().is_none());
    println!(
        "playback_work_bytes={} reserve={MAX_PLAYBACK_WORK_BYTES}",
        engine.playback_work_bytes()
    );
}

fn assert_audio(actual: &[[f32; 2]], expected: &[[f32; 2]], context: &str) {
    assert_eq!(actual.len(), expected.len());
    if let Some((frame, (a, b))) = actual
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (a, b))| a != b)
    {
        assert_eq!(a, b, "{context} first mismatch frame{frame}");
    }
}

#[test]
fn cancelling_one_batch_preserves_newer_disjoint_pending_and_applied_facts_without_phase_reset() {
    let mut engine = AudioEngine::new(sample_tracks(1, 6, MetronomeProgram::default()));
    engine.play(true);
    batch(
        &mut engine,
        1,
        &[launch_track(1), launch_track(2)],
        LaunchQuantization::Immediate,
    );
    block(&mut engine, 7);
    batch(
        &mut engine,
        2,
        &[launch_track(3), launch_track(4)],
        LaunchQuantization::Bar,
    );
    batch(
        &mut engine,
        3,
        &[launch_track(5), launch_track(6)],
        LaunchQuantization::Quarter,
    );
    let position = engine.position();
    let snapshot = engine.playback_snapshot();
    rt_scope(|| {
        assert!(engine.cancel_playback_request(2, PlaybackRejection::BackendStopped));
        assert!(!engine.cancel_playback_request(2, PlaybackRejection::BackendStopped));
        assert!(!engine.cancel_playback_request(1, PlaybackRejection::BackendStopped));
        assert!(!engine.cancel_playback_request(99, PlaybackRejection::BackendStopped));
    });
    assert_eq!(engine.position(), position);
    assert_eq!(engine.playback_snapshot(), snapshot);
    assert!(receipt(&mut engine).as_batch().unwrap().result.is_ok());
    assert_eq!(
        receipt(&mut engine).as_batch().unwrap().result,
        Err(PlaybackRejection::BackendStopped)
    );
    assert!(engine.try_playback_receipt().is_none());
    // The cancelled members are free while the newer transaction is still Busy.
    batch(
        &mut engine,
        4,
        &[launch_track(3), launch_track(4)],
        LaunchQuantization::Immediate,
    );
    let overlap = PlaybackRequest::new(
        5,
        engine.playback_scope(),
        launch_track(5),
        LaunchQuantization::Immediate,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.request_playback(overlap),
            Err(PlaybackRejection::Busy)
        )
    });
    block(&mut engine, 1);
    assert_eq!(receipt(&mut engine).serial(), 4);
    while engine.position().0 < 24000 {
        let frames = 4096.min((24000 - engine.position().0) as usize);
        block(&mut engine, frames);
    }
    assert!(engine.try_playback_receipt().is_none());
    block(&mut engine, 1);
    assert_eq!(receipt(&mut engine).serial(), 3);
    request(
        &mut engine,
        6,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Bar,
    );
    rt_scope(|| assert!(engine.cancel_playback_request(6, PlaybackRejection::BackendStopped)));
    assert_eq!(
        receipt(&mut engine).as_single().unwrap().result,
        Err(PlaybackRejection::BackendStopped)
    );
}

fn stereo_block(engine: &mut AudioEngine, frames: usize) -> Vec<[f32; 2]> {
    let mut left = vec![0.; frames];
    let mut right = vec![0.; frames];
    rt_scope(|| engine.process(&mut left, &mut right));
    left.into_iter().zip(right).map(|(l, r)| [l, r]).collect()
}

#[test]
fn batch_quantized_boundary_after_global_wrap_is_visited_once_at_actual_frame() {
    let mut engine = AudioEngine::new(sample_tracks(1, 2, MetronomeProgram::default()));
    engine.set_loop(Some((12000, 48000)));
    engine.seek(TransportPosition(47995));
    engine.play(true);
    batch(
        &mut engine,
        1,
        &[launch_track(2), launch_track(1)],
        LaunchQuantization::Quarter,
    );
    let mut played = Vec::new();
    while played.len() < 12005 {
        played.extend(block(&mut engine, 257.min(12005 - played.len())));
    }
    assert_eq!(&played[..5], &[0.; 5]);
    assert!(played[5..].iter().all(|value| *value == 1. / 64.));
    assert!(engine.try_playback_receipt().is_none());
    assert_eq!(engine.position(), TransportPosition(24000));
    assert_eq!(
        block(&mut engine, 7),
        vec![
            1. / 32.,
            1. / 64.,
            1. / 32.,
            1. / 64.,
            1. / 32.,
            1. / 64.,
            1. / 32.
        ]
    );
    let value = applied_batch(&mut engine);
    assert_eq!(value.engine_frame, EngineFrame(12005));
    assert_eq!(value.transport, TransportPosition(24000));
    assert_eq!(value.offset, 0);
    assert_eq!(value.transitions.iter().flatten().count(), 2);
    assert!(engine.try_playback_receipt().is_none());
}

#[test]
fn rejected_batch_with_already_dense_old_source_preserves_live_and_reports_existing_fallback() {
    let calls = Arc::new(AtomicUsize::new(0));
    let length = TICKS_PER_BEAT / 24000;
    let mut synth = instrument(1, 10, vec![]);
    synth.processor = Box::new(Gate {
        sequence: 0.,
        live: 0.,
        calls: calls.clone(),
    });
    let mut audio = clip(1, 0, &[0.25; 10000]);
    audio.track_id = 2;
    let mut audio_track = track(2, vec![]);
    audio_track.accepts_audio_input = true;
    let p = RenderPlan::with_instruments(
        ProjectRevision(1),
        EngineEpoch(1),
        48000,
        vec![audio],
        vec![synth],
    )
    .unwrap()
    .with_tracks(vec![track(1, vec![]), audio_track])
    .unwrap()
    .with_launcher_sources(
        1,
        vec![
            note_source(100, 2, 1, length, vec![beat_note(2, 0, length)]),
            source(200, 3, 2, &[0.5; 3]),
        ],
    )
    .unwrap();
    let (_controller, mut engine, mut sender, safety) = live_setup(p);
    let route = LiveRoute {
        target: LiveTarget {
            track: 1,
            device: 10,
        },
        ..live_route(1)
    };
    push_live(&mut sender, &safety, route, LiveMessage::Activate);
    block(&mut engine, 1);
    push_live(&mut sender, &safety, route, live_on(1));
    engine.play(true);
    batch(&mut engine, 1, &[launch()], LaunchQuantization::Immediate);
    assert!(
        block(&mut engine, 240)
            .iter()
            .all(|value| *value == 0.89 + 0.25)
    );
    applied_batch(&mut engine);
    batch(
        &mut engine,
        2,
        &[
            PlaybackAction::Launch {
                track: 2,
                slot: 200,
                clip: 3,
            },
            launch(),
        ],
        LaunchQuantization::Immediate,
    );
    let old_calls = calls.load(Ordering::Relaxed);
    assert_eq!(block(&mut engine, 4096), vec![0.45; 4096]);
    assert_eq!(calls.load(Ordering::Relaxed) - old_calls, 1);
    assert_eq!(
        receipt(&mut engine).as_batch().unwrap().result,
        Err(PlaybackRejection::EventDensity)
    );
    assert_eq!(engine.metrics().sequence_overflows, 1);
    assert_eq!(
        engine.playback_state(1),
        Some((
            TrackPlaybackAuthority::Launcher { slot: 100, clip: 2 },
            None
        ))
    );
    assert_eq!(
        engine.playback_state(2),
        Some((TrackPlaybackAuthority::Arrangement, None))
    );
    assert_eq!(
        engine.playback_snapshot().tracks[0]
            .unwrap()
            .local_phase_frames,
        4336
    );
    assert_eq!(safety.active_stream(), 1);
}

#[test]
fn targeted_cancel_preserves_real_delay_reverb_and_instrument_history_sample_for_sample() {
    let mut actual = AudioEngine::new(rollback_plan(1, Arc::new(AtomicUsize::new(0))));
    let mut reference = AudioEngine::new(rollback_plan(1, Arc::new(AtomicUsize::new(0))));
    actual.play(true);
    reference.play(true);
    assert_audio(
        &stereo_block(&mut actual, 32),
        &stereo_block(&mut reference, 32),
        "seed",
    );
    batch(
        &mut actual,
        1,
        &[launch_track(1), launch_track(2)],
        LaunchQuantization::Bar,
    );
    rt_scope(|| assert!(actual.cancel_playback_request(1, PlaybackRejection::BackendStopped)));
    assert_eq!(
        receipt(&mut actual).as_batch().unwrap().result,
        Err(PlaybackRejection::BackendStopped)
    );
    let mut energy = 0.;
    for frames in [1, 64, 137, 257, 4096] {
        let samples = stereo_block(&mut actual, frames);
        assert_audio(
            &samples,
            &stereo_block(&mut reference, frames),
            "targeted cancellation",
        );
        energy += samples
            .iter()
            .map(|sample| sample[0] * sample[0] + sample[1] * sample[1])
            .sum::<f32>();
    }
    assert!(energy > 0.01);
    assert_eq!(actual.playback_snapshot(), reference.playback_snapshot());
}

#[test]
fn scene_capture_keeps_committed_boundaries_only_and_replays_identical_pcm() {
    use studio_audio_engine::{CapturedRegion, PreparedRegion};
    let mut plan = sample_plan(1);
    let mut take = plan.performance_port();
    let mut engine = AudioEngine::new(plan);
    take.arm().unwrap();
    block(&mut engine, 49);
    assert!(!take.poll());
    engine.seek(TransportPosition(23995));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Quarter);
    let mut pcm = block(&mut engine, 11);
    request(
        &mut engine,
        2,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    );
    pcm.extend(block(&mut engine, 5));
    request(
        &mut engine,
        3,
        PlaybackAction::ResumeArrangement { track: 1 },
        LaunchQuantization::Immediate,
    );
    pcm.extend(block(&mut engine, 10));
    engine.play(false);
    block(&mut engine, 2);
    assert!(take.poll());
    assert_eq!(take.fault(), None);
    let expected = vec![
        CapturedRegion {
            start: 24000,
            end: 24006,
            track: 1,
            clip: Some(2),
            phase: 0,
        },
        CapturedRegion {
            start: 24006,
            end: 24011,
            track: 1,
            clip: None,
            phase: 0,
        },
    ];
    assert_eq!(take.passes(), &[expected]);
    let overlay = take.passes()[0]
        .iter()
        .map(|r| PreparedRegion {
            track: r.track,
            start: r.start,
            end: r.end,
            clip: r.clip,
            phase: r.phase,
        })
        .collect();
    let mut replay = AudioEngine::new(sample_plan(1).with_performance(overlay).unwrap());
    replay.seek(TransportPosition(23995));
    replay.play(true);
    assert_eq!(block(&mut replay, 26), pcm);
}

#[test]
fn scene_capture_splits_wraps_and_seeks_preserving_running_phase() {
    let mut p = sample_plan(1);
    let mut take = p.performance_port();
    let mut e = AudioEngine::new(p);
    e.play(true);
    request(&mut e, 1, launch(), LaunchQuantization::Immediate);
    block(&mut e, 7);
    e.set_loop(Some((7, 13)));
    take.arm().unwrap();
    block(&mut e, 12);
    block(&mut e, 2);
    e.seek(TransportPosition(3));
    block(&mut e, 2);
    take.stop();
    block(&mut e, 4);
    assert!(take.poll());
    let passes = take
        .passes()
        .iter()
        .map(|p| (p[0].start, p[0].end, p[0].phase))
        .collect::<Vec<_>>();
    assert_eq!(
        passes,
        vec![(7, 13, 7), (7, 13, 13), (7, 9, 19), (3, 5, 21)]
    );
    take.arm().unwrap();
    block(&mut e, 2);
    take.stop();
    block(&mut e, 1);
    assert!(take.poll());
    assert_eq!(take.regions_count(), 1);
    assert_eq!(take.passes()[0][0].phase, 27);
}

#[test]
fn scene_capture_discards_rejected_transaction_but_keeps_disjoint_accepted_change() {
    let mut p = rollback_plan(1, Arc::new(AtomicUsize::new(0)));
    let mut take = p.performance_port();
    take.arm().unwrap();
    let mut e = AudioEngine::new(p);
    e.play(true);
    batch(
        &mut e,
        1,
        &[launch_track(1), launch_track(2), launch_track(3)],
        LaunchQuantization::Immediate,
    );
    request(
        &mut e,
        2,
        PlaybackAction::StopClip { track: 4 },
        LaunchQuantization::Immediate,
    );
    block(&mut e, 4096);
    assert_eq!(
        receipt(&mut e).as_batch().unwrap().result,
        Err(PlaybackRejection::EventDensity)
    );
    assert!(!take.poll());
    assert_eq!(take.regions_count(), 1);
    assert_eq!(take.passes()[0][0].track, 4);
    assert!(take.passes()[0][0].clip.is_none());
}

#[test]
fn scene_capture_overload_and_pass_limit_explicitly_end_capture_without_breaking_playback() {
    let mut p = sample_plan(1);
    let mut take = p.performance_port();
    let mut e = AudioEngine::new(p);
    e.play(true);
    take.arm().unwrap();
    request(&mut e, 1, launch(), LaunchQuantization::Immediate);
    for _ in 0..4096 {
        block(&mut e, 1);
    }
    assert!(take.poll());
    assert!(take.fault().unwrap().contains("saturée"));
    assert_eq!(take.regions_count(), 1);
    e.set_loop(Some((0, 1)));
    take.arm().unwrap();
    block(&mut e, 257);
    take.poll();
    assert_eq!(take.passes().len(), 256);
    assert!(take.fault().unwrap().contains("passes"));
    assert!(block(&mut e, 2).into_iter().all(|v| v > 0.0));
    assert!(take.poll());
}

#[test]
fn scene_capture_keeps_arrangement_gaps_between_two_launches_in_one_pass() {
    let mut p = sample_plan(1);
    let mut take = p.performance_port();
    let mut e = AudioEngine::new(p);
    take.arm().unwrap();
    e.play(true);
    request(&mut e, 1, launch(), LaunchQuantization::Immediate);
    block(&mut e, 7);
    request(
        &mut e,
        2,
        PlaybackAction::ResumeArrangement { track: 1 },
        LaunchQuantization::Immediate,
    );
    block(&mut e, 8);
    block(&mut e, 9);
    request(&mut e, 3, launch(), LaunchQuantization::Immediate);
    block(&mut e, 6);
    take.stop();
    block(&mut e, 1);
    assert!(take.poll());
    assert_eq!(take.passes().len(), 1);
    assert_eq!(take.passes()[0].len(), 2);
    assert_eq!(take.passes()[0][0].end, 7);
    assert_eq!(take.passes()[0][1].start, 24);
}
