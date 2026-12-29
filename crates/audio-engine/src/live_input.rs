//! Scalar SPSC ingress. Allocate/transfer/drop endpoints on control owners;
//! the callback only pops Copy packets and reads/writes fixed atomics.
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use studio_realtime_contracts::{
    EngineEpoch, LIVE_INPUT_CAPACITY, LIVE_RESERVED_NOTE_ENDS, LiveFault, LiveMessage, LivePacket,
};

struct SafetyState {
    serial: AtomicU64,
    active_stream: AtomicU64,
    acknowledged_serial: AtomicU64,
    fault_stamp: AtomicU64,
}
/// Clone outside RT. This handle lives at least as long as both native owners.
#[derive(Clone)]
pub struct LiveSafety(Arc<SafetyState>);
impl Default for LiveSafety {
    fn default() -> Self {
        Self(Arc::new(SafetyState {
            serial: AtomicU64::new(1),
            active_stream: AtomicU64::new(0),
            acknowledged_serial: AtomicU64::new(0),
            fault_stamp: AtomicU64::new((1 << 4) | LiveFault::Disabled as u64),
        }))
    }
}
impl LiveSafety {
    /// Terminal serial; reaching it inhibits monitoring until service restart.
    pub const MAX_SERIAL: u64 = u64::MAX >> 4;
    /// Unconditional user/control cut. No previous operation clears a newer ACK:
    /// the serial alone invalidates the independently stamped acknowledgement.
    pub fn cut(&self, fault: LiveFault) -> u64 {
        if self.serial() == Self::MAX_SERIAL {
            return Self::MAX_SERIAL;
        }
        let serial = self
            .0
            .serial
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1)
            .min(Self::MAX_SERIAL);
        self.publish_fault(serial, fault);
        serial
    }
    /// A native operation may cut only the generation it actually observed.
    /// One bounded CAS; rejection has no effect on a newer route or its cause.
    pub fn cut_if_serial(&self, expected: u64, fault: LiveFault) -> Option<u64> {
        if expected == 0 || expected >= Self::MAX_SERIAL {
            return None;
        }
        let next = expected + 1;
        self.0
            .serial
            .compare_exchange(expected, next, Ordering::SeqCst, Ordering::SeqCst)
            .ok()?;
        self.publish_fault(next, fault);
        Some(next)
    }
    /// At most four CAS attempts, never a spin loop. Older completions cannot
    /// overwrite a newer cause. An unobserved cause is explicit, with no promise
    /// of a later update before the next cut.
    fn publish_fault(&self, serial: u64, fault: LiveFault) {
        let next = (serial << 4) | fault as u64;
        let mut observed = self.0.fault_stamp.load(Ordering::SeqCst);
        for _ in 0..4 {
            if observed >> 4 >= serial {
                return;
            }
            match self.0.fault_stamp.compare_exchange(
                observed,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return,
                Err(actual) => observed = actual,
            }
        }
    }
    pub fn serial(&self) -> u64 {
        self.0.serial.load(Ordering::SeqCst).min(Self::MAX_SERIAL)
    }
    /// Latest-state ACK; exactly one audio owner publishes acknowledgements.
    pub fn active_stream(&self) -> u64 {
        let serial = self.serial();
        if serial == Self::MAX_SERIAL {
            return 0;
        }
        let acknowledged = self.0.acknowledged_serial.load(Ordering::SeqCst);
        let stream = self.0.active_stream.load(Ordering::SeqCst);
        if acknowledged == serial && self.serial() == serial {
            stream
        } else {
            0
        }
    }
    pub fn fault(&self) -> LiveFault {
        if self.active_stream() != 0 {
            return LiveFault::None;
        }
        let serial = self.serial();
        if serial == Self::MAX_SERIAL {
            return LiveFault::InvalidRoute;
        }
        let stamp = self.0.fault_stamp.load(Ordering::SeqCst);
        if stamp >> 4 != serial || self.serial() != serial {
            return LiveFault::UnknownCause;
        }
        match stamp & 15 {
            0 => LiveFault::None,
            1 => LiveFault::Disabled,
            2 => LiveFault::Panic,
            3 => LiveFault::Saturated,
            4 => LiveFault::InputLost,
            5 => LiveFault::InvalidRoute,
            6 => LiveFault::InvalidEvent,
            7 => LiveFault::ProgramChanged,
            _ => LiveFault::UnknownCause,
        }
    }
    /// Audio-thread only. Publish stream before its serial, then recheck the cut.
    /// A stale ACK remains invisible; it never clears an acknowledgement later.
    pub fn acknowledge(&self, stream: u64, serial: u64) -> bool {
        if stream == 0 || serial == 0 || serial >= Self::MAX_SERIAL || serial != self.serial() {
            return false;
        }
        self.0.active_stream.store(stream, Ordering::SeqCst);
        self.0.acknowledged_serial.store(serial, Ordering::SeqCst);
        serial == self.serial()
    }
}

