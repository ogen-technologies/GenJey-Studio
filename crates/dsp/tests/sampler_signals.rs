//! Signal fixtures are generated locally. Rust allocations AND frees are
//! observed on the callback thread; native allocations are not claimed covered.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use studio_dsp::sampler::{DrumPadConfig, DrumRack, SampleBank, Sampler, SamplerConfig};
use studio_realtime_contracts::{
    AudioBlock, EngineFrame, Event, MAX_BLOCK_FRAMES, ProcessContext, ProcessStatus, RtNoteHandle,
    RtProcessor, TransportPosition,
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
fn context(rate: u32, start: usize) -> ProcessContext {
    ProcessContext {
        engine_frame: EngineFrame(start as u64),
        transport: TransportPosition(start as i64),
        sample_rate: rate,
    }
}
fn id(note: u64) -> RtNoteHandle {
    RtNoteHandle { clip: 1, note }
}
fn on(offset: u32, note: u64, key: u8, velocity: u8, gain: f32) -> Event {
    Event::NoteOn {
        offset,
        id: id(note),
        key,
        velocity,
        gain,
    }
}
fn off(offset: u32, note: u64) -> Event {
    Event::NoteOff {
        offset,
        id: id(note),
    }
}
fn config(looping: bool) -> SamplerConfig {
    SamplerConfig {
        attack_ms: 0.5,
        release_ms: 1.0,
        looping,
        ..SamplerConfig::default()
    }
}
fn bank(rate: u32, frames: Vec<[f32; 2]>) -> SampleBank {
    SampleBank::new(rate, frames).unwrap()
}
fn constant() -> SampleBank {
    bank(8000, vec![[1.0, 1.0]; 128])
}
fn event_offset(event: Event) -> u32 {
    match event {
        Event::NoteOn { offset, .. }
        | Event::NoteOff { offset, .. }
        | Event::AllNotesOff { offset } => offset,
    }
}
fn with_offset(event: Event, offset: u32) -> Event {
    match event {
        Event::NoteOn {
            id,
            key,
            velocity,
            gain,
            ..
        } => Event::NoteOn {
            offset,
            id,
            key,
            velocity,
            gain,
        },
        Event::NoteOff { id, .. } => Event::NoteOff { offset, id },
        Event::AllNotesOff { .. } => Event::AllNotesOff { offset },
    }
}
fn render(
    mut processor: impl RtProcessor,
    rate: u32,
    events: &[Event],
    frames: usize,
    block: usize,
) -> Vec<[f32; 2]> {
    let mut output = Vec::with_capacity(frames);
    let mut left = vec![0.0; block];
    let mut right = vec![0.0; block];
    for start in (0..frames).step_by(block) {
        let count = block.min(frames - start);
        let events: Vec<_> = events
            .iter()
            .copied()
            .filter(|e| (start..start + count).contains(&(event_offset(*e) as usize)))
            .map(|e| with_offset(e, event_offset(e) - start as u32))
            .collect();
        let ctx = context(rate, start);
        let status = rt_scope(|| {
            processor.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left[..count],
                    right: &mut right[..count],
                },
                &events,
            )
        });
        assert_eq!(status, ProcessStatus::Ok);
        output.extend(
            left[..count]
                .iter()
                .zip(&right[..count])
                .map(|(&l, &r)| [l, r]),
        );
    }
    output
}

#[test]
fn observer_detects_real_rust_allocations_and_frees() {
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    IN_RT.with(|scope| scope.set(true));
    let guard = RtGuard;
    let value = std::hint::black_box(Box::new(123_u64));
    std::hint::black_box(*value);
    drop(value);
    drop(guard);
    assert!(ALLOCS.with(Cell::get) > 0);
    assert!(FREES.with(Cell::get) > 0);
}

