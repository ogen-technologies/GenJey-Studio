//! Separate Copy-only SPSC playback and telemetry channels. Owner reserves a
//! response credit until it consumes the ACK; callback never waits or allocates.
use super::*;
use crate::control::{PlaybackDriverAck, PlaybackDriverReceipt};
use studio_realtime_contracts::{
    PlaybackAck, PlaybackBatchAck, PlaybackBatchRequest, PlaybackReceipt, PlaybackRejection,
    PlaybackRequest, PlaybackScope, PlaybackSnapshot,
};
const CAPACITY: usize = 8;
const SNAPSHOT_CAPACITY: usize = 2;
#[derive(Clone, Copy)]
struct Packet {
    id: u64,
    tag: AudioTag,
    request: PlaybackBatchRequest,
    single: bool,
}
#[derive(Clone, Copy)]
struct Correlation {
    id: u64,
    tag: AudioTag,
    serial: u64,
}
pub(super) struct PlaybackPorts {
    incoming: Producer<Packet>,
    acks: Consumer<PlaybackDriverReceipt>,
    snapshots: Consumer<PlaybackSnapshot>,
    outstanding: [Option<Correlation>; CAPACITY],
    held: Box<[Option<PlaybackDriverReceipt>; CAPACITY]>,
}
pub(super) struct PlaybackRuntime {
    incoming: Consumer<Packet>,
    acks: Producer<PlaybackDriverReceipt>,
    snapshots: Producer<PlaybackSnapshot>,
    active: Box<[Option<Packet>; CAPACITY]>,
    pending_ack: Option<PlaybackDriverReceipt>,
    last_scope: Option<PlaybackScope>,
    next_snapshot: u64,
    cancel_before: u64,
    cancel_ready: usize,
    cancel_reason: PlaybackRejection,
    cancel_ready_reason: PlaybackRejection,
}
impl PlaybackRuntime {
    pub(super) fn pair() -> (Self, PlaybackPorts) {
        let (tx, rx) = RingBuffer::new(CAPACITY);
        let (atx, arx) = RingBuffer::new(CAPACITY);
        let (stx, srx) = RingBuffer::new(SNAPSHOT_CAPACITY);
        (
            Self {
                incoming: rx,
                acks: atx,
                snapshots: stx,
                active: Box::new([None; CAPACITY]),
                pending_ack: None,
                last_scope: None,
                next_snapshot: 0,
                cancel_before: 0,
                cancel_ready: 0,
                cancel_reason: PlaybackRejection::Seek,
                cancel_ready_reason: PlaybackRejection::Seek,
            },
            PlaybackPorts {
                incoming: tx,
                acks: arx,
                snapshots: srx,
                outstanding: [None; CAPACITY],
                held: Box::new([None; CAPACITY]),
            },
        )
    }
    #[cfg(test)]
    pub(super) fn inject_unreserved_ack(&mut self, ack: PlaybackDriverAck) -> bool {
        self.acks
            .push(PlaybackDriverReceipt {
                id: ack.id,
                tag: ack.tag,
                receipt: PlaybackReceipt::from_single(ack.ack),
            })
            .is_ok()
    }
    fn send_ack(&mut self, ack: PlaybackDriverReceipt) {
        if let Err(rtrb::PushError::Full(ack)) = self.acks.push(ack) {
            self.pending_ack = Some(ack);
        }
    }
    fn refusal(packet: Packet, reason: PlaybackRejection) -> PlaybackDriverReceipt {
        let request = packet.request;
        let receipt = if packet.single {
            PlaybackReceipt::from_single(PlaybackAck {
                serial: request.serial(),
                revision: request.revision(),
                epoch: request.epoch(),
                generation: request.generation(),
                track: request.actions()[0].track(),
                result: Err(reason),
            })
        } else {
            PlaybackReceipt::from_batch(PlaybackBatchAck {
                serial: request.serial(),
                revision: request.revision(),
                epoch: request.epoch(),
                generation: request.generation(),
                result: Err(reason),
            })
        };
        PlaybackDriverReceipt {
            id: packet.id,
            tag: packet.tag,
            receipt,
        }
    }
    /// Response space is reserved before consuming an engine ACK. A defensive
    /// retained ACK never overwrites a previous response on unexpected full.
    pub(super) fn collect(&mut self, engine: &mut AudioEngine) {
        if let Some(ack) = self.pending_ack.take()
            && let Err(rtrb::PushError::Full(ack)) = self.acks.push(ack)
        {
            self.pending_ack = Some(ack);
            return;
        }
        for _ in 0..CAPACITY {
            if self.acks.is_full() || self.acks.is_abandoned() {
                break;
            }
            let Some(receipt) = engine.try_playback_receipt() else {
                break;
            };
            // All engine requests here originated in this private channel;
            // request serials are unique until the native owner consumes ACK.
            if let Some(index) = self.active.iter().position(|packet| {
                packet.is_some_and(|packet| packet.request.serial() == receipt.serial())
            }) && let Some(packet) = self.active[index].take()
            {
                self.send_ack(PlaybackDriverReceipt {
                    id: packet.id,
                    tag: packet.tag,
                    receipt,
                });
            }
        }
    }
    /// Transport and playback are separate queues. Their global owner IDs order
    /// seeks/loop edits against the already queued playback prefix, so an older
    /// unconsumed launch cannot resurrect after cancellation at this boundary.
    pub(super) fn cancel_prefix(&mut self, id: u64, reason: PlaybackRejection) {
        if id == 0 {
            self.cancel_ready_reason = reason;
            self.cancel_ready = self.incoming.slots();
        } else if id >= self.cancel_before {
            self.cancel_reason = reason;
            self.cancel_before = id;
        }
    }
    /// Cancel only older owner requests, including those admitted between two
    /// callback queue reads. Newer requests and already Applied receipts survive.
    pub(super) fn cancel_owner_prefix(
        &mut self,
        engine: &mut AudioEngine,
        id: u64,
        reason: PlaybackRejection,
    ) {
        self.collect(engine);
        for packet in self.active.iter().flatten() {
            if id == 0 || packet.id <= id {
                engine.cancel_playback_request(packet.request.serial(), reason);
            }
        }
        self.collect(engine);
        self.cancel_prefix(id, reason);
    }
    pub(super) fn adopt(&mut self, engine: &mut AudioEngine, gate: &Option<(AudioTag, AudioGate)>) {
        self.collect(engine);
        for _ in 0..CAPACITY {
            if self.pending_ack.is_some() || self.acks.is_full() || self.acks.is_abandoned() {
                break;
            }
            let Some(slot) = self.active.iter().position(Option::is_none) else {
                break;
            };
            let Ok(packet) = self.incoming.pop() else {
                break;
            };
            let cancellation = if self.cancel_ready != 0 {
                Some(self.cancel_ready_reason)
            } else if packet.id <= self.cancel_before {
                Some(self.cancel_reason)
            } else {
                None
            };
            self.cancel_ready = self.cancel_ready.saturating_sub(1);
            let scope = engine.playback_scope();
            let reason = if cancellation.is_some() {
                cancellation
            } else if packet.tag.epoch != scope.epoch {
                Some(PlaybackRejection::StaleEpoch)
            } else if packet.tag.revision != scope.revision {
                Some(PlaybackRejection::StaleRevision)
            } else if packet.tag.generation != scope.generation {
                Some(PlaybackRejection::StaleGeneration)
            } else if packet.tag.rate != scope.rate {
                Some(PlaybackRejection::ClockChanged)
            } else if gate
                .as_ref()
                .is_some_and(|(_, gate)| gate.desired_tag() != Some(packet.tag))
            {
                Some(PlaybackRejection::StaleGeneration)
            } else if gate
                .as_ref()
                .is_some_and(|(_, gate)| !gate.permits(packet.tag))
            {
                Some(PlaybackRejection::BackendStopped)
            } else {
                None
            };
            let result = reason.map_or_else(
                || {
                    if packet.single {
                        PlaybackRequest::new(
                            packet.request.serial(),
                            packet.request.scope(),
                            packet.request.actions()[0],
                            packet.request.quantization(),
                        )
                        .and_then(|single| engine.request_playback(single))
                    } else {
                        engine.request_playback_batch(packet.request)
                    }
                },
                Err,
            );
            match result {
                Ok(()) => self.active[slot] = Some(packet),
                Err(reason) => self.send_ack(Self::refusal(packet, reason)),
            }
        }
    }
    /// Audio callback on controlled faults, or owner only after true quiescence.
    /// Already applied ACKs are collected first and retain their exact result.
    pub(super) fn cancel(&mut self, engine: &mut AudioEngine, reason: PlaybackRejection) {
        self.collect(engine);
        engine.cancel_playback_requests(reason);
        self.collect(engine);
        for _ in 0..CAPACITY {
            if self.pending_ack.is_some() || self.acks.is_full() || self.acks.is_abandoned() {
                break;
            }
            let Ok(packet) = self.incoming.pop() else {
                break;
            };
            self.send_ack(Self::refusal(packet, reason));
        }
        self.publish_snapshot(engine, false);
    }
    pub(super) fn publish_snapshot(&mut self, engine: &AudioEngine, force: bool) {
        let scope = engine.playback_scope();
        let frame = engine.engine_frame().0;
        if !force && self.last_scope == Some(scope) && frame < self.next_snapshot {
            return;
        }
        if self.snapshots.is_full() || self.snapshots.is_abandoned() {
            return;
        }
        let snapshot = engine.playback_snapshot();
        if self.snapshots.push(snapshot).is_ok() {
            self.last_scope = Some(scope);
            self.next_snapshot = frame.saturating_add(u64::from(scope.rate.div_ceil(40)));
        }
    }
}
impl PlaybackPorts {
    pub(super) fn send(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: PlaybackRequest,
    ) -> Result<(), String> {
        let request = PlaybackBatchRequest::new(
            request.serial(),
            request.scope(),
            &[request.action()],
            request.quantization(),
        )
        .map_err(|e| format!("Demande de lecture invalide : {e:?}"))?;
        self.send_packet(Packet {
            id,
            tag,
            request,
            single: true,
        })
    }
    pub(super) fn send_batch(
        &mut self,
        id: u64,
        tag: AudioTag,
        request: PlaybackBatchRequest,
    ) -> Result<(), String> {
        self.send_packet(Packet {
            id,
            tag,
            request,
            single: false,
        })
    }
    fn send_packet(&mut self, packet: Packet) -> Result<(), String> {
        let Packet {
            id, tag, request, ..
        } = packet;
        if id == 0 || tag.generation == 0 {
            return Err("Identité de demande ou génération nulle".into());
        }
        if self.incoming.is_abandoned() || self.acks.is_abandoned() {
            return Err("Moteur JACK arrêté".into());
        }
        if self
            .outstanding
            .iter()
            .flatten()
            .any(|record| record.id == id || record.serial == request.serial())
        {
            return Err("Demande de lecture déjà en vol".into());
        }
        let Some(index) = self.outstanding.iter().position(Option::is_none) else {
            return Err("Huit reçus de lecture attendent leur consommation".into());
        };
        self.incoming
            .push(packet)
            .map_err(|_| "File de lecture pleine".to_string())?;
        self.outstanding[index] = Some(Correlation {
            id,
            tag,
            serial: request.serial(),
        });
        Ok(())
    }
    fn release_receipt(&mut self, receipt: PlaybackDriverReceipt) -> PlaybackDriverReceipt {
        if let Some(index) = self.outstanding.iter().position(|record| {
            record.is_some_and(|record| {
                record.id == receipt.id
                    && record.tag == receipt.tag
                    && record.serial == receipt.receipt.serial()
            })
        }) {
            self.outstanding[index] = None;
        }
        receipt
    }
    pub(super) fn try_receipt(&mut self) -> Option<PlaybackDriverReceipt> {
        let receipt = if let Some(index) = self.held.iter().position(Option::is_some) {
            let value = self.held[index].take()?;
            self.held[index..].rotate_left(1);
            value
        } else {
            self.acks.pop().ok()?
        };
        Some(self.release_receipt(receipt))
    }
    pub(super) fn try_ack(&mut self) -> Option<PlaybackDriverAck> {
        for _ in 0..CAPACITY {
            let index = self.held.iter().position(Option::is_none)?;
            let receipt = self.acks.pop().ok()?;
            if let Some(ack) = receipt.receipt.as_single() {
                self.release_receipt(receipt);
                return Some(PlaybackDriverAck {
                    id: receipt.id,
                    tag: receipt.tag,
                    ack,
                });
            }
            self.held[index] = Some(receipt); // Keep its reserved credit until a unified consumer reads it.
        }
        None
    }
    pub(super) fn try_snapshot(&mut self) -> Option<PlaybackSnapshot> {
        let mut latest = None;
        for _ in 0..SNAPSHOT_CAPACITY {
            let Ok(snapshot) = self.snapshots.pop() else {
                break;
            };
            latest = Some(snapshot);
        }
        latest
    }
}
