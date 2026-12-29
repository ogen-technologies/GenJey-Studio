use super::*;
use studio_audio_engine::{PreparedBeatNote, PreparedLauncherContent, PreparedLauncherSource};
use studio_realtime_contracts::{
    BeatTime, LaunchQuantization, MetronomeProgram, PlaybackAction, PlaybackRejection,
    PlaybackRequest, SequenceRunWindow, TICKS_PER_BEAT, TrackPlaybackAuthority,
};

fn source(slot: u64, clip_id: u64, track_id: u64, values: &[f32]) -> PreparedLauncherSource {
    let mut clip = clip(clip_id, 0, values);
    clip.track_id = track_id;
    PreparedLauncherSource {
        slot_id: slot,
        content: PreparedLauncherContent::Audio(clip),
    }
}
fn sample_plan(revision: u64) -> RenderPlan {
    sample_plan_with_clock(revision, MetronomeProgram::default())
}
fn sample_plan_with_clock(revision: u64, clock: MetronomeProgram) -> RenderPlan {
    plan(revision, vec![clip(1, 0, &[0.25; 10000])])
        .with_metronome_program(clock)
        .unwrap()
        .with_launcher_sources(revision, vec![source(100, 2, 1, &[0.5, 0.75, 1.0])])
        .unwrap()
}
fn request(
    engine: &mut AudioEngine,
    serial: u64,
    action: PlaybackAction,
    quant: LaunchQuantization,
) {
    let request = PlaybackRequest::new(serial, engine.playback_scope(), action, quant).unwrap();
    rt_scope(|| assert_eq!(engine.request_playback(request), Ok(())));
}
fn launch() -> PlaybackAction {
    PlaybackAction::Launch {
        track: 1,
        slot: 100,
        clip: 2,
    }
}
fn block(engine: &mut AudioEngine, frames: usize) -> Vec<f32> {
    let mut left = vec![0.; frames];
    let mut right = vec![0.; frames];
    rt_scope(|| engine.process(&mut left, &mut right));
    left
}
#[test]
fn audio_launch_quantized_mid_block_stop_resume_and_exact_receipts_without_double_source() {
    let mut engine = AudioEngine::new(sample_plan(1));
    engine.seek(TransportPosition(23995));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Quarter);
    assert_eq!(
        engine.playback_state(1),
        Some((TrackPlaybackAuthority::Arrangement, None))
    );
    let samples = block(&mut engine, 13);
    // Arrangement ended here, so the pre-boundary span is actually silent.
    assert_eq!(&samples[..5], &[0.; 5]);
    assert_eq!(&samples[5..], &[0.5, 0.75, 1., 0.5, 0.75, 1., 0.5, 0.75]);
    let ack = engine.try_playback_ack().unwrap();
    let applied = ack.result.unwrap();
    assert_eq!(applied.offset, 5);
    assert_eq!(applied.engine_frame, EngineFrame(5));
    assert_eq!(applied.transport, TransportPosition(24000));
    assert!(engine.try_playback_ack().is_none());
    request(
        &mut engine,
        2,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    );
    assert_eq!(block(&mut engine, 7), vec![0.; 7]);
    assert_eq!(
        engine.playback_state(1),
        Some((TrackPlaybackAuthority::LauncherSilent, None))
    );
    engine.try_playback_ack().unwrap();
    engine.seek(TransportPosition(5));
    assert_eq!(block(&mut engine, 5), vec![0.; 5]); // seek retains silent ownership
    request(
        &mut engine,
        3,
        PlaybackAction::ResumeArrangement { track: 1 },
        LaunchQuantization::Immediate,
    );
    assert_eq!(block(&mut engine, 7), vec![0.25; 7]);
    assert_eq!(
        engine.try_playback_ack().unwrap().result.unwrap().transport,
        TransportPosition(10)
    );
}
#[test]
fn audio_phase_survives_global_one_frame_loop_pause_seek_and_source_remapping() {
    let (mut control, mut engine) = engine_pair(sample_plan(1));
    engine.set_loop(Some((0, 1)));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    assert_eq!(
        block(&mut engine, 7),
        vec![0.5, 0.75, 1., 0.5, 0.75, 1., 0.5]
    );
    engine.try_playback_ack();
    engine.play(false);
    assert_eq!(block(&mut engine, 23), vec![0.; 23]);
    engine.seek(TransportPosition(9));
    engine.play(true);
    assert_eq!(block(&mut engine, 2), vec![0.75, 1.]);
    control.publish(sample_plan(2)).unwrap();
    assert_eq!(block(&mut engine, 3), vec![0.5, 0.75, 1.]);
    control.collect_retired();
    control
        .publish(
            plan(3, vec![clip(1, 0, &[0.25; 1000])])
                .with_playback_generation(3)
                .unwrap(),
        )
        .unwrap();
    assert_eq!(block(&mut engine, 9), vec![0.; 9]);
    assert_eq!(
        engine.playback_state(1),
        Some((
            TrackPlaybackAuthority::LauncherSilent,
            Some(PlaybackRejection::MissingSource)
        ))
    );
    control.collect_retired();
}
#[test]
fn pending_freezes_on_pause_and_clock_changes_cancel_with_credit_and_reason() {
    let (mut control, mut engine) = engine_pair(sample_plan(1));
    engine.seek(TransportPosition(23999));
    request(&mut engine, 1, launch(), LaunchQuantization::Quarter);
    assert_eq!(block(&mut engine, 256), vec![0.; 256]);
    assert!(engine.try_playback_ack().is_none());
    engine.play(true);
    assert_eq!(block(&mut engine, 2), vec![0., 0.5]);
    assert_eq!(engine.try_playback_ack().unwrap().result.unwrap().offset, 1);
    request(
        &mut engine,
        2,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Bar,
    );
    let new = sample_plan_with_clock(2, MetronomeProgram::new(137125, 7, 8).unwrap());
    control.publish(new).unwrap();
    block(&mut engine, 1);
    assert_eq!(
        engine.try_playback_ack().unwrap().result,
        Err(PlaybackRejection::ClockChanged)
    );
    assert!(matches!(
        engine.playback_state(1),
        Some((TrackPlaybackAuthority::Launcher { .. }, None))
    ));
    control.collect_retired();
}
#[test]
fn pending_seek_loop_change_backend_stop_and_scope_refusals_are_explicit() {
    let mut engine = AudioEngine::new(sample_plan(1));
    for (serial, reason) in [
        (1, PlaybackRejection::Seek),
        (2, PlaybackRejection::LoopChanged),
        (3, PlaybackRejection::BackendStopped),
    ] {
        request(&mut engine, serial, launch(), LaunchQuantization::Bar);
        rt_scope(|| match reason {
            PlaybackRejection::Seek => engine.seek(TransportPosition(1)),
            PlaybackRejection::LoopChanged => engine.set_loop(Some((0, 3))),
            _ => {
                assert_eq!(engine.cancel_playback_requests(reason), 1);
            }
        });
        assert_eq!(engine.try_playback_ack().unwrap().result, Err(reason));
    }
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
            _ => scope.rate = 44100,
        };
        let request =
            PlaybackRequest::new(4, scope, launch(), LaunchQuantization::Immediate).unwrap();
        rt_scope(|| assert_eq!(engine.request_playback(request), Err(reason)));
    }
    engine.set_loop(Some((1, 2)));
    let r = PlaybackRequest::new(
        5,
        engine.playback_scope(),
        launch(),
        LaunchQuantization::Quarter,
    )
    .unwrap();
    assert_eq!(
        engine.request_playback(r),
        Err(PlaybackRejection::NoLoopBoundary)
    );
    assert!(engine.try_playback_ack().is_none());
}
#[test]
fn eight_reserved_receipts_and_one_pending_per_track_never_overwrite_an_ack() {
    let clips: Vec<_> = (1..=9)
        .map(|id| {
            let mut c = clip(id, 0, &[0.25; 10]);
            c.track_id = id;
            c
        })
        .collect();
    let mut engine = AudioEngine::new(plan(1, clips));
    engine.play(true);
    for serial in 1..=8 {
        request(
            &mut engine,
            serial,
            PlaybackAction::StopClip { track: serial },
            LaunchQuantization::Immediate,
        );
    }
    let r = PlaybackRequest::new(
        9,
        engine.playback_scope(),
        PlaybackAction::StopClip { track: 9 },
        LaunchQuantization::Immediate,
    )
    .unwrap();
    assert_eq!(engine.request_playback(r), Err(PlaybackRejection::Busy));
    block(&mut engine, 1);
    assert_eq!(engine.request_playback(r), Err(PlaybackRejection::Busy));
    let first = engine.try_playback_ack().unwrap();
    assert_eq!(first.serial, 1);
    assert_eq!(engine.request_playback(r), Ok(()));
    assert_eq!(
        engine.cancel_playback_requests(PlaybackRejection::BackendStopped),
        1
    );
    for serial in 2..=9 {
        assert_eq!(engine.try_playback_ack().unwrap().serial, serial);
    }
    assert!(engine.try_playback_ack().is_none());
    request(
        &mut engine,
        10,
        PlaybackAction::ResumeArrangement { track: 1 },
        LaunchQuantization::Bar,
    );
    let busy = PlaybackRequest::new(
        11,
        engine.playback_scope(),
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    )
    .unwrap();
    assert_eq!(engine.request_playback(busy), Err(PlaybackRejection::Busy));
}

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
struct Gate {
    sequence: f32,
    live: f32,
    calls: Arc<AtomicUsize>,
}
impl RtProcessor for Gate {
    fn reset(&mut self) {
        self.sequence = 0.;
        self.live = 0.;
    }
    fn reset_sequence(&mut self) {
        self.sequence = 0.;
    }
    fn reset_live(&mut self) {
        self.live = 0.;
    }
    fn process(
        &mut self,
        _: &ProcessContext,
        a: &mut AudioBlock<'_>,
        _: &[Event],
    ) -> ProcessStatus {
        a.left.fill(0.);
        a.right.fill(0.);
        ProcessStatus::Ok
    }
    fn process_sources_window(
        &mut self,
        _: &ProcessContext,
        a: &mut AudioBlock<'_>,
        events: &[Event],
        live: &[studio_realtime_contracts::LiveEvent],
        window: SequenceRunWindow,
    ) -> ProcessStatus {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let mut seq = 0;
        let mut input = 0;
        for frame in 0..a.left.len() {
            while seq < events.len()
                && match events[seq] {
                    Event::NoteOn { offset, .. }
                    | Event::NoteOff { offset, .. }
                    | Event::AllNotesOff { offset } => offset as usize == frame,
                }
            {
                self.sequence = match events[seq] {
                    Event::NoteOn { key, .. } => f32::from(key) / 100.,
                    _ => 0.,
                };
                seq += 1;
            }
            while input < live.len() && live[input].offset() as usize == frame {
                self.live = match live[input] {
                    studio_realtime_contracts::LiveEvent::NoteOn { .. } => 0.2,
                    _ => 0.,
                };
                input += 1;
            }
            let sample = self.live
                + if window.runs_at(frame as u32) {
                    self.sequence
                } else {
                    0.
                };
            a.left[frame] = sample;
            a.right[frame] = sample;
        }
        ProcessStatus::Ok
    }
}
fn note_source(
    slot: u64,
    clip: u64,
    track: u64,
    length: i64,
    notes: Vec<PreparedBeatNote>,
) -> PreparedLauncherSource {
    PreparedLauncherSource {
        slot_id: slot,
        content: PreparedLauncherContent::Notes {
            track_id: track,
            clip_id: clip,
            length: BeatTime::from_ticks(length),
            notes,
        },
    }
}
fn beat_note(clip: u64, start: i64, end: i64) -> PreparedBeatNote {
    PreparedBeatNote {
        id: RtNoteHandle { clip, note: 1 },
        key: 69,
        velocity: 127,
        gain: 1.,
        start: BeatTime::from_ticks(start),
        end: BeatTime::from_ticks(end),
    }
}
fn gate_plan(
    revision: u64,
    clock: MetronomeProgram,
    calls: Arc<AtomicUsize>,
    length: i64,
    notes: Vec<PreparedBeatNote>,
) -> RenderPlan {
    let mut synth = instrument(1, 10, vec![note(1, 1, 0, 100000, 30)]);
    synth.processor = Box::new(Gate {
        sequence: 0.,
        live: 0.,
        calls,
    });
    instrument_plan(revision, vec![synth])
        .with_metronome_program(clock)
        .unwrap()
        .with_launcher_sources(revision, vec![note_source(100, 2, 1, length, notes)])
        .unwrap()
}
#[test]
fn notes_launcher_uses_independent_rational_cycle_endpoints_and_one_call_per_physical_block() {
    let calls = Arc::new(AtomicUsize::new(0));
    let tempo = 137125;
    let clock = MetronomeProgram::new(tempo, 7, 8).unwrap();
    let mut engine = AudioEngine::new(gate_plan(
        1,
        clock,
        calls.clone(),
        TICKS_PER_BEAT,
        vec![beat_note(2, TICKS_PER_BEAT / 4, 3 * TICKS_PER_BEAT / 4)],
    ));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    // Independent integer oracle, intentionally never repeating rounded cycles.
    let to_frame = |ticks: i64| {
        let n = i128::from(ticks) * 48000 * 60000;
        let d = i128::from(tempo) * i128::from(TICKS_PER_BEAT);
        ((n + d / 2) / d) as usize
    };
    let frames = to_frame(80 * TICKS_PER_BEAT);
    let mut expected = vec![0.; frames];
    for cycle in 0..80 {
        let start = to_frame(cycle * TICKS_PER_BEAT + TICKS_PER_BEAT / 4);
        let end = to_frame(cycle * TICKS_PER_BEAT + 3 * TICKS_PER_BEAT / 4);
        expected[start..end].fill(0.69);
    }
    let mut actual = Vec::with_capacity(frames);
    let mut blocks = 0;
    while actual.len() < frames {
        let quantum = [1, 64, 137, 257, 4096][blocks % 5];
        let n = quantum.min(frames - actual.len());
        actual.extend(block(&mut engine, n));
        blocks += 1;
    }
    assert_eq!(actual, expected);
    assert_eq!(calls.load(Ordering::Relaxed), blocks);
    assert_eq!(engine.metrics().sequence_overflows, 0);
    assert_eq!(engine.metrics().invalid_blocks, 0);
}
#[test]
fn notes_global_loop_and_live_monitor_do_not_reset_launcher_voices_or_repeat_fifo() {
    let calls = Arc::new(AtomicUsize::new(0));
    let p = gate_plan(
        1,
        MetronomeProgram::default(),
        calls.clone(),
        TICKS_PER_BEAT,
        vec![beat_note(2, 0, TICKS_PER_BEAT)],
    );
    let (_control, mut engine, mut sender, safety) = live_setup(p);
    let route = studio_realtime_contracts::LiveRoute {
        target: studio_realtime_contracts::LiveTarget {
            track: 1,
            device: 10,
        },
        ..live_route(1)
    };
    push_live(
        &mut sender,
        &safety,
        route,
        studio_realtime_contracts::LiveMessage::Activate,
    );
    block(&mut engine, 1);
    push_live(
        &mut sender,
        &safety,
        route,
        studio_realtime_contracts::LiveMessage::NoteOn {
            id: studio_realtime_contracts::LiveNoteHandle {
                stream: 1,
                occurrence: 1,
            },
            key: 60,
            velocity: 127,
        },
    );
    engine.set_loop(Some((0, 1)));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    let old = calls.load(Ordering::Relaxed);
    assert_eq!(block(&mut engine, 4096), vec![0.89; 4096]);
    assert_eq!(calls.load(Ordering::Relaxed) - old, 1);
    assert_eq!(engine.metrics().sequence_overflows, 0);
    engine.try_playback_ack();
    engine.play(false);
    assert_eq!(block(&mut engine, 257), vec![0.2; 257]);
    engine.seek(TransportPosition(999));
    engine.play(true);
    assert_eq!(block(&mut engine, 64), vec![0.89; 64]);
    request(
        &mut engine,
        2,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    );
    assert_eq!(block(&mut engine, 137), vec![0.2; 137]);
    assert_eq!(safety.active_stream(), 1);
}
#[test]
fn quantized_equality_at_21003_and_notes_tempo_change_are_explicit() {
    let clock = MetronomeProgram::new(137125, 7, 8).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut control, mut engine) = engine_pair(gate_plan(
        1,
        clock,
        calls.clone(),
        TICKS_PER_BEAT,
        vec![beat_note(2, 0, TICKS_PER_BEAT)],
    ));
    engine.seek(TransportPosition(21003));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Quarter);
    assert_eq!(block(&mut engine, 1), vec![0.69]);
    assert_eq!(engine.try_playback_ack().unwrap().result.unwrap().offset, 0);
    let changed = gate_plan(
        2,
        MetronomeProgram::new(120000, 7, 8).unwrap(),
        calls.clone(),
        TICKS_PER_BEAT,
        vec![beat_note(2, 0, TICKS_PER_BEAT)],
    );
    control.publish(changed).unwrap();
    assert_eq!(block(&mut engine, 64), vec![0.; 64]);
    assert_eq!(
        engine.playback_state(1),
        Some((
            TrackPlaybackAuthority::LauncherSilent,
            Some(PlaybackRejection::ClockChanged)
        ))
    );
    control.collect_retired();
    request(&mut engine, 2, launch(), LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 1), vec![0.69]);
    engine.try_playback_ack();
    let meter = gate_plan(
        3,
        MetronomeProgram::new(120000, 3, 4).unwrap(),
        calls,
        TICKS_PER_BEAT,
        vec![beat_note(2, 0, TICKS_PER_BEAT)],
    );
    control.publish(meter).unwrap();
    assert_eq!(block(&mut engine, 64), vec![0.69; 64]);
    assert!(matches!(
        engine.playback_state(1),
        Some((TrackPlaybackAuthority::Launcher { .. }, None))
    ));
    control.collect_retired();
}
#[test]
fn event_density_rejects_transition_before_ownership_changes_and_preserves_old_source() {
    let calls = Arc::new(AtomicUsize::new(0));
    // One-frame musical loop has NoteOn + source cut each cycle.
    let length = TICKS_PER_BEAT / 24000;
    let mut engine = AudioEngine::new(gate_plan(
        1,
        MetronomeProgram::default(),
        calls,
        length,
        vec![beat_note(2, 0, length)],
    ));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 4096), vec![0.3; 4096]);
    assert_eq!(
        engine.try_playback_ack().unwrap().result,
        Err(PlaybackRejection::EventDensity)
    );
    assert_eq!(
        engine.playback_state(1),
        Some((TrackPlaybackAuthority::Arrangement, None))
    );
    assert_eq!(engine.metrics().sequence_overflows, 0);
    request(&mut engine, 2, launch(), LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 240), vec![0.69; 240]);
    engine.try_playback_ack().unwrap().result.unwrap();
    assert_eq!(block(&mut engine, 241), vec![0.; 241]);
    assert_eq!(engine.metrics().sequence_overflows, 1);
}
#[test]
fn delay_then_reverb_tail_survives_launch_stop_and_compatible_publication() {
    let make = |revision| {
        let mut audio = track(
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
        audio.accepts_audio_input = true;
        plan(revision, vec![clip(1, 0, &[1.])])
            .with_tracks(vec![audio])
            .unwrap()
            .with_launcher_sources(revision, vec![source(100, 2, 1, &[0.; 3])])
            .unwrap()
    };
    let (mut control, mut engine) = engine_pair(make(1));
    let mut reference = AudioEngine::new(make(1));
    engine.play(true);
    reference.play(true);
    assert_eq!(block(&mut engine, 32), block(&mut reference, 32));
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 64), block(&mut reference, 64));
    engine.try_playback_ack();
    request(
        &mut engine,
        2,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    );
    control.publish(make(2)).unwrap();
    // Publication cancels the old pending scope while keeping compatible tails.
    assert_eq!(block(&mut engine, 137), block(&mut reference, 137));
    assert_eq!(
        engine.try_playback_ack().unwrap().result,
        Err(PlaybackRejection::StaleRevision)
    );
    control.collect_retired();
    request(
        &mut engine,
        3,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    );
    assert_eq!(block(&mut engine, 257), block(&mut reference, 257));
    engine.try_playback_ack();
    let mut energy = 0.;
    for _ in 0..20 {
        let actual = block(&mut engine, 257);
        let expected = block(&mut reference, 257);
        assert_eq!(actual, expected);
        energy += actual.iter().map(|x| x * x).sum::<f32>();
    }
    assert!(energy > 0.01);
    assert_eq!(engine.metrics().effect_failures, 0);
}