#[test]
fn bank_and_preparation_bounds_are_enforced_before_rt() {
    for rate in [0, 7999, 192001] {
        assert!(SampleBank::new(rate, vec![[0.0; 2]; 2]).is_err());
    }
    assert!(SampleBank::new(8000, vec![[0.0; 2]]).is_err());
    assert!(SampleBank::new(8000, vec![[0.0; 2]; 480000]).is_ok());
    assert!(SampleBank::new(8000, vec![[0.0; 2]; 480001]).is_err());
    for value in [f32::NAN, f32::INFINITY, 16.1, -16.1] {
        assert!(SampleBank::new(8000, vec![[value, 0.0]; 2]).is_err());
    }
    let source = constant();
    for rate in [0, 7999, 192001] {
        assert!(Sampler::prepare(rate, source.clone(), config(false)).is_err());
    }
    for params in [
        SamplerConfig {
            root_key: 128,
            ..config(false)
        },
        SamplerConfig {
            attack_ms: 0.0,
            ..config(false)
        },
        SamplerConfig {
            release_ms: 10001.0,
            ..config(false)
        },
        SamplerConfig {
            gain: f32::NAN,
            ..config(false)
        },
        SamplerConfig {
            pan: 1.1,
            ..config(false)
        },
    ] {
        assert!(Sampler::prepare(8000, source.clone(), params).is_err());
    }
    assert!(DrumRack::prepare(8000, vec![]).is_err());
    let pad = DrumPadConfig {
        note: 60,
        sample: source.clone(),
        config: config(false),
    };
    assert!(DrumRack::prepare(8000, vec![pad.clone(), pad.clone()]).is_err());
    assert!(
        DrumRack::prepare(
            8000,
            vec![DrumPadConfig {
                note: 128,
                ..pad.clone()
            }]
        )
        .is_err()
    );
    let pads = (0..17)
        .map(|note| DrumPadConfig {
            note,
            ..pad.clone()
        })
        .collect();
    assert!(DrumRack::prepare(8000, pads).is_err());
}

#[test]
fn source_rate_pitch_and_linear_interpolation_have_known_samples() {
    let source = bank(8000, (0..8).map(|n| [n as f32, -(n as f32)]).collect());
    for (rate, key, step, attack) in [
        (8000, 60, 1.0, 4.0),
        (8000, 72, 2.0, 4.0),
        (8000, 48, 0.5, 4.0),
        (16000, 60, 0.5, 8.0),
    ] {
        let output = render(
            Sampler::prepare(rate, source.clone(), config(false)).unwrap(),
            rate,
            &[on(0, 1, key, 127, 1.0)],
            32,
            137,
        );
        for (frame, sample) in output.iter().enumerate() {
            let position = frame as f32 * step;
            let expected = if position >= 8.0 {
                0.0
            } else {
                position.min(7.0) * (frame as f32 / attack).min(1.0)
            };
            assert_eq!(sample[0], expected, "rate{rate}/key{key}/frame{frame}");
            assert_eq!(sample[1], -expected);
        }
    }
}

#[test]
fn transposition_across_44100_to_48000_produces_correct_fundamental() {
    let source = bank(
        44100,
        (0..4410)
            .map(|n| {
                let v = (std::f64::consts::TAU * 220.0 * n as f64 / 44100.0).sin() as f32;
                [v, v]
            })
            .collect(),
    );
    let output = render(
        Sampler::prepare(48000, source, config(true)).unwrap(),
        48000,
        &[on(0, 1, 72, 127, 1.0)],
        48000,
        4096,
    );
    let signal = &output[1000..];
    let crossings = signal
        .windows(2)
        .filter(|p| p[0][0] <= 0.0 && p[1][0] > 0.0)
        .count();
    let frequency = crossings as f64 * 48000.0 / signal.len() as f64;
    assert!((frequency - 440.0).abs() < 2.0, "{frequency}");
    assert!(
        signal
            .iter()
            .all(|s| s[0].is_finite() && s[0].abs() <= 1.00001)
    );
}

#[test]
fn one_shot_loop_onset_and_release_are_sample_exact() {
    let source = bank(8000, vec![[1.0; 2]; 16]);
    let events = [on(3, 1, 60, 127, 1.0), off(13, 1)];
    let shot = render(
        Sampler::prepare(8000, source.clone(), config(false)).unwrap(),
        8000,
        &events,
        40,
        256,
    );
    let looping = render(
        Sampler::prepare(8000, source, config(true)).unwrap(),
        8000,
        &events,
        40,
        137,
    );
    for frame in 0..40 {
        let attack = if frame < 3 {
            0.0
        } else {
            ((frame - 3) as f32 / 4.0).min(1.0)
        };
        let expected = if frame >= 13 {
            (1.0 - (frame - 13) as f32 / 8.0).max(0.0)
        } else {
            attack
        };
        assert_eq!(looping[frame], [expected; 2]);
        assert_eq!(
            shot[frame],
            if frame >= 19 { [0.0; 2] } else { [expected; 2] }
        );
    }
    let during_attack = render(
        Sampler::prepare(8000, constant(), config(true)).unwrap(),
        8000,
        &[on(0, 1, 60, 127, 1.0), off(2, 1)],
        16,
        1,
    );
    assert_eq!(during_attack[2], [0.5; 2]);
    assert_eq!(during_attack[3], [0.4375; 2]);
    assert_eq!(during_attack[10], [0.0; 2]);
}

