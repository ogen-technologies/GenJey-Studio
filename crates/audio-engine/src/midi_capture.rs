//! Preallocated Copy-block recording queue. Construct and destroy both endpoints
//! outside RT after backend quiescence. The callback never clones its Arc.
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use studio_realtime_contracts::{
    EngineFrame, LiveEvent, MAX_LIVE_EVENTS_PER_BLOCK, MAX_MIDI_CAPTURE_BLOCKS,
    MAX_MIDI_CAPTURE_CC, MAX_MIDI_CAPTURE_NOTES, MidiCaptureBlock, MidiCaptureEndReason,
    MidiCaptureStamp, MidiCaptureTerminal, MidiCapturedControl, MidiRecordingSpec,
    TransportPosition,
};
struct Shared {
    // Sender is used only by the control owner. RT owns the independent
    // consumer; it never accesses the lock, not even on overload.
    cc_tx: std::sync::Mutex<Producer<MidiCapturedControl>>,
    stop: AtomicU32,
    ended: AtomicBool,
    blocks: AtomicU64,
    events: AtomicU64,
}
#[derive(Clone)]
pub struct MidiCaptureControl(Arc<Shared>);
impl MidiCaptureControl {
    /// GUI/control thread only. The next accepted callback timestamps the CC.
    pub fn send_cc(&self, cc: MidiCapturedControl) -> Result<(), &'static str> {
        if self.ended() || self.requested_stop().is_some() {
            return Err("Prise MIDI terminée");
        }
        if !cc.valid() {
            return Err("Contrôleur hors limites");
        }
        if self
            .0
            .cc_tx
            .try_lock()
            .is_ok_and(|mut tx| tx.push(cc).is_ok())
        {
            return Ok(());
        }
        self.request_stop(MidiCaptureEndReason::QueueFull);
        Err("File des contrôleurs saturée, arrêt de la prise MIDI")
    }
    pub fn request_stop(&self, reason: MidiCaptureEndReason) -> bool {
        if self.ended() {
            return false;
        }
        self.0
            .stop
            .compare_exchange(0, reason as u32, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
    pub fn requested_stop(&self) -> Option<MidiCaptureEndReason> {
        MidiCaptureEndReason::from_code(self.0.stop.load(Ordering::Acquire))
    }
    pub fn ended(&self) -> bool {
        self.0.ended.load(Ordering::Acquire)
    }
    pub fn blocks_captured(&self) -> u64 {
        self.0.blocks.load(Ordering::Acquire)
    }
    pub fn events_captured(&self) -> u64 {
        self.0.events.load(Ordering::Acquire)
    }
}
pub struct MidiCaptureRt {
    spec: MidiRecordingSpec,
    full: Producer<MidiCaptureBlock>,
    end: Producer<MidiCaptureTerminal>,
    control: MidiCaptureControl,
    sequence: u64,
    events: u64,
    ons: u32,
    elapsed: u64,
    cc: Consumer<MidiCapturedControl>,
    cc_seen: usize,
    next: Option<(EngineFrame, TransportPosition)>,
    terminal: Option<MidiCaptureTerminal>,
}
pub struct MidiCaptureReader {
    spec: MidiRecordingSpec,
    full: Consumer<MidiCaptureBlock>,
    end: Consumer<MidiCaptureTerminal>,
    control: MidiCaptureControl,
}
pub fn midi_capture_pair(
    spec: MidiRecordingSpec,
    capacity: usize,
) -> Result<(MidiCaptureRt, MidiCaptureReader, MidiCaptureControl), &'static str> {
    spec.validate()?;
    if !(2..=MAX_MIDI_CAPTURE_BLOCKS).contains(&capacity) {
        return Err("Capacité MIDI hors limites");
    }
    let (full_tx, full_rx) = RingBuffer::new(capacity);
    let (end_tx, end_rx) = RingBuffer::new(1);
    let (cc_tx, cc) = RingBuffer::new(256);
    let control = MidiCaptureControl(Arc::new(Shared {
        cc_tx: std::sync::Mutex::new(cc_tx),
        stop: AtomicU32::new(0),
        ended: AtomicBool::new(false),
        blocks: AtomicU64::new(0),
        events: AtomicU64::new(0),
    }));
    Ok((
        MidiCaptureRt {
            spec,
            full: full_tx,
            end: end_tx,
            control: control.clone(),
            sequence: 0,
            events: 0,
            ons: 0,
            elapsed: 0,
            cc,
            cc_seen: 0,
            next: None,
            terminal: None,
        },
        MidiCaptureReader {
            spec,
            full: full_rx,
            end: end_rx,
            control: control.clone(),
        },
        control,
    ))
}
impl MidiCaptureReader {
    pub fn spec(&self) -> MidiRecordingSpec {
        self.spec
    }
    pub fn control(&self) -> MidiCaptureControl {
        self.control.clone()
    }
    pub fn try_block(&mut self) -> Option<MidiCaptureBlock> {
        self.full.pop().ok()
    }
    pub fn try_terminal(&mut self) -> Option<MidiCaptureTerminal> {
        self.end.pop().ok()
    }
    pub fn is_abandoned(&self) -> bool {
        self.full.is_abandoned()
    }
}
impl Drop for MidiCaptureRt {
    // Only control/native-close after confirmed quiescence may destroy this
    // endpoint. No invented terminal: a reader reports an interrupted prefix.
    fn drop(&mut self) {
        self.control.0.ended.store(true, Ordering::Release);
    }
}
impl MidiCaptureRt {
    pub fn spec(&self) -> MidiRecordingSpec {
        self.spec
    }
    /// Non-RT only: control clone retains the endpoint's shared state.
    pub fn control(&self) -> MidiCaptureControl {
        self.control.clone()
    }
    pub fn control_ended(&self) -> bool {
        self.control.ended()
    }
    pub fn requested_stop(&self) -> Option<MidiCaptureEndReason> {
        self.control.requested_stop()
    }
    pub fn service_requested_stop(
        &mut self,
        engine: EngineFrame,
        transport: TransportPosition,
    ) -> bool {
        if let Some(reason) = self.requested_stop() {
            self.finish(reason, engine, transport, None, None);
        }
        self.control_ended()
    }
    pub fn finish(
        &mut self,
        reason: MidiCaptureEndReason,
        engine: EngineFrame,
        transport: TransportPosition,
        first_missing: Option<EngineFrame>,
        lost_frames: Option<u32>,
    ) {
        if self.terminal.is_none() && !self.control_ended() {
            self.terminal = Some(MidiCaptureTerminal {
                spec: self.spec,
                last_sequence: self.sequence,
                events_captured: self.events,
                engine_end: engine,
                transport_end: transport,
                reason,
                first_missing,
                lost_frames,
            });
        }
        if let Some(t) = self.terminal.take() {
            if let Err(rtrb::PushError::Full(t)) = self.end.push(t) {
                self.terminal = Some(t);
            } else {
                self.control.0.ended.store(true, Ordering::Release);
            }
        }
    }
    /// All-or-nothing whole admission batch. Queue exhaustion terminates at the
    /// rejected block's start, preserving every previous On/Off in order.
    pub fn push_block(&mut self, stamp: MidiCaptureStamp, events: &[LiveEvent]) -> bool {
        if self.service_requested_stop(stamp.engine_start, stamp.transport_start) {
            return false;
        }
        let fail = if self.full.is_abandoned() {
            Some(MidiCaptureEndReason::WriterLost)
        } else if stamp.spec != self.spec
            || stamp.sequence != self.sequence + 1
            || self
                .next
                .is_some_and(|next| next != (stamp.engine_start, stamp.transport_start))
        {
            Some(MidiCaptureEndReason::InvalidInput)
        } else {
            None
        };
        if let Some(reason) = fail {
            self.finish(
                reason,
                stamp.engine_start,
                stamp.transport_start,
                Some(stamp.engine_start),
                Some(stamp.frames),
            );
            return false;
        }
        let Ok(block) = MidiCaptureBlock::new(stamp, events) else {
            self.finish(
                MidiCaptureEndReason::InvalidInput,
                stamp.engine_start,
                stamp.transport_start,
                Some(stamp.engine_start),
                Some(stamp.frames),
            );
            return false;
        };
        let mut controls = [MidiCapturedControl::default(); MAX_LIVE_EVENTS_PER_BLOCK];
        let count = self.cc.slots().min(MAX_LIVE_EVENTS_PER_BLOCK);
        for dst in controls.iter_mut().take(count) {
            if let Ok(e) = self.cc.pop() {
                *dst = e;
            }
        }
        let Ok(block) = block.with_controls(&controls[..count]) else {
            self.finish(
                MidiCaptureEndReason::InvalidInput,
                stamp.engine_start,
                stamp.transport_start,
                Some(stamp.engine_start),
                Some(stamp.frames),
            );
            return false;
        };
        let ons = events
            .iter()
            .filter(|e| matches!(e, LiveEvent::NoteOn { .. }))
            .count() as u32;
        if self.ons + ons > MAX_MIDI_CAPTURE_NOTES || self.cc_seen + count > MAX_MIDI_CAPTURE_CC {
            self.finish(
                MidiCaptureEndReason::NoteLimit,
                stamp.engine_start,
                stamp.transport_start,
                Some(stamp.engine_start),
                Some(stamp.frames),
            );
            return false;
        }
        if self.full.push(block).is_err() {
            self.finish(
                MidiCaptureEndReason::QueueFull,
                stamp.engine_start,
                stamp.transport_start,
                Some(stamp.engine_start),
                Some(stamp.frames),
            );
            return false;
        }
        self.sequence = stamp.sequence;
        self.events += (events.len() + count) as u64;
        self.cc_seen += count;
        self.ons += ons;
        let next = self
            .spec
            .next_transport(stamp.transport_start, self.elapsed, stamp.frames);
        self.next = Some((
            EngineFrame(stamp.engine_start.0 + u64::from(stamp.frames)),
            next,
        ));
        self.elapsed += u64::from(stamp.frames);
        self.control
            .0
            .blocks
            .store(self.sequence, Ordering::Release);
        self.control.0.events.store(self.events, Ordering::Release);
        let options = self.spec.options();
        let elapsed = self.elapsed.saturating_sub(self.spec.count_in_frames());
        let complete = if let Some(range) = options.loop_range {
            elapsed
                >= (range.end.0 - range.start.0) as u64
                    * u64::from(studio_realtime_contracts::MAX_CAPTURE_PASSES)
        } else {
            options.punch.is_some_and(|p| next >= p.end)
        };
        if complete {
            self.finish(
                MidiCaptureEndReason::UserStop,
                EngineFrame(stamp.engine_start.0 + u64::from(stamp.frames)),
                next,
                None,
                None,
            );
        }
        true
    }
    pub fn next_sequence(&self) -> u64 {
        self.sequence + 1
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{
        EngineEpoch, LiveNoteHandle, LiveRoute, LiveTarget, MetronomeProgram, MidiCaptureId,
        ProjectRevision,
    };
    fn spec() -> MidiRecordingSpec {
        MidiRecordingSpec::new(
            MidiCaptureId(1),
            ProjectRevision(2),
            LiveRoute {
                session: 3,
                stream: 4,
                epoch: EngineEpoch(5),
                sample_rate: 48000,
                target: LiveTarget {
                    track: 6,
                    device: 7,
                },
            },
            1,
            MetronomeProgram::default(),
        )
        .unwrap()
    }
    fn stamp(seq: u64) -> MidiCaptureStamp {
        MidiCaptureStamp {
            spec: spec(),
            sequence: seq,
            engine_start: EngineFrame(100 + (seq - 1) * 64),
            transport_start: TransportPosition(1000 + (seq as i64 - 1) * 64),
            frames: 64,
        }
    }
    #[test]
    fn midi_queue_saturation_preserves_whole_fifo_batches_and_reports_missing_range() {
        let (mut rt, mut reader, c) = midi_capture_pair(spec(), 2).unwrap();
        let id = LiveNoteHandle {
            stream: 4,
            occurrence: 1,
        };
        let on = LiveEvent::NoteOn {
            offset: 0,
            id,
            key: 60,
            velocity: 100,
        };
        assert!(rt.push_block(stamp(1), &[on]));
        assert!(rt.push_block(stamp(2), &[]));
        assert!(!rt.push_block(stamp(3), &[LiveEvent::NoteOff { offset: 0, id }]));
        assert!(c.ended());
        assert_eq!(c.blocks_captured(), 2);
        assert_eq!(c.events_captured(), 1);
        assert_eq!(reader.try_block().unwrap().events(), &[on]);
        assert!(reader.try_block().unwrap().events().is_empty());
        assert!(reader.try_block().is_none());
        let t = reader.try_terminal().unwrap();
        assert_eq!(t.reason, MidiCaptureEndReason::QueueFull);
        assert_eq!(t.first_missing, Some(stamp(3).engine_start));
        assert_eq!(t.lost_frames, Some(64));
        assert_eq!(t.last_sequence, 2);
        assert_eq!(t.transport_end, stamp(3).transport_start);
    }
    #[test]
    fn midi_stop_and_writer_loss_have_reserved_terminal_without_publishing_a_block() {
        let (mut rt, mut reader, c) = midi_capture_pair(spec(), 2).unwrap();
        assert!(c.request_stop(MidiCaptureEndReason::UserStop));
        assert!(!rt.push_block(stamp(1), &[]));
        assert!(reader.try_block().is_none());
        assert_eq!(reader.try_terminal().unwrap().last_sequence, 0);
        let (mut rt, reader, c) = midi_capture_pair(spec(), 2).unwrap();
        drop(reader);
        assert!(!rt.push_block(stamp(1), &[]));
        assert!(c.ended());
    }
    #[test]
    fn midi_cc_overflow_uses_reserved_terminal_and_preserves_previous_block() {
        let (mut rt, mut reader, control) = midi_capture_pair(spec(), 2).unwrap();
        let event = MidiCapturedControl {
            channel: 15,
            controller: 64,
            value: 127,
        };
        control.send_cc(event).unwrap();
        assert!(rt.push_block(stamp(1), &[]));
        for _ in 0..256 {
            control.send_cc(event).unwrap();
        }
        assert!(control.send_cc(event).is_err());
        assert!(!rt.push_block(stamp(2), &[]));
        assert_eq!(reader.try_block().unwrap().controls(), &[event]);
        assert!(reader.try_block().is_none());
        let terminal = reader.try_terminal().unwrap();
        assert_eq!(terminal.reason, MidiCaptureEndReason::QueueFull);
        assert_eq!(terminal.events_captured, 1);
    }
    #[test]
    fn midi_invalid_offsets_and_discontinuous_time_are_atomic() {
        let (mut rt, mut reader, _) = midi_capture_pair(spec(), 2).unwrap();
        assert!(rt.push_block(stamp(1), &[]));
        let mut bad = stamp(2);
        bad.transport_start.0 += 1;
        assert!(!rt.push_block(bad, &[]));
        assert_eq!(reader.try_block().unwrap().stamp(), stamp(1));
        assert!(reader.try_block().is_none());
        assert_eq!(
            reader.try_terminal().unwrap().reason,
            MidiCaptureEndReason::InvalidInput
        );
        let bad_event = LiveEvent::NoteOff {
            offset: 64,
            id: LiveNoteHandle {
                stream: 4,
                occurrence: 1,
            },
        };
        assert!(MidiCaptureBlock::new(stamp(1), &[bad_event]).is_err());
    }
}
