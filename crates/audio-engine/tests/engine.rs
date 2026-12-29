//! These tests execute the same public engine used by the native callback and
//! renderer. The allocator observes Rust allocations AND deallocations on the
//! calling thread; it makes no claim about native backend allocations.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use studio_audio_engine::{
    AudioEngine, PUBLICATION_CAPACITY, PreparedClip, PreparedInstrument, PreparedNote, RenderPlan,
    engine_pair,
};
use studio_dsp::GainProcessor;
use studio_dsp::synth::{SubtractiveSynth, SynthConfig, SynthWaveform};
use studio_realtime_contracts::{
    AudioBlock, EngineEpoch, EngineFrame, Event, MAX_BLOCK_FRAMES, ProcessContext, ProcessStatus,
    ProjectRevision, RtNoteHandle, RtProcessor, TransportPosition,
};

thread_local! {
    static IN_RT: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    static DEALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct ObservedAllocator;

unsafe impl GlobalAlloc for ObservedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCATIONS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: Forward the exact allocation request to the system allocator.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCATIONS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: Forward the exact zeroed request to the system allocator.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCATIONS.with(|n| n.set(n.get() + 1));
                DEALLOCATIONS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: The caller promises ptr/layout identify a live allocation.
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        IN_RT.with(|scope| {
            if scope.get() {
                DEALLOCATIONS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: The caller promises ptr/layout identify the allocation to free.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: ObservedAllocator = ObservedAllocator;

struct RtGuard;
impl Drop for RtGuard {
    fn drop(&mut self) {
        IN_RT.with(|scope| scope.set(false));
    }
}

fn rt_scope(run: impl FnOnce()) {
    ALLOCATIONS.with(|n| n.set(0));
    DEALLOCATIONS.with(|n| n.set(0));
    IN_RT.with(|scope| scope.set(true));
    let guard = RtGuard;
    run();
    drop(guard);
    assert_eq!(
        ALLOCATIONS.with(Cell::get),
        0,
        "Rust allocations in RT scope"
    );
    assert_eq!(
        DEALLOCATIONS.with(Cell::get),
        0,
        "Rust deallocations in RT scope"
    );
}

fn clip(id: u64, start: i64, values: &[f32]) -> PreparedClip {
    PreparedClip {
        id,
        track_id: 1,
        start_frame: start,
        source_offset: 0,
        length_frames: values.len() as u64,
        fade_in_frames: 0,
        fade_out_frames: 0,
        power_in: false,
        power_out: false,
        gain: 1.0,
        pan: 0.0,
        muted: false,
        reverse: false,
        samples: values
            .iter()
            .map(|&sample| [sample, sample])
            .collect::<Vec<_>>()
            .into(),
    }
}

fn plan(revision: u64, clips: Vec<PreparedClip>) -> RenderPlan {
    RenderPlan::new(ProjectRevision(revision), EngineEpoch(1), 48_000, clips).unwrap()
}

fn render(mut engine: AudioEngine, block_size: usize, frames: usize) -> Vec<[f32; 2]> {
    engine.play(true);
    let mut left = vec![0.0; block_size];
    let mut right = vec![0.0; block_size];
    let mut rendered = Vec::with_capacity(frames);
    while rendered.len() < frames {
        let n = block_size.min(frames - rendered.len());
        rt_scope(|| engine.process(&mut left[..n], &mut right[..n]));
        rendered.extend(left[..n].iter().zip(&right[..n]).map(|(&l, &r)| [l, r]));
    }
    rendered
}

fn note(clip: u64, id: u64, start: i64, end: i64, key: u8) -> PreparedNote {
    PreparedNote {
        id: RtNoteHandle { clip, note: id },
        key,
        velocity: 97,
        gain: 0.73,
        start,
        end,
    }
}
fn instrument(track: u64, device: u64, notes: Vec<PreparedNote>) -> PreparedInstrument {
    let config = SynthConfig {
        waveform: SynthWaveform::Sine,
        attack_ms: 0.5,
        decay_ms: 0.5,
        sustain: 1.0,
        release_ms: 20.0,
        cutoff_hz: 20_000.0,
        gain: 0.2,
    };
    let end_frame = notes.iter().map(|n| n.end).max().unwrap_or(0) + 960;
    PreparedInstrument {
        track_id: track,
        device_id: device,
        program_key: studio_audio_engine::ProgramKey::synth([1; 8]),
        gain: 1.0,
        pan: 0.0,
        muted: false,
        notes,
        processor: Box::new(SubtractiveSynth::prepare(48_000, config).unwrap()),
        end_frame,
    }
}
fn instrument_plan(revision: u64, instruments: Vec<PreparedInstrument>) -> RenderPlan {
    RenderPlan::with_instruments(
        ProjectRevision(revision),
        EngineEpoch(1),
        48_000,
        vec![],
        instruments,
    )
    .unwrap()
}
fn synth_engine() -> AudioEngine {
    let first = instrument(
        2,
        200,
        vec![
            note(20, 1, 137, 1103, 60),
            note(20, 2, 501, 1900, 60),
            note(21, 3, 1103, 2500, 67),
        ],
    );
    let mut second = instrument(
        3,
        300,
        vec![note(30, 1, 44, 899, 48), note(30, 2, 899, 2200, 55)],
    );
    second.pan = 0.4;
    let mut engine = AudioEngine::new(
        RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48_000,
            vec![clip(10, 7, &[0.1; 500])],
            vec![second, first],
        )
        .unwrap(),
    );
    engine.set_loop(Some((233, 1751)));
    engine
}

#[test]
fn real_synth_and_audio_mix_are_identical_for_variable_blocks_and_loops() {
    let expected = render(synth_engine(), 1, 9000);
    assert!(expected.iter().any(|sample| sample[0].abs() > 0.1));
    for block in [7, 64, 128, 256, 513, MAX_BLOCK_FRAMES] {
        assert_eq!(
            render(synth_engine(), block, 9000),
            expected,
            "block {block}"
        );
    }
}

#[test]
fn seek_chases_notes_pause_freezes_and_stop_seek_clears_tails_without_heap() {
    let make = || {
        AudioEngine::new(instrument_plan(
            1,
            vec![instrument(1, 10, vec![note(10, 1, 100, 4000, 69)])],
        ))
    };
    let mut first = make();
    let mut second = make();
    first.play(true);
    second.play(true);
    let mut left = [0.0; 512];
    let mut right = [0.0; 512];
    let mut expected = [0.0; 512];
    let mut expected_right = [0.0; 512];
    rt_scope(|| first.process(&mut left, &mut right));
    rt_scope(|| second.process(&mut expected, &mut expected_right));
    first.play(false);
    rt_scope(|| first.process(&mut left, &mut right));
    assert_eq!(left, [0.0; 512]);
    assert_eq!(first.position(), TransportPosition(512));
    first.play(true);
    rt_scope(|| first.process(&mut left, &mut right));
    rt_scope(|| second.process(&mut expected, &mut expected_right));
    assert_eq!(left, expected);
    rt_scope(|| {
        first.seek(TransportPosition(700));
        second.seek(TransportPosition(700));
    });
    rt_scope(|| first.process(&mut left, &mut right));
    rt_scope(|| second.process(&mut expected, &mut expected_right));
    assert_eq!(left, expected);
    assert!(left.iter().any(|s| s.abs() > 0.05));
    rt_scope(|| {
        first.play(false);
        first.seek(TransportPosition(0));
        first.play(true);
        first.process(&mut left[..64], &mut right[..64]);
    });
    assert_eq!(left[..64], [0.0; 64]);
    rt_scope(|| {
        first.seek(TransportPosition(-64));
        first.process(&mut left[..64], &mut right[..64]);
    });
    assert_eq!(left[..64], [0.0; 64]);
}

#[test]
fn compatible_publication_preserves_phase_length_edits_and_release_tails() {
    for end in [200, 4000] {
        let make = || instrument_plan(1, vec![instrument(1, 10, vec![note(10, 1, 0, end, 69)])]);
        let (mut control, mut engine) = engine_pair(make());
        let mut expected = AudioEngine::new(make());
        engine.play(true);
        expected.play(true);
        let mut left = [0.0; 512];
        let mut right = [0.0; 512];
        let mut reference = [0.0; 512];
        let mut reference_right = [0.0; 512];
        rt_scope(|| engine.process(&mut left, &mut right));
        rt_scope(|| expected.process(&mut reference, &mut reference_right));
        assert_eq!(left, reference);
        let notes = if end == 200 {
            vec![]
        } else {
            vec![note(10, 1, 0, 6000, 69), note(10, 2, 7000, 8000, 72)]
        };
        control
            .publish(instrument_plan(2, vec![instrument(1, 10, notes)]))
            .unwrap();
        rt_scope(|| engine.process(&mut left, &mut right));
        rt_scope(|| expected.process(&mut reference, &mut reference_right));
        assert_eq!(left, reference, "note end {end}");
        assert_eq!(control.collect_retired(), 1);
    }
}

#[test]
fn maximal_program_key_preserves_state_and_detects_last_word_without_rt_heap_work() {
    use studio_audio_engine::ProgramKey;
    assert!(ProgramKey::new(vec![]).is_err());
    assert!(ProgramKey::new(vec![1; ProgramKey::MAX_WORDS + 1]).is_err());
    let make = |revision, last| {
        let mut unit = instrument(1, 10, vec![note(10, 1, 0, 6000, 69)]);
        let mut words = vec![1; ProgramKey::MAX_WORDS];
        words[ProgramKey::MAX_WORDS - 1] = last;
        unit.program_key = ProgramKey::new(words).unwrap();
        instrument_plan(revision, vec![unit])
    };
    let (mut control, mut live) = engine_pair(make(1, 1));
    let mut reference = AudioEngine::new(make(1, 1));
    live.play(true);
    reference.play(true);
    let mut left = [0.0; 137];
    let mut right = [0.0; 137];
    let mut expected = [0.0; 137];
    let mut expected_right = [0.0; 137];
    rt_scope(|| live.process(&mut left, &mut right));
    rt_scope(|| reference.process(&mut expected, &mut expected_right));
    control.publish(make(2, 1)).unwrap();
    rt_scope(|| live.process(&mut left, &mut right));
    rt_scope(|| reference.process(&mut expected, &mut expected_right));
    assert_eq!(left, expected);
    assert_eq!(control.collect_retired(), 1);
    let mut restarted = AudioEngine::new(make(3, 2));
    restarted.seek(TransportPosition(274));
    restarted.play(true);
    control.publish(make(3, 2)).unwrap();
    rt_scope(|| live.process(&mut left, &mut right));
    rt_scope(|| restarted.process(&mut expected, &mut expected_right));
    assert_eq!(left, expected);
    assert_eq!(right, expected_right);
    assert_eq!(control.collect_retired(), 1);
    assert_eq!(live.revision(), ProjectRevision(3));
}

#[test]
fn transport_boundary_keeps_its_revision_when_another_publication_arrives_before_render() {
    let (mut control, mut engine) = engine_pair(instrument_plan(
        1,
        vec![instrument(1, 10, vec![note(10, 1, 0, 1000, 69)])],
    ));
    control
        .publish(instrument_plan(
            2,
            vec![instrument(1, 10, vec![note(10, 1, 0, 1000, 69)])],
        ))
        .unwrap();
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.revision(), ProjectRevision(2));
    engine.play(true); // Transport was validated against revision2 at this boundary.
    control
        .publish(instrument_plan(
            3,
            vec![instrument(1, 10, vec![note(10, 1, 0, 1000, 72)])],
        ))
        .unwrap();
    let mut left = [0.0; 137];
    let mut right = [0.0; 137];
    rt_scope(|| engine.process_current(&mut left, &mut right));
    assert_eq!(engine.revision(), ProjectRevision(2));
    assert_eq!(engine.position(), TransportPosition(137));
    assert_eq!(engine.engine_frame().0, 137);
    assert_eq!(control.collect_retired(), 1);
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.revision(), ProjectRevision(3));
    assert_eq!(engine.position(), TransportPosition(137));
    assert_eq!(engine.engine_frame().0, 137);
    assert_eq!(control.collect_retired(), 1);
}

#[test]
fn note_gain_edit_retriggers_removed_note_releases_and_program_edit_restarts() {
    let original = note(10, 1, 0, 4000, 69);
    let (mut control, mut engine) =
        engine_pair(instrument_plan(1, vec![instrument(1, 10, vec![original])]));
    engine.play(true);
    let mut left = [0.0; 512];
    let mut right = [0.0; 512];
    rt_scope(|| engine.process(&mut left, &mut right));
    let changed = PreparedNote {
        gain: 1.37,
        ..original
    };
    control
        .publish(instrument_plan(2, vec![instrument(1, 10, vec![changed])]))
        .unwrap();
    let mut fresh = AudioEngine::new(instrument_plan(2, vec![instrument(1, 10, vec![changed])]));
    fresh.seek(TransportPosition(512));
    fresh.play(true);
    let mut reference = [0.0; 512];
    let mut reference_right = [0.0; 512];
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| fresh.process(&mut reference, &mut reference_right));
    assert_eq!(left, reference);
    control.collect_retired();
    let mut reconfigured = instrument(1, 10, vec![changed]);
    reconfigured.program_key = studio_audio_engine::ProgramKey::synth([2, 1, 1, 1, 1, 1, 1, 1]);
    control
        .publish(instrument_plan(3, vec![reconfigured]))
        .unwrap();
    fresh.seek(TransportPosition(1024));
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| fresh.process(&mut reference, &mut reference_right));
    assert_eq!(left, reference);
    control.collect_retired();
    let mut removed = instrument(1, 10, vec![]);
    removed.program_key = studio_audio_engine::ProgramKey::synth([2, 1, 1, 1, 1, 1, 1, 1]);
    control.publish(instrument_plan(4, vec![removed])).unwrap();
    rt_scope(|| engine.process(&mut left, &mut right));
    assert!(left.iter().any(|s| s.abs() > 0.01));
    rt_scope(|| engine.process(&mut left, &mut right));
    assert!(left[448..].iter().all(|s| *s == 0.0));
    assert_eq!(engine.metrics().invalid_blocks, 0);
    control.collect_retired();
}

#[test]
fn instrument_publications_stale_saturated_and_shutdown_do_not_drop_in_rt() {
    let make = |rev| instrument_plan(rev, vec![instrument(1, 10, vec![note(10, 1, 0, 5000, 60)])]);
    let (mut control, mut engine) = engine_pair(make(0));
    let mut expected = AudioEngine::new(make(0));
    engine.play(true);
    expected.play(true);
    let mut left = [0.0; 256];
    let mut right = [0.0; 256];
    let mut reference = [0.0; 256];
    let mut reference_right = [0.0; 256];
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| expected.process(&mut reference, &mut reference_right));
    for rev in [3, 2, 4, 5, 6, 7, 8, 9] {
        control.publish(make(rev)).unwrap();
    }
    let deferred = control.publish(make(10)).unwrap_err();
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| expected.process(&mut reference, &mut reference_right));
    assert_eq!(left, reference);
    assert_eq!(engine.revision(), ProjectRevision(9));
    assert_eq!(engine.metrics().rejected_plans, 1);
    let deferred = control.publish(deferred).unwrap_err();
    assert_eq!(control.collect_retired(), PUBLICATION_CAPACITY);
    control.publish(deferred).unwrap();
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| expected.process(&mut reference, &mut reference_right));
    assert_eq!(left, reference);
    control.collect_retired();
    control.publish(make(11)).unwrap();
    drop(engine);
    drop(control);
}

#[test]
fn instrument_admission_rejects_polyphony_density_bad_gain_and_identity() {
    let attempt = |instruments| {
        RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48_000,
            vec![],
            instruments,
        )
    };
    let chord: Vec<_> = (1..=17).map(|id| note(10, id, 0, 100, 60)).collect();
    assert!(attempt(vec![instrument(1, 10, chord)]).is_err());
    let dense: Vec<_> = (0..240)
        .map(|i| note(10, i + 1, i as i64 * 2, i as i64 * 2 + 1, 60))
        .collect();
    let mut engine = AudioEngine::new(attempt(vec![instrument(1, 10, dense.clone())]).unwrap());
    engine.play(true);
    let mut left = [0.0; 4096];
    let mut right = [0.0; 4096];
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(engine.metrics().invalid_blocks, 0);
    let mut too_dense = dense;
    too_dense.push(note(10, 241, 480, 481, 60));
    assert!(attempt(vec![instrument(1, 10, too_dense)]).is_err());
    for gain in [f32::NAN, -0.1, 4.01] {
        assert!(
            attempt(vec![instrument(
                1,
                10,
                vec![PreparedNote {
                    gain,
                    ..note(10, 1, 0, 100, 60)
                }]
            )])
            .is_err()
        );
    }
    assert!(
        attempt(vec![instrument(
            1,
            10,
            vec![note(10, 1, 0, 100, 60), note(10, 1, 100, 200, 60)]
        )])
        .is_err()
    );
    assert!(attempt(vec![instrument(1, 10, vec![]), instrument(2, 10, vec![])]).is_err());
    assert!(attempt(vec![instrument(1, 10, vec![]), instrument(1, 20, vec![])]).is_err());
    let huge: Vec<_> = (0..4097)
        .map(|i| note(10, i + 1, i as i64 * 5000, i as i64 * 5000 + 10, 60))
        .collect();
    assert!(attempt(vec![instrument(1, 10, huge)]).is_err());
}