#[test]
fn loop_boundary_interpolates_to_first_and_extreme_step_wraps_once() {
    let source = bank(8000, vec![[0.0, 0.0], [1.0, 1.0]]);
    let output = render(
        Sampler::prepare(8000, source, config(true)).unwrap(),
        8000,
        &[on(0, 1, 48, 127, 1.0)],
        12,
        256,
    );
    assert_eq!(&output[4..8], &[[0.0; 2], [0.5; 2], [1.0; 2], [0.5; 2]]);
    let source = bank(192000, vec![[1.0, -1.0], [2.0, -2.0]]);
    let params = SamplerConfig {
        root_key: 0,
        ..config(true)
    };
    let output = render(
        Sampler::prepare(8000, source, params).unwrap(),
        8000,
        &[on(0, 1, 127, 127, 1.0)],
        4096,
        4096,
    );
    assert!(
        output
            .iter()
            .all(|s| s[0].is_finite() && (0.0..=2.0).contains(&s[0]) && s[0] == -s[1])
    );
    assert!(output[4..].iter().all(|s| s[0] >= 1.0));
}

#[test]
fn same_key_notes_keep_identity_gain_pan_and_retrigger_independent() {
    let params = SamplerConfig {
        gain: 0.71,
        pan: 0.35,
        ..config(true)
    };
    let source = constant();
    let both = render(
        Sampler::prepare(8000, source.clone(), params).unwrap(),
        8000,
        &[on(0, 1, 60, 63, 0.37), on(0, 2, 60, 127, 0.83), off(25, 1)],
        80,
        137,
    );
    let first = render(
        Sampler::prepare(8000, source.clone(), params).unwrap(),
        8000,
        &[on(0, 1, 60, 63, 0.37), off(25, 1)],
        80,
        1,
    );
    let second = render(
        Sampler::prepare(8000, source.clone(), params).unwrap(),
        8000,
        &[on(0, 2, 60, 127, 0.83)],
        80,
        256,
    );
    for frame in 0..80 {
        for ch in 0..2 {
            assert!((both[frame][ch] - first[frame][ch] - second[frame][ch]).abs() < 1.0e-7);
        }
    }
    let unity = render(
        Sampler::prepare(8000, source, config(true)).unwrap(),
        8000,
        &[on(0, 1, 60, 127, 1.0)],
        16,
        256,
    );
    let coefficients = studio_dsp::pan_coefficients(0.35);
    for ch in 0..2 {
        assert!(
            (first[8][ch] - unity[8][ch] * (63.0 / 127.0) * 0.37 * 0.71 * coefficients[ch]).abs()
                < 1.0e-7
        );
    }
    let mut sampler = Sampler::prepare(8000, constant(), config(true)).unwrap();
    let ctx = context(8000, 0);
    let mut left = [0.0; 16];
    let mut right = [0.0; 16];
    assert_eq!(
        rt_scope(|| sampler.process(
            &ctx,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            &[on(0, 1, 60, 127, 1.0), on(8, 1, 60, 127, 1.0)]
        )),
        ProcessStatus::Ok
    );
    assert_eq!(left[8], 0.0);
    assert_eq!(left[12], 1.0);
    assert_eq!(sampler.stolen_voices(), 0);
}

fn make_rack() -> DrumRack {
    DrumRack::prepare(
        8000,
        vec![
            DrumPadConfig {
                note: 36,
                sample: bank(8000, vec![[1.0, 0.5]; 128]),
                config: SamplerConfig {
                    root_key: 36,
                    gain: 0.25,
                    pan: -1.0,
                    ..config(true)
                },
            },
            DrumPadConfig {
                note: 42,
                sample: bank(8000, vec![[-0.5, 1.0]; 128]),
                config: SamplerConfig {
                    root_key: 42,
                    gain: 0.5,
                    pan: 1.0,
                    ..config(true)
                },
            },
        ],
    )
    .unwrap()
}

