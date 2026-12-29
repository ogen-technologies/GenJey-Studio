//! Actual click signals and an independent rational/per-sample clock oracle.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use studio_dsp::metronome::Metronome;
use studio_realtime_contracts::{
    AudioBlock, CaptureLoop, EngineEpoch, EngineFrame, Event, MAX_BLOCK_FRAMES, MetronomeProgram,
    ProcessContext, ProcessSpec, ProcessStatus, RtProcessor, TransportPosition,
};
thread_local! {
    static RT:Cell<bool> = const {Cell::new(false)};
    static HEAP:Cell<(usize,usize)> = const {Cell::new((0,0))};
}
struct Alloc;
fn allocation(free: bool) {
    RT.with(|rt| {
        if rt.get() {
            HEAP.with(|heap| {
                let (a, f) = heap.get();
                heap.set(if free { (a, f + 1) } else { (a + 1, f) });
            })
        }
    });
}
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        allocation(false);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        allocation(false);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        allocation(true);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        allocation(false);
        allocation(true);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Alloc = Alloc;
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        RT.with(|rt| rt.set(false));
    }
}
fn rt<T>(f: impl FnOnce() -> T) -> T {
    HEAP.with(|heap| heap.set((0, 0)));
    RT.with(|rt| rt.set(true));
    let guard = Guard;
    let value = f();
    drop(guard);
    assert_eq!(
        HEAP.with(Cell::get),
        (0, 0),
        "Rust RT allocations and frees"
    );
    value
}
fn spec(rate: u32, max: usize) -> ProcessSpec {
    ProcessSpec {
        sample_rate: rate,
        max_block_frames: max,
        epoch: EngineEpoch(1),
    }
}
fn ctx(rate: u32, position: i64) -> ProcessContext {
    ProcessContext {
        sample_rate: rate,
        transport: TransportPosition(position),
        engine_frame: EngineFrame(300000),
    }
}
fn range(start: i64, end: i64) -> CaptureLoop {
    CaptureLoop {
        start: TransportPosition(start),
        end: TransportPosition(end),
    }
}
fn samples(
    metro: &mut Metronome,
    rate: u32,
    start: i64,
    frames: usize,
    loop_range: Option<CaptureLoop>,
) -> Vec<f32> {
    let mut left = vec![99.; frames];
    let mut right = left.clone();
    assert_eq!(
        rt(|| metro.render(
            &ctx(rate, start),
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            loop_range
        )),
        ProcessStatus::Ok
    );
    assert_eq!(left, right);
    left
}
// Derives frame positions directly from rational minute/denominator units.
// No BeatTime, pulse_frame, pulse_at_or_before or TransportCursor is called.
fn reference_pulse(pulse: i64, rate: u32, tempo: u32, den: u8) -> i64 {
    let n = i128::from(pulse) * i128::from(rate) * 240000;
    let d = i128::from(tempo) * i128::from(den);
    (((n.abs() + d / 2) / d) * n.signum()) as i64
}
fn tables(rate: u32) -> (Vec<f32>, Vec<f32>) {
    let mut metro =
        Metronome::prepare(&spec(rate, MAX_BLOCK_FRAMES), MetronomeProgram::default()).unwrap();
    let frames = rate as usize / 100;
    let accent = samples(&mut metro, rate, 0, frames, None);
    let ordinary = samples(
        &mut metro,
        rate,
        reference_pulse(1, rate, 120000, 4),
        frames,
        None,
    );
    (accent, ordinary)
}
fn oracle(
    start: i64,
    frames: usize,
    rate: u32,
    program: MetronomeProgram,
    loop_range: Option<CaptureLoop>,
) -> Vec<f32> {
    let (accent, ordinary) = tables(rate);
    let (num, den) = program.time_signature();
    let pulses: Vec<_> = (-64..=64)
        .map(|p| (p, reference_pulse(p, rate, program.tempo_milli_bpm(), den)))
        .collect();
    let mut position = start;
    (0..frames)
        .map(|_| {
            if let Some(r) = loop_range
                && position >= r.end.0
            {
                position = r.start.0 + (position - r.start.0) % (r.end.0 - r.start.0);
            }
            let (pulse, onset) = pulses
                .iter()
                .rev()
                .find(|(_, at)| *at <= position)
                .copied()
                .unwrap();
            let phase = (position - onset) as usize;
            let table = if pulse.rem_euclid(i64::from(num)) == 0 {
                &accent
            } else {
                &ordinary
            };
            let value = table.get(phase).copied().unwrap_or(0.);
            position += 1;
            value
        })
        .collect()
}
fn render_blocks(
    rate: u32,
    program: MetronomeProgram,
    start: i64,
    frames: usize,
    block: usize,
    loop_range: Option<CaptureLoop>,
) -> Vec<f32> {
    let mut metro = Metronome::prepare(&spec(rate, MAX_BLOCK_FRAMES), program).unwrap();
    let mut output = Vec::with_capacity(frames);
    let mut position = start;
    while output.len() < frames {
        let count = block.min(frames - output.len());
        output.extend(samples(&mut metro, rate, position, count, loop_range));
        for _ in 0..count {
            if let Some(r) = loop_range
                && position >= r.end.0
            {
                position = r.start.0 + (position - r.start.0) % (r.end.0 - r.start.0);
            }
            position += 1;
        }
        if let Some(r) = loop_range
            && position == r.end.0
        {
            position = r.start.0;
        }
    }
    output
}