#[test]
fn note_boundaries_off_before_on_and_same_keys_keep_distinct_identities() {
    let notes = vec![
        note(10, 1, 137, 700, 60),
        note(10, 2, 500, 1500, 60),
        note(10, 3, 700, 2000, 67),
    ];
    let actual = render(
        AudioEngine::new(instrument_plan(1, vec![instrument(1, 10, notes.clone())])),
        256,
        3000,
    );
    // Three independent processors form a signal reference for the scheduled
    // sum: shared filter is per voice, identity and event boundaries must agree.
    let singles: Vec<_> = notes
        .into_iter()
        .map(|n| {
            render(
                AudioEngine::new(instrument_plan(1, vec![instrument(1, 10, vec![n])])),
                127,
                3000,
            )
        })
        .collect();
    for frame in 0..3000 {
        let expected = singles.iter().map(|s| s[frame][0]).sum::<f32>();
        assert!(
            (actual[frame][0] - expected).abs() < 1.0e-7,
            "frame {frame}"
        );
    }
    assert!(actual[..137].iter().all(|s| s[0] == 0.0));
    assert!(actual[2960..].iter().all(|s| s[0] == 0.0));
}

#[test]
fn full_512_event_budget_reconciles_before_dense_schedule_without_heap() {
    let chord: Vec<_> = (1..=16)
        .map(|id| note(10, id, 0, 10_001, 60 + (id % 12) as u8))
        .collect();
    let (mut controller, mut engine) =
        engine_pair(instrument_plan(1, vec![instrument(1, 10, chord.clone())]));
    engine.play(true);
    let mut left = [0.0; 4096];
    let mut right = [0.0; 4096];
    rt_scope(|| {
        engine.seek(TransportPosition(9999));
        engine.process(&mut left[..1], &mut right[..1]);
    });
    assert_eq!(engine.position(), TransportPosition(10_000));
    let mut changed: Vec<_> = chord
        .into_iter()
        .map(|n| PreparedNote { gain: 1.3, ..n })
        .collect();
    changed.extend(
        (0..232).map(|i| note(11, i + 1, 10_002 + i as i64 * 2, 10_003 + i as i64 * 2, 67)),
    );
    // At frame10000: 16 old offs+16 new ons. In the block:16 chord offs
    // +232 one-frame note pairs. Exactly512 submitted events, none discarded.
    controller
        .publish(instrument_plan(2, vec![instrument(1, 10, changed)]))
        .unwrap();
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert!(left.iter().any(|s| s.abs() > 0.01));
    assert_eq!(controller.collect_retired(), 1);
}

#[test]
fn last_note_chase_in_large_pattern_and_one_frame_loop_are_bounded() {
    let notes: Vec<_> = (0..4096)
        .map(|i| note(10, i + 1, i as i64 * 5000, i as i64 * 5000 + 2000, 69))
        .collect();
    let last = *notes.last().unwrap();
    let position = TransportPosition(last.start + 777);
    let mut engine = AudioEngine::new(instrument_plan(1, vec![instrument(1, 10, notes)]));
    let mut reference = AudioEngine::new(instrument_plan(1, vec![instrument(1, 10, vec![last])]));
    engine.play(true);
    reference.play(true);
    let mut left = [0.0; 4096];
    let mut right = [0.0; 4096];
    let mut expected = [0.0; 4096];
    let mut expected_right = [0.0; 4096];
    rt_scope(|| {
        engine.seek(position);
        reference.seek(position);
        engine.process(&mut left[..512], &mut right[..512]);
        reference.process(&mut expected[..512], &mut expected_right[..512]);
    });
    assert_eq!(left[..512], expected[..512]);
    rt_scope(|| {
        engine.set_loop(Some((last.start + 888, last.start + 889)));
        engine.seek(TransportPosition(last.start + 888));
        engine.process(&mut left, &mut right);
    });
    // Repeated chase exceeds the per-hardware-block budget: reject the
    // sequence before rendering, with the explicit overflow diagnostic.
    assert_eq!(left, [0.0; 4096]);
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().sequence_overflows, 1);
}

#[test]
fn track_mute_and_gain_publications_preserve_unheard_voice_phase() {
    let make = |revision, muted, gain| {
        let mut unit = instrument(1, 10, vec![note(10, 1, 0, 5000, 69)]);
        unit.muted = muted;
        unit.gain = gain;
        instrument_plan(revision, vec![unit])
    };
    let (mut controller, mut engine) = engine_pair(make(1, false, 1.0));
    let mut reference = AudioEngine::new(make(1, false, 1.0));
    engine.play(true);
    reference.play(true);
    let mut left = [0.0; 512];
    let mut right = [0.0; 512];
    let mut expected = [0.0; 512];
    let mut expected_right = [0.0; 512];
    rt_scope(|| {
        engine.process(&mut left, &mut right);
        reference.process(&mut expected, &mut expected_right);
    });
    controller.publish(make(2, true, 1.0)).unwrap();
    rt_scope(|| {
        engine.process(&mut left, &mut right);
        reference.process(&mut expected, &mut expected_right);
    });
    assert_eq!(left, [0.0; 512]);
    controller.collect_retired();
    controller.publish(make(3, false, 0.5)).unwrap();
    rt_scope(|| {
        engine.process(&mut left, &mut right);
        reference.process(&mut expected, &mut expected_right);
    });
    for i in 0..512 {
        assert_eq!(left[i], expected[i] * 0.5);
    }
    assert_eq!(controller.collect_retired(), 1);
}

