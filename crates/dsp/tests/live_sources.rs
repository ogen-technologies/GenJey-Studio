//! Signal fixtures are generated locally. Rust allocations AND frees are
//! observed on the callback thread; native allocations are not claimed covered.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use studio_dsp::sampler::{DrumPadConfig, DrumRack, SampleBank, Sampler, SamplerConfig};
use studio_dsp::synth::{SubtractiveSynth, SynthConfig, SynthWaveform};
use studio_realtime_contracts::{
    AudioBlock, EngineFrame, Event, LiveEvent, LiveNoteHandle, MAX_BLOCK_FRAMES, ProcessContext,
    ProcessStatus, RtNoteHandle, RtProcessor, TransportPosition,
};

thread_local! {
    static IN_RT: Cell<bool> = const {Cell::new(false)};
    static ALLOCS: Cell<usize> = const {Cell::new(0)};
    static FREES: Cell<usize> = const {Cell::new(0)};
}
struct Observer;
unsafe impl GlobalAlloc for Observer {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: forward the caller's exact valid layout.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: forward the caller's exact valid layout.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        IN_RT.with(|scope| {
            if scope.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
                FREES.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: caller guarantees the old allocation and new size are valid.
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        IN_RT.with(|scope| {
            if scope.get() {
                FREES.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: caller guarantees ptr/layout identify the live allocation.
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Observer = Observer;
struct RtGuard;
impl Drop for RtGuard {
    fn drop(&mut self) {
        IN_RT.with(|scope| scope.set(false));
    }
}
fn rt_scope<T>(run: impl FnOnce() -> T) -> T {
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    IN_RT.with(|scope| scope.set(true));
    let guard = RtGuard;
    let result = run();
    drop(guard);
    assert_eq!(ALLOCS.with(Cell::get), 0, "RT Rust allocations");
    assert_eq!(FREES.with(Cell::get), 0, "RT Rust frees");
    result
}

const RATE: u32 = 8000;
fn context() -> ProcessContext {
    ProcessContext {
        engine_frame: EngineFrame(0),
        transport: TransportPosition(0),
        sample_rate: RATE,
    }
}
fn sid(n: u64) -> RtNoteHandle {
    RtNoteHandle { clip: 1, note: n }
}
fn lid(n: u64) -> LiveNoteHandle {
    LiveNoteHandle {
        stream: 1,
        occurrence: n,
    }
}
fn son(n: u64) -> Event {
    Event::NoteOn {
        offset: 0,
        id: sid(n),
        key: 60,
        velocity: 127,
        gain: 1.0,
    }
}
fn lon(n: u64) -> LiveEvent {
    LiveEvent::NoteOn {
        offset: 0,
        id: lid(n),
        key: 60,
        velocity: 127,
    }
}
fn loff(n: u64) -> LiveEvent {
    LiveEvent::NoteOff {
        offset: 0,
        id: lid(n),
    }
}
enum Instrument {
    Synth(SubtractiveSynth),
    Sampler(Sampler),
    Rack(DrumRack),
}
impl Instrument {
    fn prepare(kind: usize) -> Self {
        let config = SamplerConfig {
            attack_ms: 0.5,
            release_ms: 1.0,
            looping: true,
            ..SamplerConfig::default()
        };
        match kind {
            0 => Self::Synth(
                SubtractiveSynth::prepare(
                    RATE,
                    SynthConfig {
                        waveform: SynthWaveform::Square,
                        attack_ms: 0.5,
                        decay_ms: 0.5,
                        sustain: 1.0,
                        release_ms: 1.0,
                        cutoff_hz: 3000.0,
                        gain: 0.2,
                    },
                )
                .unwrap(),
            ),
            1 => Self::Sampler(
                Sampler::prepare(
                    RATE,
                    SampleBank::new(RATE, vec![[1.0; 2]; 97]).unwrap(),
                    config,
                )
                .unwrap(),
            ),
            _ => Self::Rack(
                DrumRack::prepare(
                    RATE,
                    vec![DrumPadConfig {
                        note: 60,
                        sample: SampleBank::new(RATE, vec![[1.0; 2]; 97]).unwrap(),
                        config,
                    }],
                )
                .unwrap(),
            ),
        }
    }
    fn processor(&mut self) -> &mut dyn RtProcessor {
        match self {
            Self::Synth(x) => x,
            Self::Sampler(x) => x,
            Self::Rack(x) => x,
        }
    }
    fn stolen(&self) -> u64 {
        match self {
            Self::Synth(x) => x.stolen_voices(),
            Self::Sampler(x) => x.stolen_voices(),
            Self::Rack(x) => x.stolen_voices(),
        }
    }
    fn render(
        &mut self,
        seq: &[Event],
        live: &[LiveEvent],
        running: bool,
        frames: usize,
    ) -> Vec<f32> {
        let mut left = vec![0.0; frames];
        let mut right = vec![0.0; frames];
        let status = rt_scope(|| {
            self.processor().process_sources(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right,
                },
                seq,
                live,
                running,
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
        assert_eq!(left, right);
        left
    }
}
fn close(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert!((a - b).abs() < 0.000002, "{a} vs {b}");
    }
}

#[test]
fn causal_equal_offset_on_off_is_not_sorted_into_a_stuck_voice() {
    for kind in 0..3 {
        let mut dsp = Instrument::prepare(kind);
        assert_eq!(
            dsp.render(&[], &[lon(1), loff(1)], false, 64),
            vec![0.0; 64]
        );
        assert_eq!(dsp.render(&[], &[], false, 64), vec![0.0; 64]);
        assert!(
            dsp.render(&[], &[loff(2), lon(2)], false, 64)
                .iter()
                .any(|x| *x != 0.0)
        );
        assert_eq!(&dsp.render(&[], &[loff(2)], false, 64)[8..], &[0.0; 56]);
    }
}
#[test]
fn pause_freezes_sequence_including_release_while_live_keeps_playing() {
    for kind in 0..3 {
        let mut combined = Instrument::prepare(kind);
        let mut sequence = Instrument::prepare(kind);
        let mut live = Instrument::prepare(kind);
        let expected: Vec<_> = sequence
            .render(&[son(1)], &[], true, 64)
            .iter()
            .zip(live.render(&[], &[lon(1)], false, 64))
            .map(|(a, b)| a + b)
            .collect();
        close(&combined.render(&[son(1)], &[lon(1)], true, 64), &expected);
        let off = Event::NoteOff {
            offset: 0,
            id: sid(1),
        };
        let expected: Vec<_> = sequence
            .render(&[off], &[], true, 2)
            .iter()
            .zip(live.render(&[], &[], false, 2))
            .map(|(a, b)| a + b)
            .collect();
        close(&combined.render(&[off], &[], true, 2), &expected);
        close(
            &combined.render(&[], &[], false, 257),
            &live.render(&[], &[], false, 257),
        );
        let expected: Vec<_> = sequence
            .render(&[], &[], true, 64)
            .iter()
            .zip(live.render(&[], &[], false, 64))
            .map(|(a, b)| a + b)
            .collect();
        close(&combined.render(&[], &[], true, 64), &expected);
    }
}
#[test]
fn namespaces_partial_resets_and_unison_occurrences_are_independent() {
    for kind in 0..3 {
        let mut dsp = Instrument::prepare(kind);
        let mut seq = Instrument::prepare(kind);
        let mut live = Instrument::prepare(kind);
        dsp.render(&[son(1)], &[lon(1)], true, 64);
        seq.render(&[son(1)], &[], true, 64);
        live.render(&[], &[lon(1)], true, 64);
        rt_scope(|| dsp.processor().reset_live());
        close(
            &dsp.render(&[], &[], true, 64),
            &seq.render(&[], &[], true, 64),
        );
        dsp.render(&[], &[lon(1)], true, 32);
        let mut reference = Instrument::prepare(kind);
        reference.render(&[], &[lon(1)], true, 32);
        rt_scope(|| dsp.processor().reset_sequence());
        close(
            &dsp.render(&[], &[], true, 64),
            &reference.render(&[], &[], true, 64),
        );
        dsp.render(&[], &[lon(2)], true, 32);
        reference.render(&[], &[], true, 32);
        let released = dsp.render(&[], &[loff(2)], true, 64);
        let continued = reference.render(&[], &[], true, 64);
        close(&released[8..], &continued[8..]);
        rt_scope(|| dsp.processor().reset());
        assert_eq!(dsp.render(&[], &[], true, 64), vec![0.0; 64]);
    }
}
#[test]
fn global_pool_and_full_576_events_have_no_heap_operations() {
    for kind in 0..3 {
        let mut dsp = Instrument::prepare(kind);
        let seq: [Event; 16] = std::array::from_fn(|i| son(i as u64 + 1));
        dsp.render(&seq, &[], true, 32);
        let live: [LiveEvent; 16] = std::array::from_fn(|i| lon(i as u64 + 1));
        let mixed = dsp.render(&[], &live, true, 32);
        assert_eq!(dsp.stolen(), 16);
        let mut reference = Instrument::prepare(kind);
        close(&mixed, &reference.render(&[], &live, true, 32));
        rt_scope(|| dsp.processor().reset());
        let seq: [Event; 512] = std::array::from_fn(|i| {
            if i < 256 {
                Event::NoteOff {
                    offset: 0,
                    id: sid(i as u64 + 1),
                }
            } else {
                son(i as u64 - 255)
            }
        });
        let live: [LiveEvent; 64] = std::array::from_fn(|i| lon(i as u64 + 1));
        assert!(dsp.render(&seq, &live, true, 64).iter().any(|x| *x != 0.0));
        assert_eq!(dsp.stolen(), 16 + 240 + 64);
    }
}
#[test]
fn live_offsets_match_variable_blocks_and_sequence_runs_before_live() {
    for kind in 0..3 {
        let events = [
            LiveEvent::NoteOn {
                offset: 7,
                id: lid(1),
                key: 60,
                velocity: 127,
            },
            LiveEvent::NoteOff {
                offset: 31,
                id: lid(1),
            },
        ];
        let mut whole = Instrument::prepare(kind);
        let expected = whole.render(&[], &events, false, 64);
        let mut split = Instrument::prepare(kind);
        let mut actual = split.render(&[], &[], false, 7);
        actual.extend(split.render(&[], &[lon(1)], false, 24));
        actual.extend(split.render(&[], &[loff(1)], false, 33));
        assert_eq!(actual, expected);
        let mut dsp = Instrument::prepare(kind);
        let seq: [Event; 16] = std::array::from_fn(|i| son(i as u64 + 1));
        let with_live = dsp.render(&seq, &[lon(1)], true, 32);
        assert_eq!(dsp.stolen(), 1);
        let mut independent = Instrument::prepare(kind);
        let seq: [Event; 15] = std::array::from_fn(|i| son(i as u64 + 2));
        close(&with_live, &independent.render(&seq, &[lon(1)], true, 32));
    }
}
#[test]
fn malformed_live_dimensions_events_and_paused_sequence_errors_are_bounded() {
    for kind in 0..3 {
        let mut dsp = Instrument::prepare(kind);
        dsp.render(&[], &[lon(1)], false, 64);
        let bad = [LiveEvent::NoteOn {
            offset: 0,
            id: lid(2),
            key: 128,
            velocity: 1,
        }];
        let many = vec![loff(1); 1_000_000];
        let malformed = [
            LiveEvent::NoteOff {
                offset: 0,
                id: LiveNoteHandle {
                    stream: 0,
                    occurrence: 1,
                },
            },
            LiveEvent::NoteOff {
                offset: 0,
                id: LiveNoteHandle {
                    stream: 1,
                    occurrence: 0,
                },
            },
        ];
        for live in [&bad[..], &many[..], &malformed[..1], &malformed[1..]] {
            let mut l = [1.0; 64];
            let mut r = [1.0; 64];
            assert_eq!(
                rt_scope(|| dsp.processor().process_sources(
                    &context(),
                    &mut AudioBlock {
                        left: &mut l,
                        right: &mut r
                    },
                    &[],
                    live,
                    false
                )),
                ProcessStatus::InvalidBlock
            );
            assert_eq!(l, [0.0; 64]);
        }
        let mut l = vec![7.0; 100_000];
        let mut r = vec![9.0; 110_000];
        assert_eq!(
            rt_scope(|| dsp.processor().process_sources(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[],
                &[],
                false
            )),
            ProcessStatus::InvalidBlock
        );
        assert!(l[..MAX_BLOCK_FRAMES].iter().all(|x| *x == 0.0));
        assert!(l[MAX_BLOCK_FRAMES..].iter().all(|x| *x == 7.0));
        let mut l = [1.0; 1];
        let mut r = [1.0; 1];
        assert_eq!(
            rt_scope(|| dsp.processor().process_sources(
                &context(),
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                &[son(1)],
                &[],
                false
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(dsp.render(&[], &[], true, 64), vec![0.0; 64]);
        assert_eq!(
            rt_scope(|| dsp.processor().process_sources(
                &context(),
                &mut AudioBlock {
                    left: &mut [],
                    right: &mut []
                },
                &[],
                &[],
                false
            )),
            ProcessStatus::Ok
        );
    }
}

#[test]
fn held_prefix_freezes_existing_sequence_releases_but_live_runs_on_full_block() {
    use studio_realtime_contracts::SequenceRunWindow;
    for kind in 0..3 {
        let mut whole = Instrument::prepare(kind);
        let mut split = Instrument::prepare(kind);
        assert_eq!(
            whole.render(&[son(1)], &[lon(1)], true, 64),
            split.render(&[son(1)], &[lon(1)], true, 64)
        );
        let off = Event::NoteOff {
            offset: 0,
            id: sid(1),
        };
        assert_eq!(
            whole.render(&[off], &[], true, 2),
            split.render(&[off], &[], true, 2)
        );
        let mut expected = split.render(&[], &[], false, 31);
        expected.extend(split.render(&[], &[], true, 106));
        let mut left = [0.; 137];
        let mut right = [0.; 137];
        assert_eq!(
            rt_scope(|| whole.processor().process_sources_window(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &[],
                &[],
                SequenceRunWindow::new(137, 31).unwrap()
            )),
            ProcessStatus::Ok
        );
        assert_eq!(left.as_slice(), expected);
        assert_eq!(left, right);
        let bad = [son(2)];
        assert_eq!(
            rt_scope(|| whole.processor().process_sources_window(
                &context(),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &bad,
                &[],
                SequenceRunWindow::new(137, 31).unwrap()
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(left, [0.; 137]);
    }
}
