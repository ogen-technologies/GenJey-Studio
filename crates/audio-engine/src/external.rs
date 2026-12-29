//! Only the final committed sequencer calendar is exported. Live input,
//! preview and offline jobs have no path to a physical destination.
use crate::{RenderPlan, instruments::InstrumentUnit};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use studio_realtime_contracts::{BlockClock, Event, MAX_INSTRUMENT_VOICES, RtNoteHandle};

#[derive(Debug, Clone, Copy)]
pub struct PreparedController {
    pub track: u64,
    /// 0 = arrangement frames, otherwise launcher clip ID and local ticks.
    pub source: u64,
    pub time: i64,
    pub controller: u8,
    pub value: u8,
}
#[derive(Debug, Default)]
pub(crate) struct ControllerSchedule {
    events: Vec<PreparedController>,
    staged: Vec<(u32, u8, u8)>,
    failed: bool,
}
impl ControllerSchedule {
    pub fn clear(&mut self) {
        self.staged.clear();
        self.failed = false;
    }
    pub fn empty(&self) -> bool {
        self.events.is_empty()
    }
    pub fn segment(
        &mut self,
        source: u64,
        start: i64,
        count: usize,
        offset: u32,
        at: impl Fn(i64) -> i64,
    ) {
        if self.failed || self.empty() {
            return;
        }
        let first = self
            .events
            .partition_point(|c| c.source < source || (c.source == source && at(c.time) < start));
        for c in &self.events[first..] {
            if c.source != source {
                break;
            }
            let delta = at(c.time).saturating_sub(start);
            if delta >= count as i64 {
                break;
            }
            if self.staged.len() == self.staged.capacity() {
                self.failed = true;
                return;
            }
            self.staged
                .push((offset + delta as u32, c.controller, c.value));
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequenceMessage {
    On { key: u8, velocity: u8 },
    Off { key: u8 },
    Controller { controller: u8, value: u8 },
    Panic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequencePacket {
    pub track: u64,
    pub frame: u64,
    pub message: SequenceMessage,
}
const CAPACITY: usize = 1024;

#[derive(Debug, Default)]
struct Link {
    target: AtomicU64,
    // Both endpoints can invalidate the backlog, including an event the
    // consumer has peeked while waiting for its intra-block offset.
    generation: AtomicU64,
    failed_generation: AtomicU64,
    latest_block: AtomicU64,
}
#[derive(Clone, Copy)]
struct Queued {
    packet: SequencePacket,
    block: u64,
    generation: u64,
}
pub struct MidiSequencePort {
    rx: Consumer<Queued>,
    link: Arc<Link>,
    sample_rate: u32,
    anchor: Option<(u64, Instant)>,
}
impl MidiSequencePort {
    pub fn select(&mut self, id: u64) {
        self.link.target.store(0, Ordering::Release);
        self.link.generation.fetch_add(1, Ordering::AcqRel);
        self.anchor = None;
        for _ in 0..CAPACITY {
            if self.rx.pop().is_err() {
                break;
            }
        }
        self.link.target.store(id, Ordering::Release);
    }
    fn peek_current(&mut self) -> Option<Queued> {
        for _ in 0..CAPACITY {
            let item = *self.rx.peek().ok()?;
            if self.link.generation.load(Ordering::Acquire) == item.generation {
                return Some(item);
            }
            self.rx.pop().ok()?;
        }
        None
    }
    pub fn take(&mut self) -> Option<SequencePacket> {
        self.peek_current()?;
        self.rx.pop().ok().map(|item| item.packet)
    }
    /// Non-RT driver only. A delay leaves the packet in the ring so a cut
    /// can invalidate it. Already elapsed blocks are never paced a second time.
    pub fn take_due(&mut self, now: Instant) -> Result<Option<SequencePacket>, Duration> {
        let Some(item) = self.peek_current() else {
            return Ok(None);
        };
        if item.block == self.link.latest_block.load(Ordering::Acquire) {
            let start = match self.anchor {
                Some((block, start)) if block == item.block => start,
                _ => {
                    self.anchor = Some((item.block, now));
                    now
                }
            };
            let frames = item.packet.frame.saturating_sub(item.block);
            let delay = Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate));
            let remaining = delay.saturating_sub(now.saturating_duration_since(start));
            if !remaining.is_zero() {
                return Err(remaining);
            }
        }
        Ok(self.rx.pop().ok().map(|queued| queued.packet))
    }
    pub fn overflow(&self) -> bool {
        let generation = self.link.generation.load(Ordering::Acquire);
        generation != 0 && self.link.failed_generation.load(Ordering::Acquire) == generation
    }
    pub fn closed(&self) -> bool {
        self.rx.is_abandoned()
    }
}
pub(crate) struct Outlet {
    tx: Producer<Queued>,
    link: Arc<Link>,
    current: u64,
    generation: u64,
    block: u64,
    notes: [Option<(RtNoteHandle, u8)>; MAX_INSTRUMENT_VOICES],
    live: bool,
}
impl std::fmt::Debug for Outlet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Outlet")
            .field("target", &self.current)
            .finish()
    }
}
impl RenderPlan {
    pub fn with_controllers(
        mut self,
        controllers: Vec<PreparedController>,
    ) -> Result<Self, String> {
        if controllers.len() > 100_000 {
            return Err("Calendrier de contrôleurs excessif".into());
        }
        for c in controllers {
            let unit = self
                .instruments
                .iter_mut()
                .find(|i| i.prepared.track_id == c.track)
                .ok_or("Contrôleur sans instrument")?;
            if c.time < 0 || c.controller > 127 || c.value > 127 {
                return Err("Contrôleur MIDI invalide".into());
            }
            unit.controllers.events.push(c);
        }
        for u in &mut self.instruments {
            if !u.controllers.empty() {
                u.controllers.events.sort_by_key(|c| (c.source, c.time));
                u.controllers.staged = Vec::with_capacity(256);
            }
        }
        Ok(self)
    }
    pub fn sequence_port(&mut self) -> MidiSequencePort {
        let (tx, rx) = RingBuffer::new(CAPACITY);
        let link = Arc::new(Link::default());
        self.playback.external = Some(Box::new(Outlet {
            tx,
            link: link.clone(),
            current: 0,
            generation: 0,
            block: 0,
            notes: [None; MAX_INSTRUMENT_VOICES],
            live: false,
        }));
        MidiSequencePort {
            rx,
            link,
            sample_rate: self.sample_rate,
            anchor: None,
        }
    }
    pub(crate) fn stop_output(&mut self) {
        if let Some(port) = &mut self.playback.external {
            port.reset_if(port.current);
        }
    }
}
impl Outlet {
    fn fail(&self) {
        // An in-flight block must not disarm a newer route.
        self.link
            .failed_generation
            .store(self.generation, Ordering::Release);
    }
    fn send(&mut self, frame: u64, message: SequenceMessage) {
        if self
            .tx
            .push(Queued {
                packet: SequencePacket {
                    frame,
                    message,
                    track: self.current,
                },
                block: self.block,
                generation: self.generation,
            })
            .is_err()
        {
            self.fail();
        }
    }
    pub fn reset_if(&mut self, id: u64) {
        if self.current == id && self.live {
            self.notes.fill(None);
            self.live = false;
            let next = self.generation.wrapping_add(1);
            if self.link.failed_generation.load(Ordering::Acquire) != self.generation
                && self
                    .link
                    .generation
                    .compare_exchange(self.generation, next, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                self.generation = next;
                self.send(0, SequenceMessage::Panic);
            }
        }
    }
    pub fn flush(
        &mut self,
        u: &InstrumentUnit,
        before: Option<&[Option<crate::PreparedNote>; MAX_INSTRUMENT_VOICES]>,
        clock: BlockClock,
        silent: bool,
    ) {
        let generation = self.link.generation.load(Ordering::Acquire);
        let target = self.link.target.load(Ordering::Acquire);
        if target != self.current || generation != self.generation {
            self.current = target;
            self.generation = generation;
            self.notes.fill(None);
            self.live = false;
        }
        if target == 0
            || u.prepared.track_id != target
            || self.link.failed_generation.load(Ordering::Acquire) == generation
        {
            return;
        }
        if !clock.playing() || silent || u.prepared.muted {
            self.reset_if(target);
            return;
        }
        if u.controllers.failed {
            self.fail();
            return;
        }
        let base = clock.engine_start().0;
        self.block = base;
        self.link.latest_block.store(base, Ordering::Release);
        let mut cc = u.controllers.staged.iter().copied().peekable();
        // A compatible plan keeps its DSP voices. A fresh port, or a port
        // returning after pause, did not hear those earlier attacks.
        if !self.live {
            let start = clock.held_frames();
            let events = &u.events[..u.event_count];
            // The final active set excludes voices released within this block.
            // Recover those from the scheduler's checkpoint unless the revision
            // removed them at the boundary. A loop may reattack the same ID.
            let released = before.into_iter().flatten().flatten().filter(|note| {
                events
                    .iter()
                    .find_map(|e| match *e {
                        Event::NoteOff { id, offset } if id == note.id => Some(offset > start),
                        Event::AllNotesOff { offset } => Some(offset > start),
                        Event::NoteOn { id, .. } if id == note.id => Some(false),
                        _ => None,
                    })
                    .unwrap_or(false)
            });
            let held = u.active.iter().flatten().filter(|note| {
                !events
                    .iter()
                    .any(|e| matches!(e, Event::NoteOn { id, .. } if *id == note.id))
            });
            for (slot, note) in held.chain(released).enumerate() {
                if slot >= self.notes.len() {
                    self.fail();
                    return;
                }
                while let Some((i, controller, value)) = cc.next_if(|(i, _, _)| *i <= start) {
                    self.send(
                        base.saturating_add(i.into()),
                        SequenceMessage::Controller { controller, value },
                    );
                }
                self.notes[slot] = Some((note.id, note.key));
                self.send(
                    base.saturating_add(start.into()),
                    SequenceMessage::On {
                        key: note.key,
                        velocity: note.velocity,
                    },
                );
            }
        }
        self.live = true;
        for event in &u.events[..u.event_count] {
            let offset = match *event {
                Event::NoteOn { offset, .. }
                | Event::NoteOff { offset, .. }
                | Event::AllNotesOff { offset } => offset,
            };
            while let Some(&(i, controller, value)) = cc.peek() {
                if i > offset || (i == offset && matches!(event, Event::AllNotesOff { .. })) {
                    break;
                }
                self.send(
                    base.saturating_add(i.into()),
                    SequenceMessage::Controller { controller, value },
                );
                cc.next();
            }
            let frame = base.saturating_add(offset.into());
            match *event {
                Event::NoteOn {
                    id, key, velocity, ..
                } => {
                    let Some(slot) = self.notes.iter_mut().find(|n| n.is_none()) else {
                        self.fail();
                        return;
                    };
                    *slot = Some((id, key));
                    self.send(frame, SequenceMessage::On { key, velocity });
                }
                Event::NoteOff { id, .. } => {
                    if let Some((_, key)) = self
                        .notes
                        .iter_mut()
                        .find(|n| n.is_some_and(|(active, _)| id == active))
                        .and_then(Option::take)
                    {
                        self.send(frame, SequenceMessage::Off { key });
                    }
                }
                Event::AllNotesOff { .. } => {
                    self.notes.fill(None);
                    self.send(frame, SequenceMessage::Panic);
                }
            }
        }
        for (i, controller, value) in cc {
            self.send(
                base.saturating_add(i.into()),
                SequenceMessage::Controller { controller, value },
            );
        }
    }
}