#[test]
fn launcher_audio_transitions_preserve_137_sample_pdc_and_mix_for_variable_quanta() {
    let make_tracks = || {
        let mut a = track(1, vec![]);
        a.accepts_audio_input = true;
        let mut b = track(2, vec![latency_effect(201, 137, false, 1.)]);
        b.accepts_audio_input = true;
        vec![a, b]
    };
    let mut later = routing_impulses();
    later[0].id = 3;
    later[1].id = 4;
    for c in &mut later {
        c.start_frame = 17;
    }
    let mut all = routing_impulses();
    all.extend(later);
    let expected = render(AudioEngine::new(effect_plan(1, all, make_tracks())), 1, 512);
    assert_eq!(expected[137], [1.; 2]);
    assert_eq!(expected[154], [1.; 2]);
    for quantum in [1, 7, 64, 137, 257, 4096] {
        let mut first = vec![0.; 128];
        first[0] = 0.4;
        let mut second = vec![0.; 128];
        second[0] = 0.6;
        let p = effect_plan(1, routing_impulses(), make_tracks())
            .with_launcher_sources(
                1,
                vec![source(100, 3, 1, &first), source(200, 4, 2, &second)],
            )
            .unwrap();
        assert_eq!(p.master_latency_frames(), 137);
        let mut engine = AudioEngine::new(p);
        engine.play(true);
        let mut actual = Vec::new();
        for end in [17, 40, 512] {
            if end == 40 {
                request(
                    &mut engine,
                    1,
                    PlaybackAction::Launch {
                        track: 1,
                        slot: 100,
                        clip: 3,
                    },
                    LaunchQuantization::Immediate,
                );
                request(
                    &mut engine,
                    2,
                    PlaybackAction::Launch {
                        track: 2,
                        slot: 200,
                        clip: 4,
                    },
                    LaunchQuantization::Immediate,
                );
            }
            if end == 512 {
                request(
                    &mut engine,
                    3,
                    PlaybackAction::StopClip { track: 1 },
                    LaunchQuantization::Immediate,
                );
                request(
                    &mut engine,
                    4,
                    PlaybackAction::StopClip { track: 2 },
                    LaunchQuantization::Immediate,
                );
            }
            while actual.len() < end {
                let n = quantum.min(end - actual.len());
                actual.extend(block(&mut engine, n).into_iter().map(|value| [value; 2]));
            }
            while engine.try_playback_ack().is_some() {}
        }
        assert_eq!(actual, expected, "quantum{quantum}");
        assert_eq!(engine.metrics().effect_failures, 0);
    }
}
#[test]
fn launcher_preparation_rejects_shared_ids_bad_dimensions_note_ownership_and_combined_limits() {
    let bad_audio = |mutator: fn(&mut PreparedClip)| {
        let mut c = clip(2, 0, &[0.5; 7]);
        mutator(&mut c);
        PreparedLauncherSource {
            slot_id: 100,
            content: PreparedLauncherContent::Audio(c),
        }
    };
    for mutate in [
        (|c: &mut PreparedClip| c.start_frame = 1) as fn(&mut PreparedClip),
        |c| c.source_offset = u64::MAX,
        |c| c.length_frames = 0,
        |c| c.gain = f32::NAN,
        |c| {
            if let studio_audio_engine::PreparedSource::Resident(buf) = &mut c.samples {
                std::sync::Arc::make_mut(buf)[0][1] = f32::INFINITY
            }
        },
        |c| c.fade_out_frames = 8,
        |c| c.id = 1,
    ] {
        assert!(
            plan(1, vec![clip(1, 0, &[0.25])])
                .with_launcher_sources(1, vec![bad_audio(mutate)])
                .is_err()
        );
    }
    assert!(
        plan(1, vec![clip(1, 0, &[0.25])])
            .with_launcher_sources(
                1,
                vec![source(100, 2, 1, &[0.5]), source(100, 3, 1, &[0.5])]
            )
            .is_err()
    );
    assert!(
        plan(1, vec![])
            .with_launcher_sources(
                1,
                vec![note_source(
                    100,
                    2,
                    1,
                    TICKS_PER_BEAT,
                    vec![beat_note(2, 0, TICKS_PER_BEAT)]
                )]
            )
            .is_err()
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let base = || {
        let mut x = instrument(1, 10, vec![]);
        x.processor = Box::new(Gate {
            sequence: 0.,
            live: 0.,
            calls: calls.clone(),
        });
        instrument_plan(1, vec![x])
    };
    for note in [
        beat_note(3, 0, TICKS_PER_BEAT),
        beat_note(2, -1, TICKS_PER_BEAT),
        beat_note(2, 1, 1),
        beat_note(2, 0, TICKS_PER_BEAT + 1),
        beat_note(2, i64::MIN, i64::MAX),
    ] {
        assert!(
            base()
                .with_launcher_sources(1, vec![note_source(100, 2, 1, TICKS_PER_BEAT, vec![note])])
                .is_err()
        );
    }
    let many = (2..=2001)
        .map(|id| source(id + 10000, id, 1, &[0.5]))
        .collect();
    assert!(
        plan(1, vec![clip(1, 0, &[0.25])])
            .with_launcher_sources(1, many)
            .is_err()
    );
    assert!(base().with_playback_generation(0).is_err());
}

#[test]
fn real_synth_sampler_and_rack_launcher_match_same_note_arrangement_across_quanta() {
    let cycle = 12000;
    let frames = cycle * 6;
    for kind in 0..3 {
        let arr: Vec<_> = (0..6)
            .map(|cycle| {
                let mut n = note(
                    cycle as u64 + 10,
                    1,
                    cycle * 12000 + 1000,
                    cycle * 12000 + 10000,
                    60,
                );
                n.velocity = 127;
                n.gain = 1.;
                n
            })
            .collect();
        let expected = render(
            AudioEngine::new(instrument_plan(
                1,
                vec![live_instrument(kind, 1, 10, arr, 1)],
            )),
            1,
            frames,
        );
        assert!(expected.iter().any(|sample| sample[0].abs() > 0.01));
        for quantum in [1, 64, 137, 257, 4096] {
            let prepared = live_instrument(kind, 1, 10, vec![], 1);
            let mut note = beat_note(2, 40000, 400000);
            note.key = 60;
            let p = instrument_plan(1, vec![prepared])
                .with_launcher_sources(1, vec![note_source(100, 2, 1, 480000, vec![note])])
                .unwrap();
            let mut engine = AudioEngine::new(p);
            engine.play(true);
            request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
            let mut actual = Vec::new();
            while actual.len() < frames {
                let n = quantum.min(frames - actual.len());
                actual.extend(block(&mut engine, n).into_iter().map(|value| [value; 2]));
            }
            assert_eq!(actual, expected, "kind{kind} quantum{quantum}");
            assert_eq!(engine.metrics().invalid_blocks, 0);
        }
    }
}
#[test]
fn countin_holds_launcher_phase_and_applies_pending_at_actual_physical_suffix_offset() {
    use studio_realtime_contracts::{
        CaptureChannels, CaptureId, CaptureSpec, MetronomeControl, PreparedRecording,
        RecordingLeadIn,
    };
    let clock = MetronomeProgram::new(300000, 1, 32).unwrap();
    let make = || {
        let mut audio = track(1, vec![]);
        audio.accepts_audio_input = true;
        plan(1, vec![clip(1, 0, &[0.25; 10000])])
            .with_tracks(vec![audio])
            .unwrap()
            .with_metronome_program(clock)
            .unwrap()
            .with_launcher_sources(1, vec![source(100, 2, 1, &[0.5, 0.75, 1.])])
            .unwrap()
    };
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
    let mut engine = AudioEngine::new(make());
    engine.set_metronome(MetronomeControl::new(false, 0).unwrap());
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 2), vec![0.5, 0.75]);
    engine.try_playback_ack();
    engine.play(false);
    rt_scope(|| engine.arm_recording(program).unwrap());
    let actual = block(&mut engine, 1207);
    assert_eq!(&actual[..1200], &[0.; 1200]);
    assert_eq!(&actual[1200..], &[1., 0.5, 0.75, 1., 0.5, 0.75, 1.]);
    engine.play(false);
    rt_scope(|| engine.arm_recording(program).unwrap());
    request(
        &mut engine,
        2,
        PlaybackAction::StopClip { track: 1 },
        LaunchQuantization::Immediate,
    );
    assert_eq!(block(&mut engine, 1207), vec![0.; 1207]);
    let applied = engine.try_playback_ack().unwrap().result.unwrap();
    assert_eq!(applied.offset, 1200);
    assert_eq!(applied.engine_frame, EngineFrame(2409));
    assert_eq!(applied.transport, TransportPosition(7000));
}

