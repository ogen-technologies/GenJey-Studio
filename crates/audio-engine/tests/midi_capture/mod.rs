//! The same synth and live ingress as monitoring, with an exclusive recorder
//! observer. All RT calls use the parent allocator's alloc AND free scope.
use super::*;
use studio_audio_engine::{MidiCaptureRt, midi_capture_pair};
use studio_realtime_contracts::{
    LiveEvent, MetronomeProgram, MidiCaptureArmRejection as R, MidiCaptureEndReason as E,
    MidiCaptureId, MidiRecordingSpec,
};
fn spec(safety: &LiveSafety) -> MidiRecordingSpec {
    MidiRecordingSpec::new(
        MidiCaptureId(1),
        ProjectRevision(1),
        live_route(1),
        safety.serial(),
        MetronomeProgram::default(),
    )
    .unwrap()
}
fn block(engine: &mut AudioEngine, capture: &mut MidiCaptureRt, n: usize) -> Vec<f32> {
    let mut l = vec![0.0; n];
    let mut r = vec![0.0; n];
    let clock = engine.preview_block(n as u32).unwrap();
    let mut status = ProcessStatus::InvalidBlock;
    rt_scope(|| {
        status = engine.process_clocked_input_current_with_midi_capture(
            &mut l,
            &mut r,
            None,
            clock,
            Some(capture),
        )
    });
    assert_eq!(status, ProcessStatus::Ok);
    l
}
#[test]
fn recording_is_a_single_fifo_observer_with_exact_consumption_clock_and_independent_monitoring() {
    for kind in 0..3 {
        let (_, mut recorded, mut sender, safety) = live_setup(live_plan(kind, 1, vec![]));
        let (_, mut control, mut other, other_safety) = live_setup(live_plan(kind, 1, vec![]));
        activate_live(&mut recorded, &mut sender, &safety, 1);
        activate_live(&mut control, &mut other, &other_safety, 1);
        let (mut capture, mut reader, stop) = midi_capture_pair(spec(&safety), 8).unwrap();
        let mut start = None;
        rt_scope(|| start = Some(recorded.arm_midi_capture(spec(&safety)).unwrap()));
        control.play(true);
        assert_eq!(start.unwrap().engine_frame, EngineFrame(1));
        assert_eq!(start.unwrap().transport, TransportPosition(0));
        for message in [live_on(1), live_on(2), live_off(1)] {
            push_live(&mut sender, &safety, live_route(1), message);
            push_live(&mut other, &other_safety, live_route(1), message);
        }
        let samples = block(&mut recorded, &mut capture, 137);
        assert_eq!(samples, render_live(&mut control, 137));
        let first = reader.try_block().unwrap();
        assert_eq!(first.stamp().sequence, 1);
        assert_eq!(first.stamp().engine_start, EngineFrame(1));
        assert_eq!(first.stamp().transport_start, TransportPosition(0));
        assert_eq!(first.stamp().frames, 137);
        assert!(matches!(first.events(), [LiveEvent::NoteOn{id:a,..},
            LiveEvent::NoteOn{id:b,..}, LiveEvent::NoteOff{id:c,..}]
            if *a == live_id(1,1) && *b == live_id(1,2) && *c == *a));
        assert!(first.events().iter().all(|e| e.offset() == 0));
        assert_eq!(recorded.metrics().live_packets, 4); // activation + three, one ingress pass
        assert_eq!(
            block(&mut recorded, &mut capture, 257),
            render_live(&mut control, 257)
        );
        assert!(reader.try_block().unwrap().events().is_empty());
        assert!(stop.request_stop(E::UserStop));
        assert_eq!(
            block(&mut recorded, &mut capture, 64),
            render_live(&mut control, 64)
        );
        let t = reader.try_terminal().unwrap();
        assert_eq!(t.engine_end, EngineFrame(395));
        assert_eq!(t.transport_end, TransportPosition(394));
        assert_eq!(t.last_sequence, 2);
        assert_eq!(t.events_captured, 3);
        assert_eq!(t.reason, E::UserStop);
        assert_eq!(safety.active_stream(), 1); // held occurrence 2 remains monitored
        push_live(&mut sender, &safety, live_route(1), live_off(2));
        push_live(&mut other, &other_safety, live_route(1), live_off(2));
        assert_eq!(
            render_live(&mut recorded, 512),
            render_live(&mut control, 512)
        );
    }
}
#[test]
fn arm_refuses_notes_held_before_this_batch_without_transport_mutation() {
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    render_live(&mut engine, 64);
    let position = engine.position();
    rt_scope(|| assert_eq!(engine.arm_midi_capture(spec(&safety)), Err(R::NotesHeld)));
    assert!(!engine.is_playing());
    assert_eq!(engine.position(), position);
    push_live(&mut sender, &safety, live_route(1), live_off(1));
    render_live(&mut engine, 64);
    push_live(&mut sender, &safety, live_route(1), live_on(2));
    // A queued new On is consumed only AFTER successful recording admission.
    rt_scope(|| assert!(engine.arm_midi_capture(spec(&safety)).is_ok()));
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 4).unwrap();
    block(&mut engine, &mut capture, 64);
    assert!(
        matches!(reader.try_block().unwrap().events(), [LiveEvent::NoteOn{id,..}]
        if *id == live_id(1,2))
    );
}
#[test]
fn full_recording_queue_loses_no_partial_batch_and_does_not_cut_live_notes() {
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 2).unwrap();
    rt_scope(|| engine.arm_midi_capture(spec(&safety)).map(|_| ()).unwrap());
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    block(&mut engine, &mut capture, 64);
    block(&mut engine, &mut capture, 64);
    push_live(&mut sender, &safety, live_route(1), live_off(1));
    block(&mut engine, &mut capture, 64);
    let t = reader.try_terminal().unwrap();
    assert_eq!(t.reason, E::QueueFull);
    assert_eq!(t.last_sequence, 2);
    assert_eq!(t.events_captured, 1);
    assert_eq!(t.engine_end, EngineFrame(129));
    assert_eq!(t.transport_end, TransportPosition(128));
    assert_eq!(t.first_missing, Some(EngineFrame(129)));
    assert_eq!(t.lost_frames, Some(64));
    assert_eq!(engine.metrics().live_packets, 3);
    assert_eq!(safety.active_stream(), 1);
    assert_eq!(reader.try_block().unwrap().events().len(), 1);
    assert!(reader.try_block().unwrap().events().is_empty());
    assert!(reader.try_block().is_none());
}
#[test]
fn cut_in_the_admission_pass_does_not_persist_earlier_events_from_the_cancelled_batch() {
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 4).unwrap();
    engine.arm_midi_capture(spec(&safety)).unwrap();
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    push_live(&mut sender, &safety, live_route(1), live_on(1)); // duplicate -> cut whole batch
    block(&mut engine, &mut capture, 64);
    assert!(reader.try_block().is_none());
    assert_eq!(reader.try_terminal().unwrap().events_captured, 0);
}
#[test]
fn compatible_plan_keeps_capture_but_clock_and_device_program_changes_end_it() {
    for mode in 0..3 {
        let (mut controller, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 4).unwrap();
        engine.arm_midi_capture(spec(&safety)).unwrap();
        block(&mut engine, &mut capture, 64);
        let next = if mode == 2 {
            instrument_plan(2, vec![live_instrument(0, 2, 200, vec![], 2)])
        } else {
            live_plan(0, 2, vec![])
        };
        let next = if mode == 1 {
            next.with_metronome_program(MetronomeProgram::new(130000, 4, 4).unwrap())
                .unwrap()
        } else {
            next
        };
        controller.publish(next).unwrap();
        rt_scope(|| engine.process(&mut [], &mut []));
        block(&mut engine, &mut capture, 137);
        if mode == 0 {
            assert!(reader.try_terminal().is_none());
            assert_eq!(reader.try_block().unwrap().stamp().sequence, 1);
            assert_eq!(reader.try_block().unwrap().stamp().sequence, 2);
        } else {
            let t = reader.try_terminal().unwrap();
            assert_eq!(t.reason, E::ProgramChanged);
            assert_eq!(t.last_sequence, 1);
            assert_eq!(t.engine_end, EngineFrame(65));
        }
        assert_eq!(controller.collect_retired(), 1);
    }
}
#[test]
fn empty_and_invalid_clock_paths_service_stop_without_consuming_live() {
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let (mut capture, mut reader, stop) = midi_capture_pair(spec(&safety), 4).unwrap();
    engine.arm_midi_capture(spec(&safety)).unwrap();
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    let empty = engine.preview_block(0).unwrap();
    rt_scope(|| {
        engine.process_clocked_input_current_with_midi_capture(
            &mut [],
            &mut [],
            None,
            empty,
            Some(&mut capture),
        );
    });
    assert_eq!(engine.metrics().live_packets, 1);
    assert!(reader.try_block().is_none());
    stop.request_stop(E::Cancelled);
    rt_scope(|| {
        engine.process_clocked_input_current_with_midi_capture(
            &mut [],
            &mut [],
            None,
            empty,
            Some(&mut capture),
        );
    });
    assert_eq!(reader.try_terminal().unwrap().reason, E::Cancelled);
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 4).unwrap();
    let stale = engine.preview_block(64).unwrap();
    engine.seek(TransportPosition(128));
    let mut l = [1.; 64];
    let mut r = [1.; 64];
    rt_scope(|| {
        assert_eq!(
            engine.process_clocked_input_current_with_midi_capture(
                &mut l,
                &mut r,
                None,
                stale,
                Some(&mut capture)
            ),
            ProcessStatus::InvalidBlock
        )
    });
    assert_eq!(reader.try_terminal().unwrap().reason, E::InvalidInput);
    assert_eq!(engine.metrics().live_packets, 1);
}

