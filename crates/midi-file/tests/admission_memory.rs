mod support;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use studio_midi_file::{ImportPolicy, parse_smf};
use support::*;
thread_local! {
    static ACTIVE:Cell<bool>=const{Cell::new(false)};
    static BYTES:Cell<usize>=const{Cell::new(0)};
}
struct Observed;
// SAFETY: all allocation/deallocation is delegated unchanged to System.
unsafe impl GlobalAlloc for Observed {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ACTIVE.with(|a| {
            if a.get() {
                BYTES.with(|n| n.set(n.get() + l.size()));
            }
        });
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        ACTIVE.with(|a| {
            if a.get() {
                BYTES.with(|n| n.set(n.get() + l.size()));
            }
        });
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ACTIVE.with(|a| {
            if a.get() {
                BYTES.with(|b| b.set(b.get() + n));
            }
        });
        unsafe { System.realloc(p, l, n) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static OBSERVED: Observed = Observed;
fn measured<T>(operation: impl FnOnce() -> T) -> (T, usize) {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE.with(|a| a.set(false));
        }
    }
    BYTES.with(|n| n.set(0));
    ACTIVE.with(|a| a.set(true));
    let guard = Guard;
    let result = operation();
    drop(guard);
    (result, BYTES.with(Cell::get))
}
#[test]
fn observer_detects_actual_heap_work() {
    let (_, bytes) = measured(|| std::hint::black_box(Box::new([7u8; 4096])));
    assert!(bytes >= 4096);
}
#[test]
fn note_ons_past_quota_are_refused_before_allocating_note_or_fifo_storage() {
    let mut track = Vec::new();
    for _ in 0..4097 {
        event(&mut track, 0, &[0x90, 60, 100]);
    }
    eot(&mut track, 1);
    let bytes = smf(0, 480, &[track]);
    let (result, allocated) =
        measured(|| parse_smf(&bytes, ImportPolicy::RejectUnsupported, &flag()));
    assert!(result.unwrap_err().contains("4096"));
    assert!(
        allocated <= 1024,
        "admission allocated {allocated} bytes before refusal"
    );
}
#[test]
fn excessive_event_count_is_rejected_without_collecting_the_declared_payload() {
    let mut track = Vec::with_capacity(4_000_004);
    for _ in 0..1_000_000 {
        track.extend_from_slice(&[0, 0xff, 1, 0]);
    }
    eot(&mut track, 0);
    let bytes = smf(0, 480, &[track]);
    let (result, allocated) = measured(|| parse_smf(&bytes, ImportPolicy::NotesOnly, &flag()));
    assert!(result.unwrap_err().contains("million"));
    assert!(
        allocated <= 1024,
        "admission allocated {allocated} bytes before refusal"
    );
}

#[test]
fn controller_budget_precedes_collection_and_notes_only_explicitly_skips_it() {
    let mut track = Vec::new();
    for _ in 0..4097 {
        event(&mut track, 0, &[0xb0, 1, 127]);
    }
    track.extend(sequential_notes(1));
    let bytes = smf(0, 480, &[track]);
    let (result, allocated) =
        measured(|| parse_smf(&bytes, ImportPolicy::RejectUnsupported, &flag()));
    assert!(result.unwrap_err().contains("4096"));
    assert!(allocated <= 1024, "admission allocated {allocated} bytes");
    let subset = parse_smf(&bytes, ImportPolicy::NotesOnly, &flag()).unwrap();
    assert!(subset.patterns[0].controllers.is_empty());
    assert_eq!(subset.report.ignored_events, 4097);
}
