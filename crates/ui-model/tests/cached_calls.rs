//! Observe allocations during cached GUI calls, not a real-time or H0 claim.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use studio_domain::{ProjectDocument, ProjectSnapshot, SynthParameters};
use studio_realtime_contracts::{BeatTime, ProjectRevision, TICKS_PER_BEAT};
use studio_ui_model::{
    PresentationContext, Presenter, SourcePeaks, projection::CanonicalPresenter,
};
thread_local! {
    static OBSERVING:Cell<bool>=const {Cell::new(false)};
    static ALLOCS:Cell<usize>=const {Cell::new(0)};
    static FREES:Cell<usize>=const {Cell::new(0)};
}
struct Observed;
// SAFETY: every request is forwarded unchanged to the system allocator. TLS
// counters are independent for each test and do not allocate while observing.
unsafe impl GlobalAlloc for Observed {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        OBSERVING.with(|on| {
            if on.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
            }
        });
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        OBSERVING.with(|on| {
            if on.get() {
                FREES.with(|n| n.set(n.get() + 1));
            }
        });
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        OBSERVING.with(|on| {
            if on.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
                FREES.with(|n| n.set(n.get() + 1));
            }
        });
        unsafe { System.realloc(p, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: Observed = Observed;
fn observe(f: impl FnOnce()) -> (usize, usize) {
    ALLOCS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    OBSERVING.with(|on| on.set(true));
    f();
    OBSERVING.with(|on| on.set(false));
    (ALLOCS.with(Cell::get), FREES.with(Cell::get))
}
#[test]
fn cached_project_and_selected_calls_do_not_allocate_or_free() {
    let calibration = observe(|| {
        let b = std::hint::black_box(Box::new([0_u8; 4096]));
        drop(std::hint::black_box(b));
    });
    assert!(calibration.0 > 0 && calibration.1 > 0);
    let mut document = ProjectDocument::new("Cache allocation");
    let id = document
        .create_instrument_clip(
            "Instrument".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(TICKS_PER_BEAT),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(
            id,
            60,
            100,
            BeatTime::ZERO,
            BeatTime::from_ticks(TICKS_PER_BEAT),
        )
        .unwrap();
    let snapshot = ProjectSnapshot {
        revision: ProjectRevision(1),
        document,
    };
    let commands = serde_json::json!([{"id":"play","label":"Lecture"}]);
    let ctx = PresentationContext {
        generation: 1,
        project_dir: "/local",
        can_undo: true,
        can_redo: false,
        commands: &commands,
        media_generation: 1,
    };
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let project = presenter.project(&snapshot, &peaks, &ctx).as_ptr();
    let selected = presenter
        .selected(&snapshot, Some(id), &peaks, &ctx)
        .as_ptr();
    let before = presenter.stats();
    let mut pointers_unchanged = true;
    let allocations = observe(|| {
        for _ in 0..1000 {
            pointers_unchanged &= std::hint::black_box(presenter.project(&snapshot, &peaks, &ctx))
                .as_ptr()
                == project;
            pointers_unchanged &=
                std::hint::black_box(presenter.selected(&snapshot, Some(id), &peaks, &ctx))
                    .as_ptr()
                    == selected;
        }
    });
    assert!(pointers_unchanged);
    assert_eq!(allocations, (0, 0));
    assert_eq!(presenter.stats(), before);
}