#[test]
fn quantized_pending_visits_wrapped_frontier_once_at_the_real_engine_frame() {
    let mut engine = AudioEngine::new(sample_plan(1));
    engine.set_loop(Some((12000, 48000)));
    engine.seek(TransportPosition(47995));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Quarter);
    let mut elapsed = 0;
    while elapsed < 12005 {
        let n = 257.min(12005 - elapsed);
        assert_eq!(block(&mut engine, n), vec![0.; n]);
        elapsed += n;
        assert!(engine.try_playback_ack().is_none());
    }
    assert_eq!(engine.position(), TransportPosition(24000));
    assert_eq!(
        block(&mut engine, 7),
        vec![0.5, 0.75, 1., 0.5, 0.75, 1., 0.5]
    );
    let applied = engine.try_playback_ack().unwrap().result.unwrap();
    assert_eq!(applied.offset, 0);
    assert_eq!(applied.engine_frame, EngineFrame(12005));
    assert_eq!(applied.transport, TransportPosition(24000));
    assert!(engine.try_playback_ack().is_none());
}

#[test]
fn fractional_empty_note_cycle_is_rejected_before_any_rt_zero_frame_wrap() {
    let empty = instrument_plan(1, vec![instrument(1, 10, vec![])])
        .with_metronome_program(MetronomeProgram::new(137125, 4, 4).unwrap())
        .unwrap();
    assert_eq!(BeatTime::from_ticks(30).to_frames(48000, 137125), 1);
    assert!(
        empty
            .with_launcher_sources(1, vec![note_source(100, 2, 1, 30, vec![])])
            .is_err()
    );
}