#[test]
fn real_synth_error_reset_paths_have_no_heap_operations() {
    let mut synth = SubtractiveSynth::prepare(48_000, SynthConfig::default()).unwrap();
    let context = ProcessContext {
        engine_frame: EngineFrame(0),
        transport: TransportPosition(0),
        sample_rate: 48_000,
    };
    let on = Event::NoteOn {
        offset: 0,
        id: RtNoteHandle { clip: 1, note: 1 },
        key: 69,
        velocity: 127,
        gain: 1.0,
    };
    let bad_gain = Event::NoteOn {
        offset: 0,
        id: RtNoteHandle { clip: 1, note: 1 },
        key: 69,
        velocity: 127,
        gain: f32::NAN,
    };
    let mut left = [0.0; MAX_BLOCK_FRAMES + 1];
    let mut right = [0.0; MAX_BLOCK_FRAMES + 1];
    let mut status = ProcessStatus::Ok;
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut left[..64],
                right: &mut right[..64],
            },
            &[on],
        )
    });
    assert_eq!(status, ProcessStatus::Ok);
    assert!(left[..64].iter().any(|s| *s != 0.0));
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut left[..64],
                right: &mut right[..64],
            },
            &[bad_gain],
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
    assert_eq!(left[..64], [0.0; 64]);
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut left[..64],
                right: &mut right[..64],
            },
            &[],
        )
    });
    assert_eq!(status, ProcessStatus::Ok);
    assert_eq!(left[..64], [0.0; 64]);
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right,
            },
            &[],
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
    assert_eq!(left[..MAX_BLOCK_FRAMES], [0.0; MAX_BLOCK_FRAMES]);
    assert_eq!(left[MAX_BLOCK_FRAMES], 0.0);
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut left[..1],
                right: &mut right[..2],
            },
            &[],
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
    let excess = [Event::NoteOff {
        offset: 0,
        id: RtNoteHandle { clip: 1, note: 1 },
    }; 513];
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut left[..64],
                right: &mut right[..64],
            },
            &excess,
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
    let wrong_rate = ProcessContext {
        sample_rate: 44_100,
        ..context
    };
    rt_scope(|| {
        status = synth.process(
            &wrong_rate,
            &mut AudioBlock {
                left: &mut left[..64],
                right: &mut right[..64],
            },
            &[on],
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
}

fn assert_bounded_silence(samples: &[f32], sentinel: f32) {
    let prefix = samples.len().min(MAX_BLOCK_FRAMES);
    assert!(samples[..prefix].iter().all(|sample| *sample == 0.0));
    assert!(samples[prefix..].iter().all(|sample| *sample == sentinel));
}

#[test]
fn huge_invalid_dsp_slices_silence_only_bounded_prefixes_without_heap() {
    const HUGE: usize = 1_000_000;
    let context = ProcessContext {
        engine_frame: EngineFrame(0),
        transport: TransportPosition(0),
        sample_rate: 48_000,
    };
    let processors: [Box<dyn RtProcessor>; 2] = [
        Box::new(SubtractiveSynth::prepare(48_000, SynthConfig::default()).unwrap()),
        Box::new(GainProcessor::new(0.5).unwrap()),
    ];
    let mut left = vec![3.0; HUGE];
    let mut right = vec![7.0; HUGE];
    for mut processor in processors {
        for (left_count, right_count) in
            [(HUGE, HUGE), (HUGE, 17), (13, HUGE), (0, HUGE), (HUGE, 0)]
        {
            left.fill(3.0);
            right.fill(7.0);
            let mut status = ProcessStatus::Ok;
            rt_scope(|| {
                status = processor.process(
                    &context,
                    &mut AudioBlock {
                        left: &mut left[..left_count],
                        right: &mut right[..right_count],
                    },
                    &[],
                )
            });
            assert_eq!(status, ProcessStatus::InvalidBlock);
            assert_bounded_silence(&left[..left_count], 3.0);
            assert_bounded_silence(&right[..right_count], 7.0);
            assert!(left[left_count..].iter().all(|s| *s == 3.0));
            assert!(right[right_count..].iter().all(|s| *s == 7.0));
        }
        let mut status = ProcessStatus::InvalidBlock;
        rt_scope(|| {
            status = processor.process(
                &context,
                &mut AudioBlock {
                    left: &mut [],
                    right: &mut [],
                },
                &[],
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
    }
}

#[test]
fn huge_invalid_engine_slices_reset_voices_and_preserve_clocks_without_heap() {
    const HUGE: usize = 1_000_000;
    let make = || {
        AudioEngine::new(instrument_plan(
            1,
            vec![instrument(1, 10, vec![note(10, 1, 0, 10_000, 69)])],
        ))
    };
    let mut engine = make();
    let mut expected = make();
    engine.play(true);
    expected.play(true);
    let mut signal = [0.0; 256];
    let mut signal_right = [0.0; 256];
    let mut reference = [0.0; 256];
    let mut reference_right = [0.0; 256];
    rt_scope(|| {
        engine.process(&mut signal, &mut signal_right);
        expected.process(&mut reference, &mut reference_right);
    });
    assert_eq!(signal, reference);
    assert!(signal.iter().any(|s| *s != 0.0));
    let position = engine.position();
    let frame = engine.engine_frame();
    let mut left = vec![3.0; HUGE];
    let mut right = vec![7.0; HUGE];
    for (left_count, right_count) in [(HUGE, HUGE), (HUGE, 17), (13, HUGE), (0, HUGE), (HUGE, 0)] {
        left.fill(3.0);
        right.fill(7.0);
        rt_scope(|| engine.process(&mut left[..left_count], &mut right[..right_count]));
        assert_bounded_silence(&left[..left_count], 3.0);
        assert_bounded_silence(&right[..right_count], 7.0);
        assert!(left[left_count..].iter().all(|s| *s == 3.0));
        assert!(right[right_count..].iter().all(|s| *s == 7.0));
        assert_eq!(engine.position(), position);
        assert_eq!(engine.engine_frame(), frame);
    }
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.metrics().invalid_blocks, 5);
    assert_eq!(engine.position(), position);
    assert_eq!(engine.engine_frame(), frame);
    rt_scope(|| {
        expected.seek(position);
        engine.process(&mut signal, &mut signal_right);
        expected.process(&mut reference, &mut reference_right);
    });
    assert_eq!(signal, reference);
}

#[test]
fn invalid_synth_events_and_context_reset_after_bounded_validation() {
    let mut synth = SubtractiveSynth::prepare(48_000, SynthConfig::default()).unwrap();
    let context = ProcessContext {
        engine_frame: EngineFrame(0),
        transport: TransportPosition(0),
        sample_rate: 48_000,
    };
    let on = Event::NoteOn {
        offset: 0,
        id: RtNoteHandle { clip: 1, note: 1 },
        key: 69,
        velocity: 127,
        gain: 1.0,
    };
    let excess = vec![on; 1_000_000];
    let invalids = [
        vec![Event::NoteOn {
            offset: 64,
            id: RtNoteHandle { clip: 1, note: 1 },
            key: 69,
            velocity: 127,
            gain: 1.0,
        }],
        vec![Event::NoteOn {
            offset: 0,
            id: RtNoteHandle { clip: 1, note: 1 },
            key: 69,
            velocity: 127,
            gain: f32::NAN,
        }],
    ];
    let mut left = [0.0; 64];
    let mut right = [0.0; 64];
    let mut status = ProcessStatus::Ok;
    for events in [
        excess.as_slice(),
        invalids[0].as_slice(),
        invalids[1].as_slice(),
    ] {
        rt_scope(|| {
            status = synth.process(
                &context,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right,
                },
                &[on],
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
        assert!(left.iter().any(|s| *s != 0.0));
        rt_scope(|| {
            status = synth.process(
                &context,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right,
                },
                events,
            )
        });
        assert_eq!(status, ProcessStatus::InvalidBlock);
        assert_eq!(left, [0.0; 64]);
        rt_scope(|| {
            status = synth.process(
                &context,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right,
                },
                &[],
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
        assert_eq!(left, [0.0; 64]);
    }
    let wrong = ProcessContext {
        sample_rate: 0,
        ..context
    };
    rt_scope(|| {
        status = synth.process(
            &wrong,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right,
            },
            &[],
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
    assert_eq!(left, [0.0; 64]);
    rt_scope(|| {
        status = synth.process(
            &context,
            &mut AudioBlock {
                left: &mut [],
                right: &mut [],
            },
            &[on],
        )
    });
    assert_eq!(status, ProcessStatus::InvalidBlock);
}

#[test]
fn gain_fades_source_offset_reverse_mute_and_half_open_range() {
    let mut source = clip(1, 3, &[0.9, 0.8, 0.1, 0.2, 0.3, 0.4, 0.7]);
    source.source_offset = 2;
    source.length_frames = 4;
    source.reverse = true;
    source.gain = 2.0;
    source.fade_in_frames = 2;
    source.fade_out_frames = 2;
    let mut muted = clip(2, 0, &[1.0; 10]);
    muted.muted = true;
    let output = render(AudioEngine::new(plan(1, vec![source, muted])), 7, 10);
    let expected = [0.0, 0.0, 0.0, 0.0, 0.3, 0.2, 0.0, 0.0, 0.0, 0.0];
    for (actual, expected) in output.iter().zip(expected) {
        assert!((actual[0] - expected).abs() < 0.000_001);
        assert_eq!(actual[0], actual[1]);
    }
}

#[test]
fn loop_seek_preroll_and_pause_are_sample_exact() {
    let mut engine = AudioEngine::new(plan(1, vec![clip(1, 0, &[0.1, 0.2, 0.3, 0.4])]));
    let mut left = [0.0; 9];
    let mut right = [0.0; 9];
    engine.seek(TransportPosition(-2));
    engine.set_loop(Some((1, 4)));
    engine.play(true);
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(left, [0.0, 0.0, 0.1, 0.2, 0.3, 0.4, 0.2, 0.3, 0.4]);
    assert_eq!(engine.position(), TransportPosition(1));
    engine.play(false);
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(left, [0.0; 9]);
    assert_eq!(engine.position(), TransportPosition(1));
    assert_eq!(engine.engine_frame().0, 18);
    engine.play(true);
    engine.seek(TransportPosition(9));
    rt_scope(|| engine.process(&mut left[..2], &mut right[..2]));
    assert_eq!(left[..2], [0.4, 0.2]);
    assert_eq!(engine.position(), TransportPosition(2));
    engine.set_loop(Some((2, 2))); // Invalid range must not spin or panic.
    engine.seek(TransportPosition(i64::MAX));
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(left, [0.0; 9]);
}

#[test]
fn one_frame_loop_has_bounded_segmentation_and_no_heap_activity() {
    let mut engine = AudioEngine::new(plan(1, vec![clip(1, 0, &[0.25])]));
    engine.play(true);
    engine.set_loop(Some((0, 1)));
    let mut left = [0.0; MAX_BLOCK_FRAMES];
    let mut right = [0.0; MAX_BLOCK_FRAMES];
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(left, [0.25; MAX_BLOCK_FRAMES]);
    assert_eq!(engine.metrics().rendered_clips, MAX_BLOCK_FRAMES as u64);
}

fn complex_engine() -> AudioEngine {
    let sine: Vec<_> = (0..1024).map(|n| (n as f32 * 0.123).sin() * 0.1).collect();
    let mut first = clip(1, 1, &sine);
    first.fade_in_frames = 9;
    first.fade_out_frames = 17;
    first.pan = -0.3;
    let mut second = clip(2, 137, &sine);
    second.source_offset = 19;
    second.length_frames = 500;
    second.reverse = true;
    second.gain = 0.4;
    second.pan = 0.7;
    let mut third = clip(3, 1, &sine);
    third.gain = 0.0001;
    let mut engine = AudioEngine::new(plan(1, vec![second, third, first]));
    engine.set_loop(Some((43, 703)));
    engine
}

#[test]
fn identical_samples_for_different_blocks_and_loop_subdivisions() {
    let expected = render(complex_engine(), 1, 10_000);
    for block in [7, 64, 128, 256, 513, MAX_BLOCK_FRAMES] {
        assert_eq!(
            render(complex_engine(), block, 10_000),
            expected,
            "block {block}"
        );
    }
}

#[test]
fn reject_bad_blocks_with_silence_without_changing_transport() {
    let mut engine = AudioEngine::new(plan(1, vec![clip(1, 0, &[0.5; 32])]));
    engine.play(true);
    let mut left = [1.0; MAX_BLOCK_FRAMES + 1];
    let mut right = [1.0; MAX_BLOCK_FRAMES + 1];
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| engine.process(&mut left[..1], &mut right[..2]));
    assert_eq!(engine.metrics().invalid_blocks, 2);
    assert_eq!(engine.position(), TransportPosition(0));
    assert_eq!(left[..MAX_BLOCK_FRAMES], [0.0; MAX_BLOCK_FRAMES]);
    assert_eq!(left[MAX_BLOCK_FRAMES], 1.0);
}

#[test]
fn publications_adopt_newest_and_return_stale_epoch_and_rate_outside_rt() {
    let (mut controller, mut engine) = engine_pair(plan(1, vec![clip(1, 0, &[0.1])]));
    controller
        .publish(plan(3, vec![clip(1, 0, &[0.3])]))
        .unwrap();
    controller
        .publish(plan(2, vec![clip(1, 0, &[0.2])]))
        .unwrap();
    controller
        .publish(
            RenderPlan::new(
                ProjectRevision(4),
                EngineEpoch(2),
                48_000,
                vec![clip(1, 0, &[0.4])],
            )
            .unwrap(),
        )
        .unwrap();
    controller
        .publish(
            RenderPlan::new(
                ProjectRevision(5),
                EngineEpoch(1),
                44_100,
                vec![clip(1, 0, &[0.5])],
            )
            .unwrap(),
        )
        .unwrap();
    engine.play(true);
    let mut left = [0.0];
    let mut right = [0.0];
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(engine.revision(), ProjectRevision(3));
    assert_eq!(left, [0.3]);
    assert_eq!(engine.metrics().adopted_plans, 1);
    assert_eq!(engine.metrics().rejected_plans, 3);
    assert_eq!(controller.pending_publications(), 4);
    assert_eq!(controller.collect_retired(), 4);
    assert_eq!(controller.pending_publications(), 0);
}

#[test]
fn return_credits_prevent_overflow_and_preserve_rejected_edit() {
    let (mut controller, mut engine) = engine_pair(plan(0, vec![clip(1, 0, &[0.1])]));
    for revision in 1..=PUBLICATION_CAPACITY as u64 {
        controller
            .publish(plan(revision, vec![clip(1, 0, &[0.2])]))
            .unwrap();
    }
    let unpublished = controller
        .publish(plan(9, vec![clip(1, 0, &[0.9])]))
        .unwrap_err();
    assert_eq!(unpublished.revision(), ProjectRevision(9));
    let mut left = [0.0];
    let mut right = [0.0];
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(engine.revision(), ProjectRevision(8));
    // Retired queue is full: producer may not consume another credit until
    // destruction has been performed by the control owner.
    let unpublished = controller.publish(unpublished).unwrap_err();
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(controller.collect_retired(), PUBLICATION_CAPACITY);
    controller.publish(unpublished).unwrap();
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(engine.revision(), ProjectRevision(9));
    assert_eq!(controller.collect_retired(), 1);
}

#[test]
fn shutdown_with_unconsumed_messages_and_either_endpoint_drop_order() {
    // Both queue Arc endpoints and every outstanding plan are destroyed outside
    // the callback. Abandoning the controller does not make process free heap.
    let (mut controller, mut engine) = engine_pair(plan(0, vec![clip(1, 0, &[0.1])]));
    for revision in 1..=8 {
        controller
            .publish(plan(revision, vec![clip(1, 0, &[0.2])]))
            .unwrap();
    }
    drop(controller);
    let mut left = [0.0];
    let mut right = [0.0];
    rt_scope(|| engine.process(&mut left, &mut right));
    rt_scope(|| engine.process(&mut left, &mut right));
    drop(engine);
    let (mut controller, engine) = engine_pair(plan(0, vec![clip(1, 0, &[0.1])]));
    controller
        .publish(plan(1, vec![clip(1, 0, &[0.2])]))
        .unwrap();
    drop(engine);
    assert!(controller.publish(plan(2, vec![])).is_err());
    drop(controller);
}

#[test]
fn interval_index_skips_inactive_project_and_stably_orders_overlap() {
    let mut clips: Vec<_> = (0..2000)
        .map(|n| clip(n, (n * 100) as i64, &[0.1]))
        .collect();
    clips.reverse();
    let mut engine = AudioEngine::new(plan(1, clips));
    engine.play(true);
    engine.seek(TransportPosition(199_900));
    let mut left = [0.0];
    let mut right = [0.0];
    rt_scope(|| engine.process(&mut left, &mut right));
    assert_eq!(left, [0.1]);
    assert_eq!(engine.metrics().rendered_clips, 1);
    assert!(engine.metrics().interval_nodes_visited < 25);
}

#[test]
fn validation_rejects_unsafe_ranges_numbers_and_resource_limits() {
    for kind in 0..8 {
        let mut invalid = clip(1, 0, &[0.1]);
        match kind {
            0 => invalid.source_offset = u64::MAX,
            1 => invalid.length_frames = u64::MAX,
            2 => invalid.fade_in_frames = 2,
            3 => invalid.gain = f32::NAN,
            4 => invalid.pan = 2.0,
            5 => {
                if let studio_audio_engine::PreparedSource::Resident(buf) = &mut invalid.samples {
                    std::sync::Arc::make_mut(buf)[0][1] = f32::INFINITY
                }
            }
            6 => invalid.start_frame = -1,
            _ => invalid.start_frame = 48_000 * 3_600,
        }
        assert!(
            RenderPlan::new(ProjectRevision(1), EngineEpoch(1), 48_000, vec![invalid]).is_err()
        );
    }
    assert!(RenderPlan::new(ProjectRevision(1), EngineEpoch(1), 0, vec![]).is_err());
    assert!(
        RenderPlan::new(
            ProjectRevision(1),
            EngineEpoch(1),
            48_000,
            vec![clip(1, 0, &[0.1]), clip(1, 1, &[0.2])]
        )
        .is_err()
    );
    let excessive: Vec<_> = (0..2001).map(|n| clip(n, 0, &[0.1])).collect();
    assert!(RenderPlan::new(ProjectRevision(1), EngineEpoch(1), 48_000, excessive).is_err());
    let tracks: Vec<_> = (1..=studio_realtime_contracts::MAX_TRACKS as u64 + 1)
        .map(|n| {
            let mut sample = clip(n, 0, &[0.1]);
            sample.track_id = n;
            sample
        })
        .collect();
    assert!(RenderPlan::new(ProjectRevision(1), EngineEpoch(1), 48_000, tracks).is_err());
}

#[test]
fn allocator_observer_detects_both_allocations_and_deallocations() {
    ALLOCATIONS.with(|n| n.set(0));
    DEALLOCATIONS.with(|n| n.set(0));
    IN_RT.with(|scope| scope.set(true));
    let guard = RtGuard;
    let allocation = vec![0_u8; std::hint::black_box(100)];
    std::hint::black_box(&allocation);
    drop(allocation);
    drop(guard);
    assert!(ALLOCATIONS.with(Cell::get) > 0);
    assert!(DEALLOCATIONS.with(Cell::get) > 0);
}

#[test]
fn interval_mixer_matches_independent_sample_reference() {
    let mut clips: Vec<_> = (0..100_u64)
        .map(|n| {
            let samples: Vec<_> = (0..(n % 11 + 1))
                .map(|index| ((index as i64 + n as i64) % 13 - 6) as f32 * 0.01)
                .collect();
            let mut source = clip(n, (n * 7 % 137) as i64, &samples);
            source.gain = (n % 5) as f32 * 0.25;
            source
        })
        .collect();
    clips.sort_by_key(|source| (source.start_frame, source.id));
    let expected: Vec<_> = (0..256_i64)
        .map(|position| {
            let mut value = 0.0;
            for source in &clips {
                let local = position - source.start_frame;
                if local >= 0 && (local as u64) < source.length_frames {
                    value += source.samples.resident()[local as usize][0] * source.gain;
                }
            }
            [value, value]
        })
        .collect();
    clips.reverse();
    let actual = render(AudioEngine::new(plan(1, clips)), 31, 256);
    assert_eq!(actual, expected);
}

#[test]
fn queues_transfer_ownership_between_control_and_audio_threads() {
    let (mut controller, mut engine) = engine_pair(plan(0, vec![clip(1, 0, &[0.1])]));
    // The channels coordinate this test outside RT. Only rtrb queue operations
    // run inside the measured callback, on a genuinely different OS thread.
    let (request_tx, request_rx) = std::sync::mpsc::channel::<bool>();
    let (response_tx, response_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let mut left = [0.0; 16];
        let mut right = [0.0; 16];
        while request_rx.recv().unwrap() {
            rt_scope(|| engine.process(&mut left, &mut right));
            response_tx.send(engine.revision()).unwrap();
        }
        // Backend stopped: engine destruction occurs outside the RT scope.
    });
    for batch in 0..4_u64 {
        for offset in 1..=PUBLICATION_CAPACITY as u64 {
            controller
                .publish(plan(batch * 8 + offset, vec![clip(1, 0, &[0.2])]))
                .unwrap();
        }
        request_tx.send(true).unwrap();
        assert_eq!(
            response_rx.recv().unwrap(),
            ProjectRevision((batch + 1) * 8)
        );
        assert_eq!(controller.collect_retired(), PUBLICATION_CAPACITY);
    }
    request_tx.send(false).unwrap();
    worker.join().unwrap();
}

// Live monitoring uses the actual internal DSP, never a MIDI-only mock.
use studio_audio_engine::{LiveInputSender, LiveSafety, live_input_pair};
use studio_dsp::sampler::{DrumPadConfig, DrumRack, SampleBank, Sampler, SamplerConfig};
use studio_realtime_contracts::{
    LiveFault, LiveMessage, LiveNoteHandle, LivePacket, LiveRoute, LiveTarget,
};

fn live_instrument(
    kind: usize,
    track: u64,
    device: u64,
    notes: Vec<PreparedNote>,
    program: u32,
) -> PreparedInstrument {
    let mut prepared = instrument(track, device, notes);
    prepared.program_key = studio_audio_engine::ProgramKey::synth([program; 8]);
    if kind != 0 {
        let bank = SampleBank::new(
            48_000,
            (0..997).map(|n| [(n as f32 * 0.043).sin(); 2]).collect(),
        )
        .unwrap();
        let config = SamplerConfig {
            attack_ms: 0.5,
            release_ms: 1.0,
            looping: true,
            gain: 0.2,
            ..SamplerConfig::default()
        };
        prepared.processor = if kind == 1 {
            Box::new(Sampler::prepare(48_000, bank, config).unwrap())
        } else {
            Box::new(
                DrumRack::prepare(
                    48_000,
                    vec![DrumPadConfig {
                        note: 60,
                        sample: bank,
                        config,
                    }],
                )
                .unwrap(),
            )
        };
    }
    prepared
}
fn live_plan(kind: usize, revision: u64, notes: Vec<PreparedNote>) -> RenderPlan {
    instrument_plan(revision, vec![live_instrument(kind, 2, 200, notes, 1)])
}
fn live_route(stream: u64) -> LiveRoute {
    LiveRoute {
        session: 11,
        stream,
        epoch: EngineEpoch(1),
        sample_rate: 48_000,
        target: LiveTarget {
            track: 2,
            device: 200,
        },
    }
}
fn live_id(stream: u64, occurrence: u64) -> LiveNoteHandle {
    LiveNoteHandle { stream, occurrence }
}
fn push_live(
    sender: &mut LiveInputSender,
    safety: &LiveSafety,
    route: LiveRoute,
    message: LiveMessage,
) {
    sender
        .try_push(LivePacket {
            route,
            cut_serial: safety.serial(),
            message,
        })
        .unwrap();
}
fn live_setup(
    plan: RenderPlan,
) -> (
    studio_audio_engine::EngineController,
    AudioEngine,
    LiveInputSender,
    LiveSafety,
) {
    let safety = LiveSafety::default();
    let (sender, input) = live_input_pair(safety.clone(), 11, EngineEpoch(1), 48_000);
    let (controller, mut engine) = engine_pair(plan);
    assert!(engine.attach_live_input(input).is_ok());
    (controller, engine, sender, safety)
}
fn activate_live(
    engine: &mut AudioEngine,
    sender: &mut LiveInputSender,
    safety: &LiveSafety,
    stream: u64,
) {
    push_live(sender, safety, live_route(stream), LiveMessage::Activate);
    let mut l = [0.0; 1];
    let mut r = [0.0; 1];
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(safety.active_stream(), stream);
}
fn render_live(engine: &mut AudioEngine, n: usize) -> Vec<f32> {
    let mut l = vec![0.0; n];
    let mut r = vec![0.0; n];
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, r);
    l
}
fn live_on(occurrence: u64) -> LiveMessage {
    LiveMessage::NoteOn {
        id: live_id(1, occurrence),
        key: 60,
        velocity: 127,
    }
}
fn live_off(occurrence: u64) -> LiveMessage {
    LiveMessage::NoteOff {
        id: live_id(1, occurrence),
    }
}

#[test]
fn live_attach_is_offline_optional_once_and_returns_rejected_endpoint_intact() {
    let mut engine = AudioEngine::new(live_plan(0, 1, vec![]));
    let safety = LiveSafety::default();
    let (sender, input) = live_input_pair(safety.clone(), 11, EngineEpoch(2), 48_000);
    let returned = engine.attach_live_input(input).err().unwrap();
    assert!(!sender.is_abandoned());
    drop(returned);
    assert!(sender.is_abandoned());
    let (_sender, input) = live_input_pair(safety.clone(), 11, EngineEpoch(1), 48_000);
    assert!(engine.attach_live_input(input).is_ok());
    let (sender, input) = live_input_pair(safety, 11, EngineEpoch(1), 48_000);
    let returned = engine.attach_live_input(input).err().unwrap();
    assert!(!sender.is_abandoned());
    drop(returned);
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
}
#[test]
fn empty_adoption_and_invalid_dimensions_do_not_consume_or_ack_ingress() {
    let (mut control, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    push_live(&mut sender, &safety, live_route(1), LiveMessage::Activate);
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    control.publish(live_plan(0, 2, vec![])).unwrap();
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.revision(), ProjectRevision(2));
    assert_eq!(safety.active_stream(), 0);
    assert_eq!(engine.metrics().live_packets, 0);
    let mut l = [9.0; 3];
    let mut r = [9.0; 2];
    rt_scope(|| engine.process_current(&mut l, &mut r));
    assert_eq!(engine.metrics().live_packets, 0);
    assert_eq!(safety.active_stream(), 0);
    // Invalid host dimensions explicitly inhibit the old queued activation.
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(engine.metrics().live_packets, 2);
    activate_live(&mut engine, &mut sender, &safety, 2);
    push_live(
        &mut sender,
        &safety,
        live_route(2),
        LiveMessage::NoteOn {
            id: live_id(2, 1),
            key: 60,
            velocity: 127,
        },
    );
    assert!(render_live(&mut engine, 64).iter().any(|x| *x != 0.0));
    assert_eq!(control.collect_retired(), 1);
}
#[test]
fn paused_transport_stop_seek_loop_and_extreme_positions_preserve_live_audio() {
    for kind in 0..3 {
        let (_control, mut engine, mut sender, safety) = live_setup(live_plan(kind, 1, vec![]));
        let (_reference_control, mut reference, mut rs, rf) =
            live_setup(live_plan(kind, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        activate_live(&mut reference, &mut rs, &rf, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut rs, &rf, live_route(1), live_on(1));
        assert_eq!(
            render_live(&mut engine, 64),
            render_live(&mut reference, 64)
        );
        assert_eq!(engine.position(), TransportPosition(0));
        rt_scope(|| {
            engine.play(true);
            engine.seek(TransportPosition(123));
            engine.set_loop(Some((123, 124)));
        });
        assert_eq!(
            render_live(&mut engine, 257),
            render_live(&mut reference, 257)
        );
        rt_scope(|| {
            engine.play(false);
            engine.seek(TransportPosition(0));
        }); // Native Stop policy.
        assert_eq!(
            render_live(&mut engine, 64),
            render_live(&mut reference, 64)
        );
        rt_scope(|| {
            engine.set_loop(None);
            engine.seek(TransportPosition(i64::MAX));
            engine.play(true);
        });
        assert_eq!(
            render_live(&mut engine, 64),
            render_live(&mut reference, 64)
        );
        push_live(&mut sender, &safety, live_route(1), live_off(1));
        push_live(&mut rs, &rf, live_route(1), live_off(1));
        assert_eq!(
            render_live(&mut engine, 1024),
            render_live(&mut reference, 1024)
        );
        assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    }
}
#[test]
fn one_frame_loop_drains_64_once_without_replaying_events_or_losing_note_ends() {
    for kind in 0..3 {
        let (_control, mut engine, mut sender, safety) = live_setup(live_plan(kind, 1, vec![]));
        let (_rc, mut reference, mut rs, rf) = live_setup(live_plan(kind, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        activate_live(&mut reference, &mut rs, &rf, 1);
        for occurrence in 1..=64 {
            push_live(&mut sender, &safety, live_route(1), live_on(occurrence));
            push_live(&mut rs, &rf, live_route(1), live_on(occurrence));
        }
        rt_scope(|| {
            engine.set_loop(Some((0, 1)));
            engine.play(true);
        });
        assert_eq!(
            render_live(&mut engine, 4096),
            render_live(&mut reference, 4096)
        );
        assert_eq!(engine.metrics().live_packets, 65);
        assert_eq!(engine.metrics().invalid_blocks, 0);
        for occurrence in 1..=64 {
            push_live(&mut sender, &safety, live_route(1), live_off(occurrence));
            push_live(&mut rs, &rf, live_route(1), live_off(occurrence));
        }
        assert_eq!(
            render_live(&mut engine, 4096),
            render_live(&mut reference, 4096)
        );
        assert_eq!(engine.metrics().live_packets, 129);
        assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    }
}
#[test]
fn live_equal_offset_fifo_and_unisons_release_the_intended_occurrence() {
    for kind in 0..3 {
        let (_control, mut engine, mut sender, safety) = live_setup(live_plan(kind, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut sender, &safety, live_route(1), live_off(1));
        assert_eq!(render_live(&mut engine, 1024), vec![0.0; 1024]);
        push_live(&mut sender, &safety, live_route(1), live_on(2));
        push_live(&mut sender, &safety, live_route(1), live_on(3));
        assert!(render_live(&mut engine, 64).iter().any(|x| *x != 0.0));
        push_live(&mut sender, &safety, live_route(1), live_off(2));
        assert!(
            render_live(&mut engine, 1024)[960..]
                .iter()
                .any(|x| *x != 0.0)
        );
        push_live(&mut sender, &safety, live_route(1), live_off(3));
        assert_eq!(&render_live(&mut engine, 1024)[960..], &[0.0; 64]);
    }
}
#[test]
fn activation_for_old_program_is_inhibited_before_new_plan_adoption_ack() {
    let (mut control, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    let requested = safety.cut(LiveFault::Disabled);
    push_live(&mut sender, &safety, live_route(2), LiveMessage::Activate);
    control
        .publish(instrument_plan(
            2,
            vec![live_instrument(0, 2, 200, vec![], 2)],
        ))
        .unwrap();
    rt_scope(|| engine.process(&mut [], &mut []));
    assert!(safety.serial() > requested);
    assert_eq!(safety.fault(), LiveFault::ProgramChanged);
    assert_eq!(safety.active_stream(), 0);
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    activate_live(&mut engine, &mut sender, &safety, 3);
    assert_eq!(control.collect_retired(), 1);
}
#[test]
fn content_publication_preserves_live_state_offs_and_track_controls() {
    for kind in 0..3 {
        let (mut control, mut engine, mut sender, safety) = live_setup(live_plan(kind, 1, vec![]));
        let (_rc, mut reference, mut rs, rf) = live_setup(live_plan(kind, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        activate_live(&mut reference, &mut rs, &rf, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut rs, &rf, live_route(1), live_on(1));
        assert_eq!(
            render_live(&mut engine, 64),
            render_live(&mut reference, 64)
        );
        // A content revision while paused must neither start sequence nor alter live phase.
        let mut next = live_instrument(kind, 2, 200, vec![note(2, 1, 0, 1000, 60)], 1);
        next.gain = 0.5;
        control.publish(instrument_plan(2, vec![next])).unwrap();
        let actual = render_live(&mut engine, 64);
        let expected = render_live(&mut reference, 64);
        for (a, b) in actual.iter().zip(expected) {
            assert_eq!(*a, b * 0.5);
        }
        assert_eq!(safety.active_stream(), 1);
        push_live(&mut sender, &safety, live_route(1), live_off(1));
        assert_eq!(&render_live(&mut engine, 1024)[960..], &[0.0; 64]);
        assert_eq!(control.collect_retired(), 1);
    }
}
#[test]
fn incompatible_program_removed_target_and_track_remap_inhibit_before_old_on() {
    for variant in 0..3 {
        let (mut control, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        render_live(&mut engine, 64);
        let old_serial = safety.serial();
        push_live(&mut sender, &safety, live_route(1), live_on(2));
        let next = match variant {
            0 => instrument_plan(2, vec![live_instrument(0, 2, 200, vec![], 2)]),
            1 => instrument_plan(2, vec![]),
            _ => instrument_plan(2, vec![live_instrument(0, 3, 200, vec![], 1)]),
        };
        control.publish(next).unwrap();
        assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
        assert_eq!(safety.active_stream(), 0);
        assert!(safety.serial() > old_serial);
        assert_eq!(safety.fault(), LiveFault::ProgramChanged);
        sender
            .try_push(LivePacket {
                route: live_route(1),
                cut_serial: old_serial,
                message: live_off(1),
            })
            .unwrap();
        assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
        assert_eq!(control.collect_retired(), 1);
        if variant == 0 {
            activate_live(&mut engine, &mut sender, &safety, 2);
            push_live(
                &mut sender,
                &safety,
                live_route(2),
                LiveMessage::NoteOn {
                    id: live_id(2, 1),
                    key: 60,
                    velocity: 127,
                },
            );
            assert!(render_live(&mut engine, 64).iter().any(|x| *x != 0.0));
        }
    }
}
#[test]
fn queue_saturation_panic_and_input_loss_cut_without_affecting_sequence() {
    for fault in [LiveFault::Panic, LiveFault::Saturated, LiveFault::InputLost] {
        let (_control, mut engine, mut sender, safety) =
            live_setup(live_plan(0, 1, vec![note(2, 1, 0, 10_000, 60)]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        render_live(&mut engine, 64);
        engine.play(true);
        render_live(&mut engine, 64);
        if fault == LiveFault::Panic {
            safety.cut(fault);
        } else if fault == LiveFault::Saturated {
            for _ in 0..192 {
                push_live(&mut sender, &safety, live_route(1), live_off(99));
            }
            let packet = LivePacket {
                route: live_route(1),
                cut_serial: safety.serial(),
                message: live_on(2),
            };
            assert!(sender.try_push(packet).is_err());
        } else {
            drop(sender);
        }
        assert!(render_live(&mut engine, 1024).iter().any(|x| *x != 0.0));
        assert_eq!(safety.active_stream(), 0);
        assert_eq!(safety.fault(), fault);
        engine.play(false);
        assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    }
}
#[test]
fn two_activations_and_physical_note_overflow_are_explicitly_inhibited() {
    let (_control, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    push_live(&mut sender, &safety, live_route(1), LiveMessage::Activate);
    push_live(&mut sender, &safety, live_route(2), LiveMessage::Activate);
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(safety.active_stream(), 0);
    assert_eq!(safety.fault(), LiveFault::InvalidRoute);
    activate_live(&mut engine, &mut sender, &safety, 3);
    for occurrence in 1..=65 {
        push_live(
            &mut sender,
            &safety,
            live_route(3),
            LiveMessage::NoteOn {
                id: live_id(3, occurrence),
                key: 60,
                velocity: 127,
            },
        );
    }
    assert!(render_live(&mut engine, 64).iter().any(|x| *x != 0.0));
    assert_eq!(engine.metrics().live_packets, 67);
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(safety.active_stream(), 0);
    assert_eq!(safety.fault(), LiveFault::Saturated);
}
#[test]
fn stale_lifecycle_routes_and_duplicate_occurrences_never_reactivate() {
    let (_control, mut engine, mut sender, safety) = live_setup(live_plan(0, 1, vec![]));
    activate_live(&mut engine, &mut sender, &safety, 1);
    for variant in 0..4 {
        let mut route = live_route(1);
        match variant {
            0 => route.session = 99,
            1 => route.epoch = EngineEpoch(2),
            2 => route.sample_rate = 44_100,
            _ => route.stream = 999,
        };
        push_live(&mut sender, &safety, route, live_on(1));
    }
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(engine.metrics().live_rejected_packets, 4);
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(safety.fault(), LiveFault::InvalidEvent);
    push_live(&mut sender, &safety, live_route(1), LiveMessage::Activate);
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(safety.active_stream(), 0);
}

#[test]
fn hardware_sequence_overflow_keeps_live_and_audio_running_with_explicit_metric() {
    for kind in 0..3 {
        let prepared = live_instrument(kind, 2, 200, vec![note(2, 1, 0, 1, 60)], 1);
        let plan = RenderPlan::with_instruments(
            ProjectRevision(1),
            EngineEpoch(1),
            48_000,
            vec![clip(1, 0, &[0.25])],
            vec![prepared],
        )
        .unwrap();
        let (_control, mut engine, mut sender, safety) = live_setup(plan);
        let (_rc, mut reference, mut rs, rf) = live_setup(live_plan(kind, 1, vec![]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        activate_live(&mut reference, &mut rs, &rf, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut rs, &rf, live_route(1), live_on(1));
        engine.set_loop(Some((0, 1)));
        engine.play(true);
        let actual = render_live(&mut engine, 4096);
        let expected = render_live(&mut reference, 4096);
        for (a, b) in actual.iter().zip(expected) {
            assert_eq!(*a, b + 0.25);
        }
        assert_eq!(engine.metrics().sequence_overflows, 1);
        assert_eq!(engine.metrics().invalid_blocks, 0);
        assert_eq!(engine.position(), TransportPosition(0));
        assert_eq!(safety.active_stream(), 1);
        // A later small callback is admissible; cursor/chase were reset at its
        // current position rather than retaining an obsolete rejected window.
        // 240 NoteOn + 240 explicit source-cut events fill the 480 budget.
        render_live(&mut engine, 240);
        assert_eq!(engine.metrics().sequence_overflows, 1);
        assert_eq!(engine.metrics().invalid_blocks, 0);
    }
}
#[test]
fn chase_admission_is_32_per_hardware_block_and_rejects_before_any_note() {
    let make = || AudioEngine::new(live_plan(0, 1, vec![note(2, 1, 0, 1000, 60)]));
    let mut admitted = make();
    admitted.seek(TransportPosition(1));
    admitted.set_loop(Some((1, 2)));
    admitted.play(true);
    render_live(&mut admitted, 32);
    assert_eq!(admitted.metrics().sequence_overflows, 0);
    let mut rejected = make();
    rejected.seek(TransportPosition(1));
    rejected.set_loop(Some((1, 2)));
    rejected.play(true);
    assert_eq!(render_live(&mut rejected, 33), vec![0.0; 33]);
    assert_eq!(rejected.metrics().sequence_overflows, 1);
    assert_eq!(rejected.position(), TransportPosition(1));
    // Initial position is beyond the loop: only the actual wrapped chase counts.
    let mut wrapped = make();
    wrapped.seek(TransportPosition(100));
    wrapped.set_loop(Some((1, 2)));
    wrapped.play(true);
    render_live(&mut wrapped, 32);
    assert_eq!(wrapped.metrics().sequence_overflows, 0);
}

#[test]
fn incompatible_live_processor_errors_inhibit_the_route_without_rt_destruction() {
    let mut unsupported = live_instrument(0, 2, 200, vec![], 1);
    unsupported.processor = Box::new(GainProcessor::new(1.0).unwrap());
    let (_control, mut engine, mut sender, safety) =
        live_setup(instrument_plan(1, vec![unsupported]));
    push_live(&mut sender, &safety, live_route(1), LiveMessage::Activate);
    assert_eq!(render_live(&mut engine, 64), vec![0.0; 64]);
    assert_eq!(safety.active_stream(), 0);
    assert_eq!(safety.fault(), LiveFault::InvalidEvent);
    assert_eq!(engine.metrics().invalid_blocks, 1);
}

#[test]
fn scheduled_480_chase_32_and_live_64_share_one_real_processor_without_heap() {
    for kind in 0..3 {
        let chord: Vec<_> = (1..=16).map(|id| note(10, id, 0, 10_001, 60)).collect();
        let (mut control, mut engine, mut sender, safety) =
            live_setup(live_plan(kind, 1, chord.clone()));
        activate_live(&mut engine, &mut sender, &safety, 1);
        rt_scope(|| {
            engine.play(true);
            engine.seek(TransportPosition(9999));
        });
        render_live(&mut engine, 1);
        let mut changed: Vec<_> = chord
            .into_iter()
            .map(|n| PreparedNote { gain: 1.3, ..n })
            .collect();
        changed.extend(
            (0..232).map(|i| note(11, i + 1, 10_002 + i as i64 * 2, 10_003 + i as i64 * 2, 60)),
        );
        control.publish(live_plan(kind, 2, changed)).unwrap();
        for occurrence in 1..=64 {
            push_live(&mut sender, &safety, live_route(1), live_on(occurrence));
        }
        let output = render_live(&mut engine, 4096);
        assert!(output.iter().any(|x| *x != 0.0));
        assert_eq!(engine.metrics().sequence_overflows, 0);
        assert_eq!(engine.metrics().invalid_blocks, 0);
        assert_eq!(engine.metrics().live_packets, 65);
        assert_eq!(safety.active_stream(), 1);
        assert_eq!(control.collect_retired(), 1);
    }
}

// Track inserts use canonical prepared identity and exactly the same callback.
use studio_audio_engine::{PreparedEffect, PreparedTrack, ProgramKey};
use studio_realtime_contracts::{EffectProgram, MAX_EFFECT_MEMORY_BYTES};
fn effect(id: u64, program: EffectProgram, bypassed: bool) -> PreparedEffect {
    let words = program.key_words().to_vec();
    let dsp = studio_dsp::prepare_effect(48_000, program).unwrap();
    PreparedEffect {
        accepts_sidechain: matches!(program, EffectProgram::Compressor { .. }),
        device_id: id,
        program_key: ProgramKey::new(words).unwrap(),
        bypassed,
        memory_bytes: dsp.memory_bytes,
        tail_frames: dsp.tail_frames,
        latency_frames: dsp.latency_frames,
        processor: dsp.processor,
    }
}
fn track(id: u64, effects: Vec<PreparedEffect>) -> PreparedTrack {
    PreparedTrack {
        track_id: id,
        accepts_audio_input: false,
        gain: 1.0,
        pan: 0.0,
        muted: false,
        effects,
    }
}
fn effect_plan(revision: u64, clips: Vec<PreparedClip>, tracks: Vec<PreparedTrack>) -> RenderPlan {
    plan(revision, clips).with_tracks(tracks).unwrap()
}
fn short_delay() -> EffectProgram {
    EffectProgram::Delay {
        time_ms: 1.0,
        feedback: 0.5,
        mix: 1.0,
    }
}

#[test]
fn track_sum_precedes_nonlinear_inserts_and_gain_pan_mute_follow_chain() {
    let drive = EffectProgram::Drive {
        amount: 4.0,
        mix: 1.0,
    };
    let mut first = track(1, vec![effect(101, drive, false)]);
    first.gain = 0.5;
    first.pan = -1.0;
    let mut second = clip(3, 0, &[0.3; 17]);
    second.track_id = 2;
    let mut second_track = track(2, vec![]);
    second_track.muted = true;
    let output = render(
        AudioEngine::new(effect_plan(
            1,
            vec![clip(2, 0, &[0.3; 17]), clip(1, 0, &[0.2; 17]), second],
            vec![second_track, first],
        )),
        7,
        17,
    );
    let expected = (4.0_f32 * 0.5).tanh() * 0.5 * std::f32::consts::SQRT_2;
    for sample in output {
        assert_eq!(sample, [expected, 0.0]);
    }
}
#[test]
fn ordered_inserts_have_distinct_audible_results_and_stable_visual_track_order() {
    let low = EffectProgram::LowPass { cutoff_hz: 800.0 };
    let drive = EffectProgram::Drive {
        amount: 8.0,
        mix: 1.0,
    };
    let make = |reverse| {
        let effects = if reverse {
            vec![effect(102, drive, false), effect(101, low, false)]
        } else {
            vec![effect(101, low, false), effect(102, drive, false)]
        };
        AudioEngine::new(effect_plan(
            1,
            vec![clip(1, 0, &[1.0])],
            vec![track(1, effects)],
        ))
    };
    let a = render(make(false), 64, 256);
    let b = render(make(true), 64, 256);
    assert!(a[0][0] > b[0][0] * 4.0);
    assert_eq!(a, render(make(false), 1, 256));
    let two = |reverse| {
        let mut other = clip(2, 0, &[0.2; 97]);
        other.track_id = 2;
        let mut tracks = vec![
            track(1, vec![effect(101, low, false)]),
            track(2, vec![effect(102, drive, false)]),
        ];
        if reverse {
            tracks.reverse();
        }
        AudioEngine::new(effect_plan(1, vec![clip(1, 0, &[0.3; 97]), other], tracks))
    };
    assert_eq!(render(two(false), 127, 300), render(two(true), 64, 300));
}
#[test]
fn loop_keeps_delay_state_and_delay_executes_once_per_hardware_block() {
    let make = || {
        let mut engine = AudioEngine::new(effect_plan(
            1,
            vec![clip(1, 0, &[1.0])],
            vec![track(1, vec![effect(101, short_delay(), false)])],
        ));
        engine.set_loop(Some((0, 1)));
        engine
    };
    let expected = render(make(), 1, 200);
    assert_eq!(expected[0], [0.0; 2]);
    assert_eq!(expected[48], [1.0; 2]);
    assert_eq!(expected[96], [1.5; 2]);
    for block in [7, 64, 128, 257, 4096] {
        assert_eq!(render(make(), block, 200), expected);
    }
    struct Count(std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl RtProcessor for Count {
        fn process(
            &mut self,
            _: &ProcessContext,
            _: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            ProcessStatus::Ok
        }
    }
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let e = PreparedEffect {
        accepts_sidechain: false,
        device_id: 101,
        program_key: ProgramKey::new(vec![1]).unwrap(),
        bypassed: false,
        memory_bytes: 0,
        tail_frames: 0,
        latency_frames: 0,
        processor: Box::new(Count(count.clone())),
    };
    let mut engine = AudioEngine::new(effect_plan(
        1,
        vec![clip(1, 0, &[1.0])],
        vec![track(1, vec![e])],
    ));
    engine.set_loop(Some((0, 1)));
    engine.play(true);
    let mut l = [0.0; 4096];
    let mut r = [0.0; 4096];
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1);
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1);
}
#[test]
fn pause_drains_track_tails_and_explicit_seek_resets_delay_without_heap_or_ring_clear() {
    let make = || {
        AudioEngine::new(effect_plan(
            1,
            vec![clip(1, 0, &[1.0])],
            vec![track(1, vec![effect(101, short_delay(), false)])],
        ))
    };
    let mut engine = make();
    engine.play(true);
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| engine.process(&mut l[..32], &mut r[..32]));
    engine.play(false);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(engine.position(), TransportPosition(32));
    assert_eq!(l[16], 1.0);
    assert_eq!(l[63], 0.0);
    rt_scope(|| engine.seek(TransportPosition(32)));
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 64]);
    engine.play(true);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 64]);
}
#[test]
fn bypass_crossfade_is_exactly_64_samples_and_preserves_fed_delay_state() {
    let make = |revision, bypassed| {
        effect_plan(
            revision,
            vec![clip(1, 0, &[1.0; 300])],
            vec![track(
                1,
                vec![effect(
                    101,
                    EffectProgram::Drive {
                        amount: 1.0,
                        mix: 1.0,
                    },
                    bypassed,
                )],
            )],
        )
    };
    let (mut controller, mut engine) = engine_pair(make(1, false));
    engine.play(true);
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| engine.process(&mut l[..32], &mut r[..32]));
    controller.publish(make(2, true)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    let wet = 1.0_f32.tanh();
    for (n, value) in l.iter().enumerate() {
        let factor = 1.0 - (n + 1) as f32 / 64.0;
        assert_eq!(*value, (1.0 - factor) + wet * factor);
    }
    assert_eq!(l[63], 1.0);
    controller.collect_retired();
    controller.publish(make(3, false)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[63], wet);
    let delay = |rev, bypass| {
        effect_plan(
            rev,
            vec![clip(1, 0, &[1.0])],
            vec![track(1, vec![effect(101, short_delay(), bypass)])],
        )
    };
    let (mut controller, mut engine) = engine_pair(delay(1, true));
    engine.play(true);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[0], 1.0);
    assert_eq!(l[48], 0.0);
    controller.publish(delay(2, false)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[32], 0.5 * 33.0 / 64.0);
}
#[test]
fn compatible_insert_reorder_and_other_parameter_edits_preserve_delay_history() {
    let make = |revision, changed| {
        let pass = effect(
            102,
            EffectProgram::Drive {
                amount: if changed { 8.0 } else { 4.0 },
                mix: 0.0,
            },
            false,
        );
        let delay = effect(101, short_delay(), false);
        let chain = if revision == 1 {
            vec![delay, pass]
        } else {
            vec![pass, delay]
        };
        effect_plan(revision, vec![clip(1, 0, &[1.0])], vec![track(1, chain)])
    };
    let (mut controller, mut engine) = engine_pair(make(1, false));
    engine.play(true);
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| engine.process(&mut l[..32], &mut r[..32]));
    controller.publish(make(2, true)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[16], 1.0);
    controller.collect_retired();
    let changed = effect_plan(
        3,
        vec![clip(1, 0, &[1.0])],
        vec![track(
            1,
            vec![effect(
                101,
                EffectProgram::Delay {
                    time_ms: 2.0,
                    feedback: 0.5,
                    mix: 1.0,
                },
                false,
            )],
        )],
    );
    controller.publish(changed).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 64]);
}
#[test]
fn compatible_fx_live_edits_preserve_all_three_real_instrument_voice_phases() {
    for kind in 0..3 {
        let make = |revision, amount| {
            live_plan(kind, revision, vec![note(20, 1, 0, 6000, 60)])
                .with_tracks(vec![track(
                    2,
                    vec![effect(
                        201,
                        EffectProgram::Drive { amount, mix: 1.0 },
                        false,
                    )],
                )])
                .unwrap()
        };
        let (mut controller, mut engine, mut sender, safety) = live_setup(make(1, 2.0));
        let (_, mut dry, mut dry_sender, dry_safety) =
            live_setup(live_plan(kind, 1, vec![note(20, 1, 0, 6000, 60)]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        activate_live(&mut dry, &mut dry_sender, &dry_safety, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut dry_sender, &dry_safety, live_route(1), live_on(1));
        engine.play(true);
        dry.play(true);
        for phase in 0..3 {
            if phase == 1 {
                controller.publish(make(2, 4.0)).unwrap();
            }
            if phase == 2 {
                engine.play(false);
                dry.play(false);
            }
            let actual = render_live(&mut engine, 257);
            let raw = render_live(&mut dry, 257);
            let amount = if phase == 0 { 2.0 } else { 4.0 };
            for (a, b) in actual.iter().zip(raw) {
                assert_eq!(*a, (amount * b).tanh());
            }
            assert_eq!(safety.active_stream(), 1);
            assert_eq!(engine.metrics().invalid_blocks, 0);
        }
        push_live(&mut sender, &safety, live_route(1), live_off(1));
        push_live(&mut dry_sender, &dry_safety, live_route(1), live_off(1));
        let actual = render_live(&mut engine, 2000);
        let raw = render_live(&mut dry, 2000);
        for (a, b) in actual.iter().zip(raw) {
            assert_eq!(*a, (4.0 * b).tanh());
        }
        assert!(actual[1000..].iter().all(|x| *x == 0.0));
    }
}
#[test]
fn insert_fault_silences_its_track_without_erasing_other_tracks_and_counts_error() {
    struct Bad(bool);
    impl RtProcessor for Bad {
        fn process(
            &mut self,
            _: &ProcessContext,
            a: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            a.left.fill(f32::NAN);
            a.right.fill(f32::INFINITY);
            if self.0 {
                ProcessStatus::InvalidBlock
            } else {
                ProcessStatus::Ok
            }
        }
    }
    for status in [false, true] {
        let e = PreparedEffect {
            accepts_sidechain: false,
            device_id: 101,
            program_key: ProgramKey::new(vec![1]).unwrap(),
            bypassed: false,
            memory_bytes: 0,
            tail_frames: 0,
            latency_frames: 0,
            processor: Box::new(Bad(status)),
        };
        let mut other = clip(2, 0, &[0.3; 64]);
        other.track_id = 2;
        let mut engine = AudioEngine::new(effect_plan(
            1,
            vec![clip(1, 0, &[0.7; 64]), other],
            vec![track(1, vec![e]), track(2, vec![])],
        ));
        engine.play(true);
        let mut l = [0.0; 64];
        let mut r = [0.0; 64];
        rt_scope(|| engine.process(&mut l, &mut r));
        assert_eq!(l, [0.3; 64]);
        assert_eq!(r, [0.3; 64]);
        assert_eq!(engine.metrics().invalid_blocks, 1);
        assert_eq!(engine.metrics().effect_failures, 1);
    }
}
#[test]
fn fx_publications_reject_stale_plans_and_saturated_retirement_never_frees_in_rt() {
    let make = |revision| {
        effect_plan(
            revision,
            vec![clip(1, 0, &[1.0])],
            vec![track(1, vec![effect(101, short_delay(), false)])],
        )
    };
    let (mut controller, mut engine) = engine_pair(make(1));
    engine.play(true);
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    controller.publish(make(3)).unwrap();
    controller.publish(make(2)).unwrap();
    for revision in 4..=9 {
        controller.publish(make(revision)).unwrap();
    }
    let pending = controller.publish(make(10)).unwrap_err();
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.revision(), ProjectRevision(9));
    assert_eq!(engine.metrics().rejected_plans, 1);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[48], 1.0);
    let pending = controller.publish(pending).unwrap_err();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[32], 0.5);
    assert_eq!(controller.collect_retired(), 8);
    controller.publish(pending).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(engine.revision(), ProjectRevision(10));
    assert_eq!(controller.collect_retired(), 1);
    controller.publish(make(11)).unwrap();
    drop(controller);
    rt_scope(|| engine.process(&mut l, &mut r));
    drop(engine);
    let (mut controller, engine) = engine_pair(make(1));
    controller.publish(make(2)).unwrap();
    drop(engine);
    assert!(controller.publish(make(3)).is_err());
    drop(controller);
}
#[test]
fn track_plan_preparation_rejects_missing_shared_invalid_and_over_budget_inserts() {
    let attempt = |tracks| plan(1, vec![clip(1, 0, &[0.1])]).with_tracks(tracks);
    assert!(attempt(vec![]).is_err());
    assert!(attempt(vec![track(1, vec![]), track(1, vec![])]).is_err());
    assert!(attempt(vec![track(1, vec![]), track(0, vec![])]).is_err());
    let mut invalid = track(1, vec![]);
    invalid.gain = f32::NAN;
    assert!(attempt(vec![invalid]).is_err());
    let mut invalid = track(1, vec![]);
    invalid.pan = 1.01;
    assert!(attempt(vec![invalid]).is_err());
    assert!(
        attempt(vec![track(
            1,
            (1..=5).map(|id| effect(id, short_delay(), false)).collect()
        )])
        .is_err()
    );
    assert!(
        attempt(vec![
            track(1, vec![effect(101, short_delay(), false)]),
            track(2, vec![effect(101, short_delay(), false)])
        ])
        .is_err()
    );
    let mut invalid = effect(101, short_delay(), false);
    invalid.memory_bytes = MAX_EFFECT_MEMORY_BYTES + 1;
    assert!(attempt(vec![track(1, vec![invalid])]).is_err());
    let mut invalid = effect(101, short_delay(), false);
    invalid.tail_frames = 48_000 * 8 + 1;
    assert!(attempt(vec![track(1, vec![invalid])]).is_err());
    let mut invalid = clip(1, 0, &[0.1]);
    invalid.pan = 0.1;
    assert!(
        plan(1, vec![invalid])
            .with_tracks(vec![track(1, vec![])])
            .is_err()
    );
    let max = studio_realtime_contracts::MAX_TRACKS as u64;
    for count in [64, 65, max] {
        assert!(attempt((1..=count).map(|id| track(id, vec![])).collect()).is_ok());
    }
    let too_many: Vec<_> = (1..=max + 1).map(|id| track(id, vec![])).collect();
    assert!(attempt(too_many).is_err());
    let invalid = instrument_plan(1, vec![instrument(1, 10, vec![])])
        .with_tracks(vec![track(1, vec![effect(10, short_delay(), false)])]);
    assert!(invalid.is_err());
}
#[test]
fn track_render_tail_is_bounded_including_instrument_release_and_bypassed_delay() {
    let bypass = effect_plan(
        1,
        vec![clip(1, 0, &[1.0])],
        vec![track(1, vec![effect(101, short_delay(), true)])],
    );
    assert_eq!(bypass.end_frame(), 1);
    let make = || {
        vec![track(
            1,
            (101..=104)
                .map(|id| {
                    effect(
                        id,
                        EffectProgram::Delay {
                            time_ms: 1000.0,
                            feedback: 0.75,
                            mix: 1.0,
                        },
                        false,
                    )
                })
                .collect(),
        )]
    };
    let audio = plan(1, vec![clip(1, 0, &[1.0])])
        .with_tracks(make())
        .unwrap();
    assert_eq!(audio.end_frame(), 1 + 480_000);
    let mut inst = instrument(1, 10, vec![note(20, 1, 0, 100, 60)]);
    inst.end_frame = 100 + 480_000;
    let instrument = instrument_plan(1, vec![inst])
        .with_musical_end(100)
        .unwrap()
        .with_tracks(make())
        .unwrap();
    assert_eq!(instrument.end_frame(), 100 + 480_000);
}

#[test]
fn muted_track_keeps_insert_state_and_midi_panic_leaves_shared_track_tails_explicit() {
    let make = |revision, muted| {
        let mut t = track(1, vec![effect(101, short_delay(), false)]);
        t.muted = muted;
        effect_plan(revision, vec![clip(1, 0, &[1.0])], vec![t])
    };
    let (mut controller, mut engine) = engine_pair(make(1, true));
    engine.play(true);
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 64]);
    controller.publish(make(2, false)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[32], 0.5);
    let plan = live_plan(1, 1, vec![])
        .with_tracks(vec![track(2, vec![effect(201, short_delay(), false)])])
        .unwrap();
    let (_, mut engine, mut sender, safety) = live_setup(plan);
    activate_live(&mut engine, &mut sender, &safety, 1);
    push_live(&mut sender, &safety, live_route(1), live_on(1));
    let played = render_live(&mut engine, 256);
    assert!(played.iter().any(|x| x.abs() > 0.01));
    safety.cut(LiveFault::Panic);
    let tails = render_live(&mut engine, 256);
    assert_eq!(safety.active_stream(), 0);
    assert!(tails.iter().any(|x| x.abs() > 0.01));
    rt_scope(|| engine.seek(TransportPosition(0)));
    assert_eq!(render_live(&mut engine, 256), vec![0.0; 256]);
}

#[test]
fn complete_musical_end_preserves_empty_and_long_midi_clip_spans() {
    let empty = instrument_plan(1, vec![instrument(1, 10, vec![])])
        .with_musical_end(50 * 48_000)
        .unwrap()
        .with_tracks(vec![track(1, vec![])])
        .unwrap();
    assert_eq!(empty.end_frame(), 50 * 48_000);
    let early = instrument_plan(1, vec![instrument(1, 10, vec![note(20, 1, 0, 200, 60)])])
        .with_musical_end(50 * 48_000)
        .unwrap()
        .with_tracks(vec![track(1, vec![effect(101, short_delay(), false)])])
        .unwrap();
    assert!(early.end_frame() > 50 * 48_000);
    assert!(early.end_frame() <= 60 * 48_000);
    assert!(
        plan(1, vec![clip(1, 0, &[1.0; 100])])
            .with_musical_end(99)
            .is_err()
    );
    assert!(plan(1, vec![]).with_musical_end(-1).is_err());
    assert!(plan(1, vec![]).with_musical_end(3_601 * 48_000).is_err());
    assert!(
        effect_plan(1, vec![], vec![track(1, vec![])])
            .with_musical_end(100)
            .is_err()
    );
}

// Controlled latency fixture: this is an algorithmic 137-sample delay, not a
// musical delay parameter or a claimed measurement of an audio peripheral.
use studio_audio_engine::{PreparedConnection, PreparedRouting, RoutingConnectionId, RoutingTap};
struct FixtureLatency {
    ring: Vec<[f32; 2]>,
    position: usize,
    valid: usize,
    gain: f32,
}
impl RtProcessor for FixtureLatency {
    fn process(
        &mut self,
        _: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _: &[Event],
    ) -> ProcessStatus {
        for frame in 0..audio.left.len() {
            let input = [audio.left[frame], audio.right[frame]];
            let output = if self.ring.is_empty() {
                input
            } else {
                let old = if self.valid == self.ring.len() {
                    self.ring[self.position]
                } else {
                    [0.0; 2]
                };
                self.ring[self.position] = input;
                self.position = (self.position + 1) % self.ring.len();
                self.valid = (self.valid + 1).min(self.ring.len());
                old
            };
            audio.left[frame] = output[0] * self.gain;
            audio.right[frame] = output[1] * self.gain;
        }
        ProcessStatus::Ok
    }
    fn reset(&mut self) {
        self.position = 0;
        self.valid = 0;
    }
}
fn latency_effect(id: u64, latency: u32, bypassed: bool, gain: f32) -> PreparedEffect {
    PreparedEffect {
        accepts_sidechain: false,
        device_id: id,
        program_key: ProgramKey::new(vec![9, gain.to_bits()]).unwrap(),
        bypassed,
        memory_bytes: latency as usize * 8,
        tail_frames: 0,
        latency_frames: latency,
        processor: Box::new(FixtureLatency {
            ring: vec![[0.0; 2]; latency as usize],
            position: 0,
            valid: 0,
            gain,
        }),
    }
}
fn route_main(source: u64, destination: Option<u64>) -> PreparedConnection {
    PreparedConnection {
        id: RoutingConnectionId::Main(source),
        source,
        destination,
        gain: 1.0,
        tap: RoutingTap::PostFader,
        enabled: true,
    }
}
fn route_send(id: u64, source: u64, bus: u64, gain: f32, tap: RoutingTap) -> PreparedConnection {
    PreparedConnection {
        id: RoutingConnectionId::Send(id),
        source,
        destination: Some(bus),
        gain,
        tap,
        enabled: true,
    }
}
fn routing_plan(
    revision: u64,
    clips: Vec<PreparedClip>,
    tracks: Vec<PreparedTrack>,
    buses: Vec<u64>,
    connections: Vec<PreparedConnection>,
) -> RenderPlan {
    effect_plan(revision, clips, tracks)
        .with_routing(PreparedRouting {
            sidechains: vec![],
            bus_tracks: buses,
            connections,
        })
        .unwrap()
}
fn routing_impulses() -> Vec<PreparedClip> {
    let mut other = clip(2, 0, &[0.6]);
    other.track_id = 2;
    vec![clip(1, 0, &[0.4]), other]
}
#[test]
fn pdc_aligns_zero_and_137_samples_at_master_with_all_block_sizes_and_no_heap() {
    let make = || {
        routing_plan(
            1,
            routing_impulses(),
            vec![
                track(1, vec![]),
                track(2, vec![latency_effect(201, 137, false, 1.0)]),
            ],
            vec![],
            vec![route_main(2, None), route_main(1, None)],
        )
    };
    let prepared = make();
    assert_eq!(prepared.master_latency_frames(), 137);
    assert_eq!(prepared.track_latency_frames(1), Some((0, 0)));
    assert_eq!(prepared.track_latency_frames(2), Some((0, 137)));
    assert_eq!(prepared.track_latency_frames(99), None);
    assert_eq!(prepared.routing_memory_bytes(), 137 * 8 * 2); // edge PDC + dry bypass
    assert_eq!(prepared.end_frame(), 138);
    let expected = render(AudioEngine::new(prepared), 1, 512);
    assert_eq!(expected[137], [1.0; 2]);
    assert!(
        expected
            .iter()
            .enumerate()
            .all(|(i, sample)| i == 137 || *sample == [0.0; 2])
    );
    for block in [7, 64, 128, 257, 4096] {
        assert_eq!(render(AudioEngine::new(make()), block, 512), expected);
    }
    // with_tracks by itself also supplies a compensated default master routing.
    let default = effect_plan(
        1,
        routing_impulses(),
        vec![
            track(1, vec![]),
            track(2, vec![latency_effect(201, 137, false, 1.0)]),
        ],
    );
    assert_eq!(render(AudioEngine::new(default), 17, 512), expected);
}
#[test]
fn pdc_aligns_at_bus_then_master_and_sums_before_the_bus_processor() {
    let make = || {
        let mut other = clip(4, 0, &[0.25]);
        other.track_id = 4;
        let mut clips = routing_impulses();
        clips.push(other);
        routing_plan(
            1,
            clips,
            vec![
                track(4, vec![]),
                track(3, vec![latency_effect(301, 137, false, 2.0)]),
                track(2, vec![]),
                track(1, vec![latency_effect(101, 137, false, 1.0)]),
            ],
            vec![3],
            vec![
                route_main(4, None),
                route_main(3, None),
                route_main(2, Some(3)),
                route_main(1, Some(3)),
            ],
        )
    };
    let prepared = make();
    assert_eq!(prepared.master_latency_frames(), 274);
    assert_eq!(prepared.track_latency_frames(3), Some((137, 274)));
    assert_eq!(prepared.routing_memory_bytes(), (137 + 274 + 137 + 137) * 8);
    assert_eq!(prepared.end_frame(), 275);
    let expected = render(AudioEngine::new(prepared), 1, 512);
    assert_eq!(expected[274], [2.25; 2]);
    assert!(
        expected
            .iter()
            .enumerate()
            .all(|(i, sample)| i == 274 || *sample == [0.0; 2])
    );
    for block in [7, 64, 137, 256, 4096] {
        assert_eq!(render(AudioEngine::new(make()), block, 512), expected);
    }
    let make_drive = || {
        routing_plan(
            1,
            routing_impulses(),
            vec![
                track(1, vec![]),
                track(2, vec![]),
                track(
                    3,
                    vec![effect(
                        301,
                        EffectProgram::Drive {
                            amount: 4.0,
                            mix: 1.0,
                        },
                        false,
                    )],
                ),
            ],
            vec![3],
            vec![
                route_main(1, Some(3)),
                route_main(2, Some(3)),
                route_main(3, None),
            ],
        )
    };
    let output = render(AudioEngine::new(make_drive()), 64, 64);
    assert_eq!(output[0], [4.0_f32.tanh(); 2]);
}
#[test]
fn pdc_send_return_aligns_dry_and_wet_and_preserves_latency_in_bypass() {
    for bypassed in [false, true] {
        let make = || {
            routing_plan(
                1,
                vec![clip(1, 0, &[0.5])],
                vec![
                    track(1, vec![]),
                    track(2, vec![latency_effect(201, 137, bypassed, 2.0)]),
                ],
                vec![2],
                vec![
                    route_main(1, None),
                    route_main(2, None),
                    route_send(101, 1, 2, 0.5, RoutingTap::PostFader),
                ],
            )
        };
        let prepared = make();
        assert_eq!(prepared.master_latency_frames(), 137);
        assert_eq!(prepared.end_frame(), 138);
        let expected = render(AudioEngine::new(prepared), 1, 512);
        assert_eq!(expected[137], [if bypassed { 0.75 } else { 1.0 }; 2]);
        assert!(
            expected
                .iter()
                .enumerate()
                .all(|(i, sample)| i == 137 || *sample == [0.0; 2])
        );
        for block in [64, 128, 257, 4096] {
            assert_eq!(render(AudioEngine::new(make()), block, 512), expected);
        }
    }
}
#[test]
fn send_pre_post_fader_explicit_mute_and_connection_solo_gates_are_effective() {
    let make = |tap, muted, main_enabled, send_enabled| {
        let mut source = track(1, vec![]);
        source.gain = 0.25;
        source.pan = -1.0;
        source.muted = muted;
        let mut bus = track(2, vec![]);
        bus.gain = 0.5;
        let mut main = route_main(1, None);
        main.enabled = main_enabled;
        let mut send = route_send(101, 1, 2, 0.5, tap);
        send.enabled = send_enabled;
        routing_plan(
            1,
            vec![clip(1, 0, &[1.0; 7])],
            vec![source, bus],
            vec![2],
            vec![main, route_main(2, None), send],
        )
    };
    let center = std::f32::consts::SQRT_2 * 0.25;
    assert_eq!(
        render(
            AudioEngine::new(make(RoutingTap::PreFader, false, true, true)),
            7,
            7
        ),
        vec![[center + 0.25, 0.25]; 7]
    );
    assert_eq!(
        render(
            AudioEngine::new(make(RoutingTap::PostFader, false, true, true)),
            7,
            7
        ),
        vec![[center + center * 0.25, 0.0]; 7]
    );
    // Bus solo can gate the source's dry output while keeping only its send.
    assert_eq!(
        render(
            AudioEngine::new(make(RoutingTap::PreFader, false, false, true)),
            7,
            7
        ),
        vec![[0.25; 2]; 7]
    );
    assert_eq!(
        render(
            AudioEngine::new(make(RoutingTap::PreFader, false, true, false)),
            7,
            7
        ),
        vec![[center, 0.0]; 7]
    );
    for tap in [RoutingTap::PreFader, RoutingTap::PostFader] {
        assert_eq!(
            render(AudioEngine::new(make(tap, true, true, true)), 7, 7),
            vec![[0.0; 2]; 7]
        );
    }
    let mut source = track(1, vec![]);
    source.gain = 0.0;
    let zero_fader_pre = routing_plan(
        1,
        vec![clip(1, 0, &[1.0])],
        vec![source, track(2, vec![])],
        vec![2],
        vec![
            route_main(1, None),
            route_main(2, None),
            route_send(101, 1, 2, 0.5, RoutingTap::PreFader),
        ],
    );
    assert_eq!(
        render(AudioEngine::new(zero_fader_pre), 1, 1),
        vec![[0.5; 2]]
    );
}
#[test]
fn routing_sum_order_uses_connection_identity_independent_of_topology_and_blocks() {
    let make = |reverse| {
        // For this fan-in, Main(30) must precede Send(10) and Send(20), even
        // though sources 10 and 20 execute before source 30 in the DAG.
        let mut clips = vec![];
        for (id, value) in [(10, 1.0e-7), (20, -16.0), (30, 16.0)] {
            let mut source = clip(id, 0, &[value; 19]);
            source.track_id = id;
            clips.push(source);
        }
        let mut tracks = vec![
            track(10, vec![]),
            track(20, vec![]),
            track(30, vec![]),
            track(40, vec![]),
        ];
        let mut a = route_main(10, None);
        a.enabled = false;
        let mut b = route_main(20, None);
        b.enabled = false;
        let mut edges = vec![
            a,
            b,
            route_main(30, Some(40)),
            route_main(40, None),
            route_send(20, 10, 40, 1.0, RoutingTap::PreFader),
            route_send(10, 20, 40, 1.0, RoutingTap::PreFader),
        ];
        if reverse {
            tracks.reverse();
            edges.reverse();
            clips.reverse();
        }
        routing_plan(1, clips, tracks, vec![40], edges)
    };
    // Canonical (16 - 16) + epsilon preserves epsilon; source traversal
    // (epsilon - 16) + 16 would erase it.
    let expected = render(AudioEngine::new(make(false)), 1, 19);
    assert_eq!(expected, vec![[1.0e-7; 2]; 19]);
    assert_eq!(render(AudioEngine::new(make(true)), 7, 19), expected);
}
#[test]
fn routing_validates_ids_ports_main_send_cycles_and_capacity_before_callback() {
    let attempt = |buses, connections| {
        effect_plan(
            1,
            vec![],
            vec![track(1, vec![]), track(2, vec![]), track(3, vec![])],
        )
        .with_routing(PreparedRouting {
            sidechains: vec![],
            bus_tracks: buses,
            connections,
        })
    };
    let valid = || {
        vec![
            route_main(1, Some(2)),
            route_main(2, None),
            route_main(3, None),
        ]
    };
    assert!(attempt(vec![2], valid()).is_ok());
    assert!(attempt(vec![2, 2], valid()).is_err());
    assert!(attempt(vec![4], valid()).is_err());
    assert!(attempt(vec![], valid()).is_err());
    assert!(attempt(vec![2], vec![route_main(1, Some(2)), route_main(2, None)]).is_err());
    let mut duplicate = valid();
    duplicate.push(route_main(2, None));
    assert!(attempt(vec![2], duplicate).is_err());
    let mut bad = valid();
    bad[0].source = 4;
    assert!(attempt(vec![2], bad).is_err());
    let mut bad = valid();
    bad[0].id = RoutingConnectionId::Main(7);
    assert!(attempt(vec![2], bad).is_err());
    for gain in [0.5, f32::NAN, f32::INFINITY] {
        let mut bad = valid();
        bad[0].gain = gain;
        assert!(attempt(vec![2], bad).is_err());
    }
    let mut bad = valid();
    bad[0].tap = RoutingTap::PreFader;
    assert!(attempt(vec![2], bad).is_err());
    for gain in [-0.01, 2.01, f32::NAN] {
        let mut bad = valid();
        bad.push(route_send(101, 1, 2, gain, RoutingTap::PreFader));
        assert!(attempt(vec![2], bad).is_err());
    }
    let mut bad = valid();
    let mut send = route_send(101, 1, 2, 1.0, RoutingTap::PreFader);
    send.destination = None;
    bad.push(send);
    assert!(attempt(vec![2], bad).is_err());
    let mut bad = valid();
    bad.push(route_send(0, 1, 2, 1.0, RoutingTap::PreFader));
    assert!(attempt(vec![2], bad).is_err());
    let mut cycle = valid();
    let mut back = route_send(101, 2, 1, 0.0, RoutingTap::PreFader);
    back.enabled = false;
    cycle.push(back);
    let error = attempt(vec![1, 2], cycle).unwrap_err();
    assert!(error.contains("Main(1)") && error.contains("Send(101)"));
    let mut self_cycle = valid();
    self_cycle.push(route_send(102, 2, 2, 0.0, RoutingTap::PostFader));
    assert!(attempt(vec![2], self_cycle).is_err());
    let mut maximum = valid();
    maximum.extend((1..=253).map(|id| route_send(id, 1, 2, 0.0, RoutingTap::PreFader)));
    assert!(attempt(vec![2], maximum.clone()).is_ok());
    maximum.push(route_send(254, 1, 2, 0.0, RoutingTap::PreFader));
    assert!(attempt(vec![2], maximum).is_err());
    assert!(
        plan(1, vec![])
            .with_routing(PreparedRouting {
                sidechains: vec![],
                bus_tracks: vec![],
                connections: vec![]
            })
            .is_err()
    );
    assert!(
        routing_plan(
            1,
            vec![],
            vec![track(1, vec![])],
            vec![],
            vec![route_main(1, None)]
        )
        .with_routing(PreparedRouting {
            sidechains: vec![],
            bus_tracks: vec![],
            connections: vec![route_main(1, None)]
        })
        .is_err()
    );
    assert!(
        effect_plan(1, vec![clip(1, 0, &[1.0])], vec![track(1, vec![])])
            .with_routing(PreparedRouting {
                sidechains: vec![],
                bus_tracks: vec![1],
                connections: vec![route_main(1, None)]
            })
            .is_err()
    );
    assert!(
        instrument_plan(1, vec![instrument(1, 101, vec![])])
            .with_tracks(vec![track(1, vec![])])
            .unwrap()
            .with_routing(PreparedRouting {
                sidechains: vec![],
                bus_tracks: vec![1],
                connections: vec![route_main(1, None)]
            })
            .is_err()
    );
}
#[test]
fn routing_path_and_combined_processor_alignment_memory_are_admitted_together() {
    assert!(
        plan(1, vec![])
            .with_tracks(vec![track(1, vec![latency_effect(101, 8193, false, 1.0)])])
            .is_err()
    );
    assert!(
        plan(1, vec![])
            .with_tracks(vec![track(
                1,
                vec![
                    latency_effect(101, 4097, false, 1.0),
                    latency_effect(102, 4096, false, 1.0)
                ]
            )])
            .is_err()
    );
    let maximum = routing_plan(
        1,
        vec![],
        vec![
            track(1, vec![latency_effect(101, 4096, false, 1.0)]),
            track(2, vec![latency_effect(201, 4096, true, 1.0)]),
        ],
        vec![2],
        vec![route_main(1, Some(2)), route_main(2, None)],
    );
    assert_eq!(maximum.master_latency_frames(), 8192);
    assert!(
        effect_plan(
            1,
            vec![],
            vec![
                track(1, vec![latency_effect(101, 4097, false, 1.0)]),
                track(2, vec![latency_effect(201, 4096, false, 1.0)])
            ]
        )
        .with_routing(PreparedRouting {
            sidechains: vec![],
            bus_tracks: vec![2],
            connections: vec![route_main(1, Some(2)), route_main(2, None)]
        })
        .is_err()
    );
    let mut fx = latency_effect(101, 137, false, 1.0);
    fx.memory_bytes = MAX_EFFECT_MEMORY_BYTES;
    assert!(
        plan(1, vec![])
            .with_tracks(vec![track(1, vec![fx])])
            .is_err()
    ); // bypass dry alone costs memory
    let mut fx = latency_effect(101, 137, false, 1.0);
    fx.memory_bytes = MAX_EFFECT_MEMORY_BYTES - 137 * 8;
    let at_limit = plan(1, vec![])
        .with_tracks(vec![track(1, vec![fx])])
        .unwrap();
    assert_eq!(at_limit.routing_memory_bytes(), 137 * 8);
    let mut fx = latency_effect(101, 137, false, 1.0);
    fx.memory_bytes = MAX_EFFECT_MEMORY_BYTES - 137 * 8;
    assert!(
        plan(1, vec![])
            .with_tracks(vec![track(1, vec![fx]), track(2, vec![])])
            .is_err()
    ); // default edge PDC adds another137
    let mut fx = latency_effect(101, 137, false, 1.0);
    fx.memory_bytes = MAX_EFFECT_MEMORY_BYTES - 137 * 8;
    let base = plan(1, vec![]).with_tracks(vec![
        track(1, vec![fx]),
        track(2, vec![latency_effect(201, 137, false, 1.0)]),
    ]);
    assert!(base.is_err()); // second processor and second aligned dry counted
}
#[test]
fn routing_pause_drains_pdc_seek_invalidates_without_ring_clear_loop_preserves() {
    let make = || {
        routing_plan(
            1,
            routing_impulses(),
            vec![
                track(1, vec![]),
                track(2, vec![latency_effect(201, 137, false, 1.0)]),
            ],
            vec![],
            vec![route_main(1, None), route_main(2, None)],
        )
    };
    let mut engine = AudioEngine::new(make());
    engine.play(true);
    let mut l = [0.0; 256];
    let mut r = [0.0; 256];
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    engine.play(false);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(engine.position(), TransportPosition(64));
    assert_eq!(l[73], 1.0);
    assert_eq!(l.iter().filter(|sample| **sample != 0.0).count(), 1);
    let mut engine = AudioEngine::new(make());
    engine.play(true);
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    rt_scope(|| engine.seek(TransportPosition(64)));
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 256]);
    let expected = {
        let mut looping = AudioEngine::new(make());
        looping.set_loop(Some((0, 1)));
        render(looping, 1, 400)
    };
    assert!(expected[..137].iter().all(|sample| *sample == [0.0; 2]));
    assert!(expected[137..].iter().all(|sample| *sample == [1.0; 2]));
    for block in [7, 64, 256, 4096] {
        let mut looping = AudioEngine::new(make());
        looping.set_loop(Some((0, 1)));
        assert_eq!(render(looping, block, 400), expected);
    }
}
#[test]
fn routing_publication_preserves_pdc_and_dry_state_across_gain_gate_order_edits() {
    let make = |revision, gated: bool, bypassed| {
        let mut main = route_main(1, None);
        main.enabled = !gated;
        let mut send = route_send(
            101,
            1,
            3,
            if revision == 1 { 0.25 } else { 0.5 },
            RoutingTap::PreFader,
        );
        send.enabled = true;
        routing_plan(
            revision,
            routing_impulses(),
            vec![
                track(3, vec![]),
                track(2, vec![latency_effect(201, 137, bypassed, 2.0)]),
                track(1, vec![]),
            ],
            vec![3],
            vec![send, route_main(3, None), route_main(2, Some(3)), main],
        )
    };
    let (mut controller, mut engine) = engine_pair(make(1, true, false));
    engine.play(true);
    let mut l = [0.0; 256];
    let mut r = [0.0; 256];
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    controller.publish(make(2, false, true)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    // Crossfade reaches fully dry before the queued pulse at frame137. Both
    // source direct and send were queued despite previous main gate/gain.
    assert_eq!(l[73], 0.4 + 0.6 + 0.4 * 0.5);
    assert_eq!(l.iter().filter(|sample| **sample != 0.0).count(), 1);
    assert_eq!(controller.collect_retired(), 1);
}
#[test]
fn routing_publication_rejects_stale_epochs_saturation_without_any_rt_heap_drop() {
    let make = |revision| {
        routing_plan(
            revision,
            routing_impulses(),
            vec![
                track(1, vec![]),
                track(2, vec![latency_effect(201, 137, false, 1.0)]),
            ],
            vec![],
            vec![route_main(1, None), route_main(2, None)],
        )
    };
    let (mut controller, mut engine) = engine_pair(make(1));
    engine.play(true);
    let mut l = [0.0; 256];
    let mut r = [0.0; 256];
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    controller.publish(make(3)).unwrap();
    controller.publish(make(2)).unwrap();
    for revision in 4..=9 {
        controller.publish(make(revision)).unwrap();
    }
    let pending = controller.publish(make(10)).unwrap_err();
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.revision(), ProjectRevision(9));
    assert_eq!(engine.metrics().rejected_plans, 1);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l[73], 1.0);
    assert!(controller.publish(pending).is_err());
    assert_eq!(controller.collect_retired(), 8);
    for (epoch, rate) in [(2, 48_000), (1, 44_100)] {
        let stale = RenderPlan::new(
            ProjectRevision(20),
            EngineEpoch(epoch),
            rate,
            routing_impulses(),
        )
        .unwrap()
        .with_tracks(vec![
            track(1, vec![]),
            track(2, vec![latency_effect(201, 137, false, 1.0)]),
        ])
        .unwrap()
        .with_routing(PreparedRouting {
            sidechains: vec![],
            bus_tracks: vec![],
            connections: vec![route_main(1, None), route_main(2, None)],
        })
        .unwrap();
        controller.publish(stale).unwrap();
    }
    controller.publish(make(11)).unwrap();
    rt_scope(|| engine.process(&mut [], &mut []));
    assert_eq!(engine.revision(), ProjectRevision(11));
    assert_eq!(engine.metrics().rejected_plans, 3);
    assert_eq!(controller.collect_retired(), 3);
    controller.publish(make(12)).unwrap();
    drop(controller);
    rt_scope(|| engine.process(&mut l, &mut r));
    drop(engine);
    let (mut controller, engine) = engine_pair(make(1));
    controller.publish(make(2)).unwrap();
    drop(engine);
    assert!(controller.publish(make(3)).is_err());
    drop(controller);
}
#[test]
fn routing_latency_change_resets_incompatible_effect_and_edge_delay_history() {
    let make = |revision, latency| {
        routing_plan(
            revision,
            routing_impulses(),
            vec![
                track(1, vec![]),
                track(2, vec![latency_effect(201, latency, false, 1.0)]),
            ],
            vec![],
            vec![route_main(1, None), route_main(2, None)],
        )
    };
    let (mut controller, mut engine) = engine_pair(make(1, 137));
    engine.play(true);
    let mut l = [0.0; 256];
    let mut r = [0.0; 256];
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    controller.publish(make(2, 138)).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    // Program words are unchanged, so latency itself must invalidate both the
    // processor history, aligned dry and affected convergence ring.
    assert_eq!(l, [0.0; 256]);
    assert_eq!(controller.collect_retired(), 1);
}
#[test]
fn routing_connection_identity_endpoints_and_tap_changes_do_not_reuse_old_audio() {
    for change in 0..3 {
        let make = |revision| {
            let mut send = route_send(101, 1, 3, 1.0, RoutingTap::PreFader);
            if revision != 1 {
                match change {
                    0 => send.id = RoutingConnectionId::Send(102),
                    1 => send.source = 4,
                    _ => send.tap = RoutingTap::PostFader,
                }
            }
            let mut direct = route_main(1, None);
            direct.enabled = false;
            let mut delayed = route_main(2, Some(3));
            delayed.enabled = false;
            routing_plan(
                revision,
                vec![clip(1, 0, &[1.0])],
                vec![
                    track(1, vec![]),
                    track(2, vec![latency_effect(201, 137, false, 1.0)]),
                    track(3, vec![]),
                    track(4, vec![]),
                ],
                vec![3],
                vec![
                    direct,
                    delayed,
                    route_main(3, None),
                    route_main(4, None),
                    send,
                ],
            )
        };
        let (mut controller, mut engine) = engine_pair(make(1));
        engine.play(true);
        let mut l = [0.0; 256];
        let mut r = [0.0; 256];
        rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
        controller.publish(make(2)).unwrap();
        rt_scope(|| engine.process(&mut l, &mut r));
        assert_eq!(l, [0.0; 256]);
        assert_eq!(controller.collect_retired(), 1);
    }
}
#[test]
fn routing_tail_sums_per_bus_path_with_compensation_and_ten_second_cap() {
    let mut fx = latency_effect(101, 137, false, 1.0);
    fx.tail_frames = 100;
    let mut bus_fx = latency_effect(201, 137, false, 1.0);
    bus_fx.tail_frames = 200;
    let actual = routing_plan(
        1,
        vec![clip(1, 0, &[1.0])],
        vec![track(1, vec![fx]), track(2, vec![bus_fx])],
        vec![2],
        vec![route_main(1, Some(2)), route_main(2, None)],
    );
    assert_eq!(actual.end_frame(), 1 + 274 + 100 + 200);
    let mut fx = latency_effect(101, 137, false, 1.0);
    fx.tail_frames = 48_000 * 8;
    let mut bus_fx = latency_effect(201, 137, false, 1.0);
    bus_fx.tail_frames = 48_000 * 8;
    let capped = routing_plan(
        1,
        vec![clip(1, 0, &[1.0])],
        vec![track(1, vec![fx]), track(2, vec![bus_fx])],
        vec![2],
        vec![route_main(1, Some(2)), route_main(2, None)],
    );
    assert_eq!(capped.end_frame(), 1 + 480_000);
}

#[test]
fn routing_bus_insert_fault_discards_queued_output_but_keeps_other_track_sound() {
    struct LaterFault {
        calls: usize,
    }
    impl RtProcessor for LaterFault {
        fn process(
            &mut self,
            _: &ProcessContext,
            _: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            self.calls += 1;
            if self.calls == 2 {
                ProcessStatus::InvalidBlock
            } else {
                ProcessStatus::Ok
            }
        }
    }
    let fault = PreparedEffect {
        accepts_sidechain: false,
        device_id: 301,
        program_key: ProgramKey::new(vec![10]).unwrap(),
        bypassed: false,
        memory_bytes: 0,
        tail_frames: 0,
        latency_frames: 0,
        processor: Box::new(LaterFault { calls: 0 }),
    };
    let mut other = clip(2, 0, &[0.3; 512]);
    other.track_id = 2;
    let mut engine = AudioEngine::new(routing_plan(
        1,
        vec![clip(1, 0, &[0.7; 512]), other],
        vec![
            track(1, vec![]),
            track(2, vec![latency_effect(201, 137, false, 1.0)]),
            track(3, vec![fault]),
        ],
        vec![3],
        vec![
            route_main(1, Some(3)),
            route_main(2, None),
            route_main(3, None),
        ],
    ));
    engine.play(true);
    let mut l = [0.0; 256];
    let mut r = [0.0; 256];
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    // Bus fault must clear its previously queued master PDC history, avoiding
    // delayed leakage of the last valid bus block into this error block.
    rt_scope(|| engine.process(&mut l, &mut r));
    assert!(l[..73].iter().all(|sample| *sample == 0.0));
    assert!(l[73..].iter().all(|sample| *sample == 0.3));
    assert_eq!(engine.metrics().effect_failures, 1);
    assert_eq!(engine.metrics().invalid_blocks, 1);
}
#[test]
fn routing_finite_processor_output_overflow_is_silenced_and_export_observable() {
    struct Huge;
    impl RtProcessor for Huge {
        fn process(
            &mut self,
            _: &ProcessContext,
            audio: &mut AudioBlock<'_>,
            _: &[Event],
        ) -> ProcessStatus {
            audio.left.fill(f32::MAX);
            audio.right.fill(f32::MAX);
            ProcessStatus::Ok
        }
    }
    let huge = PreparedEffect {
        accepts_sidechain: false,
        device_id: 101,
        program_key: ProgramKey::new(vec![10]).unwrap(),
        bypassed: false,
        memory_bytes: 0,
        tail_frames: 0,
        latency_frames: 0,
        processor: Box::new(Huge),
    };
    let mut source = track(1, vec![huge]);
    source.gain = 16.0;
    let mut engine = AudioEngine::new(routing_plan(
        1,
        vec![],
        vec![source, track(2, vec![])],
        vec![2],
        vec![route_main(1, Some(2)), route_main(2, None)],
    ));
    engine.play(true);
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 64]);
    assert_eq!(r, [0.0; 64]);
    assert_eq!(engine.metrics().invalid_blocks, 1);
    assert_eq!(engine.metrics().effect_failures, 1);
}
#[test]
fn routing_bad_host_block_resets_all_pending_pdc_without_heap_and_preserves_clocks() {
    let mut engine = AudioEngine::new(routing_plan(
        1,
        routing_impulses(),
        vec![
            track(1, vec![]),
            track(2, vec![latency_effect(201, 137, false, 1.0)]),
        ],
        vec![],
        vec![route_main(1, None), route_main(2, None)],
    ));
    engine.play(true);
    let mut l = [0.0; 256];
    let mut r = [0.0; 256];
    rt_scope(|| engine.process(&mut l[..64], &mut r[..64]));
    let frame = engine.engine_frame();
    let position = engine.position();
    rt_scope(|| engine.process(&mut l[..63], &mut r[..64]));
    assert_eq!(engine.engine_frame(), frame);
    assert_eq!(engine.position(), position);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 256]);
    assert_eq!(r, [0.0; 256]);
    assert_eq!(engine.metrics().invalid_blocks, 1);
}
#[test]
fn routing_real_synth_sampler_and_drum_live_sources_share_the_bus_chain() {
    for kind in 0..3 {
        let make = |revision, gain| {
            live_plan(kind, revision, vec![note(20, 1, 0, 6000, 60)])
                .with_tracks(vec![track(2, vec![]), {
                    let mut bus = track(
                        3,
                        vec![effect(
                            301,
                            EffectProgram::Drive {
                                amount: 4.0,
                                mix: 1.0,
                            },
                            false,
                        )],
                    );
                    bus.gain = gain;
                    bus
                }])
                .unwrap()
                .with_routing(PreparedRouting {
                    sidechains: vec![],
                    bus_tracks: vec![3],
                    connections: vec![route_main(2, Some(3)), route_main(3, None)],
                })
                .unwrap()
        };
        let (mut controller, mut engine, mut sender, safety) = live_setup(make(1, 0.5));
        let (_, mut dry, mut dry_sender, dry_safety) =
            live_setup(live_plan(kind, 1, vec![note(20, 1, 0, 6000, 60)]));
        activate_live(&mut engine, &mut sender, &safety, 1);
        activate_live(&mut dry, &mut dry_sender, &dry_safety, 1);
        push_live(&mut sender, &safety, live_route(1), live_on(1));
        push_live(&mut dry_sender, &dry_safety, live_route(1), live_on(1));
        engine.play(true);
        dry.play(true);
        for phase in 0..3 {
            if phase == 1 {
                controller.publish(make(2, 0.25)).unwrap();
            }
            if phase == 2 {
                engine.play(false);
                dry.play(false);
            }
            let output = render_live(&mut engine, 257);
            let input = render_live(&mut dry, 257);
            let gain = if phase == 0 { 0.5 } else { 0.25 };
            for (actual, raw) in output.iter().zip(input) {
                assert_eq!(*actual, (4.0 * raw).tanh() * gain);
            }
            assert_eq!(safety.active_stream(), 1);
            assert_eq!(engine.metrics().invalid_blocks, 0);
        }
        assert_eq!(controller.collect_retired(), 1);
        push_live(&mut sender, &safety, live_route(1), live_off(1));
        push_live(&mut dry_sender, &dry_safety, live_route(1), live_off(1));
        let output = render_live(&mut engine, 2000);
        let input = render_live(&mut dry, 2000);
        for (actual, raw) in output.iter().zip(input) {
            assert_eq!(*actual, (4.0 * raw).tanh() * 0.25);
        }
    }
}