#[test]
fn rack_mapping_pan_gain_unmapped_and_note_off_are_independent() {
    let mut rack = make_rack();
    let mut left = [0.0; 64];
    let mut right = [0.0; 64];
    let ctx = context(8000, 0);
    let events = [
        on(0, 1, 36, 127, 0.4),
        on(0, 2, 42, 63, 0.8),
        on(1, 3, 37, 127, 1.0),
        off(10, 1),
        off(11, 3),
    ];
    assert_eq!(
        rt_scope(|| rack.process(
            &ctx,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            &events
        )),
        ProcessStatus::Ok
    );
    assert_eq!(rack.unmapped_notes(), 1);
    assert_eq!(rack.stolen_voices(), 0);
    let expected_left = 0.25 * 0.4 * std::f32::consts::SQRT_2;
    let expected_right = (63.0 / 127.0) * 0.8 * 0.5 * std::f32::consts::SQRT_2;
    assert!((left[8] - expected_left).abs() < 1.0e-7);
    assert!((right[8] - expected_right).abs() < 1.0e-7);
    assert_eq!(left[18], 0.0);
    assert!((right[18] - expected_right).abs() < 1.0e-7);
    rt_scope(|| rack.reset());
    assert_eq!(
        rt_scope(|| rack.process(
            &ctx,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            &[]
        )),
        ProcessStatus::Ok
    );
    assert_eq!(left, [0.0; 64]);
    assert_eq!(right, [0.0; 64]);
    assert_eq!(rack.unmapped_notes(), 1);
}

#[test]
fn rack_polyphony_is_16_total_even_across_16_pads() {
    let source = constant();
    let pads = (0..16)
        .map(|i| DrumPadConfig {
            note: 36 + i,
            sample: source.clone(),
            config: SamplerConfig {
                root_key: 36 + i,
                ..config(true)
            },
        })
        .collect();
    let mut rack = DrumRack::prepare(8000, pads).unwrap();
    let events: Vec<_> = (1..=32)
        .map(|i| on(0, i, 36 + ((i - 1) % 16) as u8, 127, 1.0))
        .collect();
    let mut left = [0.0; 16];
    let mut right = [0.0; 16];
    let ctx = context(8000, 0);
    assert_eq!(
        rt_scope(|| rack.process(
            &ctx,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            &events
        )),
        ProcessStatus::Ok
    );
    assert_eq!(rack.stolen_voices(), 16);
    assert_eq!(left[8], 16.0);
    assert_eq!(right[8], 16.0);
    assert_eq!(
        rt_scope(|| rack.process(
            &ctx,
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            &[Event::AllNotesOff { offset: 0 }]
        )),
        ProcessStatus::Ok
    );
    assert_eq!(left, [0.0; 16]);
    assert_eq!(rack.stolen_voices(), 16);
}

#[test]
fn full_512_event_capacity_and_voice_replacement_execute_without_heap() {
    let source = constant();
    let mut sampler = Sampler::prepare(8000, source.clone(), config(true)).unwrap();
    let mut rack = DrumRack::prepare(
        8000,
        vec![DrumPadConfig {
            note: 60,
            sample: source,
            config: config(true),
        }],
    )
    .unwrap();
    let events: [Event; 512] = std::array::from_fn(|i| on(0, i as u64 + 1, 60, 127, 1.0));
    let mut left = [0.0; 16];
    let mut right = [0.0; 16];
    let ctx = context(8000, 0);
    for processor in [
        &mut sampler as &mut dyn RtProcessor,
        &mut rack as &mut dyn RtProcessor,
    ] {
        assert_eq!(
            rt_scope(|| processor.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &events
            )),
            ProcessStatus::Ok
        );
        assert_eq!(left[8], 16.0);
        assert_eq!(right[8], 16.0);
    }
    assert_eq!(sampler.stolen_voices(), 496);
    assert_eq!(rack.stolen_voices(), 496);
    assert_eq!(rack.unmapped_notes(), 0);
}

