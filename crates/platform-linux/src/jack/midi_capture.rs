//! Native ownership of the MIDI recording observer. All endpoints are returned
//! to the control owner before destruction; audio transfers no heap payloads.
use super::*;
use studio_audio_engine::MidiCaptureRt;
use studio_realtime_contracts::{
    MidiCaptureArmRejection as Rejection, MidiCaptureEndReason as End,
};

pub(super) const MIDI_CAPTURE_CAPACITY: usize = 8;
pub(super) struct MidiArmPacket {
    pub(super) id: u64,
    pub(super) tag: AudioTag,
    pub(super) endpoint: MidiCaptureRt,
}
pub(super) struct MidiCapturePorts {
    pub(super) incoming: Producer<MidiArmPacket>,
    pub(super) retired: Consumer<MidiCaptureRt>,
    pub(super) acks: Consumer<crate::control::MidiCaptureArmAck>,
    pub(super) outstanding: usize,
    pub(super) outstanding_acks: usize,
}
pub(super) struct MidiCaptureRuntime {
    pub(super) incoming: Consumer<MidiArmPacket>,
    pub(super) retired: Producer<MidiCaptureRt>,
    pub(super) acks: Producer<crate::control::MidiCaptureArmAck>,
    pub(super) pending: Option<MidiCaptureRt>,
    pub(super) pending_ack: Option<crate::control::MidiCaptureArmAck>,
    pub(super) active: Option<MidiCaptureRt>,
    pub(super) cancel_serial: u64,
    pub(super) last_arm_id: u64,
    cancelled_ready: usize,
}
impl MidiCaptureRuntime {
    /// Control owner only, before activating the callback.
    pub(super) fn pair() -> (Self, MidiCapturePorts) {
        let (tx, rx) = RingBuffer::new(MIDI_CAPTURE_CAPACITY);
        let (retired_tx, retired_rx) = RingBuffer::new(MIDI_CAPTURE_CAPACITY);
        let (ack_tx, ack_rx) = RingBuffer::new(MIDI_CAPTURE_CAPACITY);
        (
            Self {
                incoming: rx,
                retired: retired_tx,
                acks: ack_tx,
                pending: None,
                pending_ack: None,
                active: None,
                cancel_serial: 0,
                last_arm_id: 0,
                cancelled_ready: 0,
            },
            MidiCapturePorts {
                incoming: tx,
                retired: retired_rx,
                acks: ack_rx,
                outstanding: 0,
                outstanding_acks: 0,
            },
        )
    }
    pub(super) fn finish(
        &mut self,
        reason: End,
        engine: &AudioEngine,
        missing_frames: Option<u32>,
    ) {
        if let Some(endpoint) = &mut self.active {
            if endpoint.service_requested_stop(engine.engine_frame(), engine.position()) {
                return;
            }
            let missing_frames = missing_frames.filter(|frames| *frames != 0);
            endpoint.finish(
                reason,
                engine.engine_frame(),
                engine.position(),
                missing_frames.map(|_| engine.engine_frame()),
                missing_frames,
            );
        }
    }
    fn retire(&mut self, endpoint: MidiCaptureRt) {
        if let Err(rtrb::PushError::Full(endpoint)) = self.retired.push(endpoint) {
            self.pending = Some(endpoint);
        }
    }
    pub(super) fn cancel(&mut self, id: u64) {
        self.cancel_serial = self.cancel_serial.max(id);
        if id == 0 {
            // Legacy untagged Stop has no comparable command ID. Invalidate the
            // exact queued prefix observed at this boundary; later Arms remain usable.
            self.cancelled_ready = self.incoming.slots();
        }
    }
    pub(super) fn adopt(
        &mut self,
        engine: &mut AudioEngine,
        gate: &Option<(AudioTag, AudioGate)>,
        allow_arm: bool,
    ) {
        if let Some(endpoint) = &mut self.active
            && endpoint.service_requested_stop(engine.engine_frame(), engine.position())
        {
            engine.cancel_midi_countin();
        }
        if let Some(ack) = self.pending_ack.take()
            && let Err(rtrb::PushError::Full(ack)) = self.acks.push(ack)
        {
            self.pending_ack = Some(ack);
            return;
        }
        if let Some(endpoint) = self.pending.take()
            && let Err(rtrb::PushError::Full(endpoint)) = self.retired.push(endpoint)
        {
            self.pending = Some(endpoint);
            return;
        }
        if self
            .active
            .as_ref()
            .is_some_and(MidiCaptureRt::control_ended)
        {
            if self.retired.is_full() {
                return;
            }
            if let Some(endpoint) = self.active.take() {
                self.retire(endpoint);
            }
        }
        if !allow_arm {
            return;
        }
        for _ in 0..MIDI_CAPTURE_CAPACITY {
            // Reserving both return paths precedes pop and any transport change.
            if self.retired.is_full() || self.acks.is_full() {
                break;
            }
            let Ok(MidiArmPacket {
                id,
                tag,
                mut endpoint,
            }) = self.incoming.pop()
            else {
                break;
            };
            let spec = endpoint.spec();
            let queue_cancelled = self.cancelled_ready != 0;
            self.cancelled_ready = self.cancelled_ready.saturating_sub(1);
            let requested_stop =
                endpoint.service_requested_stop(engine.engine_frame(), engine.position());
            let rejection = if queue_cancelled
                || requested_stop
                || id == 0
                || id <= self.cancel_serial
                || id <= self.last_arm_id
            {
                Some(Rejection::Cancelled)
            } else if tag.epoch != engine.epoch()
                || tag.rate != engine.sample_rate()
                || tag.generation != spec.route().session
                || gate
                    .as_ref()
                    .is_some_and(|(_, gate)| !gate.permits(tag) || gate.desired_tag() != Some(tag))
            {
                Some(Rejection::StaleTag)
            } else if tag.revision != engine.revision() {
                Some(Rejection::WrongRevision)
            } else if self.active.is_some() {
                Some(Rejection::Busy)
            } else if spec.validate().is_err()
                || spec.revision() != tag.revision
                || spec.route().epoch != tag.epoch
                || spec.route().sample_rate != tag.rate
            {
                Some(Rejection::InvalidSpec)
            } else {
                None
            };
            self.last_arm_id = self.last_arm_id.max(id);
            let start = if let Some(rejection) = rejection {
                Err(rejection)
            } else {
                engine.arm_midi_capture(spec)
            };
            let ack = crate::control::MidiCaptureArmAck {
                id,
                tag,
                capture_id: spec.id(),
                start: start.ok(),
                result: start.map(|_| ()),
            };
            if let Err(rejection) = start {
                let reason = match rejection {
                    Rejection::Cancelled => End::Cancelled,
                    Rejection::StaleTag => End::InvalidEpoch,
                    Rejection::Busy => End::ControlBackpressure,
                    Rejection::Unavailable => End::InputLost,
                    Rejection::LoopUnsupported => End::LoopChanged,
                    _ => End::InvalidInput,
                };
                endpoint.finish(reason, engine.engine_frame(), engine.position(), None, None);
                self.retire(endpoint);
            } else {
                self.active = Some(endpoint);
            }
            if let Err(rtrb::PushError::Full(ack)) = self.acks.push(ack) {
                self.pending_ack = Some(ack);
                break;
            }
        }
    }
    /// Native owner after confirmed callback quiescence. Also terminates Arms
    /// whose queue was never consumed, before dropping their prepared endpoints.
    pub(super) fn close(&mut self, engine: &AudioEngine) {
        self.finish(End::BackendLost, engine, None);
        if let Some(mut endpoint) = self.pending.take()
            && !endpoint.service_requested_stop(engine.engine_frame(), engine.position())
        {
            endpoint.finish(
                End::BackendLost,
                engine.engine_frame(),
                engine.position(),
                None,
                None,
            );
        }
        for _ in 0..MIDI_CAPTURE_CAPACITY {
            let Ok(mut packet) = self.incoming.pop() else {
                break;
            };
            if !packet
                .endpoint
                .service_requested_stop(engine.engine_frame(), engine.position())
            {
                packet.endpoint.finish(
                    End::BackendLost,
                    engine.engine_frame(),
                    engine.position(),
                    None,
                    None,
                );
            }
        }
    }
}
impl JackBackend {
    #[allow(clippy::result_large_err, reason = "returns prepared ownership intact")]
    pub fn arm_midi_capture(
        &mut self,
        id: u64,
        tag: AudioTag,
        endpoint: MidiCaptureRt,
    ) -> Result<(), (MidiCaptureRt, String)> {
        let spec = endpoint.spec();
        if id == 0
            || spec.validate().is_err()
            || spec.revision() != tag.revision
            || spec.route().session != tag.generation
            || spec.route().epoch != tag.epoch
            || spec.route().sample_rate != tag.rate
            || tag.rate != self.rate
        {
            return Err((endpoint, "Contexte d’armement MIDI incohérent".into()));
        }
        let ports = &mut self.midi_recording;
        if self.owner.client.is_null()
            || ports.outstanding == MIDI_CAPTURE_CAPACITY
            || ports.outstanding_acks == MIDI_CAPTURE_CAPACITY
            || ports.incoming.is_full()
            || ports.incoming.is_abandoned()
            || ports.acks.is_abandoned()
        {
            return Err((
                endpoint,
                "Capacité d’armement MIDI pleine ou moteur arrêté".into(),
            ));
        }
        match ports.incoming.push(MidiArmPacket { id, tag, endpoint }) {
            Ok(()) => {
                ports.outstanding += 1;
                ports.outstanding_acks += 1;
                Ok(())
            }
            Err(rtrb::PushError::Full(packet)) => {
                Err((packet.endpoint, "File d’armement MIDI pleine".into()))
            }
        }
    }
    pub fn try_midi_arm_ack(&mut self) -> Option<crate::control::MidiCaptureArmAck> {
        let ack = self.midi_recording.acks.pop().ok()?;
        self.midi_recording.outstanding_acks =
            self.midi_recording.outstanding_acks.saturating_sub(1);
        Some(ack)
    }
    pub(super) fn collect_midi_captures(&mut self) -> usize {
        let mut count = 0;
        while self.midi_recording.retired.pop().is_ok() {
            self.midi_recording.outstanding = self.midi_recording.outstanding.saturating_sub(1);
            count += 1;
        }
        count
    }
}
