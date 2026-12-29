//! Native ABI duplex fixture, distinct from physical AUDIO_HARDWARE qualification.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fs,
    path::PathBuf,
    process::Command,
};
use studio_audio_engine::{CaptureReader, CaptureRt, PreparedTrack, RenderPlan, capture_pair};
use studio_platform_linux::{AudioBackend, AudioTag, InputSelection, JackBackend};
use studio_realtime_contracts::{
    CaptureChannels, CaptureEndReason, CaptureId, CaptureSpec, EngineEpoch, InputMonitorRoute,
    ProjectRevision,
};
thread_local! {static RT:Cell<bool>=const{Cell::new(false)};static HEAP:Cell<(usize,usize)>=const{Cell::new((0,0))};}
struct Alloc;
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        RT.with(|r| {
            if r.get() {
                HEAP.with(|c| {
                    let (a, b) = c.get();
                    c.set((a + 1, b));
                })
            }
        });
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        RT.with(|r| {
            if r.get() {
                HEAP.with(|c| {
                    let (a, b) = c.get();
                    c.set((a + 1, b));
                })
            }
        });
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        RT.with(|r| {
            if r.get() {
                HEAP.with(|c| {
                    let (a, b) = c.get();
                    c.set((a, b + 1));
                })
            }
        });
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        RT.with(|r| {
            if r.get() {
                HEAP.with(|c| {
                    let (a, b) = c.get();
                    c.set((a + 1, b + 1));
                })
            }
        });
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Alloc = Alloc;
fn rt<T>(f: impl FnOnce() -> T) -> T {
    HEAP.with(|c| c.set((0, 0)));
    RT.with(|r| r.set(true));
    let result = f();
    RT.with(|r| r.set(false));
    assert_eq!(HEAP.with(Cell::get), (0, 0), "Rust RT allocations/frees");
    result
}
fn tag() -> AudioTag {
    AudioTag {
        generation: 1,
        revision: ProjectRevision(1),
        epoch: EngineEpoch(1),
        rate: 48000,
    }
}
fn plan(muted: bool) -> RenderPlan {
    RenderPlan::new(ProjectRevision(1), EngineEpoch(1), 48000, vec![])
        .unwrap()
        .with_tracks(vec![PreparedTrack {
            track_id: 1,
            accepts_audio_input: true,
            gain: 0.5,
            pan: 0.,
            muted,
            effects: vec![],
        }])
        .unwrap()
}
fn selection() -> InputSelection {
    InputSelection {
        left: "fixture:capture_L".into(),
        right: Some("fixture:capture_R".into()),
    }
}
fn pair_spec(channels: CaptureChannels) -> CaptureSpec {
    CaptureSpec {
        loop_range: None,
        id: CaptureId(1),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
        track: 1,
        channels,
    }
}
fn pair(
    channels: CaptureChannels,
    capacity: usize,
) -> (
    CaptureRt,
    CaptureReader,
    studio_audio_engine::CaptureControl,
) {
    capture_pair(pair_spec(channels), capacity).unwrap()
}
fn child() {
    let library =
        unsafe { libloading::Library::new(std::env::var_os("STUDIO_JACK_LIBRARY").unwrap()) }
            .unwrap();
    let run = unsafe {
        *library
            .get::<unsafe extern "C" fn(u32) -> i32>(b"fixture_run\0")
            .unwrap()
    };
    let output = unsafe {
        *library
            .get::<unsafe extern "C" fn(i32, i32) -> f32>(b"fixture_output\0")
            .unwrap()
    };
    let alias = unsafe {
        *library
            .get::<unsafe extern "C" fn(i32)>(b"fixture_alias\0")
            .unwrap()
    };
    let disconnect = unsafe {
        *library
            .get::<unsafe extern "C" fn(i32)>(b"fixture_disconnect\0")
            .unwrap()
    };
    let gap = unsafe {
        *library
            .get::<unsafe extern "C" fn(u32)>(b"fixture_gap\0")
            .unwrap()
    };
    let fail_right = unsafe {
        *library
            .get::<unsafe extern "C" fn(i32)>(b"fixture_fail_right\0")
            .unwrap()
    };
    let input_connections = unsafe {
        *library
            .get::<unsafe extern "C" fn() -> i32>(b"fixture_input_connections\0")
            .unwrap()
    };
    let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
    assert_eq!(unsafe { input_connections() }, 0);
    backend.discover_inputs().unwrap();
    assert_eq!(unsafe { input_connections() }, 0);
    let (cap, mut reader, ctrl) = pair(CaptureChannels::Stereo, 2);
    unsafe { fail_right(1) };
    let (cap, _) = backend
        .begin_capture(tag(), cap, selection())
        .err()
        .unwrap();
    assert!(!ctrl.ended());
    assert_eq!(unsafe { input_connections() }, 0);
    unsafe { fail_right(0) };
    backend.play(true).unwrap();
    assert!(backend.begin_capture(tag(), cap, selection()).is_ok());
    rt(|| unsafe { run(16) });
    assert!(reader.try_block().is_some());
    drop(backend);
    assert!(reader.try_terminal().is_some());
    for channels in [
        CaptureChannels::Stereo,
        CaptureChannels::MonoLeft,
        CaptureChannels::MonoRight,
    ] {
        let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
        assert_eq!(backend.discover_inputs().unwrap().len(), 2);
        backend.play(true).unwrap();
        backend
            .set_input_monitor(
                tag(),
                Some(InputMonitorRoute { track: 1, channels }),
                selection(),
            )
            .unwrap();
        let (cap, mut reader, ctrl) = pair(channels, 2);
        assert!(backend.begin_capture(tag(), cap, selection()).is_ok());
        unsafe { alias(1) };
        for count in [16, 128, 4096, 17] {
            assert_eq!(rt(|| unsafe { run(count) }), 0);
            let block = reader.try_block().unwrap();
            assert_eq!(block.stamp().frames, count);
            let expected = match channels {
                CaptureChannels::Stereo => [0.25, -0.5],
                CaptureChannels::MonoLeft => [0.25, 0.25],
                CaptureChannels::MonoRight => [-0.5, -0.5],
            };
            assert!(block.samples().iter().all(|sample| *sample == expected));
            assert_eq!(unsafe { output(0, 0) }, expected[0] * 0.5);
            assert_eq!(unsafe { output(1, 0) }, expected[1] * 0.5);
            reader.recycle(block).unwrap();
        }
        // MonitorOff never disconnects input or stops a simultaneously active take.
        backend.set_input_monitor(tag(), None, selection()).unwrap();
        let (changed_cap, mut changed_reader, changed_control) = pair(channels, 2);
        let changed = InputSelection {
            left: "fixture:capture_R".into(),
            right: Some("fixture:capture_L".into()),
        };
        let (changed_cap, _) = backend
            .begin_capture(tag(), changed_cap, changed)
            .err()
            .unwrap();
        assert!(!changed_control.ended());
        drop(changed_cap);
        assert!(changed_reader.try_terminal().is_some());
        let before = ctrl.captured_frames();
        rt(|| unsafe { run(16) });
        assert_eq!(ctrl.captured_frames(), before + 16);
        assert_eq!(unsafe { output(0, 0) }, 0.);
        let block = reader.try_block().unwrap();
        let expected = match channels {
            CaptureChannels::Stereo => [0.25, -0.5],
            CaptureChannels::MonoLeft => [0.25, 0.25],
            CaptureChannels::MonoRight => [-0.5, -0.5],
        };
        assert_eq!(block.samples()[0], expected);
        reader.recycle(block).unwrap();
        ctrl.request_stop(CaptureEndReason::UserStop);
        assert_eq!(rt(|| unsafe { run(0) }), 0);
        assert_eq!(
            reader.try_terminal().unwrap().reason,
            CaptureEndReason::UserStop
        );
        assert!(ctrl.ended());
        assert_eq!(rt(|| unsafe { run(16) }), 0);
        assert_eq!(backend.collect_retired(), 1);
        drop(backend);
    }
    // Requested and actually adopted monitoring both reserve source identities.
    let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
    backend
        .set_input_monitor(
            tag(),
            Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }),
            selection(),
        )
        .unwrap();
    let changed = InputSelection {
        left: "fixture:capture_R".into(),
        right: Some("fixture:capture_L".into()),
    };
    assert!(
        backend
            .set_input_monitor(
                tag(),
                Some(InputMonitorRoute {
                    track: 1,
                    channels: CaptureChannels::Stereo
                }),
                changed.clone()
            )
            .is_err()
    );
    rt(|| unsafe { run(16) });
    backend.set_input_monitor(tag(), None, selection()).unwrap();
    assert!(
        backend
            .set_input_monitor(
                tag(),
                Some(InputMonitorRoute {
                    track: 1,
                    channels: CaptureChannels::Stereo
                }),
                changed.clone()
            )
            .is_err()
    );
    rt(|| unsafe { run(16) });
    backend
        .set_input_monitor(
            tag(),
            Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }),
            changed,
        )
        .unwrap();
    rt(|| unsafe { run(16) });
    assert_eq!(unsafe { output(0, 0) }, -0.25);
    drop(backend);
    unsafe { alias(0) };
    // A stale monitor packet releases its pending reservation after consumption.
    let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
    let stale = AudioTag {
        revision: ProjectRevision(9),
        ..tag()
    };
    backend
        .set_input_monitor(
            stale,
            Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }),
            selection(),
        )
        .unwrap();
    let changed = InputSelection {
        left: "fixture:capture_R".into(),
        right: Some("fixture:capture_L".into()),
    };
    assert!(
        backend
            .set_input_monitor(
                tag(),
                Some(InputMonitorRoute {
                    track: 1,
                    channels: CaptureChannels::Stereo
                }),
                changed.clone()
            )
            .is_err()
    );
    rt(|| unsafe { run(16) });
    backend
        .set_input_monitor(
            tag(),
            Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }),
            changed,
        )
        .unwrap();
    rt(|| unsafe { run(16) });
    let next = RenderPlan::new(ProjectRevision(2), EngineEpoch(1), 48000, vec![])
        .unwrap()
        .with_tracks(vec![PreparedTrack {
            track_id: 2,
            accepts_audio_input: true,
            gain: 1.,
            pan: 0.,
            muted: false,
            effects: vec![],
        }])
        .unwrap();
    backend.publish(next).unwrap();
    rt(|| unsafe { run(16) });
    backend
        .set_input_monitor(
            AudioTag {
                revision: ProjectRevision(2),
                ..tag()
            },
            Some(InputMonitorRoute {
                track: 2,
                channels: CaptureChannels::Stereo,
            }),
            selection(),
        )
        .unwrap();
    rt(|| unsafe { run(16) });
    assert_eq!(unsafe { output(0, 0) }, 0.25);
    drop(backend);
    // Raw capture is independent of track mute and monitor Off.
    let mut backend = JackBackend::open(|_| Ok(plan(true))).unwrap();
    backend.play(true).unwrap();
    let (cap, mut reader, _) = pair(CaptureChannels::Stereo, 2);
    assert!(backend.begin_capture(tag(), cap, selection()).is_ok());
    rt(|| unsafe { run(16) });
    assert_eq!(unsafe { output(0, 0) }, 0.);
    let block = reader.try_block().unwrap();
    assert_eq!(block.samples()[0], [0.25, -0.5]);
    reader.recycle(block).unwrap();
    backend.seek(1024).unwrap();
    rt(|| unsafe { run(16) });
    let end = reader.try_terminal().unwrap();
    assert_eq!(end.reason, CaptureEndReason::Seek);
    assert_eq!(end.transport_end.0, 16);
    assert_eq!(end.frames_captured.0, 16);
    drop(backend);
    // Transport pause/loop and actual device discontinuity terminate before loss.
    for cause in 0..5 {
        let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
        backend.play(true).unwrap();
        let (cap, mut reader, _) = pair(CaptureChannels::Stereo, 2);
        assert!(backend.begin_capture(tag(), cap, selection()).is_ok());
        rt(|| unsafe { run(16) });
        let block = reader.try_block().unwrap();
        reader.recycle(block).unwrap();
        let expected = match cause {
            0 => {
                backend.play(false).unwrap();
                CaptureEndReason::TransportStopped
            }
            1 => {
                backend.set_loop(Some((0, 32))).unwrap();
                CaptureEndReason::LoopChanged
            }
            2 => {
                unsafe { gap(13) };
                CaptureEndReason::DeviceDiscontinuity
            }
            3 => {
                unsafe { disconnect(1) };
                backend.status();
                CaptureEndReason::InputLost
            }
            _ => CaptureEndReason::InvalidInput,
        };
        rt(|| unsafe { run(if cause == 4 { 4097 } else { 16 }) });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.reason, expected);
        assert_eq!(end.frames_captured.0, 16);
        if cause == 2 {
            assert_eq!(end.lost_frames, Some(13));
        }
        if cause == 3 {
            assert_eq!(end.lost_frames, None);
        }
        drop(backend);
        unsafe { disconnect(0) };
    }
    // Loop subdivision captures one physical callback, before exactly one full
    // monitoring/insert pass. The native fixture is ABI evidence, not hardware.
    for channels in [
        CaptureChannels::MonoLeft,
        CaptureChannels::MonoRight,
        CaptureChannels::Stereo,
    ] {
        let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
        backend.set_loop(Some((100, 356))).unwrap();
        backend.seek(300).unwrap();
        backend.play(true).unwrap();
        backend
            .set_input_monitor(
                tag(),
                Some(InputMonitorRoute { track: 1, channels }),
                selection(),
            )
            .unwrap();
        let range = studio_realtime_contracts::CaptureLoop {
            start: studio_realtime_contracts::TransportPosition(100),
            end: studio_realtime_contracts::TransportPosition(356),
        };
        let (endpoint, mut reader, control) = capture_pair(
            CaptureSpec {
                loop_range: Some(range),
                ..pair_spec(channels)
            },
            2,
        )
        .unwrap();
        assert!(backend.begin_capture(tag(), endpoint, selection()).is_ok());
        let mut position = studio_realtime_contracts::TransportPosition(300);
        let mut pass = 0;
        let mut frame = 0;
        for frames in [56, 128, 512, 17] {
            let map = studio_realtime_contracts::CaptureTimeline::for_block(
                position,
                Some(range),
                frames,
                pass,
            )
            .unwrap();
            rt(|| unsafe { run(frames) });
            assert!(!control.ended());
            let block = reader.try_block().unwrap();
            assert_eq!(block.spans(), map.spans());
            assert_eq!(block.stamp().engine_start.0, frame);
            assert_eq!(block.stamp().source_start.0, frame);
            let expected = match channels {
                CaptureChannels::Stereo => [0.25, -0.5],
                CaptureChannels::MonoLeft => [0.25, 0.25],
                CaptureChannels::MonoRight => [-0.5, -0.5],
            };
            assert!(block.samples().iter().all(|sample| *sample == expected));
            for n in 0..frames as i32 {
                assert_eq!(unsafe { output(0, n) }, expected[0] * 0.5);
                assert_eq!(unsafe { output(1, n) }, expected[1] * 0.5);
            }
            reader.recycle(block).unwrap();
            assert!(reader.try_block().is_none());
            position = map.next_transport();
            pass = map.next_pass();
            frame += u64::from(frames);
        }
        // Repeating identical bounds must not terminate a capture.
        backend.set_loop(Some((100, 356))).unwrap();
        rt(|| unsafe { run(16) });
        assert!(!control.ended());
        let block = reader.try_block().unwrap();
        reader.recycle(block).unwrap();
        backend.set_loop(None).unwrap();
        rt(|| unsafe { run(16) });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.reason, CaptureEndReason::LoopChanged);
        assert_eq!(end.engine_end.0, frame + 16);
        assert_eq!(end.frames_captured.0, frame + 16);
        drop(backend);
    }
    // Seek, pause and Stop retire the old loop stream before mutating transport.
    for cause in 0..3 {
        let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
        backend.set_loop(Some((100, 356))).unwrap();
        backend.seek(300).unwrap();
        backend.play(true).unwrap();
        let (endpoint, mut reader, _) = capture_pair(
            CaptureSpec {
                loop_range: Some(studio_realtime_contracts::CaptureLoop {
                    start: studio_realtime_contracts::TransportPosition(100),
                    end: studio_realtime_contracts::TransportPosition(356),
                }),
                ..pair_spec(CaptureChannels::Stereo)
            },
            2,
        )
        .unwrap();
        assert!(backend.begin_capture(tag(), endpoint, selection()).is_ok());
        rt(|| unsafe { run(128) });
        let block = reader.try_block().unwrap();
        reader.recycle(block).unwrap();
        let reason = match cause {
            0 => {
                backend.seek(222).unwrap();
                CaptureEndReason::Seek
            }
            1 => {
                backend.play(false).unwrap();
                CaptureEndReason::TransportStopped
            }
            _ => {
                backend.stop().unwrap();
                CaptureEndReason::TransportStopped
            }
        };
        rt(|| unsafe { run(16) });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.reason, reason);
        assert_eq!(end.transport_end.0, 172);
        assert_eq!(end.engine_end.0, 128);
        assert_eq!(end.frames_captured.0, 128);
        assert_eq!((end.first_missing, end.lost_frames), (None, None));
        drop(backend);
    }
    // Prefix limit ends at frame64 while playback and monitoring render4096.
    let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
    backend.set_loop(Some((137, 138))).unwrap();
    backend.seek(137).unwrap();
    backend.play(true).unwrap();
    backend
        .set_input_monitor(
            tag(),
            Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }),
            selection(),
        )
        .unwrap();
    let (endpoint, mut reader, control) = capture_pair(
        CaptureSpec {
            loop_range: Some(studio_realtime_contracts::CaptureLoop {
                start: studio_realtime_contracts::TransportPosition(137),
                end: studio_realtime_contracts::TransportPosition(138),
            }),
            ..pair_spec(CaptureChannels::Stereo)
        },
        2,
    )
    .unwrap();
    assert!(backend.begin_capture(tag(), endpoint, selection()).is_ok());
    rt(|| unsafe { run(4096) });
    let end = reader.try_terminal().unwrap();
    assert!(control.ended());
    assert_eq!(end.reason, CaptureEndReason::PassLimit);
    assert_eq!(end.engine_end.0, 64);
    assert_eq!(end.frames_captured.0, 64);
    assert_eq!(end.transport_end.0, 137);
    assert_eq!((end.first_missing, end.lost_frames), (None, None));
    assert_eq!(unsafe { output(0, 4095) }, 0.125);
    assert_eq!(unsafe { output(1, 4095) }, -0.25);
    let block = reader.try_block().unwrap();
    assert_eq!(block.spans().len(), 64);
    reader.recycle(block).unwrap();
    rt(|| unsafe { run(16) });
    assert!(reader.try_block().is_none());
    assert_eq!(backend.collect_retired(), 1);
    drop(backend);
    // Admission validates frozen bounds and rejects a loop pre-roll. Beyond-end
    // starts normalise before sampling and do not invent recorded passes.
    for mode in 0..3 {
        let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
        backend.set_loop(Some((100, 356))).unwrap();
        backend.seek(if mode == 2 { 868 } else { 99 }).unwrap();
        backend.play(true).unwrap();
        let (endpoint, mut reader, _) = capture_pair(
            CaptureSpec {
                loop_range: Some(studio_realtime_contracts::CaptureLoop {
                    start: studio_realtime_contracts::TransportPosition(100),
                    end: studio_realtime_contracts::TransportPosition(if mode == 0 {
                        357
                    } else {
                        356
                    }),
                }),
                ..pair_spec(CaptureChannels::Stereo)
            },
            2,
        )
        .unwrap();
        assert!(backend.begin_capture(tag(), endpoint, selection()).is_ok());
        rt(|| unsafe { run(16) });
        if mode == 2 {
            let block = reader.try_block().unwrap();
            assert_eq!(block.stamp().transport_start.0, 100);
            assert_eq!(block.spans()[0].pass(), 0);
            reader.recycle(block).unwrap();
        } else {
            assert_eq!(
                reader.try_terminal().unwrap().reason,
                if mode == 0 {
                    CaptureEndReason::LoopChanged
                } else {
                    CaptureEndReason::InvalidTimeline
                }
            );
            assert!(reader.try_block().is_none());
        }
        drop(backend);
    }
    // Endpoint queued but never consumed is completed on quiescent close.
    let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
    let (cap, mut reader, ctrl) = pair(CaptureChannels::Stereo, 2);
    assert!(backend.begin_capture(tag(), cap, selection()).is_ok());
    drop(backend);
    assert!(ctrl.ended());
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::BackendLost
    );
    // Saturation reserves return capacity, preserves endpoint and refuses silently dropping it.
    let mut backend = JackBackend::open(|_| Ok(plan(false))).unwrap();
    backend.play(true).unwrap();
    let mut readers = Vec::new();
    for _ in 0..8 {
        let (cap, reader, _) = pair(CaptureChannels::Stereo, 2);
        assert!(backend.begin_capture(tag(), cap, selection()).is_ok());
        readers.push(reader);
    }
    let (cap, mut reader, ctrl) = pair(CaptureChannels::Stereo, 2);
    let (cap, _) = backend
        .begin_capture(tag(), cap, selection())
        .err()
        .unwrap();
    assert!(!ctrl.ended());
    rt(|| unsafe { run(16) });
    drop(backend);
    drop(cap);
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::BackendLost
    );
    for reader in &mut readers {
        assert!(reader.try_terminal().is_some());
    }
    planned_child(&library);
}
fn planned_child(library: &libloading::Library) {
    use studio_realtime_contracts::{
        MetronomeControl, MetronomeProgram, PreparedRecording, RecordingLeadIn, RecordingPhase,
        TransportPosition,
    };
    let run = unsafe {
        *library
            .get::<unsafe extern "C" fn(u32) -> i32>(b"fixture_run\0")
            .unwrap()
    };
    let output = unsafe {
        *library
            .get::<unsafe extern "C" fn(i32, i32) -> f32>(b"fixture_output\0")
            .unwrap()
    };
    let ramp = unsafe {
        *library
            .get::<unsafe extern "C" fn(i32)>(b"fixture_ramp\0")
            .unwrap()
    };
    let set_clock = unsafe {
        *library
            .get::<unsafe extern "C" fn(u32)>(b"fixture_clock\0")
            .unwrap()
    };
    let connections = unsafe {
        *library
            .get::<unsafe extern "C" fn() -> i32>(b"fixture_input_connections\0")
            .unwrap()
    };
    let clock = MetronomeProgram::new(300000, 1, 32).unwrap();
    let prepared = |spec, at, end: Option<i64>, lead| {
        PreparedRecording::new(
            spec,
            ProjectRevision(1),
            clock,
            TransportPosition(at),
            end.map(TransportPosition),
            lead,
        )
        .unwrap()
    };
    for (start, at, end, frames) in [
        (0, 0, 17, 64),
        (0, 17, 37, 64),
        (-17, 0, 1, 64),
        (0, 64, 81, 64),
        (0, 63, 64, 64),
        (0, 0, 64, 64),
    ] {
        let mut backend =
            JackBackend::open(|_| Ok(plan(false).with_metronome_program(clock).unwrap())).unwrap();
        assert_eq!(
            unsafe { connections() },
            0,
            "project opening never connects input"
        );
        let (endpoint, mut reader, control) = pair(CaptureChannels::Stereo, 2);
        let p = prepared(
            endpoint.spec(),
            at,
            Some(end),
            RecordingLeadIn::PreRoll {
                start: TransportPosition(start),
            },
        );
        assert!(
            backend
                .arm_capture(7, tag(), endpoint, selection(), p)
                .is_ok()
        );
        assert!(backend.try_arm_ack().is_none());
        assert_eq!(backend.status().playing, Some(false));
        unsafe {
            ramp(1);
            set_clock(u32::MAX - 15);
        }
        assert_eq!(rt(|| unsafe { run(frames) }), 0);
        let ack = backend.try_arm_ack().unwrap();
        assert_eq!(ack.id, 7);
        assert_eq!(ack.capture_id, p.spec().id);
        assert_eq!(ack.result, Ok(()));
        let offset = (at - start) as u32;
        let physical_offset = if offset == frames {
            assert!(reader.try_block().is_none());
            assert_eq!(rt(|| unsafe { run(32) }), 0);
            0
        } else {
            offset
        };
        let block = reader.try_block().unwrap();
        assert_eq!(block.stamp().engine_start.0, u64::from(offset));
        assert_eq!(
            block.stamp().device_frame32,
            Some((u32::MAX - 15).wrapping_add(offset))
        );
        assert_eq!(block.stamp().frames, (end - at) as u32);
        assert_eq!(
            block.samples()[0],
            [
                0.25 + physical_offset as f32 / 4096.0,
                -0.5 - physical_offset as f32 / 4096.0
            ]
        );
        reader.recycle(block).unwrap();
        let terminal = reader.try_terminal().unwrap();
        assert_eq!(terminal.reason, CaptureEndReason::PunchOut);
        assert_eq!(terminal.engine_end.0, (end - start) as u64);
        assert_eq!(terminal.transport_end.0, end);
        assert!(control.ended());
        assert_eq!(backend.status().playing, Some(true));
        assert_eq!(
            backend.status().recording_phase,
            Some(RecordingPhase::Finishing)
        );
        assert_eq!(rt(|| unsafe { run(0) }), 0);
        assert_eq!(backend.collect_retired(), 1);
        assert_eq!(backend.status().recording_phase, None);
        drop(backend);
    }
    // A full CountIn and an intra-block gate; click/monitor are listening only.
    let mut backend =
        JackBackend::open(|_| Ok(plan(false).with_metronome_program(clock).unwrap())).unwrap();
    backend
        .set_input_monitor(
            tag(),
            Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo,
            }),
            selection(),
        )
        .unwrap();
    backend
        .set_metronome(MetronomeControl::new(false, 200).unwrap())
        .unwrap();
    let (endpoint, mut reader, _) = pair(CaptureChannels::Stereo, 2);
    let p = prepared(
        endpoint.spec(),
        0,
        Some(17),
        RecordingLeadIn::CountIn { bars: 1 },
    );
    assert!(
        backend
            .arm_capture(7, tag(), endpoint, selection(), p)
            .is_ok()
    );
    unsafe {
        ramp(1);
        set_clock(u32::MAX - 15);
    }
    assert_eq!(rt(|| unsafe { run(1199) }), 0);
    assert_eq!(backend.try_arm_ack().unwrap().result, Ok(()));
    assert!(reader.try_block().is_none());
    assert_eq!(unsafe { output(0, 0) }, 0.25 * 0.5 + 0.2);
    assert_eq!(unsafe { output(1, 0) }, -0.5 * 0.5 + 0.2);
    assert_eq!(backend.status().position, 0);
    assert_eq!(
        backend.status().recording_phase,
        Some(RecordingPhase::Counting)
    );
    assert_eq!(rt(|| unsafe { run(128) }), 0);
    let block = reader.try_block().unwrap();
    assert_eq!(block.stamp().engine_start.0, 1200);
    assert_eq!(
        block.stamp().device_frame32,
        Some((u32::MAX - 15).wrapping_add(1200))
    );
    assert_eq!(block.stamp().frames, 17);
    assert_eq!(
        block.samples()[0],
        [0.25 + 1.0 / 4096.0, -0.5 - 1.0 / 4096.0]
    );
    assert_eq!(unsafe { output(0, 1) }, block.samples()[0][0] * 0.5);
    assert_eq!(unsafe { output(1, 1) }, block.samples()[0][1] * 0.5);
    reader.recycle(block).unwrap();
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::PunchOut
    );
    assert_eq!(backend.status().position, 127);
    drop(backend);
    unsafe {
        ramp(0);
    }
    // Pending cancellation before adoption, and waiting cancellation without WAV/data.
    for lead in [
        RecordingLeadIn::CountIn { bars: 1 },
        RecordingLeadIn::PreRoll {
            start: TransportPosition(-50),
        },
    ] {
        for before in [false, true] {
            let mut backend =
                JackBackend::open(|_| Ok(plan(false).with_metronome_program(clock).unwrap()))
                    .unwrap();
            let (endpoint, mut reader, control) = pair(CaptureChannels::Stereo, 2);
            let p = prepared(endpoint.spec(), 0, None, lead);
            if before {
                control.request_stop(CaptureEndReason::Cancelled);
            }
            assert!(
                backend
                    .arm_capture(7, tag(), endpoint, selection(), p)
                    .is_ok()
            );
            assert_eq!(rt(|| unsafe { run(1) }), 0);
            if !before {
                control.request_stop(CaptureEndReason::WriterIo);
                assert_eq!(rt(|| unsafe { run(0) }), 0);
            }
            let ack = backend.try_arm_ack().unwrap();
            assert_eq!(ack.result.is_ok(), !before);
            let terminal = reader.try_terminal().unwrap();
            assert_eq!(terminal.frames_captured.0, 0);
            assert!(reader.try_block().is_none());
            assert_eq!(
                terminal.reason,
                if before {
                    CaptureEndReason::Cancelled
                } else {
                    CaptureEndReason::WriterIo
                }
            );
            assert_eq!(
                backend.status().playing,
                Some(!before && matches!(lead, RecordingLeadIn::PreRoll { .. }))
            );
            assert_eq!(backend.status().recording_phase, None);
            drop(backend);
        }
    }
    // Queued Arm lifetime is returned/terminated on native quiescent close.
    let mut backend =
        JackBackend::open(|_| Ok(plan(false).with_metronome_program(clock).unwrap())).unwrap();
    let (endpoint, mut reader, control) = pair(CaptureChannels::Stereo, 2);
    let p = prepared(
        endpoint.spec(),
        0,
        None,
        RecordingLeadIn::CountIn { bars: 1 },
    );
    assert!(
        backend
            .arm_capture(7, tag(), endpoint, selection(), p)
            .is_ok()
    );
    drop(backend);
    assert!(control.ended());
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::BackendLost
    );
}

#[test]
fn real_native_duplex_capture_monitoring_alias_wrap_faults_and_unconsumed_close() {
    if std::env::var_os("STUDIO_CAPTURE_CHILD").is_some() {
        child();
        return;
    }
    let dir = std::env::temp_dir().join(format!("studio-capture-native-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let library = dir.join("capture.so");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/jack_capture.c");
    let result = Command::new("cc")
        .args([
            "-shared", "-fPIC", "-std=c11", "-Wall", "-Wextra", "-Werror",
        ])
        .arg(source)
        .arg("-o")
        .arg(&library)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let result = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "real_native_duplex_capture_monitoring_alias_wrap_faults_and_unconsumed_close",
            "--nocapture",
        ])
        .env("STUDIO_CAPTURE_CHILD", "1")
        .env("STUDIO_JACK_LIBRARY", library)
        .status()
        .unwrap();
    assert!(result.success());
}