#[test]
fn sampler_and_rack_outputs_match_for_all_block_sizes_and_event_boundaries() {
    let source = bank(
        8000,
        (0..17)
            .map(|n| [n as f32 / 17.0, -(n as f32 / 34.0)])
            .collect(),
    );
    let events = [
        on(3, 1, 60, 100, 1.0),
        on(130, 2, 72, 63, 0.37),
        off(500, 1),
        off(500, 2),
        on(500, 3, 48, 127, 0.83),
        Event::AllNotesOff { offset: 1300 },
    ];
    let expected = render(
        Sampler::prepare(8000, source.clone(), config(true)).unwrap(),
        8000,
        &events,
        5000,
        1,
    );
    let rack_events = [
        on(3, 1, 36, 100, 1.0),
        on(130, 2, 42, 63, 0.37),
        off(500, 1),
        off(500, 2),
        on(500, 3, 36, 127, 0.83),
        Event::AllNotesOff { offset: 1300 },
    ];
    let rack_expected = render(make_rack(), 8000, &rack_events, 5000, 1);
    for block in [137, 256, 4096] {
        assert_eq!(
            render(
                Sampler::prepare(8000, source.clone(), config(true)).unwrap(),
                8000,
                &events,
                5000,
                block
            ),
            expected
        );
        assert_eq!(
            render(make_rack(), 8000, &rack_events, 5000, block),
            rack_expected
        );
    }
    assert!(expected[1300..].iter().all(|s| *s == [0.0; 2]));
}

#[test]
fn huge_invalid_buffers_events_context_and_empty_blocks_are_bounded() {
    let mut processors: [Box<dyn RtProcessor>; 2] = [
        Box::new(Sampler::prepare(8000, constant(), config(true)).unwrap()),
        Box::new(make_rack()),
    ];
    let mut left = vec![3.0; 1_000_000];
    let mut right = vec![7.0; 1_000_000];
    let ctx = context(8000, 0);
    let excessive = vec![on(0, 1, 60, 127, 1.0); 1_000_000];
    for processor in &mut processors {
        for (l, r) in [
            (1_000_000, 1_000_000),
            (1_000_000, 1),
            (2, 1_000_000),
            (0, 1_000_000),
        ] {
            left.fill(3.0);
            right.fill(7.0);
            let status = rt_scope(|| {
                processor.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left[..l],
                        right: &mut right[..r],
                    },
                    &[],
                )
            });
            assert_eq!(status, ProcessStatus::InvalidBlock);
            for (samples, sentinel) in [(&left[..l], 3.0), (&right[..r], 7.0)] {
                assert!(
                    samples[..samples.len().min(MAX_BLOCK_FRAMES)]
                        .iter()
                        .all(|s| *s == 0.0)
                );
                assert!(
                    samples[samples.len().min(MAX_BLOCK_FRAMES)..]
                        .iter()
                        .all(|s| *s == sentinel)
                );
            }
        }
        assert_eq!(
            rt_scope(|| processor.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut [],
                    right: &mut []
                },
                &[]
            )),
            ProcessStatus::Ok
        );
        for events in [
            excessive.as_slice(),
            &[on(64, 1, 36, 127, 1.0)],
            &[on(0, 1, 36, 127, f32::NAN)],
            &[on(0, 1, 36, 0, 1.0)],
            &[on(0, 1, 255, 127, 1.0)],
            &[on(0, 0, 36, 127, 1.0)],
            &[on(0, 1, 36, 127, 1.0), off(0, 1)],
            &[on(0, 2, 36, 127, 1.0), on(0, 1, 36, 127, 1.0)],
        ] {
            assert_eq!(
                rt_scope(|| processor.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left[..64],
                        right: &mut right[..64]
                    },
                    &[on(0, 1, 36, 127, 1.0)]
                )),
                ProcessStatus::Ok
            );
            let status = rt_scope(|| {
                processor.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left[..64],
                        right: &mut right[..64],
                    },
                    events,
                )
            });
            assert_eq!(status, ProcessStatus::InvalidBlock);
            assert_eq!(left[..64], [0.0; 64]);
            assert_eq!(
                rt_scope(|| processor.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left[..64],
                        right: &mut right[..64]
                    },
                    &[]
                )),
                ProcessStatus::Ok
            );
            assert_eq!(left[..64], [0.0; 64]);
        }
        let wrong = ProcessContext {
            sample_rate: 48000,
            ..ctx
        };
        assert_eq!(
            rt_scope(|| processor.process(
                &wrong,
                &mut AudioBlock {
                    left: &mut left[..64],
                    right: &mut right[..64]
                },
                &[]
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(
            rt_scope(|| processor.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut [],
                    right: &mut []
                },
                &[on(0, 1, 36, 127, 1.0)]
            )),
            ProcessStatus::InvalidBlock
        );
        rt_scope(|| processor.reset());
    }
}