#[test]
fn prepared_clicks_are_finite_unit_peak_short_stereo_and_distinct_in_pitch() {
    for rate in [8000, 8001, 44100, 48000, 192000, 384000] {
        let (accent, ordinary) = tables(rate);
        assert_eq!(accent.len(), rate as usize / 100);
        assert!(accent.len() <= 3840);
        assert_eq!(accent[0], 1.);
        assert_eq!(ordinary[0], 1.);
        assert_eq!(accent.last(), Some(&0.));
        assert_eq!(ordinary.last(), Some(&0.));
        for table in [&accent, &ordinary] {
            assert!(table.iter().all(|s| s.is_finite() && s.abs() <= 1.));
            let rms = (table.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>()
                / table.len() as f64)
                .sqrt();
            assert!((0.1..0.6).contains(&rms), "Fs{rate} RMS{rms}");
        }
        let crossings =
            |table: &[f32]| table.windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count();
        assert!(crossings(&accent) > crossings(&ordinary));
        assert_ne!(accent, ordinary);
    }
}
#[test]
fn quarter_pulses_120_bpm_and_silent_gaps_match_known_onsets() {
    let rate = 48000;
    let program = MetronomeProgram::default();
    let actual = render_blocks(rate, program, 0, 96000, 256, None);
    assert_eq!(actual[0], 1.);
    assert_eq!(actual[24000], 1.);
    assert_eq!(actual[48000], 1.);
    assert_eq!(actual[72000], 1.);
    for gap in [480..24000, 24480..48000, 48480..72000, 72480..96000] {
        assert!(actual[gap].iter().all(|v| *v == 0.));
    }
    assert_eq!(actual, oracle(0, 96000, rate, program, None));
}
#[test]
fn seven_eighths_accent_and_negative_preroll_follow_integer_meter() {
    let rate = 48000;
    let program = MetronomeProgram::new(120000, 7, 8).unwrap();
    let start = -84000;
    let actual = render_blocks(rate, program, start, 180000, 513, None);
    assert_eq!(actual, oracle(start, 180000, rate, program, None));
    let (accent, ordinary) = tables(rate);
    assert_eq!(&actual[..480], &accent);
    assert_eq!(&actual[12000..12480], &ordinary);
    assert_eq!(&actual[84000..84480], &accent);
    assert_eq!(&actual[168000..168480], &accent);
}
#[test]
fn fractional_tempo_rates_and_denominators_match_independent_sample_clock() {
    for rate in [8000, 44100, 48000, 192000, 384000] {
        for tempo in [20000, 123456, 300000] {
            for den in [1, 8, 32] {
                let program = MetronomeProgram::new(tempo, 5, den).unwrap();
                for pulse in [-7, -1, 0, 5, 6] {
                    let start = reference_pulse(pulse, rate, tempo, den) - 137;
                    let actual = render_blocks(rate, program, start, 4096, 257, None);
                    assert_eq!(
                        actual,
                        oracle(start, 4096, rate, program, None),
                        "Fs{rate} tempo{tempo} den{den} pulse{pulse}"
                    );
                }
            }
        }
    }
}
#[test]
fn arbitrary_blocks_and_loop_boundaries_exact_end_beyond_end_match_sample_oracle() {
    let rate = 48000;
    let program = MetronomeProgram::new(123456, 7, 8).unwrap();
    let ranges = [
        range(0, 17),
        range(0, 24000),
        range(137, 301),
        range(11660, 11983),
    ];
    for r in ranges {
        for start in [
            r.start.0 - 137,
            r.start.0,
            r.end.0 - 1,
            r.end.0,
            r.end.0 + 3 * (r.end.0 - r.start.0) + 13,
        ] {
            let expected = oracle(start, 8193, rate, program, Some(r));
            for block in [1, 7, 128, 256, 513, 4096] {
                assert_eq!(
                    render_blocks(rate, program, start, 8193, block, Some(r)),
                    expected,
                    "range{r:?} start{start} block{block}"
                );
            }
        }
    }
}
#[test]
fn one_frame_loop_retriggers_every_sample_without_event_budget_or_heap() {
    let rate = 48000;
    let program = MetronomeProgram::default();
    let mut metro = Metronome::prepare(&spec(rate, 4096), program).unwrap();
    assert_eq!(
        samples(&mut metro, rate, 0, 4096, Some(range(0, 1))),
        vec![1.; 4096]
    );
    // A one-frame loop off the pulse grid retains that table phase instead of
    // inventing a new pulse at loop.start.
    let expected = oracle(137, 4096, rate, program, Some(range(137, 138)));
    assert_eq!(
        samples(&mut metro, rate, 137, 4096, Some(range(137, 138))),
        expected
    );
}
#[test]
fn seek_and_copy_only_program_changes_have_no_stale_voice_or_timing_state() {
    let rate = 48000;
    let mut metro = Metronome::prepare(&spec(rate, 4096), MetronomeProgram::default()).unwrap();
    samples(&mut metro, rate, 0, 137, None);
    assert_eq!(samples(&mut metro, rate, 1000, 4096, None), vec![0.; 4096]);
    for program in [
        MetronomeProgram::new(123456, 7, 8).unwrap(),
        MetronomeProgram::new(300000, 1, 32).unwrap(),
        MetronomeProgram::default(),
    ] {
        rt(|| metro.set_program(program));
        assert_eq!(metro.program(), program);
        let start = reference_pulse(
            -1,
            rate,
            program.tempo_milli_bpm(),
            program.time_signature().1,
        ) + 13;
        assert_eq!(
            samples(&mut metro, rate, start, 4096, None),
            oracle(start, 4096, rate, program, None)
        );
        // EngineFrame never contributes to musical time.
        let mut left = [0.; 137];
        let mut right = [0.; 137];
        let mut context = ctx(rate, start);
        context.engine_frame = EngineFrame(u64::MAX);
        assert_eq!(
            rt(|| metro.render(
                &context,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                None
            )),
            ProcessStatus::Ok
        );
        assert_eq!(left.as_slice(), &oracle(start, 137, rate, program, None));
    }
}
#[test]
fn trait_processor_replaces_input_ignores_midi_and_is_identical_to_render() {
    let rate = 48000;
    let program = MetronomeProgram::default();
    let mut metro = Metronome::prepare(&spec(rate, 4096), program).unwrap();
    let mut left = [f32::NAN; 4096];
    let mut right = [-99.; 4096];
    let events = vec![Event::AllNotesOff { offset: u32::MAX }; 65536];
    assert_eq!(
        rt(|| metro.process(
            &ctx(rate, -13),
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            &events
        )),
        ProcessStatus::Ok
    );
    assert_eq!(left, right);
    assert_eq!(left.as_slice(), oracle(-13, 4096, rate, program, None));
    rt(|| metro.reset());
}
#[test]
fn invalid_preparation_and_audio_inputs_clear_only_the_prepared_prefix_without_heap() {
    let program = MetronomeProgram::default();
    for rate in [0, 7999, 384001, u32::MAX] {
        assert!(Metronome::prepare(&spec(rate, 4096), program).is_err());
    }
    for max in [0, 4097, usize::MAX] {
        assert!(Metronome::prepare(&spec(48000, max), program).is_err());
    }
    let mut metro = Metronome::prepare(&spec(48000, 128), program).unwrap();
    let mut left = vec![9.; 1_000_000];
    let mut right = left.clone();
    assert_eq!(
        rt(|| metro.render(
            &ctx(48000, 0),
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            None
        )),
        ProcessStatus::InvalidBlock
    );
    assert!(left[..128].iter().chain(&right[..128]).all(|v| *v == 0.));
    assert!(left[128..].iter().chain(&right[128..]).all(|v| *v == 9.));
    for (rate, position, r) in [
        (44100, 0, None),
        (48000, 0, Some(range(1, 1))),
        (48000, 0, Some(range(-1, 2))),
        (48000, i64::MAX, None),
        (48000, i64::MIN, None),
    ] {
        let mut left = [9.; 128];
        let mut right = [9.; 128];
        assert_eq!(
            rt(|| metro.render(
                &ctx(rate, position),
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                r
            )),
            ProcessStatus::InvalidBlock
        );
        assert_eq!(left, [0.; 128]);
        assert_eq!(right, [0.; 128]);
    }
    let mut left = [9.; 160];
    let mut right = [9.; 64];
    assert_eq!(
        rt(|| metro.render(
            &ctx(48000, 0),
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            None
        )),
        ProcessStatus::InvalidBlock
    );
    assert_eq!(left[..128], [0.; 128]);
    assert_eq!(left[128..], [9.; 32]);
    assert_eq!(right, [0.; 64]);
    assert_eq!(
        rt(|| metro.render(
            &ctx(48000, 0),
            &mut AudioBlock {
                left: &mut [],
                right: &mut []
            },
            None
        )),
        ProcessStatus::Ok
    );
}

