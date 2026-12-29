//! Audio-to-control journal of committed launcher transitions. One producer
//! belongs to one plan. The consumer reconstructs passes off the audio thread.
use crate::{RenderPlan, playback::TrackRuntime};
use rtrb::{Consumer, Producer, RingBuffer};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
use studio_realtime_contracts::{
    BlockClock, MAX_TRACKS, PlaybackAction, TrackPlaybackAuthority as Authority, TransportCursor,
};

const IDLE: u8 = 0;
const ARMED: u8 = 1;
const RUNNING: u8 = 2;
const STOP: u8 = 3;
const FINISHED: u8 = 4;
const OVERFLOW: u8 = 5;
const CAPACITY: usize = 4096;
const _: () = assert!(2 * MAX_TRACKS < CAPACITY);
const MAX_REGIONS: usize = 4096;
const MAX_PASSES: usize = 256;

#[derive(Clone, Copy, Debug)]
struct Change {
    offset: u32,
    track: u64,
    clip: Option<u64>,
    phase: u64,
    resume: bool,
}
#[derive(Clone, Copy, Debug)]
enum Item {
    Change(Change),
    // Commit marker. Items preceding an absent marker are never applied.
    Window(BlockClock),
}

pub(crate) struct PerformanceCapture {
    tx: Producer<Item>,
    state: Arc<AtomicU8>,
}
impl std::fmt::Debug for PerformanceCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PerformanceCapture")
    }
}