#[test]
fn maximal_routing_dag_64_tracks_256_connections_renders_without_allocations_or_frees() {
    let tracks = (1..=64)
        .map(|id| {
            track(
                id,
                if id == 1 || id == 32 {
                    vec![latency_effect(id * 100 + 1, 137, false, 1.0)]
                } else {
                    vec![]
                },
            )
        })
        .collect();
    let buses = (2..=64).collect();
    let mut connections: Vec<_> = (1..=64)
        .map(|id| route_main(id, (id != 64).then_some(id + 1)))
        .collect();
    connections.extend((1..=192).map(|id| {
        let mut send = route_send(id, 1, 64, 0.0, RoutingTap::PreFader);
        send.enabled = false;
        send
    }));
    let prepared = routing_plan(1, vec![clip(1, 0, &[1.0])], tracks, buses, connections);
    assert_eq!(prepared.master_latency_frames(), 274);
    assert_eq!(prepared.track_latency_frames(64), Some((274, 274)));
    // Zero gain/gated sends still need their137 samples of convergence PDC.
    assert_eq!(prepared.routing_memory_bytes(), (192 * 137 + 2 * 137) * 8);
    let output = render(AudioEngine::new(prepared), 4096, 4096);
    assert_eq!(output[274], [1.0; 2]);
    assert!(
        output
            .iter()
            .enumerate()
            .all(|(i, sample)| i == 274 || *sample == [0.0; 2])
    );
}

