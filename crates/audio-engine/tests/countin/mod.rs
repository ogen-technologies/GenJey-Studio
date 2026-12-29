//! Real engine signals and shared block clock, without a physical backend.
use super::*;
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureId, CaptureSpec, MetronomeControl, MetronomeProgram,
    PreparedRecording, RecordingLeadIn, RecordingPhase, RecordingProgramError,
};
fn clock_program() -> MetronomeProgram {
    // One 32nd-note measure at300BPM:1200frames, independently rounded.
    MetronomeProgram::new(300_000, 1, 32).unwrap()
}
fn record_spec() -> CaptureSpec {
    CaptureSpec {
        id: CaptureId(71),
        epoch: EngineEpoch(1),
        sample_rate: 48_000,
        track: 1,
        channels: CaptureChannels::Stereo,
        loop_range: None,
    }
}
fn program(at: i64, end: Option<i64>, lead: RecordingLeadIn) -> PreparedRecording {
    PreparedRecording::new(
        record_spec(),
        ProjectRevision(1),
        clock_program(),
        TransportPosition(at),
        end.map(TransportPosition),
        lead,
    )
    .unwrap()
}
fn audio_plan(at: i64) -> RenderPlan {
    let mut audio = track(1, vec![]);
    audio.accepts_audio_input = true;
    effect_plan(1, vec![clip(1, at, &[0.125; 2000])], vec![audio])
        .with_metronome_program(clock_program())
        .unwrap()
}
fn process_clock(
    engine: &mut AudioEngine,
    l: &mut [f32],
    r: &mut [f32],
    input: Option<AudioInput<'_>>,
) {
    rt_scope(|| {
        let first = engine.preview_block(l.len() as u32).unwrap();
        assert_eq!(engine.preview_block(l.len() as u32).unwrap(), first);
        assert_eq!(
            engine.process_clocked_input_current(l, r, input, first),
            ProcessStatus::Ok
        );
    });
}
#[test]
fn rt_observer_positive_control_counts_real_heap_alloc_and_free() {
    ALLOCATIONS.with(|c| c.set(0));
    DEALLOCATIONS.with(|c| c.set(0));
    IN_RT.with(|c| c.set(true));
    let value = std::hint::black_box(Box::new(91_u64));
    drop(std::hint::black_box(value));
    IN_RT.with(|c| c.set(false));
    assert!(ALLOCATIONS.with(Cell::get) > 0);
    assert!(DEALLOCATIONS.with(Cell::get) > 0);
}
#[test]
fn countin_clock_and_audio_match_independent_virtual_click_oracle_all_quanta() {
    let at = 7017; // Deliberately off-grid: record_at−remaining preserves phase.
    let p = program(at, Some(at + 17), RecordingLeadIn::CountIn { bars: 1 });
    assert_eq!(p.lead_frames().unwrap(), 1200);
    let mut click = studio_dsp::metronome::Metronome::prepare(
        &studio_realtime_contracts::ProcessSpec {
            sample_rate: 48000,
            epoch: EngineEpoch(1),
            max_block_frames: 4096,
        },
        clock_program(),
    )
    .unwrap();
    let mut oracle = [0.; 1200];
    let mut oracle_r = [0.; 1200];
    click.render(
        &ProcessContext {
            engine_frame: EngineFrame(0),
            transport: TransportPosition(at - 1200),
            sample_rate: 48000,
        },
        &mut AudioBlock {
            left: &mut oracle,
            right: &mut oracle_r,
        },
        None,
    );
    assert!(oracle.iter().any(|v| v.abs() > 0.9));
    for quantum in [1, 17, 128, 137, 4096] {
        let mut engine = AudioEngine::new(audio_plan(at));
        engine.set_metronome(MetronomeControl::new(false, 350).unwrap());
        rt_scope(|| assert_eq!(engine.arm_recording(p), Ok(())));
        assert_eq!(engine.position().0, at);
        assert_eq!(engine.recording_phase(), Some(RecordingPhase::Counting));
        let mut left = [0.; 4096];
        let mut right = [0.; 4096];
        let mut elapsed = 0;
        while elapsed < 1500 {
            let n = quantum.min(1500 - elapsed);
            let clock = engine.preview_block(n as u32).unwrap();
            assert_eq!(
                clock.held_frames(),
                (1200usize.saturating_sub(elapsed)).min(n) as u32
            );
            assert_eq!(clock.engine_start().0, elapsed as u64);
            process_clock(&mut engine, &mut left[..n], &mut right[..n], None);
            for i in 0..n {
                let frame = elapsed + i;
                let expected = if frame < 1200 {
                    oracle[frame] * 0.35
                } else {
                    0.125
                };
                assert_eq!(left[i], expected, "quantum{quantum},frame{frame}");
                assert_eq!(right[i], expected);
            }
            elapsed += n;
            assert_eq!(
                engine.position().0,
                at + elapsed.saturating_sub(1200) as i64
            );
        }
        assert_eq!(engine.recording_phase(), Some(RecordingPhase::Finishing));
        assert!(engine.is_playing(), "punch-out never stops playback");
        assert_eq!(engine.metrics().invalid_blocks, 0);
    }
}
#[test]
fn zero_and_exact_boundary_do_not_advance_or_reset_the_clock() {
    let mut engine = AudioEngine::new(audio_plan(0));
    engine.set_metronome(MetronomeControl::new(false, 0).unwrap());
    rt_scope(|| {
        engine
            .arm_recording(program(0, None, RecordingLeadIn::CountIn { bars: 1 }))
            .unwrap()
    });
    assert_eq!(
        engine.capture_timeline(1, 0).unwrap_err(),
        studio_realtime_contracts::CaptureTimelineError::NotPlaying
    );
    let empty = engine.preview_block(0).unwrap();
    process_clock(&mut engine, &mut [], &mut [], None);
    assert_eq!(engine.preview_block(0).unwrap(), empty);
    let mut l = [0.; 1200];
    let mut r = [0.; 1200];
    process_clock(&mut engine, &mut l, &mut r, None);
    assert_eq!(l, [0.; 1200]);
    assert_eq!(engine.position().0, 0);
    assert_eq!(engine.recording_phase(), Some(RecordingPhase::Capturing));
    assert_eq!(engine.preview_block(1).unwrap().held_frames(), 0);
    process_clock(&mut engine, &mut l[..1], &mut r[..1], None);
    assert_eq!(l[0], 0.125);
    assert_eq!(engine.position().0, 1);
}
#[test]
fn preroll_negative_plays_arrangement_and_punch_finishing_keeps_playback() {
    let mut engine = AudioEngine::new(audio_plan(0));
    let p = program(
        17,
        Some(37),
        RecordingLeadIn::PreRoll {
            start: TransportPosition(-23),
        },
    );
    rt_scope(|| engine.arm_recording(p).unwrap());
    assert_eq!(engine.recording_phase(), Some(RecordingPhase::Waiting));
    let mut l = [0.; 64];
    let mut r = [0.; 64];
    process_clock(&mut engine, &mut l, &mut r, None);
    assert_eq!(&l[..23], &[0.; 23]);
    assert_eq!(&l[23..], &[0.125; 41]);
    assert_eq!(engine.engine_frame().0, 64);
    assert_eq!(engine.position().0, 41);
    assert_eq!(engine.recording_phase(), Some(RecordingPhase::Finishing));
    rt_scope(|| engine.cancel_recording_program());
    assert!(engine.is_playing());
    process_clock(&mut engine, &mut l, &mut r, None);
    assert_eq!(l, [0.125; 64]);
}
#[test]
fn cancellation_releases_countin_hold_but_not_preroll_and_same_loop_is_idempotent() {
    for action in 0..4 {
        let mut engine = AudioEngine::new(audio_plan(91));
        rt_scope(|| {
            engine
                .arm_recording(program(91, None, RecordingLeadIn::CountIn { bars: 1 }))
                .unwrap()
        });
        let mut l = [0.; 11];
        let mut r = [0.; 11];
        process_clock(&mut engine, &mut l, &mut r, None);
        rt_scope(|| engine.set_loop(None));
        assert_eq!(engine.recording_phase(), Some(RecordingPhase::Counting));
        rt_scope(|| match action {
            0 => engine.cancel_recording_program(),
            1 => engine.play(false),
            2 => engine.seek(TransportPosition(111)),
            _ => engine.set_loop(Some((0, 1))),
        });
        assert_eq!(engine.recording_phase(), None);
        assert!(!engine.is_playing());
        assert_eq!(engine.position().0, if action == 2 { 111 } else { 91 });
    }
    let mut engine = AudioEngine::new(audio_plan(91));
    rt_scope(|| {
        engine
            .arm_recording(program(
                91,
                None,
                RecordingLeadIn::PreRoll {
                    start: TransportPosition(0),
                },
            ))
            .unwrap()
    });
    rt_scope(|| engine.cancel_recording_program());
    assert!(engine.is_playing());
    assert_eq!(engine.position().0, 0);
}
#[test]
fn rejected_arm_preserves_transport_frame_play_state_and_existing_program() {
    let mut engine = AudioEngine::new(audio_plan(91));
    engine.seek(TransportPosition(11));
    engine.play(true);
    let before = (
        engine.position(),
        engine.engine_frame(),
        engine.is_playing(),
    );
    for lead in [
        RecordingLeadIn::CountIn { bars: 1 },
        RecordingLeadIn::PreRoll {
            start: TransportPosition(0),
        },
    ] {
        rt_scope(|| {
            assert_eq!(
                engine.arm_recording(program(91, None, lead)),
                Err(RecordingProgramError::Busy)
            )
        });
        assert_eq!(
            (
                engine.position(),
                engine.engine_frame(),
                engine.is_playing()
            ),
            before
        );
    }
    let mismatch = PreparedRecording::new(
        record_spec(),
        ProjectRevision(2),
        clock_program(),
        TransportPosition(91),
        None,
        RecordingLeadIn::None,
    )
    .unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.arm_recording(mismatch),
            Err(RecordingProgramError::Mismatch)
        )
    });
    assert_eq!(
        (
            engine.position(),
            engine.engine_frame(),
            engine.is_playing()
        ),
        before
    );
    engine.play(false);
    rt_scope(|| {
        engine
            .arm_recording(program(91, None, RecordingLeadIn::CountIn { bars: 1 }))
            .unwrap()
    });
    let before = engine.preview_block(64).unwrap();
    rt_scope(|| {
        assert_eq!(
            engine.arm_recording(program(91, None, RecordingLeadIn::None)),
            Err(RecordingProgramError::Busy)
        )
    });
    assert_eq!(engine.preview_block(64).unwrap(), before);
}
#[test]
fn live_three_real_instruments_and_monitoring_nonlinear_chain_are_not_doubled_at_gate() {
    for kind in 0..3 {
        let make = || {
            let mut audio = track(
                1,
                vec![effect(
                    101,
                    EffectProgram::Drive {
                        amount: 3.0,
                        mix: 1.0,
                    },
                    false,
                )],
            );
            audio.accepts_audio_input = true;
            RenderPlan::with_instruments(
                ProjectRevision(1),
                EngineEpoch(1),
                48000,
                vec![],
                vec![live_instrument(kind, 2, 200, vec![], 1)],
            )
            .unwrap()
            .with_tracks(vec![
                audio,
                track(
                    2,
                    vec![effect(
                        202,
                        EffectProgram::Drive {
                            amount: 2.0,
                            mix: 1.0,
                        },
                        false,
                    )],
                ),
            ])
            .unwrap()
            .with_metronome_program(clock_program())
            .unwrap()
        };
        let (_c, mut actual, mut sender, safety) = live_setup(make());
        let (_rc, mut expected, mut ref_sender, ref_safety) = live_setup(make());
        activate_live(&mut actual, &mut sender, &safety, 1);
        activate_live(&mut expected, &mut ref_sender, &ref_safety, 1);
        for engine in [&mut actual, &mut expected] {
            engine
                .set_input_monitor(Some(studio_realtime_contracts::InputMonitorRoute {
                    track: 1,
                    channels: CaptureChannels::Stereo,
                }))
                .unwrap();
            engine.set_metronome(MetronomeControl::new(false, 0).unwrap());
        }
        rt_scope(|| {
            actual
                .arm_recording(program(7017, None, RecordingLeadIn::CountIn { bars: 1 }))
                .unwrap()
        });
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut ref_sender, &ref_safety, live_route(1), live_on(1));
        let raw_l = [0.125; 4096];
        let raw_r = [-0.25; 4096];
        let mut l = [0.; 4096];
        let mut r = [0.; 4096];
        let mut ref_l = [0.; 4096];
        let mut ref_r = [0.; 4096];
        for n in [1199, 128, 4096, 17] {
            let input = AudioInput {
                left: &raw_l[..n],
                right: &raw_r[..n],
            };
            process_clock(&mut actual, &mut l[..n], &mut r[..n], Some(input));
            rt_scope(|| {
                expected.process_input_current(&mut ref_l[..n], &mut ref_r[..n], Some(input))
            });
            assert_eq!(&l[..n], &ref_l[..n], "kind{kind},n{n}");
            assert_eq!(&r[..n], &ref_r[..n]);
        }
        assert_eq!(
            actual.metrics().live_packets,
            expected.metrics().live_packets
        );
        assert_eq!(safety.active_stream(), 1);
        assert_eq!(actual.metrics().invalid_blocks, 0);
    }
}
#[test]
fn stale_or_invalid_clock_has_bounded_silence_no_time_advance_and_releases_hold() {
    let mut engine = AudioEngine::new(audio_plan(0));
    rt_scope(|| {
        engine
            .arm_recording(program(0, None, RecordingLeadIn::CountIn { bars: 1 }))
            .unwrap()
    });
    let clock = engine.preview_block(64).unwrap();
    let mut l = [1.; 65];
    let mut r = [1.; 65];
    rt_scope(|| {
        assert_eq!(
            engine.process_clocked_input_current(&mut l, &mut r, None, clock),
            ProcessStatus::InvalidBlock
        )
    });
    assert_eq!(l, [0.; 65]);
    assert_eq!(r, [0.; 65]);
    assert_eq!(engine.engine_frame().0, 0);
    assert_eq!(engine.recording_phase(), None);
    assert!(!engine.is_playing());
}
#[test]
fn one_full_graph_call_and_sample_precise_sequenced_events_across_countin_gate() {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    };
    #[derive(Default)]
    struct Trace {
        calls: AtomicUsize,
        frames: AtomicUsize,
        sequence_frames: AtomicUsize,
        live_events: AtomicUsize,
        sequence_on: AtomicU64,
        sequence_off: AtomicU64,
        sequence_resets: AtomicUsize,
    }
    struct Source(Arc<Trace>);
    impl RtProcessor for Source {
        fn process(
            &mut self,
            _: &ProcessContext,
            a: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            a.left.fill(0.0);
            a.right.fill(0.0);
            ProcessStatus::Ok
        }
        fn reset_sequence(&mut self) {
            self.0.sequence_resets.fetch_add(1, Ordering::Relaxed);
        }
        fn process_sources_window(
            &mut self,
            c: &ProcessContext,
            a: &mut AudioBlock<'_>,
            events: &[Event],
            live: &[studio_realtime_contracts::LiveEvent],
            window: studio_realtime_contracts::SequenceRunWindow,
        ) -> ProcessStatus {
            self.0.frames.fetch_add(a.left.len(), Ordering::Relaxed);
            self.0.calls.fetch_add(1, Ordering::Relaxed);
            self.0.sequence_frames.fetch_add(
                (window.frames() - window.start()) as usize,
                Ordering::Relaxed,
            );
            self.0.live_events.fetch_add(live.len(), Ordering::Relaxed);
            for event in events {
                match *event {
                    Event::NoteOn { offset, .. } => self
                        .0
                        .sequence_on
                        .store(c.engine_frame.0 + u64::from(offset), Ordering::Relaxed),
                    Event::NoteOff { offset, .. } => self
                        .0
                        .sequence_off
                        .store(c.engine_frame.0 + u64::from(offset), Ordering::Relaxed),
                    _ => {}
                }
            }
            self.process(c, a, events)
        }
    }
    struct Insert(Arc<Trace>);
    impl RtProcessor for Insert {
        fn process(
            &mut self,
            _: &ProcessContext,
            a: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            self.0.calls.fetch_add(1, Ordering::Relaxed);
            self.0.frames.fetch_add(a.left.len(), Ordering::Relaxed);
            ProcessStatus::Ok
        }
    }
    let source = Arc::new(Trace::default());
    let insert = Arc::new(Trace::default());
    let mut synth = instrument(2, 200, vec![note(11, 1, 7000, 7017, 60)]);
    synth.processor = Box::new(Source(source.clone()));
    let e = PreparedEffect {
        accepts_sidechain: false,
        device_id: 101,
        program_key: ProgramKey::new(vec![111]).unwrap(),
        bypassed: false,
        memory_bytes: 0,
        tail_frames: 0,
        latency_frames: 0,
        processor: Box::new(Insert(insert.clone())),
    };
    let mut audio = track(1, vec![e]);
    audio.accepts_audio_input = true;
    audio.gain = 0.5;
    let plan = RenderPlan::with_instruments(
        ProjectRevision(1),
        EngineEpoch(1),
        48000,
        vec![],
        vec![synth],
    )
    .unwrap()
    .with_tracks(vec![audio, track(2, vec![])])
    .unwrap()
    .with_metronome_program(clock_program())
    .unwrap();
    let (_controller, mut engine, mut sender, safety) = live_setup(plan);
    activate_live(&mut engine, &mut sender, &safety, 1);
    engine
        .set_input_monitor(Some(studio_realtime_contracts::InputMonitorRoute {
            track: 1,
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    engine.set_metronome(MetronomeControl::new(false, 0).unwrap());
    rt_scope(|| {
        engine
            .arm_recording(program(7000, None, RecordingLeadIn::CountIn { bars: 1 }))
            .unwrap()
    });
    let reset_count = source.sequence_resets.load(Ordering::Relaxed);
    let calls = insert.calls.load(Ordering::Relaxed);
    let source_calls = source.calls.load(Ordering::Relaxed);
    let processed = source.frames.load(Ordering::Relaxed);
    let effect_frames = insert.frames.load(Ordering::Relaxed);
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    let mut l = [0.; 4096];
    let mut r = [0.; 4096];
    let raw_l = [0.25; 4096];
    let raw_r = [-0.5; 4096];
    process_clock(
        &mut engine,
        &mut l,
        &mut r,
        Some(AudioInput {
            left: &raw_l,
            right: &raw_r,
        }),
    );
    assert_eq!(insert.calls.load(Ordering::Relaxed) - calls, 1);
    assert_eq!(insert.frames.load(Ordering::Relaxed) - effect_frames, 4096);
    assert_eq!(source.frames.load(Ordering::Relaxed) - processed, 4096);
    assert_eq!(source.calls.load(Ordering::Relaxed) - source_calls, 1);
    assert_eq!(source.sequence_frames.load(Ordering::Relaxed), 4096 - 1200);
    assert_eq!(source.live_events.load(Ordering::Relaxed), 1);
    assert_eq!(source.sequence_on.load(Ordering::Relaxed), 1201);
    assert_eq!(source.sequence_off.load(Ordering::Relaxed), 1218);
    assert_eq!(
        source.sequence_resets.load(Ordering::Relaxed),
        reset_count,
        "gate never seeks/resets"
    );
    assert_eq!(l, [0.125; 4096]);
    assert_eq!(r, [-0.25; 4096]);
}
