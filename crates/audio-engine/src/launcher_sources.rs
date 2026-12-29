//! Source-only launcher preparation DTOs. Built on control workers, never DSP
//! instances; ownership transfers with the render plan and retires outside RT.
use crate::PreparedClip;
use studio_realtime_contracts::{BeatTime, RtNoteHandle};

/// Local musical endpoints are converted independently for each loop cycle.
/// Repeating a rounded sample length would accumulate drift at fractional tempo.
#[derive(Clone, Copy, Debug)]
pub struct PreparedBeatNote {
    pub id: RtNoteHandle,
    pub key: u8,
    pub velocity: u8,
    pub gain: f32,
    pub start: BeatTime,
    pub end: BeatTime,
}
#[derive(Debug)]
pub enum PreparedLauncherContent {
    /// start_frame must be zero; the buffer already includes source trimming,
    /// resampling and comp. Gain/fades/reverse remain instance properties.
    Audio(PreparedClip),
    Notes {
        track_id: u64,
        clip_id: u64,
        length: BeatTime,
        notes: Vec<PreparedBeatNote>,
    },
}
#[derive(Debug)]
pub struct PreparedLauncherSource {
    pub slot_id: u64,
    pub content: PreparedLauncherContent,
}
impl PreparedLauncherSource {
    pub fn track_id(&self) -> u64 {
        match &self.content {
            PreparedLauncherContent::Audio(clip) => clip.track_id,
            PreparedLauncherContent::Notes { track_id, .. } => *track_id,
        }
    }
    pub fn clip_id(&self) -> u64 {
        match &self.content {
            PreparedLauncherContent::Audio(clip) => clip.id,
            PreparedLauncherContent::Notes { clip_id, .. } => *clip_id,
        }
    }
}

use crate::instruments::InstrumentUnit;
use crate::model::{ClipUnit, PreparedNote};
use std::collections::BTreeSet;
use studio_dsp::pan_coefficients;
use studio_realtime_contracts::{
    Event, MAX_BLOCK_FRAMES, MAX_INSTRUMENT_VOICES, MAX_PATTERN_NOTES, MAX_PROJECT_SECONDS,
    MAX_SCHEDULED_EVENTS_PER_BLOCK, TICKS_PER_BEAT,
};