mod sidechains;

#[test]
fn repeated_capture_previews_preserve_real_synth_audio_and_boundary_resets() {
    let mut actual = synth_engine();
    let mut expected = synth_engine();
    actual.play(true);
    expected.play(true);
    actual.seek(TransportPosition(4000)); // normalises from beyond end on first sample
    expected.seek(TransportPosition(4000));
    let mut pass = 0;
    for frames in [1, 137, 128, 4096, 1518, 17, 256, 4096] {
        let before = (actual.position(), actual.engine_frame(), actual.metrics());
        let mut map = None;
        rt_scope(|| {
            for _ in 0..3 {
                map = Some(actual.capture_timeline(frames, pass).unwrap());
            }
        });
        let map = map.unwrap();
        assert_eq!(
            (actual.position(), actual.engine_frame(), actual.metrics()),
            before
        );
        let mut left = vec![0.; frames as usize];
        let mut right = left.clone();
        let mut ref_left = left.clone();
        let mut ref_right = left.clone();
        rt_scope(|| actual.process_current(&mut left, &mut right));
        rt_scope(|| expected.process_current(&mut ref_left, &mut ref_right));
        assert_eq!(left, ref_left);
        assert_eq!(right, ref_right);
        assert_eq!(actual.position(), map.next_transport());
        assert_eq!(
            (actual.position(), actual.engine_frame(), actual.metrics()),
            (
                expected.position(),
                expected.engine_frame(),
                expected.metrics()
            )
        );
        pass = map.next_pass();
    }
}
#[test]
fn capture_preview_does_not_consume_or_duplicate_live_notes_across_loops_seek_and_pause() {
    for kind in 0..3 {
        let (_, mut actual, mut tx, safety) =
            live_setup(live_plan(kind, 1, vec![note(20, 1, 137, 400, 60)]));
        let (_, mut expected, mut ref_tx, ref_safety) =
            live_setup(live_plan(kind, 1, vec![note(20, 1, 137, 400, 60)]));
        activate_live(&mut actual, &mut tx, &safety, 1);
        activate_live(&mut expected, &mut ref_tx, &ref_safety, 1);
        actual.play(true);
        expected.play(true);
        actual.set_loop(Some((137, 701)));
        expected.set_loop(Some((137, 701)));
        actual.seek(TransportPosition(600));
        expected.seek(TransportPosition(600));
        push_live(&mut tx, &safety, live_route(1), live_on(1));
        push_live(&mut ref_tx, &ref_safety, live_route(1), live_on(1));
        let mut pass = 0;
        for frames in [128, 4096, 100, 56] {
            let mut map = None;
            rt_scope(|| map = Some(actual.capture_timeline(frames as u32, pass).unwrap()));
            let map = map.unwrap();
            assert_eq!(
                render_live(&mut actual, frames),
                render_live(&mut expected, frames)
            );
            assert_eq!(actual.metrics(), expected.metrics());
            pass = map.next_pass();
        }
        push_live(&mut tx, &safety, live_route(1), live_off(1));
        push_live(&mut ref_tx, &ref_safety, live_route(1), live_off(1));
        actual.seek(TransportPosition(150));
        expected.seek(TransportPosition(150));
        rt_scope(|| {
            actual.capture_timeline(128, 0).unwrap();
        });
        assert_eq!(
            render_live(&mut actual, 128),
            render_live(&mut expected, 128)
        );
        actual.play(false);
        expected.play(false);
        assert!(actual.capture_timeline(128, 0).is_err());
        assert_eq!(
            render_live(&mut actual, 128),
            render_live(&mut expected, 128)
        );
        assert_eq!(actual.metrics(), expected.metrics());
    }
}