#[test]
fn admitted_raw_notes_are_preserved_with_an_explicit_dsp_failure_terminal() {
    struct RejectLive;
    impl RtProcessor for RejectLive {
        fn process(
            &mut self,
            _: &ProcessContext,
            audio: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            audio.left.fill(0.0);
            audio.right.fill(0.0);
            ProcessStatus::Ok
        }
        fn process_sources(
            &mut self,
            _: &ProcessContext,
            audio: &mut AudioBlock<'_>,
            _: &[Event],
            live: &[LiveEvent],
            _: bool,
        ) -> ProcessStatus {
            audio.left.fill(0.0);
            audio.right.fill(0.0);
            if live.is_empty() {
                ProcessStatus::Ok
            } else {
                ProcessStatus::InvalidBlock
            }
        }
    }
    let mut unit = live_instrument(0, 2, 200, vec![], 1);
    unit.processor = Box::new(RejectLive);
    let (_, mut engine, mut sender, safety) = live_setup(instrument_plan(1, vec![unit]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 4).unwrap();
    engine.arm_midi_capture(spec(&safety)).unwrap();
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    assert!(
        block(&mut engine, &mut capture, 64)
            .iter()
            .all(|s| *s == 0.0)
    );
    assert_eq!(reader.try_block().unwrap().events().len(), 1);
    let t = reader.try_terminal().unwrap();
    assert_eq!(t.reason, E::InvalidInput);
    assert_eq!(t.last_sequence, 1);
    assert_eq!(t.engine_end, EngineFrame(65));
    assert_eq!(t.transport_end, TransportPosition(64));
    assert_eq!(t.first_missing, None);
    assert_eq!(t.lost_frames, None);
}

#[test]
fn duration_limit_and_note_limit_preserve_the_last_complete_prefix() {
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    engine.seek(TransportPosition(48000 * 3600 - 64));
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 4).unwrap();
    engine.arm_midi_capture(spec(&safety)).unwrap();
    block(&mut engine, &mut capture, 64);
    block(&mut engine, &mut capture, 64);
    let t = reader.try_terminal().unwrap();
    assert_eq!(t.reason, E::DurationLimit);
    assert_eq!(t.last_sequence, 1);
    assert_eq!(t.transport_end, TransportPosition(48000 * 3600));
    assert_eq!(t.first_missing, Some(EngineFrame(65)));
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let (mut capture, mut reader, _) = midi_capture_pair(spec(&safety), 2).unwrap();
    engine.arm_midi_capture(spec(&safety)).unwrap();
    for batch in 0..128 {
        for i in 0..32 {
            let id = batch * 32 + i + 1;
            push_live(&mut sender, &safety, live_route(1), live_on(id));
            push_live(&mut sender, &safety, live_route(1), live_off(id));
        }
        block(&mut engine, &mut capture, 64);
        assert_eq!(reader.try_block().unwrap().events().len(), 64);
    }
    push_live(&mut sender, &safety, live_route(1), live_on(4097));
    block(&mut engine, &mut capture, 64);
    let t = reader.try_terminal().unwrap();
    assert_eq!(t.reason, E::NoteLimit);
    assert_eq!(t.last_sequence, 128);
    assert_eq!(t.events_captured, 8192);
    assert!(reader.try_block().is_none());
    assert_eq!(safety.active_stream(), 1);
}