impl PerformanceCapture {
    pub(crate) fn observe(
        &mut self,
        clock: BlockClock,
        before: &[TrackRuntime; MAX_TRACKS],
        transition: impl Fn(usize) -> Option<(u32, PlaybackAction)>,
    ) {
        let state = self.state.load(Ordering::Acquire);
        if state == STOP || (state == RUNNING && !clock.playing()) {
            self.state.store(FINISHED, Ordering::Release);
            return;
        }
        if !matches!(state, ARMED | RUNNING) || !clock.playing() || clock.sequence_frames() == 0 {
            return;
        }
        if state == ARMED
            && self
                .state
                .compare_exchange(ARMED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        // Reserve for a full scene transaction, including initial ownership,
        // so overload never leaves a half-observed batch.
        if self.tx.slots() < 2 * MAX_TRACKS + 1 {
            self.state.store(OVERFLOW, Ordering::Release);
            return;
        }
        for (i, rt) in before.iter().enumerate() {
            if rt.track == 0 {
                continue;
            }
            if state == ARMED && rt.authority != Authority::Arrangement {
                let clip = match rt.authority {
                    Authority::Launcher { clip, .. } => Some(clip),
                    _ => None,
                };
                let _ = self.tx.push(Item::Change(Change {
                    offset: clock.held_frames(),
                    track: rt.track,
                    clip,
                    phase: rt.phase,
                    resume: false,
                }));
            }
            if let Some((offset, action)) = transition(i) {
                let clip = match action {
                    PlaybackAction::Launch { clip, .. } => Some(clip),
                    _ => None,
                };
                let _ = self.tx.push(Item::Change(Change {
                    offset,
                    track: rt.track,
                    clip,
                    phase: 0,
                    resume: matches!(action, PlaybackAction::ResumeArrangement { .. }),
                }));
            }
        }
        let _ = self.tx.push(Item::Window(clock));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CapturedRegion {
    pub track: u64,
    pub clip: Option<u64>,
    pub phase: u64,
    pub start: i64,
    pub end: i64,
}
#[derive(Default)]
struct Builder {
    changes: Vec<Change>,
    active: BTreeMap<u64, (Option<u64>, u64, Option<usize>)>,
    passes: Vec<Vec<CapturedRegion>>,
    last_end: Option<i64>,
    total: usize,
}
impl Builder {
    fn window(&mut self, clock: BlockClock) -> Result<(), &'static str> {
        if self.changes.is_empty() && self.active.is_empty() {
            // Arrangement-only gaps do not start a new pass unless the
            // transport wrapped or jumped. A one-frame loop stays O(1).
            let start = clock.transport_start().0;
            let end = start.saturating_add(i64::from(clock.sequence_frames()));
            self.last_end = (self.last_end == Some(start)
                && clock.loop_range().is_none_or(|r| end < r.end.0))
            .then_some(end);
            return Ok(());
        }
        let mut cursor = TransportCursor::new(clock.transport_start(), clock.loop_range())
            .map_err(|_| "Boucle invalide")?;
        self.changes.sort_by_key(|c| c.offset);
        let mut events = self.changes.drain(..).peekable();
        let mut offset = clock.held_frames();
        while offset < clock.frames() {
            while events.peek().is_some_and(|c| c.offset <= offset) {
                if let Some(e) = events.next() {
                    if e.resume {
                        self.active.remove(&e.track);
                    } else {
                        self.active.insert(e.track, (e.clip, e.phase, None));
                    }
                }
            }
            let len = events.peek().map_or(clock.frames(), |c| c.offset) - offset;
            let segment = cursor
                .next_segment(len)
                .ok_or("Limite de la prise atteinte")?;
            let (start, end) = (segment.start().0, segment.end().0);
            if segment.wrapped_before() || self.last_end != Some(start) {
                if self.passes.last().is_none_or(|p| !p.is_empty()) {
                    if self.passes.len() >= MAX_PASSES {
                        return Err("Limite de 256 passes atteinte");
                    }
                    self.passes.push(Vec::new());
                }
                for (_, _, index) in self.active.values_mut() {
                    *index = None;
                }
            }
            self.last_end = Some(end);
            let pass = self.passes.last_mut().ok_or("Passe absente")?;
            for (&track, (clip, phase, index)) in &mut self.active {
                if end > 0 {
                    if let Some(i) = *index {
                        pass[i].end = end;
                    } else {
                        if self.total == MAX_REGIONS {
                            return Err("Limite de 4 096 régions atteinte");
                        }
                        self.total += 1;
                        *index = Some(pass.len());
                        let initial = if clip.is_some() {
                            phase.saturating_add(start.min(0).unsigned_abs())
                        } else {
                            0
                        };
                        pass.push(CapturedRegion {
                            track,
                            clip: *clip,
                            phase: initial,
                            start: start.max(0),
                            end,
                        });
                    }
                }
                *phase = phase.saturating_add(u64::from(segment.frames()));
            }
            offset += segment.frames();
        }
        Ok(())
    }
}

pub struct PerformancePort {
    state: Arc<AtomicU8>,
    rx: Consumer<Item>,
    builder: Builder,
    fault: Option<&'static str>,
}
impl RenderPlan {
    pub fn performance_port(&mut self) -> PerformancePort {
        let (tx, rx) = RingBuffer::new(CAPACITY);
        let state = Arc::new(AtomicU8::new(IDLE));
        self.playback.performance_capture = Some(Box::new(PerformanceCapture {
            state: state.clone(),
            tx,
        }));
        PerformancePort {
            state,
            rx,
            builder: Builder::default(),
            fault: None,
        }
    }
}
impl PerformancePort {
    pub fn arm(&mut self) -> Result<(), &'static str> {
        if self.rx.is_abandoned() {
            return Err("Plan de lecture périmé");
        }
        if matches!(self.state.load(Ordering::Acquire), ARMED | RUNNING | STOP) {
            return Err("Une prise est déjà armée");
        }
        while self.rx.pop().is_ok() {}
        self.builder = Builder::default();
        self.fault = None;
        self.state.store(ARMED, Ordering::Release);
        Ok(())
    }
    pub fn stop(&self) {
        let _ = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                matches!(n, ARMED | RUNNING).then_some(STOP)
            });
    }
    /// Drain a bounded prefix. Observing the terminal state *before* reading
    /// the queue guarantees that a completed final block is not missed.
    pub fn poll(&mut self) -> bool {
        let state = self.state.load(Ordering::Acquire);
        let abandoned = self.rx.is_abandoned();
        let n = self.rx.slots();
        for _ in 0..n {
            let Ok(item) = self.rx.pop() else { break };
            if self.fault.is_some() {
                continue;
            }
            match item {
                Item::Change(c) => self.builder.changes.push(c),
                Item::Window(c) => {
                    if let Err(e) = self.builder.window(c) {
                        self.fault = Some(e);
                        self.stop();
                    }
                }
            }
        }
        if state == OVERFLOW {
            self.fault = Some("File de la prise saturée");
        }
        if abandoned && !matches!(state, FINISHED | IDLE) {
            self.fault = Some("Le plan audio a été fermé");
        }
        matches!(state, IDLE | FINISHED | OVERFLOW) || abandoned
    }
    pub fn fault(&self) -> Option<&'static str> {
        self.fault
    }
    pub fn passes(&self) -> &[Vec<CapturedRegion>] {
        &self.builder.passes
    }
    pub fn regions_count(&self) -> usize {
        self.builder.total
    }
}
