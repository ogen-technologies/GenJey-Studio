use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
use studio_audio_engine::{
    AudioEngine, CaptureControl, CaptureReader, CaptureRt, PreparedTrack, RenderPlan, capture_pair,
    engine_pair,
};
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureEndReason, CaptureId, CaptureSpec, EngineEpoch,
    EngineFrame, InputMonitorRoute, ProjectRevision, TransportPosition,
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
fn rt(f: impl FnOnce()) {
    HEAP.with(|c| c.set((0, 0)));
    RT.with(|r| r.set(true));
    f();
    RT.with(|r| r.set(false));
    assert_eq!(HEAP.with(Cell::get), (0, 0));
}
fn spec(channels: CaptureChannels) -> CaptureSpec {
    CaptureSpec {
        loop_range: None,
        id: CaptureId(1),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
        track: 1,
        channels,
    }
}
fn pair(channels: CaptureChannels, capacity: usize) -> (CaptureRt, CaptureReader, CaptureControl) {
    capture_pair(spec(channels), capacity).unwrap()
}
#[test]
fn channels_wrap_and_variable_blocks_preserve_original_raw_samples() {
    for channels in [
        CaptureChannels::MonoLeft,
        CaptureChannels::MonoRight,
        CaptureChannels::Stereo,
    ] {
        let (mut cap, mut reader, ctrl) = pair(channels, 2);
        let mut frame = 0;
        let mut device = u32::MAX - 15;
        for count in [1, 15, 128, 4096, 17] {
            let left = vec![0.25; count];
            let right = vec![-0.5; count];
            rt(|| {
                cap.process(
                    AudioInput {
                        left: &left,
                        right: &right,
                    },
                    EngineFrame(frame),
                    TransportPosition(frame as i64),
                    Some(device),
                )
            });
            let block = reader.try_block().unwrap();
            assert_eq!(block.stamp().source_start.0, frame);
            assert_eq!(block.stamp().frames as usize, count);
            let expected = match channels {
                CaptureChannels::MonoLeft => [0.25, 0.25],
                CaptureChannels::MonoRight => [-0.5, -0.5],
                CaptureChannels::Stereo => [0.25, -0.5],
            };
            assert!(block.samples().iter().all(|sample| *sample == expected));
            reader.recycle(block).unwrap();
            frame += count as u64;
            device = device.wrapping_add(count as u32);
        }
        assert_eq!(ctrl.captured_frames(), frame);
        assert!(ctrl.request_stop(CaptureEndReason::UserStop));
        assert!(!ctrl.request_stop(CaptureEndReason::WriterIo));
        rt(|| {
            cap.process(
                AudioInput {
                    left: &[],
                    right: &[],
                },
                EngineFrame(frame),
                TransportPosition(frame as i64),
                Some(device),
            )
        });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.reason, CaptureEndReason::UserStop);
        assert_eq!(end.frames_captured.0, frame);
        assert!(ctrl.ended());
        assert!(reader.try_terminal().is_none());
    }
}
#[test]
fn pool_exhaustion_retains_valid_prefix_and_records_missing_range() {
    let (mut cap, mut reader, ctrl) = pair(CaptureChannels::Stereo, 2);
    for n in 0..3 {
        rt(|| {
            cap.process(
                AudioInput {
                    left: &[0.25; 16],
                    right: &[-0.5; 16],
                },
                EngineFrame(n * 16),
                TransportPosition(n as i64 * 16),
                None,
            )
        });
    }
    let end = reader.try_terminal().unwrap();
    assert_eq!(end.reason, CaptureEndReason::PoolExhausted);
    assert_eq!(end.frames_captured.0, 32);
    assert_eq!(end.first_missing, Some(EngineFrame(32)));
    assert_eq!(end.lost_frames, Some(16));
    assert_eq!(ctrl.captured_frames(), 32);
    for n in 1..=2 {
        let block = reader.try_block().unwrap();
        assert_eq!(block.stamp().sequence, n);
        reader.recycle(block).unwrap();
    }
    assert!(reader.try_block().is_none());
}
#[test]
fn reader_loss_and_unconsumed_endpoint_drop_always_end() {
    let (mut cap, reader, ctrl) = pair(CaptureChannels::Stereo, 2);
    drop(reader);
    rt(|| {
        cap.process(
            AudioInput {
                left: &[0.; 16],
                right: &[0.; 16],
            },
            EngineFrame(0),
            TransportPosition(0),
            None,
        )
    });
    assert!(ctrl.ended());
    let (cap, mut reader, ctrl) = pair(CaptureChannels::Stereo, 2);
    drop(cap);
    assert!(ctrl.ended());
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::BackendLost
    );
}
#[test]
fn gaps_and_invalid_inputs_are_bounded_and_do_not_fabricate_audio() {
    for mode in 0..5 {
        let (mut cap, mut reader, _) = pair(CaptureChannels::Stereo, 2);
        rt(|| {
            cap.process(
                AudioInput {
                    left: &[0.25; 8],
                    right: &[-0.5; 8],
                },
                EngineFrame(0),
                TransportPosition(0),
                Some(100),
            )
        });
        let block = reader.try_block().unwrap();
        reader.recycle(block).unwrap();
        let oversized = vec![0.; 4097];
        rt(|| match mode {
            0 => cap.process(
                AudioInput {
                    left: &[0.; 8],
                    right: &[0.; 8],
                },
                EngineFrame(20),
                TransportPosition(20),
                Some(120),
            ),
            1 => cap.process(
                AudioInput {
                    left: &[0.; 8],
                    right: &[0.; 8],
                },
                EngineFrame(8),
                TransportPosition(8),
                Some(120),
            ),
            2 => cap.process(
                AudioInput {
                    left: &[f32::NAN; 8],
                    right: &[0.; 8],
                },
                EngineFrame(8),
                TransportPosition(8),
                None,
            ),
            3 => cap.process(
                AudioInput {
                    left: &[0.; 8],
                    right: &[0.; 7],
                },
                EngineFrame(8),
                TransportPosition(8),
                None,
            ),
            _ => cap.process(
                AudioInput {
                    left: &oversized,
                    right: &oversized,
                },
                EngineFrame(8),
                TransportPosition(8),
                None,
            ),
        });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.frames_captured.0, 8);
        assert_eq!(
            end.reason,
            if mode < 2 {
                CaptureEndReason::DeviceDiscontinuity
            } else {
                CaptureEndReason::InvalidInput
            }
        );
        if mode < 2 {
            assert_eq!(end.first_missing, Some(EngineFrame(8)));
            assert_eq!(end.lost_frames, Some(12));
        }
        assert!(reader.try_block().is_none());
    }
}
#[test]
fn integer_overflow_is_an_explicit_terminal_and_foreign_recycle_is_refused() {
    let (mut cap, mut reader, _) = pair(CaptureChannels::Stereo, 2);
    rt(|| {
        cap.process(
            AudioInput {
                left: &[0.; 8],
                right: &[0.; 8],
            },
            EngineFrame(u64::MAX - 1),
            TransportPosition(0),
            None,
        )
    });
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::DurationLimit
    );
    let (mut cap, mut reader, _) = pair(CaptureChannels::Stereo, 2);
    let (mut other, mut other_reader, _) = capture_pair(
        CaptureSpec {
            loop_range: None,
            id: CaptureId(1),
            ..spec(CaptureChannels::Stereo)
        },
        2,
    )
    .unwrap();
    other.process(
        AudioInput {
            left: &[0.; 8],
            right: &[0.; 8],
        },
        EngineFrame(0),
        TransportPosition(0),
        None,
    );
    assert!(reader.recycle(other_reader.try_block().unwrap()).is_err());
    rt(|| {
        cap.finish(
            CaptureEndReason::UserStop,
            EngineFrame(0),
            TransportPosition(0),
            None,
            None,
        )
    });
}
fn plan(revision: u64, audio: bool, mute: bool) -> RenderPlan {
    RenderPlan::new(ProjectRevision(revision), EngineEpoch(1), 48000, vec![])
        .unwrap()
        .with_tracks(vec![PreparedTrack {
            track_id: 1,
            accepts_audio_input: audio,
            gain: 0.5,
            pan: 0.,
            muted: mute,
            effects: vec![],
        }])
        .unwrap()
}
#[test]
fn monitoring_is_independent_of_transport_and_track_selection_then_obeys_mix() {
    let mut engine = AudioEngine::new(plan(1, true, false));
    assert!(
        engine
            .set_input_monitor(Some(InputMonitorRoute {
                track: 2,
                channels: CaptureChannels::Stereo
            }))
            .is_err()
    );
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: 1,
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    let mut left = [0.; 8];
    let mut right = [0.; 8];
    rt(|| {
        engine.process_input_current(
            &mut left,
            &mut right,
            Some(AudioInput {
                left: &[0.25; 8],
                right: &[-0.5; 8],
            }),
        )
    });
    assert_eq!(left, [0.125; 8]);
    assert_eq!(right, [-0.25; 8]);
    assert_eq!(engine.position(), TransportPosition(0));
    assert_eq!(engine.engine_frame(), EngineFrame(8));
    engine.set_input_monitor(None).unwrap();
    rt(|| {
        engine.process_input_current(
            &mut left,
            &mut right,
            Some(AudioInput {
                left: &[0.25; 8],
                right: &[-0.5; 8],
            }),
        )
    });
    assert_eq!(left, [0.; 8]);
    let mut engine = AudioEngine::new(plan(1, true, true));
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: 1,
            channels: CaptureChannels::MonoRight,
        }))
        .unwrap();
    rt(|| {
        engine.process_input_current(
            &mut left,
            &mut right,
            Some(AudioInput {
                left: &[0.25; 8],
                right: &[-0.5; 8],
            }),
        )
    });
    assert_eq!(left, [0.; 8]);
}
#[test]
fn monitor_route_is_inhibited_if_track_is_removed_or_changes_capability() {
    let (mut control, mut engine) = engine_pair(plan(1, true, false));
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: 1,
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    control.publish(plan(2, false, false)).unwrap();
    rt(|| engine.process(&mut [], &mut []));
    assert!(engine.input_monitor().is_none());
    assert_eq!(control.collect_retired(), 1);
    assert!(
        engine
            .set_input_monitor(Some(InputMonitorRoute {
                track: 1,
                channels: CaptureChannels::Stereo
            }))
            .is_err()
    );
}

