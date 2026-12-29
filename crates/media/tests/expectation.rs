use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use studio_media::{WavExpectation, decode_wav, decode_wav_expected, write_wav};
thread_local! {static WATCH:Cell<bool>=const{Cell::new(false)};static LARGEST:Cell<usize>=const{Cell::new(0)};}
struct Observer;
fn observe(bytes: usize) {
    WATCH.with(|watch| {
        if watch.get() {
            LARGEST.with(|largest| largest.set(largest.get().max(bytes)));
        }
    });
}
unsafe impl GlobalAlloc for Observer {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        observe(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        observe(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        observe(new);
        unsafe { System.realloc(ptr, layout, new) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Observer = Observer;
fn watched<T>(f: impl FnOnce() -> T) -> (T, usize) {
    LARGEST.with(|c| c.set(0));
    WATCH.with(|c| c.set(true));
    let value = f();
    WATCH.with(|c| c.set(false));
    (value, LARGEST.with(Cell::get))
}
#[test]
fn changed_metadata_is_rejected_before_large_frame_allocation() {
    let path =
        std::env::temp_dir().join(format!("studio-wav-expectation-{}.wav", std::process::id()));
    let frames = 131072;
    write_wav(&path, 48000, &vec![[0.25, -0.25]; frames]).unwrap();
    for expected in [
        WavExpectation {
            sample_rate: 48000,
            channels: 2,
            frames: 2,
        },
        WavExpectation {
            sample_rate: 44100,
            channels: 2,
            frames: frames as u64,
        },
        WavExpectation {
            sample_rate: 48000,
            channels: 1,
            frames: frames as u64,
        },
    ] {
        let (result, largest) = watched(|| decode_wav_expected(&path, expected));
        assert!(result.unwrap_err().contains("avant allocation"));
        assert!(
            largest < 65536,
            "contradictory header allocated {largest} bytes"
        );
    }
    let (audio, largest) = watched(|| {
        decode_wav_expected(
            &path,
            WavExpectation {
                sample_rate: 48000,
                channels: 2,
                frames: frames as u64,
            },
        )
    });
    let audio = audio.unwrap();
    assert_eq!(audio.frames.len(), frames);
    assert!(
        largest >= frames * 8,
        "observer failed to see admitted allocation"
    );
    assert_eq!(decode_wav(&path).unwrap(), audio);
    std::fs::remove_file(path).unwrap();
}
