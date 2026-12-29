//! Real engine adoption with internal processors; allocator observes this thread.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use studio_audio_engine::{
    AudioEngine, PreparedInstrument, PreparedNote, ProgramKey, RenderPlan, engine_pair,
};
use studio_dsp::{
    sampler::{DrumPadConfig, DrumRack, SampleBank, Sampler, SamplerConfig},
    synth::{SubtractiveSynth, SynthConfig, SynthWaveform},
};
use studio_realtime_contracts::{EngineEpoch, ProjectRevision, RtNoteHandle, RtProcessor};
thread_local! {
    static OBSERVE: Cell<bool> = const { Cell::new(false) };
    static ALLOC: Cell<usize> = const { Cell::new(0) };
    static FREE: Cell<usize> = const { Cell::new(0) };
}
struct Alloc;
fn count(free: bool) {
    OBSERVE.with(|o| {
        if o.get() {
            if free {
                FREE.with(|n| n.set(n.get() + 1));
            } else {
                ALLOC.with(|n| n.set(n.get() + 1));
            }
        }
    });
}
// SAFETY: The observer delegates every operation and original layout to System.
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(false);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count(false);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count(false);
        count(true);
        unsafe { System.realloc(p, l, n) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count(true);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Alloc = Alloc;
struct RtGuard;
impl Drop for RtGuard {
    fn drop(&mut self) {
        OBSERVE.with(|observe| observe.set(false));
    }
}
fn rt(run: impl FnOnce()) {
    ALLOC.with(|n| n.set(0));
    FREE.with(|n| n.set(0));
    OBSERVE.with(|o| o.set(true));
    let guard = RtGuard;
    run();
    drop(guard);
    assert_eq!(ALLOC.with(Cell::get), 0);
    assert_eq!(FREE.with(Cell::get), 0);
}
fn processor(kind: u32) -> Box<dyn RtProcessor> {
    if kind == 0 {
        return Box::new(
            SubtractiveSynth::prepare(
                48000,
                SynthConfig {
                    waveform: SynthWaveform::Sine,
                    attack_ms: 40.0,
                    decay_ms: 0.5,
                    sustain: 1.0,
                    release_ms: 5.0,
                    ..SynthConfig::default()
                },
            )
            .unwrap(),
        );
    }
    let frames = (0..257)
        .map(|i| {
            let s = (i as f32 * 0.13).sin() * 0.4;
            [s, -s]
        })
        .collect();
    let bank = SampleBank::new(48000, frames).unwrap();
    let config = SamplerConfig {
        root_key: 60,
        looping: true,
        attack_ms: 40.0,
        release_ms: 5.0,
        ..SamplerConfig::default()
    };
    if kind == 1 {
        Box::new(Sampler::prepare(48000, bank, config).unwrap())
    } else {
        Box::new(
            DrumRack::prepare(
                48000,
                vec![DrumPadConfig {
                    note: 60,
                    sample: bank,
                    config,
                }],
            )
            .unwrap(),
        )
    }
}
fn note(clip: u64, id: u64) -> PreparedNote {
    PreparedNote {
        id: RtNoteHandle { clip, note: id },
        key: 60,
        velocity: 100,
        gain: 0.37,
        start: 0,
        end: 8000,
    }
}
fn plan(kind: u32, revision: u64, notes: Vec<PreparedNote>) -> RenderPlan {
    RenderPlan::with_instruments(
        ProjectRevision(revision),
        EngineEpoch(1),
        48000,
        vec![],
        vec![PreparedInstrument {
            track_id: 1,
            device_id: 2,
            program_key: ProgramKey::synth([kind; 8]),
            gain: 1.0,
            pan: 0.0,
            muted: false,
            notes,
            processor: processor(kind),
            end_frame: 9000,
        }],
    )
    .unwrap()
}
fn compare(a: &mut AudioEngine, b: &mut AudioEngine, n: usize) {
    let (mut l, mut r, mut x, mut y) = ([0.0; 256], [0.0; 256], [0.0; 256], [0.0; 256]);
    rt(|| a.process(&mut l[..n], &mut r[..n]));
    b.process(&mut x[..n], &mut y[..n]);
    assert_eq!(l[..n], x[..n]);
    assert_eq!(r[..n], y[..n]);
}
#[test]
fn internal_instruments_keep_held_phase_through_identity_adoption_pause_undo_redo_and_noteoff_without_rt_heap_work()
 {
    for kind in 0..3 {
        let initial = vec![note(1, 10), note(1, 11), note(2, 10)];
        let (mut control, mut engine) = engine_pair(plan(kind, 1, initial.clone()));
        let mut reference = AudioEngine::new(plan(kind, 1, initial.clone()));
        engine.play(true);
        reference.play(true);
        for _ in 0..12 {
            compare(&mut engine, &mut reference, 137);
        }
        let detached = vec![note(1, 20), note(1, 21), note(2, 10)];
        control.publish(plan(kind, 2, detached.clone())).unwrap();
        compare(&mut engine, &mut reference, 137);
        assert_eq!(engine.revision(), ProjectRevision(2));
        assert_eq!(control.collect_retired(), 1);
        engine.play(false);
        reference.play(false);
        compare(&mut engine, &mut reference, 137);
        control.publish(plan(kind, 3, initial)).unwrap();
        rt(|| engine.process(&mut [], &mut []));
        compare(&mut engine, &mut reference, 137);
        engine.play(true);
        reference.play(true);
        compare(&mut engine, &mut reference, 137);
        control.collect_retired();
        control.publish(plan(kind, 4, detached)).unwrap();
        compare(&mut engine, &mut reference, 137);
        control.collect_retired();
        for _ in 0..70 {
            compare(&mut engine, &mut reference, 137);
        }
        let (mut l, mut r) = ([1.0; 256], [1.0; 256]);
        engine.process(&mut l, &mut r);
        assert!(
            l.iter().chain(&r).all(|s| *s == 0.0),
            "new NoteOff must release every transferred voice, kind{kind}"
        );
        assert_eq!(engine.metrics().invalid_blocks, 0);
    }
}
#[test]
fn differing_music_or_clip_never_uses_identity_transfer() {
    for kind in 0..3 {
        for field in 0..6 {
            let initial = note(1, 10);
            let (mut control, mut engine) = engine_pair(plan(kind, 1, vec![initial]));
            let mut unchanged = AudioEngine::new(plan(kind, 1, vec![initial]));
            engine.play(true);
            unchanged.play(true);
            for _ in 0..12 {
                compare(&mut engine, &mut unchanged, 137);
            }
            let mut changed = note(1, 20);
            match field {
                0 => changed.id.clip = 2,
                1 => changed.end += 137,
                2 => changed.start = 1,
                3 => changed.key = 61,
                4 => changed.velocity = 99,
                _ => changed.gain = 0.4,
            }
            control.publish(plan(kind, 2, vec![changed])).unwrap();
            let (mut l, mut r, mut x, mut y) = ([0.0; 137], [0.0; 137], [0.0; 137], [0.0; 137]);
            rt(|| engine.process(&mut l, &mut r));
            unchanged.process(&mut x, &mut y);
            assert!(
                l != x || r != y,
                "kind{kind} field{field} unexpectedly retained voice"
            );
            control.collect_retired();
        }
    }
}

#[test]
fn exact_id_owner_is_reserved_before_matching_an_identical_overlapping_note() {
    for kind in 0..3 {
        let initial = vec![note(1, 10), note(1, 11)];
        let (mut control, mut engine) = engine_pair(plan(kind, 1, initial.clone()));
        let (mut reference_control, mut reference) = engine_pair(plan(kind, 1, initial));
        engine.play(true);
        reference.play(true);
        for _ in 0..12 {
            compare(&mut engine, &mut reference, 137);
        }
        let mut changed = note(1, 10);
        changed.key = 61;
        control
            .publish(plan(kind, 2, vec![note(1, 20), changed]))
            .unwrap();
        reference_control
            .publish(plan(kind, 2, vec![note(1, 11), changed]))
            .unwrap();
        for _ in 0..20 {
            compare(&mut engine, &mut reference, 137);
        }
        control.collect_retired();
        reference_control.collect_retired();
    }
}