#[test]
fn loop_capture_preview_preserves_real_delay_tail_and_monitoring_runs_once_per_full_block() {
    use studio_audio_engine::capture_pair;
    use studio_realtime_contracts::{
        AudioInput, CaptureChannels, CaptureId, CaptureSpec, InputMonitorRoute,
    };
    let make = || {
        let mut monitored = track(1, vec![effect(101, short_delay(), false)]);
        monitored.accepts_audio_input = true;
        let mut engine = AudioEngine::new(effect_plan(1, vec![], vec![monitored]));
        engine.set_loop(Some((0, 17)));
        engine.play(true);
        engine
            .set_input_monitor(Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }))
            .unwrap();
        engine
    };
    let mut actual = make();
    let mut expected = make();
    let (mut capture, mut reader, _) = capture_pair(
        CaptureSpec {
            id: CaptureId(1),
            epoch: EngineEpoch(1),
            sample_rate: 48000,
            track: 1,
            channels: CaptureChannels::Stereo,
            loop_range: actual.loop_range(),
        },
        2,
    )
    .unwrap();
    let mut raw = [0.; 256];
    raw[0] = 1.;
    let mut frame = 0;
    for frames in [16, 32, 128, 256] {
        let mut left = vec![0.; frames];
        let mut right = left.clone();
        let mut ref_left = left.clone();
        let mut ref_right = left.clone();
        rt_scope(|| {
            let map = actual
                .capture_timeline(frames as u32, capture.next_pass())
                .unwrap();
            capture.process_timeline(
                AudioInput {
                    left: &raw[..frames],
                    right: &raw[..frames],
                },
                actual.engine_frame(),
                None,
                map,
            );
            actual.process_input_current(
                &mut left,
                &mut right,
                Some(AudioInput {
                    left: &raw[..frames],
                    right: &raw[..frames],
                }),
            );
        });
        rt_scope(|| {
            expected.process_input_current(
                &mut ref_left,
                &mut ref_right,
                Some(AudioInput {
                    left: &raw[..frames],
                    right: &raw[..frames],
                }),
            )
        });
        assert_eq!(left, ref_left);
        assert_eq!(right, ref_right);
        let block = reader.try_block().unwrap();
        assert_eq!(block.stamp().source_start.0, frame);
        assert_eq!(block.samples()[0], [raw[0]; 2]);
        reader.recycle(block).unwrap();
        if frame >= 48 {
            assert!(
                left.iter().any(|sample| *sample != 0.),
                "delay carries state across loops"
            );
        }
        frame += frames as u64;
        raw.fill(0.);
    }
}