#[test]
fn observer_detects_actual_allocations_and_frees() {
    HEAP.with(|heap| heap.set((0, 0)));
    RT.with(|rt| rt.set(true));
    let guard = Guard;
    let value = std::hint::black_box(Box::new(123_u64));
    std::hint::black_box(*value);
    drop(value);
    drop(guard);
    let (allocations, frees) = HEAP.with(Cell::get);
    assert!(allocations > 0 && frees > 0);
}
#[test]
fn last_representable_pulse_tail_is_valid_until_musical_domain_is_exceeded() {
    let rate = 8000;
    let program = MetronomeProgram::new(300000, 32, 32).unwrap();
    let pulse = i64::MAX / 120000;
    let onset = reference_pulse(pulse, rate, 300000, 32);
    let (accent, ordinary) = tables(rate);
    let table = if pulse.rem_euclid(32) == 0 {
        accent
    } else {
        ordinary
    };
    let mut metro = Metronome::prepare(&spec(rate, 4096), program).unwrap();
    assert_eq!(samples(&mut metro, rate, onset + 7, 64, None), table[7..71]);
    let mut left = [9.; 194];
    let mut right = [9.; 194];
    assert_eq!(
        rt(|| metro.render(
            &ctx(rate, onset + 7),
            &mut AudioBlock {
                left: &mut left,
                right: &mut right
            },
            None
        )),
        ProcessStatus::InvalidBlock
    );
    assert_eq!(left, [0.; 194]);
    assert_eq!(right, [0.; 194]);
}