#[derive(Debug)]
pub(crate) enum LauncherContent {
    Audio(ClipUnit),
    Notes(BeatSchedule),
}
#[derive(Debug)]
pub(crate) struct LauncherUnit {
    pub slot: u64,
    pub clip: u64,
    pub track: u64,
    pub content: LauncherContent,
}
#[derive(Debug)]
struct TickEvent {
    tick: i64,
    event: Event,
    note: Option<PreparedBeatNote>,
}
#[derive(Debug)]
struct TickNode {
    note: usize,
    end: i64,
    left: Option<usize>,
    right: Option<usize>,
}
#[derive(Debug)]
pub(crate) struct BeatSchedule {
    length: i64,
    notes: Vec<PreparedBeatNote>,
    calendar: Vec<TickEvent>,
    nodes: Vec<TickNode>,
    root: Option<usize>,
}
impl BeatSchedule {
    pub(crate) fn prepare(
        clip: u64,
        length: BeatTime,
        mut notes: Vec<PreparedBeatNote>,
        rate: u32,
        tempo: u32,
    ) -> Result<Self, String> {
        let frames = length.to_frames(rate, tempo);
        let length_n = i128::from(length.ticks()) * i128::from(rate) * 60_000;
        let length_d = i128::from(tempo) * i128::from(TICKS_PER_BEAT);
        if length.ticks() <= 0
            || length_n < length_d
            || frames <= 0
            || frames as u64 > u64::from(rate) * MAX_PROJECT_SECONDS
            || notes.len() > MAX_PATTERN_NOTES
        {
            return Err("Invalid launcher pattern length/capacity".into());
        }
        let mut ids = BTreeSet::new();
        let mut calendar = Vec::with_capacity(notes.len() * 2);
        for note in &notes {
            let duration_n = (i128::from(note.end.ticks()) - i128::from(note.start.ticks()))
                * i128::from(rate)
                * 60_000;
            let duration_d = i128::from(tempo) * i128::from(TICKS_PER_BEAT);
            if note.id.clip != clip
                || note.id.note == 0
                || !ids.insert(note.id)
                || note.key > 127
                || !(1..=127).contains(&note.velocity)
                || !note.gain.is_finite()
                || !(0.0..=4.0).contains(&note.gain)
                || note.start.ticks() < 0
                || note.end <= note.start
                || note.end > length
                || duration_n < duration_d
            {
                return Err(
                    "Invalid launcher note identity, endpoints or sub-frame duration".into(),
                );
            }
            calendar.push(TickEvent {
                tick: note.start.ticks(),
                event: Event::NoteOn {
                    offset: 0,
                    id: note.id,
                    key: note.key,
                    velocity: note.velocity,
                    gain: note.gain,
                },
                note: Some(*note),
            });
            calendar.push(TickEvent {
                tick: note.end.ticks(),
                event: Event::NoteOff {
                    offset: 0,
                    id: note.id,
                },
                note: None,
            });
        }
        calendar.sort_by_key(|event| {
            (
                event.tick,
                match event.event {
                    Event::NoteOff { .. } => 0,
                    _ => 1,
                },
            )
        });
        let mut active = 0usize;
        let mut first = 0usize;
        for (index, event) in calendar.iter().enumerate() {
            match event.event {
                Event::NoteOn { .. } => active += 1,
                _ => active = active.saturating_sub(1),
            }
            if active > MAX_INSTRUMENT_VOICES {
                return Err("More than 16 launcher notes at once".into());
            }
            let frame = BeatTime::from_ticks(event.tick).to_frames(rate, tempo);
            while first < index
                && frame - BeatTime::from_ticks(calendar[first].tick).to_frames(rate, tempo)
                    >= MAX_BLOCK_FRAMES as i64
            {
                first += 1;
            }
            if index - first + 1 > MAX_SCHEDULED_EVENTS_PER_BLOCK {
                return Err("Launcher note density exceeds 480 events".into());
            }
        }
        notes.sort_by_key(|note| (note.start, note.id));
        let mut nodes = Vec::with_capacity(notes.len());
        let root = build_ticks(&notes, &mut nodes, 0, notes.len());
        Ok(Self {
            length: length.ticks(),
            notes,
            calendar,
            nodes,
            root,
        })
    }
    pub(crate) fn memory_bytes(&self) -> usize {
        self.notes.capacity() * std::mem::size_of::<PreparedBeatNote>()
            + self.calendar.capacity() * std::mem::size_of::<TickEvent>()
            + self.nodes.capacity() * std::mem::size_of::<TickNode>()
    }
    /// Frame endpoints are independently rounded at absolute cycle ticks. This
    /// avoids cumulative sample drift and uses i128 without floating clocks.
    pub(crate) fn frame(&self, cycle: u64, tick: i64, rate: u32, tempo: u32) -> u64 {
        let ticks = i128::from(cycle) * i128::from(self.length) + i128::from(tick);
        let n = ticks * i128::from(rate) * 60_000;
        let d = i128::from(tempo) * i128::from(TICKS_PER_BEAT);
        ((n + d / 2) / d).min(i128::from(u64::MAX)) as u64
    }
    pub(crate) fn cycle_at(&self, phase: u64, rate: u32, tempo: u32) -> u64 {
        let n = i128::from(phase) * i128::from(tempo) * i128::from(TICKS_PER_BEAT);
        let d = i128::from(self.length) * i128::from(rate) * 60_000;
        let mut cycle = (n / d).min(i128::from(u64::MAX - 1)) as u64;
        // At most one correction for independently rounded endpoints.
        if self.frame(cycle + 1, 0, rate, tempo) <= phase {
            cycle += 1;
        } else if cycle != 0 && self.frame(cycle, 0, rate, tempo) > phase {
            cycle -= 1;
        }
        cycle
    }
    pub(crate) fn cycle_start(&self, phase: u64, rate: u32, tempo: u32) -> u64 {
        self.frame(self.cycle_at(phase, rate, tempo), 0, rate, tempo)
    }
    pub(crate) fn cycle_end(&self, phase: u64, rate: u32, tempo: u32) -> u64 {
        self.frame(
            self.cycle_at(phase, rate, tempo).saturating_add(1),
            0,
            rate,
            tempo,
        )
    }
    fn converted(&self, note: PreparedBeatNote, cycle: u64, rate: u32, tempo: u32) -> PreparedNote {
        PreparedNote {
            id: note.id,
            key: note.key,
            velocity: note.velocity,
            gain: note.gain,
            start: self
                .frame(cycle, note.start.ticks(), rate, tempo)
                .min(i64::MAX as u64) as i64,
            end: self
                .frame(cycle, note.end.ticks(), rate, tempo)
                .min(i64::MAX as u64) as i64,
        }
    }
    pub(crate) fn append(
        &self,
        instrument: &mut InstrumentUnit,
        phase: u64,
        frames: usize,
        offset: u32,
        rate: u32,
        tempo: u32,
    ) -> bool {
        let cycle = self.cycle_at(phase, rate, tempo);
        if instrument.reconcile {
            let mut desired = [None; MAX_INSTRUMENT_VOICES];
            let mut count = 0;
            if let Some(root) = self.root {
                self.query(root, cycle, phase, rate, tempo, &mut desired, &mut count);
            }
            if !instrument.reconcile_to(desired, offset) {
                return false;
            }
        }
        let end = phase.saturating_add(frames as u64);
        let first = self
            .calendar
            .partition_point(|event| self.frame(cycle, event.tick, rate, tempo) < phase);
        let last = self
            .calendar
            .partition_point(|event| self.frame(cycle, event.tick, rate, tempo) < end);
        for event in &self.calendar[first..last] {
            let at = offset + (self.frame(cycle, event.tick, rate, tempo) - phase) as u32;
            let note = event
                .note
                .map(|note| self.converted(note, cycle, rate, tempo));
            let event = match event.event {
                Event::NoteOn {
                    id,
                    key,
                    velocity,
                    gain,
                    ..
                } => Event::NoteOn {
                    offset: at,
                    id,
                    key,
                    velocity,
                    gain,
                },
                Event::NoteOff { id, .. } => Event::NoteOff { offset: at, id },
                Event::AllNotesOff { .. } => Event::AllNotesOff { offset: at },
            };
            if !instrument.append_event(event, note) {
                return false;
            }
        }
        true
    }
    #[allow(clippy::too_many_arguments)]
    fn query(
        &self,
        index: usize,
        cycle: u64,
        phase: u64,
        rate: u32,
        tempo: u32,
        output: &mut [Option<PreparedNote>; MAX_INSTRUMENT_VOICES],
        count: &mut usize,
    ) {
        let node = &self.nodes[index];
        if self.frame(cycle, node.end, rate, tempo) <= phase {
            return;
        }
        if let Some(left) = node.left {
            self.query(left, cycle, phase, rate, tempo, output, count);
        }
        let note = self.notes[node.note];
        if self.frame(cycle, note.start.ticks(), rate, tempo) >= phase {
            return;
        }
        if self.frame(cycle, note.end.ticks(), rate, tempo) > phase && *count < output.len() {
            output[*count] = Some(self.converted(note, cycle, rate, tempo));
            *count += 1;
        }
        if let Some(right) = node.right {
            self.query(right, cycle, phase, rate, tempo, output, count);
        }
    }
}
fn build_ticks(
    notes: &[PreparedBeatNote],
    nodes: &mut Vec<TickNode>,
    start: usize,
    end: usize,
) -> Option<usize> {
    if start == end {
        return None;
    }
    let mid = start + (end - start) / 2;
    let left = build_ticks(notes, nodes, start, mid);
    let right = build_ticks(notes, nodes, mid + 1, end);
    let mut max_end = notes[mid].end.ticks();
    for child in [left, right].into_iter().flatten() {
        max_end = max_end.max(nodes[child].end);
    }
    let index = nodes.len();
    nodes.push(TickNode {
        note: mid,
        end: max_end,
        left,
        right,
    });
    Some(index)
}
pub(crate) fn audio_unit(
    clip: PreparedClip,
    track_index: Option<usize>,
    rate: u32,
) -> Result<ClipUnit, String> {
    if clip.id == 0
        || clip.track_id == 0
        || clip.start_frame != 0
        || clip.length_frames == 0
        || clip.length_frames > u64::from(rate) * MAX_PROJECT_SECONDS
        || clip
            .source_offset
            .checked_add(clip.length_frames)
            .is_none_or(|end| end > clip.samples.frames() as u64)
        || clip.fade_in_frames > clip.length_frames
        || clip.fade_out_frames > clip.length_frames
        || !clip.gain.is_finite()
        || !(0.0..=16.0).contains(&clip.gain)
        || !clip.pan.is_finite()
        || !(-1.0..=1.0).contains(&clip.pan)
        || clip
            .samples
            .resident()
            .iter()
            .flatten()
            .any(|sample| !sample.is_finite() || sample.abs() > 16.)
        || (track_index.is_some() && (clip.pan != 0. || clip.muted))
    {
        return Err("Invalid launcher audio source, instance properties or decoded range".into());
    }
    let channel_gain = pan_coefficients(clip.pan).map(|value| value * clip.gain);
    Ok(ClipUnit {
        curves: None,
        end: clip.length_frames as i64,
        clip,
        channel_gain,
        track_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepared_source_layout_fits_control_side_admission_reserves() {
        let note_bytes = std::mem::size_of::<PreparedBeatNote>()
            + 2 * std::mem::size_of::<TickEvent>()
            + std::mem::size_of::<TickNode>();
        let source_bytes =
            std::mem::size_of::<PreparedLauncherSource>() + std::mem::size_of::<LauncherUnit>();
        println!(
            "LAUNCHER_LAYOUT note_owned_bytes={note_bytes} transient_source_bytes={source_bytes} beat_note={} tick_event={} tick_node={} prepared_source={} source_unit={}",
            std::mem::size_of::<PreparedBeatNote>(),
            std::mem::size_of::<TickEvent>(),
            std::mem::size_of::<TickNode>(),
            std::mem::size_of::<PreparedLauncherSource>(),
            std::mem::size_of::<LauncherUnit>()
        );
        // 384 covers note vectors, calendar/tree and temporary sorting slack.
        // Source DTO + prepared unit coexist during control-side construction.
        assert!(note_bytes <= 384);
        assert!(source_bytes <= 384);
    }
}