#[test]
fn monitoring_enters_the_shared_raw_sum_before_real_drive_and_fader() {
    use studio_audio_engine::{PreparedClip, PreparedEffect, ProgramKey};
    use studio_realtime_contracts::EffectProgram;
    let program = EffectProgram::Drive {
        amount: 2.,
        mix: 1.,
    };
    let dsp = studio_dsp::prepare_effect(48000, program).unwrap();
    let plan = RenderPlan::new(
        ProjectRevision(1),
        EngineEpoch(1),
        48000,
        vec![PreparedClip {
            id: 1,
            track_id: 1,
            start_frame: 0,
            source_offset: 0,
            length_frames: 16,
            fade_in_frames: 0,
            fade_out_frames: 0,
            power_in: false,
            power_out: false,
            gain: 1.,
            pan: 0.,
            muted: false,
            reverse: false,
            samples: vec![[0.25; 2]; 16].into(),
        }],
    )
    .unwrap()
    .with_tracks(vec![PreparedTrack {
        track_id: 1,
        accepts_audio_input: true,
        gain: 0.5,
        pan: 0.,
        muted: false,
        effects: vec![PreparedEffect {
            device_id: 2,
            program_key: ProgramKey::new(program.key_words().to_vec()).unwrap(),
            bypassed: false,
            accepts_sidechain: false,
            memory_bytes: dsp.memory_bytes,
            tail_frames: dsp.tail_frames,
            latency_frames: dsp.latency_frames,
            processor: dsp.processor,
        }],
    }])
    .unwrap();
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: 1,
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    let mut left = [0.; 16];
    let mut right = [0.; 16];
    rt(|| {
        engine.process_input_current(
            &mut left,
            &mut right,
            Some(AudioInput {
                left: &[0.25; 16],
                right: &[0.25; 16],
            }),
        )
    });
    let expected = 1_f32.tanh() * 0.5;
    assert!(
        left.iter()
            .chain(&right)
            .all(|sample| (*sample - expected).abs() < 1e-7)
    );
}

