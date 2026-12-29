//! Prepared note calendar, bounded event scratch and exclusively owned DSP.
use crate::model::{PreparedInstrument, PreparedNote};
use std::collections::BTreeSet;
use studio_dsp::pan_coefficients;
use studio_realtime_contracts::{
    AudioBlock, Event, LiveEvent, MAX_BLOCK_FRAMES, MAX_INSTRUMENT_EVENTS_PER_BLOCK,
    MAX_INSTRUMENT_VOICES, MAX_PATTERN_NOTES, MAX_SCHEDULED_EVENTS_PER_BLOCK, ProcessContext,
    ProcessStatus, RtNoteHandle, SequenceRunWindow,
};
const SCHEDULE_BUDGET: usize = MAX_SCHEDULED_EVENTS_PER_BLOCK;
#[derive(Debug)]
struct Scheduled {
    frame: i64,
    event: Event,
}
#[derive(Debug)]
struct ActiveNode {
    note: usize,
    max_end: i64,
    left: Option<usize>,
    right: Option<usize>,
}
#[derive(Debug)]
pub(crate) struct InstrumentUnit {
    pub prepared: PreparedInstrument,
    pub track_index: Option<usize>,
    calendar: Vec<Scheduled>,
    nodes: Vec<ActiveNode>,
    root: Option<usize>,
    pub(crate) active: [Option<PreparedNote>; MAX_INSTRUMENT_VOICES],
    pub(crate) reconcile: bool,
    pub(crate) controllers: crate::external::ControllerSchedule,
    pub(crate) events: [Event; MAX_INSTRUMENT_EVENTS_PER_BLOCK],
    pub(crate) event_count: usize,
    left: Vec<f32>,
    right: Vec<f32>,
    channel_gain: [f32; 2],
    scheduled_count: usize,
    chase_events: usize,
}
impl InstrumentUnit {
    pub fn prepare(
        mut prepared: PreparedInstrument,
        duration_limit: i64,
        tail_limit: i64,
    ) -> Result<Self, String> {
        if prepared.track_id == 0
            || prepared.device_id == 0
            || prepared.notes.len() > MAX_PATTERN_NOTES
        {
            return Err("Invalid instrument identity/note capacity".into());
        }
        if !prepared.gain.is_finite()
            || !(0.0..=16.0).contains(&prepared.gain)
            || !prepared.pan.is_finite()
            || !(-1.0..=1.0).contains(&prepared.pan)
        {
            return Err("Invalid instrument gain/pan".into());
        }
        if prepared.end_frame < 0 || prepared.end_frame > tail_limit {
            return Err("Instrument end exceeds the 1-hour project plus bounded release".into());
        }
        let mut ids = BTreeSet::new();
        let mut calendar = Vec::with_capacity(prepared.notes.len() * 2);
        for note in &prepared.notes {
            if note.id.clip == 0
                || note.id.note == 0
                || !ids.insert(note.id)
                || note.key > 127
                || !(1..=127).contains(&note.velocity)
                || !note.gain.is_finite()
                || !(0.0..=4.0).contains(&note.gain)
                || note.start < 0
                || note.end <= note.start
                || note.end > prepared.end_frame
                || note.end > duration_limit
            {
                return Err("Invalid prepared note identity, range, pitch or velocity".into());
            }
            calendar.push(Scheduled {
                frame: note.start,
                event: Event::NoteOn {
                    offset: 0,
                    id: note.id,
                    key: note.key,
                    velocity: note.velocity,
                    gain: note.gain,
                },
            });
            calendar.push(Scheduled {
                frame: note.end,
                event: Event::NoteOff {
                    offset: 0,
                    id: note.id,
                },
            });
        }
        calendar.sort_by_key(|item| (item.frame, rank(item.event), handle(item.event)));
        let mut playing = 0usize;
        let mut first = 0;
        for (index, item) in calendar.iter().enumerate() {
            match item.event {
                Event::NoteOn { .. } => {
                    playing += 1;
                    if playing > MAX_INSTRUMENT_VOICES {
                        return Err("More than 16 simultaneous notes on an instrument".into());
                    }
                }
                Event::NoteOff { .. } => playing = playing.saturating_sub(1),
                Event::AllNotesOff { .. } => playing = 0,
            }
            while first < index && item.frame - calendar[first].frame >= MAX_BLOCK_FRAMES as i64 {
                first += 1;
            }
            if index - first + 1 > SCHEDULE_BUDGET {
                return Err("More than 480 note events in a 4096-frame window".into());
            }
        }
        prepared.notes.sort_by_key(|note| (note.start, note.id));
        let mut nodes = Vec::with_capacity(prepared.notes.len());
        let root = build(&prepared.notes, &mut nodes, 0, prepared.notes.len());
        let channel_gain = pan_coefficients(prepared.pan).map(|v| {
            if prepared.muted {
                0.0
            } else {
                v * prepared.gain
            }
        });
        Ok(Self {
            prepared,
            track_index: None,
            calendar,
            nodes,
            root,
            active: [None; MAX_INSTRUMENT_VOICES],
            reconcile: true,
            events: [Event::AllNotesOff { offset: 0 }; MAX_INSTRUMENT_EVENTS_PER_BLOCK],
            controllers: Default::default(),
            event_count: 0,
            left: vec![0.0; MAX_BLOCK_FRAMES],
            right: vec![0.0; MAX_BLOCK_FRAMES],
            channel_gain,
            scheduled_count: 0,
            chase_events: 0,
        })
    }
    pub fn reset_at(&mut self, _position: i64) {
        self.prepared.processor.reset_sequence();
        self.active = [None; MAX_INSTRUMENT_VOICES];
        self.reconcile = true;
    }
    pub fn take_compatible_state(&mut self, old: &mut Self, _position: i64) {
        // The fresh unused Box moves into the retired plan, never drops on RT.
        std::mem::swap(&mut self.prepared.processor, &mut old.prepared.processor);
        self.active = old.active;
        self.reconcile = true;
    }
    fn desired(&self, position: i64) -> [Option<PreparedNote>; MAX_INSTRUMENT_VOICES] {
        let mut active = [None; MAX_INSTRUMENT_VOICES];
        let mut count = 0;
        if let Some(root) = self.root {
            query(
                &self.prepared.notes,
                &self.nodes,
                root,
                position,
                &mut active,
                &mut count,
            );
        }
        active
    }
    fn push(&mut self, event: Event) -> bool {
        if self.event_count >= self.events.len() {
            return false;
        }
        self.events[self.event_count] = event;
        self.event_count += 1;
        true
    }
    pub(crate) fn memory_bytes(&self) -> usize {
        self.prepared.notes.capacity() * std::mem::size_of::<PreparedNote>()
            + self.calendar.capacity() * std::mem::size_of::<Scheduled>()
            + self.nodes.capacity() * std::mem::size_of::<ActiveNode>()
            + (self.left.capacity() + self.right.capacity()) * std::mem::size_of::<f32>()
            + std::mem::size_of::<Self>()
    }
    pub(crate) fn begin_block(&mut self) {
        self.controllers.clear();
        self.event_count = 0;
        self.scheduled_count = 0;
        self.chase_events = 0;
    }
    pub(crate) fn push_scheduled(&mut self, event: Event) -> bool {
        self.scheduled_count += 1;
        self.scheduled_count <= MAX_SCHEDULED_EVENTS_PER_BLOCK && self.push(event)
    }
    pub(crate) fn push_chase(&mut self, event: Event) -> bool {
        self.chase_events += 1;
        self.chase_events <= 2 * MAX_INSTRUMENT_VOICES && self.push(event)
    }
    pub(crate) fn cut_at_offset(&mut self, offset: u32) -> bool {
        self.active.fill(None);
        self.reconcile = true;
        self.push_scheduled(Event::AllNotesOff { offset })
    }
    pub(crate) fn append_arrangement(&mut self, start: i64, frames: usize, offset: u32) -> bool {
        let end = start.saturating_add(frames as i64);
        if self.reconcile {
            let desired = self.desired(start);
            if !self.reconcile_to(desired, offset) {
                return false;
            }
        }
        let first = self.calendar.partition_point(|item| item.frame < start);
        let last = self.calendar.partition_point(|item| item.frame < end);
        for index in first..last {
            let item = &self.calendar[index];
            let event = with_offset(item.event, offset + (item.frame - start) as u32);
            let note = match event {
                Event::NoteOn { id, .. } => self
                    .prepared
                    .notes
                    .binary_search_by_key(&(item.frame, id), |n| (n.start, n.id))
                    .ok()
                    .map(|index| self.prepared.notes[index]),
                _ => None,
            };
            if !self.append_event(event, note) {
                return false;
            }
        }
        true
    }
    pub(crate) fn reconcile_to(
        &mut self,
        desired: [Option<PreparedNote>; MAX_INSTRUMENT_VOICES],
        offset: u32,
    ) -> bool {
        // Existing identities have priority even when their musical properties
        // changed. Each old voice may be transferred once, never across clips.
        // Fixed16² passes, no traversal of the project or full calendar.
        let mut reserved = [false; MAX_INSTRUMENT_VOICES];
        let mut present = [false; MAX_INSTRUMENT_VOICES];
        for (old_index, old) in self.active.iter().enumerate() {
            for (new_index, new) in desired.iter().enumerate() {
                if let (Some(old), Some(new)) = (old, new)
                    && old.id == new.id
                {
                    reserved[old_index] = true;
                    present[new_index] = true;
                }
            }
        }
        for (index, new) in desired.iter().enumerate() {
            let Some(new) = new.filter(|_| !present[index]) else {
                continue;
            };
            let candidate = self.active.iter().enumerate().position(|(old_index, old)| {
                !reserved[old_index] && old.is_some_and(|old| identical_music(old, new))
            });
            if let Some(old_index) = candidate
                && let Some(old) = self.active[old_index]
                && self.prepared.processor.remap_sequence_note(old.id, new.id)
            {
                self.active[old_index] = Some(new);
                reserved[old_index] = true;
            }
        }
        for old in self.active.into_iter().flatten() {
            if !desired.iter().flatten().any(|new| same_voice(old, *new))
                && !self.push_chase(Event::NoteOff { offset, id: old.id })
            {
                return false;
            }
        }
        for new in desired.into_iter().flatten() {
            if !self
                .active
                .iter()
                .flatten()
                .any(|old| same_voice(*old, new))
                && !self.push_chase(Event::NoteOn {
                    offset,
                    id: new.id,
                    key: new.key,
                    velocity: new.velocity,
                    gain: new.gain,
                })
            {
                return false;
            }
        }
        self.active = desired;
        self.reconcile = false;
        true
    }
    pub(crate) fn append_event(&mut self, event: Event, note: Option<PreparedNote>) -> bool {
        if !self.push_scheduled(event) {
            return false;
        }
        match event {
            Event::NoteOff { id, .. } => {
                for active in &mut self.active {
                    if active.is_some_and(|n| n.id == id) {
                        *active = None;
                    }
                }
            }
            Event::NoteOn { .. } => {
                let Some(slot) = self.active.iter_mut().find(|slot| slot.is_none()) else {
                    return false;
                };
                *slot = note;
            }
            Event::AllNotesOff { .. } => self.active.fill(None),
        }
        true
    }
    pub(crate) fn process_block(
        &mut self,
        context: ProcessContext,
        left: &mut [f32],
        right: &mut [f32],
        live: &[LiveEvent],
        window: SequenceRunWindow,
    ) -> ProcessStatus {
        // In-place bounded insertion sort merges resets/chase with calendars;
        // same-sample reset and NoteOff precede NoteOn by persistent identity.
        for index in 1..self.event_count {
            let mut pos = index;
            while pos > 0 && event_order(self.events[pos]) < event_order(self.events[pos - 1]) {
                self.events.swap(pos, pos - 1);
                pos -= 1;
            }
        }
        let status = self.prepared.processor.process_sources_window(
            &context,
            &mut AudioBlock {
                left: &mut self.left[..left.len()],
                right: &mut self.right[..right.len()],
            },
            &self.events[..self.event_count],
            live,
            window,
        );
        if status != ProcessStatus::Ok {
            return self.fail(context.transport.0);
        }
        for index in 0..left.len() {
            left[index] += self.left[index] * self.channel_gain[0];
            right[index] += self.right[index] * self.channel_gain[1];
        }
        status
    }
    fn fail(&mut self, position: i64) -> ProcessStatus {
        self.reset_at(position);
        ProcessStatus::InvalidBlock
    }
}
fn same_voice(a: PreparedNote, b: PreparedNote) -> bool {
    a.id == b.id
        && a.key == b.key
        && a.velocity == b.velocity
        && a.start == b.start
        && a.gain == b.gain
}
fn identical_music(a: PreparedNote, b: PreparedNote) -> bool {
    a.id.clip == b.id.clip
        && a.id != b.id
        && a.start == b.start
        && a.end == b.end
        && a.key == b.key
        && a.velocity == b.velocity
        && a.gain == b.gain
}
fn rank(event: Event) -> u8 {
    match event {
        Event::AllNotesOff { .. } => 0,
        Event::NoteOff { .. } => 1,
        Event::NoteOn { .. } => 2,
    }
}
fn handle(event: Event) -> RtNoteHandle {
    match event {
        Event::NoteOn { id, .. } | Event::NoteOff { id, .. } => id,
        Event::AllNotesOff { .. } => RtNoteHandle { clip: 0, note: 0 },
    }
}
fn event_order(event: Event) -> (u32, u8, RtNoteHandle) {
    let offset = match event {
        Event::NoteOn { offset, .. }
        | Event::NoteOff { offset, .. }
        | Event::AllNotesOff { offset } => offset,
    };
    (offset, rank(event), handle(event))
}
fn with_offset(event: Event, offset: u32) -> Event {
    match event {
        Event::NoteOn {
            id,
            key,
            velocity,
            gain,
            ..
        } => Event::NoteOn {
            offset,
            id,
            key,
            velocity,
            gain,
        },
        Event::NoteOff { id, .. } => Event::NoteOff { offset, id },
        Event::AllNotesOff { .. } => Event::AllNotesOff { offset },
    }
}
fn build(
    notes: &[PreparedNote],
    nodes: &mut Vec<ActiveNode>,
    start: usize,
    end: usize,
) -> Option<usize> {
    if start == end {
        return None;
    }
    let mid = start + (end - start) / 2;
    let left = build(notes, nodes, start, mid);
    let right = build(notes, nodes, mid + 1, end);
    let mut max_end = notes[mid].end;
    for child in [left, right].into_iter().flatten() {
        max_end = max_end.max(nodes[child].max_end);
    }
    let index = nodes.len();
    nodes.push(ActiveNode {
        note: mid,
        max_end,
        left,
        right,
    });
    Some(index)
}
fn query(
    notes: &[PreparedNote],
    nodes: &[ActiveNode],
    index: usize,
    position: i64,
    active: &mut [Option<PreparedNote>; MAX_INSTRUMENT_VOICES],
    count: &mut usize,
) {
    let node = &nodes[index];
    if node.max_end <= position {
        return;
    }
    if let Some(left) = node.left {
        query(notes, nodes, left, position, active, count);
    }
    let note = notes[node.note];
    if note.start >= position {
        return;
    }
    if note.end > position && *count < active.len() {
        active[*count] = Some(note);
        *count += 1;
    }
    if let Some(right) = node.right {
        query(notes, nodes, right, position, active, count);
    }
}