#[test]
fn midi_countin_holds_transport_across_partial_blocks_then_wraps_and_timestamps_cc() {
    use studio_realtime_contracts::{CaptureLoop, MidiCaptureOptions, MidiCapturedControl};
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    engine.set_loop(Some((24000, 24100)));
    let spec = spec(&safety)
        .with_options(MidiCaptureOptions {
            loop_range: Some(CaptureLoop {
                start: TransportPosition(24000),
                end: TransportPosition(24100),
            }),
            count_in: 1,
            channel: 3,
            punch: None,
        })
        .unwrap();
    let (mut capture, mut reader, control) = midi_capture_pair(spec, 8).unwrap();
    rt_scope(|| engine.arm_midi_capture(spec).map(|_| ()).unwrap());
    assert_eq!(spec.count_in_frames(), 96000);
    let mut heard = false;
    for _ in 0..23 {
        heard |= block(&mut engine, &mut capture, 4096)
            .iter()
            .any(|v| v.abs() > 0.0001);
        assert_eq!(
            reader.try_block().unwrap().stamp().transport_start,
            TransportPosition(24000)
        );
        assert_eq!(engine.position(), TransportPosition(24000));
    }
    assert!(heard);
    assert_eq!(engine.preview_block(1957).unwrap().held_frames(), 1792);
    block(&mut engine, &mut capture, 1957);
    reader.try_block().unwrap();
    assert_eq!(engine.position(), TransportPosition(24065));
    let cc = MidiCapturedControl {
        channel: 3,
        controller: 64,
        value: 127,
    };
    control.send_cc(cc).unwrap();
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    block(&mut engine, &mut capture, 277);
    let b = reader.try_block().unwrap();
    assert_eq!(b.controls(), &[cc]);
    assert_eq!(b.events().len(), 1);
    assert_eq!(b.stamp().transport_start, TransportPosition(24065));
    assert_eq!(engine.position(), TransportPosition(24042));
    control.request_stop(E::UserStop);
    block(&mut engine, &mut capture, 1);
    assert_eq!(
        reader.try_terminal().unwrap().transport_end,
        TransportPosition(24042)
    );
}

