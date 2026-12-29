//! Owned preallocated blocks; the RT endpoint is destroyed only after backend quiescence.
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use studio_realtime_contracts::{
    AudioInput, CaptureEndReason, CaptureSpan, CaptureSpec, CaptureStamp, CaptureTerminal,
    CaptureTimeline, EngineFrame, MAX_BLOCK_FRAMES, MAX_CAPTURE_POOL_BLOCKS, SourceFrame,
    TransportPosition,
};
static NEXT_POOL: AtomicU64 = AtomicU64::new(1);
#[derive(Debug)]
pub struct CaptureBlock {
    pool: u64,
    stamp: CaptureStamp,
    timeline: CaptureTimeline,
    samples: [[f32; 2]; MAX_BLOCK_FRAMES],
}
impl CaptureBlock {
    pub fn stamp(&self) -> CaptureStamp {
        self.stamp
    }
    pub fn spans(&self) -> &[CaptureSpan] {
        self.timeline.spans()
    }
    pub fn samples(&self) -> &[[f32; 2]] {
        &self.samples[..self.stamp.frames as usize]
    }
}
struct Shared {
    stop: AtomicU32,
    captured: AtomicU64,
    ended: AtomicBool,
}
/// Clone only outside RT. Requests reserve no audio queue space and never wait.
#[derive(Clone)]
pub struct CaptureControl(Arc<Shared>);
fn reason_code(reason: CaptureEndReason) -> u32 {
    match reason {
        CaptureEndReason::UserStop => 1,
        CaptureEndReason::Cancelled => 2,
        CaptureEndReason::Seek => 3,
        CaptureEndReason::TransportStopped => 4,
        CaptureEndReason::InvalidEpoch => 5,
        CaptureEndReason::InputLost => 6,
        CaptureEndReason::InvalidInput => 7,
        CaptureEndReason::PoolExhausted => 8,
        CaptureEndReason::WriterLost => 9,
        CaptureEndReason::WriterIo => 10,
        CaptureEndReason::BackendLost => 11,
        CaptureEndReason::ControlBackpressure => 12,
        CaptureEndReason::DeviceDiscontinuity => 13,
        CaptureEndReason::DurationLimit => 14,
        CaptureEndReason::LoopUnsupported => 15,
        CaptureEndReason::PassLimit => 16,
        CaptureEndReason::LoopChanged => 17,
        CaptureEndReason::InvalidTimeline => 18,
        CaptureEndReason::PunchOut => 19,
    }
}
fn reason_from(code: u32) -> Option<CaptureEndReason> {
    match code {
        1 => Some(CaptureEndReason::UserStop),
        2 => Some(CaptureEndReason::Cancelled),
        3 => Some(CaptureEndReason::Seek),
        4 => Some(CaptureEndReason::TransportStopped),
        5 => Some(CaptureEndReason::InvalidEpoch),
        6 => Some(CaptureEndReason::InputLost),
        7 => Some(CaptureEndReason::InvalidInput),
        8 => Some(CaptureEndReason::PoolExhausted),
        9 => Some(CaptureEndReason::WriterLost),
        10 => Some(CaptureEndReason::WriterIo),
        11 => Some(CaptureEndReason::BackendLost),
        12 => Some(CaptureEndReason::ControlBackpressure),
        13 => Some(CaptureEndReason::DeviceDiscontinuity),
        14 => Some(CaptureEndReason::DurationLimit),
        15 => Some(CaptureEndReason::LoopUnsupported),
        16 => Some(CaptureEndReason::PassLimit),
        17 => Some(CaptureEndReason::LoopChanged),
        18 => Some(CaptureEndReason::InvalidTimeline),
        19 => Some(CaptureEndReason::PunchOut),
        _ => None,
    }
}
impl CaptureControl {
    pub fn request_stop(&self, reason: CaptureEndReason) -> bool {
        if self.ended() {
            return false;
        }
        self.0
            .stop
            .compare_exchange(0, reason_code(reason), Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
    pub fn requested_stop(&self) -> Option<CaptureEndReason> {
        reason_from(self.0.stop.load(Ordering::SeqCst))
    }
    pub fn captured_frames(&self) -> u64 {
        self.0.captured.load(Ordering::Acquire)
    }
    pub fn ended(&self) -> bool {
        self.0.ended.load(Ordering::Acquire)
    }
}
pub struct CaptureRt {
    spec: CaptureSpec,
    free: Consumer<Box<CaptureBlock>>,
    full: Producer<Box<CaptureBlock>>,
    end: Producer<CaptureTerminal>,
    control: CaptureControl,
    sequence: u64,
    frames: u64,
    held: Option<Box<CaptureBlock>>,
    terminal: Option<CaptureTerminal>,
    next_engine: Option<EngineFrame>,
    next_device: Option<u32>,
    next_transport: Option<TransportPosition>,
    next_pass: u8,
}
pub struct CaptureReader {
    pool: u64,
    spec: CaptureSpec,
    free: Producer<Box<CaptureBlock>>,
    full: Consumer<Box<CaptureBlock>>,
    end: Consumer<CaptureTerminal>,
    control: CaptureControl,
}
impl CaptureReader {
    pub fn spec(&self) -> CaptureSpec {
        self.spec
    }
    pub fn control(&self) -> CaptureControl {
        self.control.clone()
    }
    pub fn try_block(&mut self) -> Option<Box<CaptureBlock>> {
        self.full.pop().ok()
    }
    pub fn recycle(&mut self, block: Box<CaptureBlock>) -> Result<(), Box<CaptureBlock>> {
        if block.pool != self.pool || block.stamp.spec != self.spec {
            return Err(block);
        }
        self.free.push(block).map_err(|PushError::Full(b)| b)
    }
    pub fn try_terminal(&mut self) -> Option<CaptureTerminal> {
        self.end.pop().ok()
    }
}
impl Drop for CaptureReader {
    fn drop(&mut self) {
        self.control.request_stop(CaptureEndReason::WriterLost);
    }
}
pub fn capture_pair(
    spec: CaptureSpec,
    capacity: usize,
) -> Result<(CaptureRt, CaptureReader, CaptureControl), String> {
    spec.validate().map_err(str::to_owned)?;
    if !(2..=MAX_CAPTURE_POOL_BLOCKS).contains(&capacity) {
        return Err("Capture pool must hold2..64blocks".into());
    }
    let pool = NEXT_POOL
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| "Capture pool identities exhausted".to_string())?;
    let (mut free, rt_free) = RingBuffer::new(capacity);
    let (full, reader_full) = RingBuffer::new(capacity);
    let (end, reader_end) = RingBuffer::new(1);
    let stamp = CaptureStamp {
        spec,
        sequence: 0,
        engine_start: EngineFrame(0),
        source_start: SourceFrame(0),
        transport_start: TransportPosition(0),
        device_frame32: None,
        frames: 0,
    };
    for _ in 0..capacity {
        let block = Box::new(CaptureBlock {
            pool,
            stamp,
            timeline: CaptureTimeline::linear(TransportPosition(0), 0)
                .map_err(|_| "Empty capture map invalid")?,
            samples: [[0.0; 2]; MAX_BLOCK_FRAMES],
        });
        if free.push(block).is_err() {
            return Err("Capture pool initialization failed".into());
        }
    }
    let control = CaptureControl(Arc::new(Shared {
        stop: AtomicU32::new(0),
        captured: AtomicU64::new(0),
        ended: AtomicBool::new(false),
    }));
    Ok((
        CaptureRt {
            spec,
            free: rt_free,
            full,
            end,
            control: control.clone(),
            sequence: 0,
            frames: 0,
            held: None,
            terminal: None,
            next_engine: None,
            next_device: None,
            next_transport: None,
            next_pass: 0,
        },
        CaptureReader {
            pool,
            spec,
            free,
            full: reader_full,
            end: reader_end,
            control: control.clone(),
        },
        control,
    ))
}
impl CaptureRt {
    pub fn spec(&self) -> CaptureSpec {
        self.spec
    }
    /// Copy-only pass cursor;64 means the voluntarily completed final pass.
    pub fn next_pass(&self) -> u8 {
        self.next_pass
    }
    /// Called by the callback before playback, using the engine's pure preview.
    /// Owns one prepared block per callback regardless of the number of wraps.
    pub fn process_timeline(
        &mut self,
        input: AudioInput<'_>,
        engine: EngineFrame,
        device: Option<u32>,
        timeline: CaptureTimeline,
    ) {
        let transport = timeline.start();
        if let Some(terminal) = self.terminal.take()
            && let Err(PushError::Full(value)) = self.end.push(terminal)
        {
            self.terminal = Some(value);
        }
        if self.control.ended() {
            return;
        }
        if let Some(reason) = reason_from(self.control.0.stop.load(Ordering::SeqCst)) {
            self.finish(reason, engine, transport, None, None);
            return;
        }
        if self.full.is_abandoned() || self.free.is_abandoned() {
            self.finish(
                CaptureEndReason::WriterLost,
                engine,
                transport,
                Some(engine),
                None,
            );
            return;
        }
        if input.left.len() != input.right.len()
            || input.left.len() > MAX_BLOCK_FRAMES
            || input
                .left
                .iter()
                .chain(input.right.iter())
                .any(|v| !v.is_finite())
        {
            self.finish(
                CaptureEndReason::InvalidInput,
                engine,
                transport,
                Some(engine),
                Some(input.left.len().min(u32::MAX as usize) as u32),
            );
            return;
        }
        if self.next_engine.is_some_and(|n| n != engine) {
            self.finish(
                CaptureEndReason::DeviceDiscontinuity,
                engine,
                transport,
                self.next_engine,
                self.next_engine
                    .and_then(|expected| engine.0.checked_sub(expected.0))
                    .and_then(|lost| u32::try_from(lost).ok()),
            );
            return;
        }
        if let (Some(expected), Some(actual)) = (self.next_device, device)
            && expected != actual
        {
            self.finish(
                CaptureEndReason::DeviceDiscontinuity,
                engine,
                transport,
                self.next_engine.or(Some(engine)),
                Some(actual.wrapping_sub(expected)).filter(|gap| *gap <= i32::MAX as u32),
            );
            return;
        }
        if timeline
            .validate(
                self.next_transport.unwrap_or(transport),
                self.spec.loop_range,
                input.left.len() as u32,
                self.next_pass,
            )
            .is_err()
        {
            self.finish(
                CaptureEndReason::InvalidTimeline,
                engine,
                transport,
                Some(engine),
                None,
            );
            return;
        }
        if input.left.is_empty() {
            return;
        }
        let frames = timeline.frames();
        if engine.0.checked_add(u64::from(frames)).is_none()
            || self.sequence.checked_add(1).is_none()
        {
            self.finish(
                CaptureEndReason::DurationLimit,
                engine,
                transport,
                Some(engine),
                Some(frames),
            );
            return;
        }
        let max_frames = (u64::from(self.spec.sample_rate) * 3600).min(512 * 1024 * 1024 / 8);
        if self.frames.saturating_add(u64::from(frames)) > max_frames {
            self.finish(
                CaptureEndReason::DurationLimit,
                engine,
                transport,
                Some(engine),
                Some(frames),
            );
            return;
        }
        let Ok(mut block) = self.free.pop() else {
            self.finish(
                CaptureEndReason::PoolExhausted,
                engine,
                transport,
                Some(engine),
                Some(frames),
            );
            return;
        };
        block.stamp = CaptureStamp {
            spec: self.spec,
            sequence: self.sequence + 1,
            engine_start: engine,
            source_start: SourceFrame(self.frames),
            transport_start: transport,
            device_frame32: device,
            frames,
        };
        block.timeline = timeline;
        for n in 0..frames as usize {
            block.samples[n] = match self.spec.channels {
                studio_realtime_contracts::CaptureChannels::MonoLeft => [input.left[n]; 2],
                studio_realtime_contracts::CaptureChannels::MonoRight => [input.right[n]; 2],
                studio_realtime_contracts::CaptureChannels::Stereo => {
                    [input.left[n], input.right[n]]
                }
            };
        }
        match self.full.push(block) {
            Ok(()) => {
                self.sequence += 1;
                self.frames += u64::from(frames);
                self.next_engine = Some(EngineFrame(engine.0 + u64::from(frames)));
                self.next_transport = Some(timeline.next_transport());
                self.next_pass = timeline.next_pass();
                self.next_device = device.map(|v| v.wrapping_add(frames));
                self.control
                    .0
                    .captured
                    .store(self.frames, Ordering::Release);
                if timeline.reached_pass_limit() {
                    self.finish(
                        CaptureEndReason::PassLimit,
                        EngineFrame(engine.0 + u64::from(frames)),
                        timeline.next_transport(),
                        None,
                        None,
                    );
                }
            }
            Err(PushError::Full(block)) => {
                self.held = Some(block);
                self.finish(
                    CaptureEndReason::WriterLost,
                    engine,
                    transport,
                    Some(engine),
                    Some(frames),
                );
            }
        }
    }
    pub fn requested_stop(&self) -> Option<CaptureEndReason> {
        self.control.requested_stop()
    }
    pub fn service_requested_stop(
        &mut self,
        engine: EngineFrame,
        transport: TransportPosition,
    ) -> bool {
        if let Some(reason) = self.requested_stop() {
            self.finish(reason, engine, transport, None, None);
            return true;
        }
        false
    }
    pub fn control_ended(&self) -> bool {
        self.control.ended()
    }
    /// Control asks stop separately; callback services it even on zero-length/error returns.
    pub fn finish(
        &mut self,
        reason: CaptureEndReason,
        engine: EngineFrame,
        transport: TransportPosition,
        missing: Option<EngineFrame>,
        lost: Option<u32>,
    ) {
        if self.control.ended() {
            return;
        }
        let code = self
            .control
            .0
            .stop
            .compare_exchange(0, reason_code(reason), Ordering::SeqCst, Ordering::SeqCst)
            .err()
            .unwrap_or(reason_code(reason));
        let reason = reason_from(code).unwrap_or(reason);
        let terminal = CaptureTerminal {
            spec: self.spec,
            last_sequence: self.sequence,
            frames_captured: SourceFrame(self.frames),
            engine_end: engine,
            transport_end: transport,
            reason,
            first_missing: missing,
            lost_frames: lost,
        };
        if let Err(PushError::Full(value)) = self.end.push(terminal) {
            self.terminal = Some(value);
        }
        self.control.0.ended.store(true, Ordering::Release);
    }
    /// Legacy linear admission. A loop spec needs the explicit shared timeline.
    pub fn process(
        &mut self,
        input: AudioInput<'_>,
        engine: EngineFrame,
        transport: TransportPosition,
        device: Option<u32>,
    ) {
        if self.spec.loop_range.is_some() {
            self.finish(
                CaptureEndReason::LoopUnsupported,
                engine,
                transport,
                None,
                None,
            );
            return;
        }
        // Bound the preview before construction. The common path services stops
        // and reports invalid dimensions before checking the resulting map.
        let timeline =
            CaptureTimeline::linear(transport, input.left.len().min(MAX_BLOCK_FRAMES) as u32);
        match timeline {
            Ok(timeline) => self.process_timeline(input, engine, device, timeline),
            Err(_) => self.finish(
                CaptureEndReason::DurationLimit,
                engine,
                transport,
                Some(engine),
                Some(input.left.len().min(u32::MAX as usize) as u32),
            ),
        }
    }
}

// The endpoint and its heap-owned queues must only be dropped after backend
// quiescence on the non-RT owner. Pending, never-consumed starts terminate too.
impl Drop for CaptureRt {
    fn drop(&mut self) {
        self.finish(
            CaptureEndReason::BackendLost,
            self.next_engine.unwrap_or(EngineFrame(0)),
            self.next_transport.unwrap_or(TransportPosition(0)),
            None,
            None,
        );
    }
}