#[test]
fn listening_clock_is_block_invariant_and_heap_free_on_short_loops_and_seek() {
    use studio_realtime_contracts::{MetronomeControl, MetronomeProgram};
    let program = MetronomeProgram::new(123456, 7, 8).unwrap();
    for range in [None, Some((17, 13701)), Some((0, 1))] {
        let generate = |quantum| {
            let mut engine =
                AudioEngine::new(plan(1, vec![]).with_metronome_program(program).unwrap());
            assert!(engine.metronome_available());
            assert!(engine.set_metronome(MetronomeControl::new(true, 350).unwrap()));
            engine.seek(TransportPosition(-17));
            engine.set_loop(range);
            render(engine, quantum, 60000)
        };
        let expected = generate(1);
        assert_eq!(generate(137), expected);
        assert_eq!(generate(4096), expected);
        if range != Some((0, 1)) {
            assert!(expected.iter().any(|f| f[0].abs() > 0.3));
        }
        assert!(expected.iter().all(|f| f[0] == f[1] && f[0].is_finite()));
    }
}

#[test]
fn listening_clock_defaults_off_and_pause_disable_do_not_change_transport_or_project() {
    use studio_realtime_contracts::MetronomeControl;
    let fresh = || AudioEngine::new(plan(1, vec![clip(1, 0, &[0.1; 512])]));
    let baseline = render(fresh(), 137, 512);
    assert!(baseline.iter().all(|f| *f == [0.1; 2]));
    let mut engine = fresh();
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| {
        assert!(engine.set_metronome(MetronomeControl::new(true, 200).unwrap()));
        engine.process(&mut l, &mut r);
    });
    assert_eq!(l, [0.0; 64]);
    assert_eq!(engine.position().0, 0);
    engine.play(true);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert!(l.iter().any(|&v| (v - 0.1).abs() > 0.15));
    let position = engine.position();
    let frame = engine.engine_frame();
    rt_scope(|| {
        assert!(engine.set_metronome(MetronomeControl::new(false, 200).unwrap()));
    });
    assert_eq!(engine.position(), position);
    assert_eq!(engine.engine_frame(), frame);
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.1; 64]);
    assert_eq!(engine.revision(), ProjectRevision(1));
    assert_eq!(render(fresh(), 137, 512), baseline);
}