#[test]
fn source_schedule_is_final_preparation_and_cannot_bypass_a_later_track_fx_pipeline() {
    assert!(
        sample_plan(1)
            .with_tracks(vec![track(1, vec![effect(101, short_delay(), false)])])
            .is_err()
    );
    assert!(sample_plan(1).with_musical_end(10000).is_err());
    assert!(sample_plan(1).with_launcher_sources(2, vec![]).is_err());
}

#[test]
fn final_launcher_schedule_rejects_clock_changes_that_would_admit_zero_frame_notes() {
    let notes = vec![PreparedBeatNote {
        id: RtNoteHandle { clip: 2, note: 1 },
        key: 60,
        velocity: 100,
        gain: 1.0,
        start: BeatTime::ZERO,
        end: BeatTime::from_ticks(40),
    }];
    let make = || instrument_plan(1, vec![instrument(1, 10, vec![])]);
    assert!(
        make()
            .with_launcher_sources(1, vec![note_source(100, 2, 1, 80, notes.clone())])
            .is_ok()
    );
    let final_plan = make()
        .with_launcher_sources(1, vec![note_source(100, 2, 1, 80, notes.clone())])
        .unwrap();
    let faster = MetronomeProgram::new(300000, 4, 4).unwrap();
    assert!(final_plan.with_metronome_program(faster).is_err());
    assert!(
        make()
            .with_metronome_program(faster)
            .unwrap()
            .with_launcher_sources(1, vec![note_source(100, 2, 1, 80, notes)])
            .is_err()
    );
}