pub struct LiveInputSender {
    producer: Producer<LivePacket>,
    safety: LiveSafety,
}
pub struct LiveInputReceiver {
    consumer: Consumer<LivePacket>,
    pub safety: LiveSafety,
    pub session: u64,
    pub epoch: EngineEpoch,
    pub sample_rate: u32,
}
pub fn live_input_pair(
    safety: LiveSafety,
    session: u64,
    epoch: EngineEpoch,
    sample_rate: u32,
) -> (LiveInputSender, LiveInputReceiver) {
    let (producer, consumer) = RingBuffer::new(LIVE_INPUT_CAPACITY);
    (
        LiveInputSender {
            producer,
            safety: safety.clone(),
        },
        LiveInputReceiver {
            consumer,
            safety,
            session,
            epoch,
            sample_rate,
        },
    )
}
impl LiveInputSender {
    pub fn safety(&self) -> &LiveSafety {
        &self.safety
    }
    pub fn is_abandoned(&self) -> bool {
        self.producer.is_abandoned()
    }
    /// Note starts/control cannot consume the 64 reserved note-end slots.
    /// On saturation, reset is out-of-band; the missing end is never hidden.
    pub fn try_push(&mut self, packet: LivePacket) -> Result<(), LivePacket> {
        let end = matches!(packet.message, LiveMessage::NoteOff { .. });
        if self.producer.is_abandoned()
            || (!end && self.producer.slots() <= LIVE_RESERVED_NOTE_ENDS)
        {
            self.safety
                .cut_if_serial(packet.cut_serial, LiveFault::Saturated);
            return Err(packet);
        }
        match self.producer.push(packet) {
            Ok(()) => Ok(()),
            Err(PushError::Full(packet)) => {
                self.safety
                    .cut_if_serial(packet.cut_serial, LiveFault::Saturated);
                Err(packet)
            }
        }
    }
}
impl LiveInputReceiver {
    pub fn try_pop(&mut self) -> Option<LivePacket> {
        self.consumer.pop().ok()
    }
    pub fn is_abandoned(&self) -> bool {
        self.consumer.is_abandoned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{LiveNoteHandle, LiveRoute, LiveTarget};
    fn packet(safety: &LiveSafety, off: bool) -> LivePacket {
        let id = LiveNoteHandle {
            stream: 1,
            occurrence: 1,
        };
        LivePacket {
            route: LiveRoute {
                session: 1,
                stream: 1,
                epoch: EngineEpoch(1),
                sample_rate: 48000,
                target: LiveTarget {
                    track: 1,
                    device: 2,
                },
            },
            cut_serial: safety.serial(),
            message: if off {
                LiveMessage::NoteOff { id }
            } else {
                LiveMessage::NoteOn {
                    id,
                    key: 60,
                    velocity: 100,
                }
            },
        }
    }
    #[test]
    fn reserved_note_ends_and_out_of_band_cut() {
        let safety = LiveSafety::default();
        let (mut sender, mut receiver) = live_input_pair(safety.clone(), 1, EngineEpoch(1), 48000);
        for _ in 0..192 {
            sender.try_push(packet(&safety, false)).unwrap();
        }
        let serial = safety.serial();
        assert!(sender.try_push(packet(&safety, false)).is_err());
        assert!(safety.serial() > serial);
        for _ in 0..64 {
            sender.try_push(packet(&safety, true)).unwrap();
        }
        assert!(sender.try_push(packet(&safety, true)).is_err());
        let mut count = 0;
        while receiver.try_pop().is_some() {
            count += 1;
        }
        assert_eq!(count, 256);
        assert_eq!(safety.fault(), LiveFault::Saturated);
    }
    #[test]
    fn cut_invalidates_activation_without_consuming_queue_capacity() {
        let safety = LiveSafety::default();
        let serial = safety.serial();
        assert!(safety.acknowledge(4, serial));
        safety.cut(LiveFault::Panic);
        assert_eq!(safety.active_stream(), 0);
        assert!(!safety.acknowledge(4, serial));
        assert!(safety.acknowledge(5, safety.serial()));
    }
    #[test]
    fn concurrent_cut_never_leaves_an_expired_activation_acknowledged() {
        use std::sync::Barrier;
        for _ in 0..100 {
            let safety = LiveSafety::default();
            let serial = safety.serial();
            let barrier = Arc::new(Barrier::new(2));
            let audio_safety = safety.clone();
            let audio_barrier = Arc::clone(&barrier);
            let audio = std::thread::spawn(move || {
                audio_barrier.wait();
                audio_safety.acknowledge(4, serial)
            });
            barrier.wait();
            safety.cut(LiveFault::Panic);
            let _ = audio.join().unwrap();
            assert_eq!(safety.active_stream(), 0);
            assert_eq!(safety.fault(), LiveFault::Panic);
            assert!(!safety.acknowledge(4, serial));
        }
    }
    #[test]
    fn obsolete_native_cut_and_sender_failure_preserve_fresh_ack_and_cause() {
        let safety = LiveSafety::default();
        let old = safety.serial();
        let (mut sender, input) = live_input_pair(safety.clone(), 1, EngineEpoch(1), 48000);
        let stale = packet(&safety, false);
        drop(input);
        let current = safety.cut(LiveFault::Disabled);
        assert!(safety.acknowledge(22, current));
        assert_eq!(safety.cut_if_serial(old, LiveFault::InputLost), None);
        assert!(sender.try_push(stale).is_err());
        safety.publish_fault(old, LiveFault::Saturated);
        assert_eq!(safety.serial(), current);
        assert_eq!(safety.active_stream(), 22);
        assert_eq!(safety.fault(), LiveFault::None);
        let next = safety.cut_if_serial(current, LiveFault::InputLost).unwrap();
        assert_eq!(next, current + 1);
        assert_eq!(safety.active_stream(), 0);
        assert_eq!(safety.fault(), LiveFault::InputLost);
    }
    #[test]
    fn late_cut_completion_never_erases_a_fresh_ack_or_newer_fault() {
        let safety = LiveSafety::default();
        let old = safety.0.serial.fetch_add(1, Ordering::SeqCst) + 1;
        assert_eq!(safety.fault(), LiveFault::UnknownCause);
        let current = safety.cut(LiveFault::Panic);
        safety.publish_fault(old, LiveFault::Saturated);
        assert_eq!(safety.fault(), LiveFault::Panic);
        assert!(safety.acknowledge(22, current));
        safety.publish_fault(old, LiveFault::InputLost);
        assert_eq!(safety.active_stream(), 22);
        assert_eq!(safety.fault(), LiveFault::None);
    }
    #[test]
    fn serial_exhaustion_inhibits_without_wrap_or_reusing_old_ack() {
        let safety = LiveSafety::default();
        safety
            .0
            .serial
            .store(LiveSafety::MAX_SERIAL - 1, Ordering::SeqCst);
        let current = safety.serial();
        assert!(safety.acknowledge(22, current));
        assert_eq!(safety.cut(LiveFault::Panic), LiveSafety::MAX_SERIAL);
        assert_eq!(safety.active_stream(), 0);
        assert_eq!(safety.fault(), LiveFault::InvalidRoute);
        assert_eq!(safety.cut(LiveFault::Disabled), LiveSafety::MAX_SERIAL);
        assert!(!safety.acknowledge(23, LiveSafety::MAX_SERIAL));
        assert!(
            safety
                .cut_if_serial(LiveSafety::MAX_SERIAL, LiveFault::Panic)
                .is_none()
        );
    }
}