#[test]
fn midi_countin_cancel_and_punch_end_never_modify_live_monitoring() {
    use studio_realtime_contracts::{CaptureLoop, MidiCaptureOptions};
    let (_, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let count = spec(&safety)
        .with_options(MidiCaptureOptions {
            count_in: 1,
            ..Default::default()
        })
        .unwrap();
    let (mut capture, mut reader, control) = midi_capture_pair(count, 8).unwrap();
    engine.arm_midi_capture(count).unwrap();
    block(&mut engine, &mut capture, 137);
    control.request_stop(E::UserStop);
    block(&mut engine, &mut capture, 137);
    assert!(!engine.is_playing());
    assert_eq!(engine.position(), TransportPosition(0));
    assert_eq!(reader.try_terminal().unwrap().reason, E::UserStop);
    let punch = spec(&safety)
        .with_options(MidiCaptureOptions {
            punch: Some(CaptureLoop {
                start: TransportPosition(15),
                end: TransportPosition(65),
            }),
            ..Default::default()
        })
        .unwrap();
    let (mut capture, mut reader, _) = midi_capture_pair(punch, 8).unwrap();
    engine.arm_midi_capture(punch).unwrap();
    block(&mut engine, &mut capture, 137);
    assert!(engine.is_playing());
    assert_eq!(engine.position(), TransportPosition(137));
    assert_eq!(reader.try_terminal().unwrap().last_sequence, 1);
    assert_eq!(safety.active_stream(), 1);
}