#[test]
fn playback_snapshot_is_heap_free_actual_bounded_state_and_never_consumes_receipts() {
    let mut engine = AudioEngine::new(sample_plan(1));
    let mut snapshot = engine.playback_snapshot();
    assert_eq!(
        snapshot.tracks[0].unwrap().authority,
        TrackPlaybackAuthority::Arrangement
    );
    assert!(snapshot.tracks[1..].iter().all(Option::is_none));
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    rt_scope(|| snapshot = engine.playback_snapshot());
    assert_eq!(
        snapshot.tracks[0].unwrap().authority,
        TrackPlaybackAuthority::Arrangement
    );
    block(&mut engine, 7);
    rt_scope(|| snapshot = engine.playback_snapshot());
    assert_eq!(snapshot.scope, engine.playback_scope());
    assert_eq!(snapshot.engine_frame, EngineFrame(7));
    assert_eq!(snapshot.transport, TransportPosition(7));
    let state = snapshot.tracks[0].unwrap();
    assert_eq!(state.track, 1);
    assert_eq!(state.local_phase_frames, 7);
    assert_eq!(
        state.authority,
        TrackPlaybackAuthority::Launcher { slot: 100, clip: 2 }
    );
    assert_eq!(state.reason, None);
    // Repeated telemetry is independent from the reserved command receipt.
    rt_scope(|| snapshot = engine.playback_snapshot());
    assert_eq!(engine.try_playback_ack().unwrap().serial, 1);
    assert!(engine.try_playback_ack().is_none());
    engine.play(false);
    block(&mut engine, 11);
    rt_scope(|| snapshot = engine.playback_snapshot());
    assert_eq!(snapshot.engine_frame, EngineFrame(18));
    assert_eq!(snapshot.transport, TransportPosition(7));
    assert_eq!(snapshot.tracks[0].unwrap().local_phase_frames, 7);
}