#[test]
fn listening_clock_adopts_project_meter_without_heap_drop_and_retains_runtime_level() {
    use studio_realtime_contracts::{MetronomeControl, MetronomeProgram};
    let (mut controller, mut engine) = engine_pair(plan(1, vec![]));
    let control = MetronomeControl::new(true, 700).unwrap();
    assert!(engine.set_metronome(control));
    engine.play(true);
    engine.seek(TransportPosition(12000));
    let mut l = [0.0; 64];
    let mut r = [0.0; 64];
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(l, [0.0; 64]); // half a 4/4 pulse, outside its 10ms table
    controller
        .publish(
            plan(2, vec![])
                .with_metronome_program(MetronomeProgram::new(120000, 7, 8).unwrap())
                .unwrap(),
        )
        .unwrap();
    rt_scope(|| {
        engine.process(&mut [], &mut []);
        engine.seek(TransportPosition(12000));
        engine.process(&mut l, &mut r);
    });
    assert!(l.iter().any(|&v| v.abs() > 0.6));
    assert_eq!(engine.metronome_control(), control);
    assert_eq!(engine.revision(), ProjectRevision(2));
    assert_eq!(controller.collect_retired(), 1);
    rt_scope(|| {
        engine.seek(TransportPosition(12000));
        engine.play(false);
        engine.process(&mut l, &mut r);
    });
    assert_eq!(l, [0.0; 64]);
}

mod countin;

mod midi_capture;

mod launcher;

mod automation;

mod meters;

#[test]
fn a_cold_seek_keeps_the_attack_until_ready_and_never_blocks_capture_or_the_callback() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use studio_audio_engine::{PAGE_FRAMES, PageReader, PreparedSource};

    struct Slow(Arc<AtomicBool>);
    impl PageReader for Slow {
        fn frames(&self) -> usize {
            8 * PAGE_FRAMES
        }
        fn read(
            &mut self,
            start: usize,
            out: &mut [[f32; 2]],
            cancel: &AtomicBool,
        ) -> Result<(), String> {
            while start > 0 && !self.0.load(Ordering::Acquire) {
                if cancel.load(Ordering::Acquire) {
                    return Err("cancel".into());
                }
                std::thread::sleep(std::time::Duration::from_micros(100));
            }
            out.fill([0.; 2]);
            out[0] = [0.625, -0.125];
            Ok(())
        }
    }
    let paused = Arc::new(AtomicBool::new(false));
    let prepare = |rev| {
        let mut c = clip(1, 0, &[0.]);
        c.length_frames = (8 * PAGE_FRAMES) as u64;
        c.samples = PreparedSource::Paged {
            reader: 0,
            frames: c.length_frames as usize,
        };
        plan(rev, vec![c])
            .with_page_readers(vec![Box::new(Slow(paused.clone()))], &false.into())
            .unwrap()
    };
    let (mut owner, mut engine) = engine_pair(prepare(1));
    let at = TransportPosition((2 * PAGE_FRAMES) as i64);
    let mut l = [1.; 512];
    let mut r = l;
    rt_scope(|| {
        engine.play(true);
        engine.seek(at);
        engine.process(&mut l, &mut r);
    });
    assert_eq!(engine.position(), at);
    assert_eq!(engine.engine_frame().0, 512);
    assert!(l.iter().chain(&r).all(|s| *s == 0.));
    assert_eq!(engine.metrics().missing_frames, 0);
    paused.store(true, Ordering::Release);
    engine.wait_for_media(512, &false.into()).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!([l[0], r[0]], [0.625, -0.125]);
    assert_eq!(engine.position().0, at.0 + 512);
    assert_eq!(engine.metrics().missing_frames, 0);

    let mut edit = prepare(2);
    edit.prime_cursor(at.0, &false.into()).unwrap();
    owner.publish(edit).unwrap();
    rt_scope(|| engine.process(&mut l, &mut r));
    assert_eq!(engine.revision(), ProjectRevision(2));
    assert_eq!(engine.position().0, at.0 + 1024);
    assert_eq!(engine.metrics().missing_frames, 0);

    paused.store(false, Ordering::Release);
    let mut engine = AudioEngine::new(prepare(3));
    rt_scope(|| {
        engine.seek(at);
        engine.play(true);
        // Recording has agreed an explicit physical clock before DSP.
        let clock = engine.preview_block(512).unwrap();
        engine.process_clocked_input_current(&mut l, &mut r, None, clock);
    });
    assert_eq!(engine.position().0, at.0 + 512);
    assert_eq!(engine.metrics().missing_frames, 512);
    let mut engine = AudioEngine::new(prepare(4));
    rt_scope(|| {
        engine.seek(at);
        engine.play(true);
        for _ in 0..11 {
            engine.process(&mut l, &mut r);
        }
    });
    assert!(
        engine.position() > at,
        "a stalled reader must not freeze the transport"
    );
    paused.store(true, Ordering::Release);
}