use studio_realtime_contracts::{CaptureLoop, CaptureTimeline};
fn loop_range(start: i64, end: i64) -> CaptureLoop {
    CaptureLoop {
        start: TransportPosition(start),
        end: TransportPosition(end),
    }
}
fn loop_pair(
    channels: CaptureChannels,
    range: CaptureLoop,
    capacity: usize,
) -> (CaptureRt, CaptureReader, CaptureControl) {
    capture_pair(
        CaptureSpec {
            loop_range: Some(range),
            ..spec(channels)
        },
        capacity,
    )
    .unwrap()
}
#[test]
fn loop_spans_preserve_pcm_one_block_per_callback_and_all_channel_layouts() {
    let range = loop_range(100, 356);
    for channels in [
        CaptureChannels::MonoLeft,
        CaptureChannels::MonoRight,
        CaptureChannels::Stereo,
    ] {
        let (mut cap, mut reader, control) = loop_pair(channels, range, 2);
        let left: [f32; 4096] = std::array::from_fn(|n| n as f32 / 4096.);
        let right = left.map(|sample| -sample);
        let mut transport = TransportPosition(300);
        let mut frame = 0;
        let mut device = u32::MAX - 15;
        for count in [56, 128, 4096, 17] {
            let map =
                CaptureTimeline::for_block(transport, Some(range), count, cap.next_pass()).unwrap();
            rt(|| {
                cap.process_timeline(
                    AudioInput {
                        left: &left[..count as usize],
                        right: &right[..count as usize],
                    },
                    EngineFrame(frame),
                    Some(device),
                    map,
                )
            });
            assert!(!control.ended());
            let block = reader.try_block().unwrap();
            assert_eq!(block.spans(), map.spans());
            assert_eq!(block.stamp().source_start.0, frame);
            assert_eq!(block.stamp().engine_start.0, frame);
            assert_eq!(block.stamp().transport_start, transport);
            for (n, sample) in block.samples().iter().enumerate() {
                let expected = match channels {
                    CaptureChannels::MonoLeft => [left[n]; 2],
                    CaptureChannels::MonoRight => [right[n]; 2],
                    CaptureChannels::Stereo => [left[n], right[n]],
                };
                assert_eq!(*sample, expected);
            }
            assert!(
                reader.try_block().is_none(),
                "one physical block, never one per span"
            );
            reader.recycle(block).unwrap();
            transport = map.next_transport();
            frame += u64::from(count);
            device = device.wrapping_add(count);
            assert_eq!(cap.next_pass(), map.next_pass());
        }
        control.request_stop(CaptureEndReason::UserStop);
        let empty = CaptureTimeline::for_block(transport, Some(range), 0, cap.next_pass()).unwrap();
        rt(|| {
            cap.process_timeline(
                AudioInput {
                    left: &[],
                    right: &[],
                },
                EngineFrame(frame),
                Some(device),
                empty,
            )
        });
        let terminal = reader.try_terminal().unwrap();
        assert_eq!(terminal.reason, CaptureEndReason::UserStop);
        assert_eq!(terminal.engine_end, EngineFrame(frame));
        assert_eq!(terminal.transport_end, transport);
        assert_eq!(terminal.frames_captured.0, frame);
    }
}
#[test]
fn final_pass_captures_only_prefix_and_terminal_can_precede_reader_drain() {
    let range = loop_range(100, 356);
    let (mut cap, mut reader, control) = loop_pair(CaptureChannels::Stereo, range, 2);
    let mut frame = 0;
    for pass in 0..63 {
        let map =
            CaptureTimeline::for_block(TransportPosition(100), Some(range), 256, pass).unwrap();
        rt(|| {
            cap.process_timeline(
                AudioInput {
                    left: &[0.25; 256],
                    right: &[-0.5; 256],
                },
                EngineFrame(frame),
                None,
                map,
            )
        });
        let block = reader.try_block().unwrap();
        reader.recycle(block).unwrap();
        frame += 256;
    }
    let first = CaptureTimeline::for_block(TransportPosition(100), Some(range), 200, 63).unwrap();
    rt(|| {
        cap.process_timeline(
            AudioInput {
                left: &[0.25; 200],
                right: &[-0.5; 200],
            },
            EngineFrame(frame),
            None,
            first,
        )
    });
    frame += 200;
    let last = CaptureTimeline::for_block(TransportPosition(300), Some(range), 128, 63).unwrap();
    rt(|| {
        cap.process_timeline(
            AudioInput {
                left: &[0.25; 128],
                right: &[-0.5; 128],
            },
            EngineFrame(frame),
            None,
            last,
        )
    });
    let end = reader.try_terminal().unwrap();
    assert!(control.ended());
    assert_eq!(cap.next_pass(), 64);
    assert_eq!(end.reason, CaptureEndReason::PassLimit);
    assert_eq!(end.last_sequence, 65);
    assert_eq!(end.frames_captured.0, 64 * 256);
    assert_eq!(end.engine_end.0, 64 * 256);
    assert_eq!(end.transport_end, TransportPosition(100));
    assert_eq!((end.first_missing, end.lost_frames), (None, None));
    let previous = reader.try_block().unwrap();
    let final_block = reader.try_block().unwrap();
    assert_eq!(final_block.stamp().frames, 56);
    assert_eq!(final_block.spans()[0].pass(), 63);
    assert_eq!(final_block.samples().len(), 56);
    reader.recycle(previous).unwrap();
    reader.recycle(final_block).unwrap();
    // The next hardware callback must not attempt a pass64 map or publish audio.
    rt(|| {
        cap.process_timeline(
            AudioInput {
                left: &[0.; 128],
                right: &[0.; 128],
            },
            EngineFrame(frame + 128),
            None,
            last,
        )
    });
    assert!(reader.try_block().is_none());
    assert!(reader.try_terminal().is_none());
}
#[test]
fn one_frame_loop_records_64_samples_of_a_full_hardware_callback_without_allocating() {
    let range = loop_range(137, 138);
    let (mut cap, mut reader, _) = loop_pair(CaptureChannels::Stereo, range, 2);
    let map = CaptureTimeline::for_block(TransportPosition(137), Some(range), 4096, 0).unwrap();
    rt(|| {
        cap.process_timeline(
            AudioInput {
                left: &[0.25; 4096],
                right: &[-0.5; 4096],
            },
            EngineFrame(9000),
            Some(u32::MAX - 15),
            map,
        )
    });
    let end = reader.try_terminal().unwrap();
    assert_eq!(end.engine_end, EngineFrame(9064));
    assert_eq!(end.frames_captured.0, 64);
    assert_eq!(end.reason, CaptureEndReason::PassLimit);
    assert_eq!((end.first_missing, end.lost_frames), (None, None));
    let block = reader.try_block().unwrap();
    assert_eq!(block.spans().len(), 64);
    assert_eq!(block.stamp().device_frame32, Some(u32::MAX - 15));
    assert_eq!(block.samples().len(), 64);
    reader.recycle(block).unwrap();
}
#[test]
fn loop_maps_require_frozen_bounds_expected_pass_and_transport_before_publication() {
    let range = loop_range(100, 356);
    for mode in 0..4 {
        let (mut cap, mut reader, _) = loop_pair(CaptureChannels::Stereo, range, 2);
        let initial =
            CaptureTimeline::for_block(TransportPosition(300), Some(range), 128, 0).unwrap();
        rt(|| {
            cap.process_timeline(
                AudioInput {
                    left: &[0.; 128],
                    right: &[0.; 128],
                },
                EngineFrame(0),
                None,
                initial,
            )
        });
        let block = reader.try_block().unwrap();
        reader.recycle(block).unwrap();
        let next = match mode {
            0 => CaptureTimeline::for_block(TransportPosition(172), Some(range), 128, 0),
            1 => CaptureTimeline::for_block(TransportPosition(173), Some(range), 128, 1),
            2 => CaptureTimeline::for_block(
                TransportPosition(172),
                Some(loop_range(100, 357)),
                128,
                1,
            ),
            _ => CaptureTimeline::linear(TransportPosition(172), 128),
        }
        .unwrap();
        rt(|| {
            cap.process_timeline(
                AudioInput {
                    left: &[0.; 128],
                    right: &[0.; 128],
                },
                EngineFrame(128),
                None,
                next,
            )
        });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.reason, CaptureEndReason::InvalidTimeline);
        assert_eq!(end.frames_captured.0, 128);
        assert!(reader.try_block().is_none());
    }
    // The linear API retains its explicit refusal for a frozen loop spec.
    let (mut cap, mut reader, _) = loop_pair(CaptureChannels::Stereo, range, 2);
    rt(|| {
        cap.process(
            AudioInput {
                left: &[0.; 16],
                right: &[0.; 16],
            },
            EngineFrame(0),
            TransportPosition(100),
            None,
        )
    });
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::LoopUnsupported
    );
}
#[test]
fn loop_gaps_saturation_writer_loss_and_first_stop_keep_exact_valid_prefix() {
    let range = loop_range(100, 356);
    for mode in 0..5 {
        let (mut cap, mut reader, control) = loop_pair(CaptureChannels::Stereo, range, 2);
        let first =
            CaptureTimeline::for_block(TransportPosition(300), Some(range), 128, 0).unwrap();
        rt(|| {
            cap.process_timeline(
                AudioInput {
                    left: &[0.; 128],
                    right: &[0.; 128],
                },
                EngineFrame(0),
                Some(100),
                first,
            )
        });
        let second =
            CaptureTimeline::for_block(first.next_transport(), Some(range), 128, first.next_pass())
                .unwrap();
        let (engine, device, expected) = match mode {
            0 => (141, Some(241), CaptureEndReason::DeviceDiscontinuity),
            1 => (128, Some(241), CaptureEndReason::DeviceDiscontinuity),
            2 => {
                rt(|| {
                    cap.process_timeline(
                        AudioInput {
                            left: &[0.; 128],
                            right: &[0.; 128],
                        },
                        EngineFrame(128),
                        Some(228),
                        second,
                    )
                });
                (256, Some(356), CaptureEndReason::PoolExhausted)
            }
            3 => {
                assert!(control.request_stop(CaptureEndReason::Seek));
                assert!(!control.request_stop(CaptureEndReason::WriterIo));
                (128, Some(228), CaptureEndReason::Seek)
            }
            _ => (128, Some(228), CaptureEndReason::UserStop),
        };
        if mode == 4 {
            control.request_stop(CaptureEndReason::UserStop);
        }
        let next = if mode == 2 {
            CaptureTimeline::for_block(
                second.next_transport(),
                Some(range),
                128,
                second.next_pass(),
            )
            .unwrap()
        } else {
            second
        };
        rt(|| {
            cap.process_timeline(
                AudioInput {
                    left: &[0.; 128],
                    right: &[0.; 128],
                },
                EngineFrame(engine),
                device,
                next,
            )
        });
        let end = reader.try_terminal().unwrap();
        assert_eq!(end.reason, expected);
        assert_eq!(end.frames_captured.0, if mode == 2 { 256 } else { 128 });
        if mode < 2 {
            assert_eq!(end.first_missing, Some(EngineFrame(128)));
            assert_eq!(end.lost_frames, Some(13));
        }
        if mode == 2 {
            assert_eq!(end.first_missing, Some(EngineFrame(256)));
            assert_eq!(end.lost_frames, Some(128));
        }
    }
    let (mut cap, reader, control) = loop_pair(CaptureChannels::Stereo, range, 2);
    drop(reader);
    let map = CaptureTimeline::for_block(TransportPosition(100), Some(range), 16, 0).unwrap();
    rt(|| {
        cap.process_timeline(
            AudioInput {
                left: &[0.; 16],
                right: &[0.; 16],
            },
            EngineFrame(0),
            None,
            map,
        )
    });
    assert!(control.ended());
}
#[test]
fn linear_transport_discontinuity_is_rejected_and_negative_preroll_is_valid() {
    let (mut cap, mut reader, _) = pair(CaptureChannels::Stereo, 2);
    rt(|| {
        cap.process(
            AudioInput {
                left: &[0.; 128],
                right: &[0.; 128],
            },
            EngineFrame(1000),
            TransportPosition(-128),
            None,
        )
    });
    let block = reader.try_block().unwrap();
    assert_eq!(block.stamp().transport_start, TransportPosition(-128));
    reader.recycle(block).unwrap();
    rt(|| {
        cap.process(
            AudioInput {
                left: &[0.; 16],
                right: &[0.; 16],
            },
            EngineFrame(1128),
            TransportPosition(1),
            None,
        )
    });
    assert_eq!(
        reader.try_terminal().unwrap().reason,
        CaptureEndReason::InvalidTimeline
    );
}
#[test]
fn engine_preview_normalises_beyond_end_without_changing_playback_and_rejects_preroll_loop_capture()
{
    let range = loop_range(100, 356);
    let mut engine = AudioEngine::new(plan(1, true, false));
    engine.set_loop(Some((100, 356)));
    assert!(engine.capture_timeline(1, 0).is_err());
    assert!(
        engine.capture_timeline(0, 0).is_err(),
        "capture before loop start remains invalid"
    );
    engine.play(true);
    engine.seek(TransportPosition(868));
    let before = (engine.position(), engine.engine_frame(), engine.metrics());
    let mut map = None;
    rt(|| map = Some(engine.capture_timeline(128, 0).unwrap()));
    let map = map.unwrap();
    assert_eq!(map.start(), TransportPosition(100));
    assert_eq!(map.first_pass(), 0);
    assert_eq!(
        (engine.position(), engine.engine_frame(), engine.metrics()),
        before
    );
    let (mut cap, mut reader, _) = loop_pair(CaptureChannels::Stereo, range, 2);
    rt(|| {
        cap.process_timeline(
            AudioInput {
                left: &[0.25; 128],
                right: &[-0.5; 128],
            },
            engine.engine_frame(),
            None,
            map,
        )
    });
    let mut left = [0.; 128];
    let mut right = [0.; 128];
    rt(|| engine.process_current(&mut left, &mut right));
    assert_eq!(engine.position(), map.next_transport());
    assert_eq!(engine.engine_frame(), EngineFrame(128));
    let block = reader.try_block().unwrap();
    reader.recycle(block).unwrap();
    engine.seek(TransportPosition(99));
    assert!(engine.capture_timeline(128, 0).is_err());
}