mod scenes;

#[test]
fn first_immediate_launch_of_a_paged_slot_has_its_first_block_before_admission() {
    struct Constant;
    impl studio_audio_engine::PageReader for Constant {
        fn frames(&self) -> usize {
            12000
        }
        fn read(
            &mut self,
            _: usize,
            out: &mut [[f32; 2]],
            _: &std::sync::atomic::AtomicBool,
        ) -> Result<(), String> {
            out.fill([0.75; 2]);
            Ok(())
        }
    }
    let mut slot = source(100, 2, 1, &[0.0]);
    let PreparedLauncherContent::Audio(c) = &mut slot.content else {
        unreachable!()
    };
    c.length_frames = 10000;
    c.source_offset = 1900;
    c.samples = studio_audio_engine::PreparedSource::Paged {
        reader: 0,
        frames: 12000,
    };
    let p = plan(1, vec![clip(1, 0, &[0.25])])
        .with_launcher_sources(1, vec![slot])
        .unwrap()
        .with_page_readers(vec![Box::new(Constant)], &false.into())
        .unwrap();
    let mut engine = AudioEngine::new(p);
    engine.play(true);
    request(&mut engine, 1, launch(), LaunchQuantization::Immediate);
    assert_eq!(block(&mut engine, 509), vec![0.75; 509]);
    assert!(engine.try_playback_ack().unwrap().result.is_ok());
    assert_eq!(engine.metrics().missing_frames, 0);
}
