//! Loop-aware recording of the admitted live batch. These timestamps describe
//! engine consumption, not the physical arrival time at an ALSA device.
use crate::{
    CaptureLoop, EngineFrame, LiveEvent, LiveNoteHandle, LiveRoute, MAX_BLOCK_FRAMES,
    MAX_LIVE_EVENTS_PER_BLOCK, MetronomeProgram, ProjectRevision, TransportPosition,
};
use serde::{Deserialize, Serialize};
pub const MAX_MIDI_CAPTURE_BLOCKS: usize = 64;
pub const MAX_MIDI_CAPTURE_NOTES: u32 = 4096;
pub const MAX_MIDI_CAPTURE_CC: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MidiCapturedControl {
    pub channel: u8,
    pub controller: u8,
    pub value: u8,
}
impl MidiCapturedControl {
    pub fn valid(self) -> bool {
        self.channel < 16 && self.controller < 128 && self.value < 128
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiCaptureOptions {
    pub loop_range: Option<CaptureLoop>,
    pub punch: Option<CaptureLoop>,
    pub count_in: u8,
    pub channel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiCaptureId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SpecFields")]
pub struct MidiRecordingSpec {
    id: MidiCaptureId,
    revision: ProjectRevision,
    route: LiveRoute,
    cut_serial: u64,
    clock: MetronomeProgram,
    options: MidiCaptureOptions,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecFields {
    id: MidiCaptureId,
    revision: ProjectRevision,
    route: LiveRoute,
    cut_serial: u64,
    clock: MetronomeProgram,
    #[serde(default)]
    options: MidiCaptureOptions,
}
impl TryFrom<SpecFields> for MidiRecordingSpec {
    type Error = &'static str;
    fn try_from(v: SpecFields) -> Result<Self, Self::Error> {
        Self::new(v.id, v.revision, v.route, v.cut_serial, v.clock)?.with_options(v.options)
    }
}
impl MidiRecordingSpec {
    pub fn new(
        id: MidiCaptureId,
        revision: ProjectRevision,
        route: LiveRoute,
        cut_serial: u64,
        clock: MetronomeProgram,
    ) -> Result<Self, &'static str> {
        if id.0 == 0
            || route.session == 0
            || route.stream == 0
            || route.epoch.0 == 0
            || route.target.track == 0
            || route.target.device == 0
            || !(8000..=192000).contains(&route.sample_rate)
            || cut_serial == 0
            || cut_serial >= (u64::MAX >> 4)
        {
            return Err("Identité, route ou fréquence de prise MIDI invalide");
        }
        Ok(Self {
            id,
            revision,
            route,
            cut_serial,
            clock,
            options: MidiCaptureOptions::default(),
        })
    }
    pub fn options(self) -> MidiCaptureOptions {
        self.options
    }
    pub fn with_options(mut self, options: MidiCaptureOptions) -> Result<Self, &'static str> {
        let max = i64::from(self.route.sample_rate) * 3600;
        if !matches!(options.count_in, 0 | 1 | 2 | 4)
            || options.channel >= 16
            || [options.loop_range, options.punch]
                .into_iter()
                .flatten()
                .any(|r| !r.valid_bounds() || r.end.0 > max)
            || matches!((options.loop_range, options.punch),(Some(r),Some(p)) if p.start<r.start || p.end>r.end)
        {
            return Err("Canal, décompte ou plage de prise MIDI hors limites");
        }
        self.options = options;
        Ok(self)
    }
    pub fn count_in_frames(self) -> u64 {
        let pulses = -i64::from(self.options.count_in) * i64::from(self.clock.time_signature().0);
        self.clock
            .pulse_frame(pulses, self.route.sample_rate)
            .map_or(0, |t| t.0.unsigned_abs())
    }
    /// Progress of a whole callback. Hold the count-in prefix and wrap the
    /// remainder arithmetically, even for a loop shorter than a block.
    pub fn next_transport(
        self,
        start: TransportPosition,
        elapsed: u64,
        frames: u32,
    ) -> TransportPosition {
        let held = self.count_in_frames().saturating_sub(elapsed);
        let mut end = start
            .0
            .saturating_add(u64::from(frames).saturating_sub(held) as i64);
        if let Some(r) = self.options.loop_range
            && end >= r.end.0
        {
            end = r.start.0 + (end - r.start.0) % (r.end.0 - r.start.0);
        }
        TransportPosition(end)
    }
    pub fn validate(self) -> Result<(), &'static str> {
        Self::new(
            self.id,
            self.revision,
            self.route,
            self.cut_serial,
            self.clock,
        )?
        .with_options(self.options)
        .map(|_| ())
    }
    pub fn id(self) -> MidiCaptureId {
        self.id
    }
    pub fn revision(self) -> ProjectRevision {
        self.revision
    }
    pub fn route(self) -> LiveRoute {
        self.route
    }
    pub fn cut_serial(self) -> u64 {
        self.cut_serial
    }
    pub fn clock(self) -> MetronomeProgram {
        self.clock
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiCaptureStart {
    pub engine_frame: EngineFrame,
    pub transport: TransportPosition,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiCaptureStamp {
    pub spec: MidiRecordingSpec,
    pub sequence: u64,
    pub engine_start: EngineFrame,
    pub transport_start: TransportPosition,
    pub frames: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiCaptureBlock {
    stamp: MidiCaptureStamp,
    events: [LiveEvent; MAX_LIVE_EVENTS_PER_BLOCK],
    count: u8,
    controls: [MidiCapturedControl; MAX_LIVE_EVENTS_PER_BLOCK],
    cc_count: u8,
}
impl MidiCaptureBlock {
    pub fn new(stamp: MidiCaptureStamp, input: &[LiveEvent]) -> Result<Self, &'static str> {
        stamp.spec.validate()?;
        if stamp.sequence == 0
            || stamp.frames == 0
            || stamp.frames as usize > MAX_BLOCK_FRAMES
            || stamp
                .engine_start
                .0
                .checked_add(u64::from(stamp.frames))
                .is_none()
            || stamp.transport_start.0 < 0
            || stamp.spec.options.loop_range.map_or_else(
                || {
                    stamp
                        .transport_start
                        .0
                        .checked_add(i64::from(stamp.frames))
                        .is_none_or(|end| end > i64::from(stamp.spec.route().sample_rate) * 3600)
                },
                |r| stamp.transport_start < r.start || stamp.transport_start >= r.end,
            )
            || input.len() > MAX_LIVE_EVENTS_PER_BLOCK
        {
            return Err("Bloc de prise MIDI hors limites");
        }
        let mut last_offset = 0;
        for event in input {
            let (id, key_velocity_valid) = match *event {
                LiveEvent::NoteOn {
                    id, key, velocity, ..
                } => (id, key <= 127 && (1..=127).contains(&velocity)),
                LiveEvent::NoteOff { id, .. } => (id, true),
            };
            if event.offset() >= stamp.frames
                || event.offset() < last_offset
                || id.stream != stamp.spec.route().stream
                || id.occurrence == 0
                || !key_velocity_valid
            {
                return Err("Événement MIDI invalide ou hors ordre");
            }
            last_offset = event.offset();
        }
        let mut events = [LiveEvent::NoteOff {
            offset: 0,
            id: LiveNoteHandle {
                stream: 0,
                occurrence: 0,
            },
        }; MAX_LIVE_EVENTS_PER_BLOCK];
        events[..input.len()].copy_from_slice(input);
        Ok(Self {
            stamp,
            events,
            count: input.len() as u8,
            controls: [MidiCapturedControl::default(); MAX_LIVE_EVENTS_PER_BLOCK],
            cc_count: 0,
        })
    }
    pub fn stamp(self) -> MidiCaptureStamp {
        self.stamp
    }
    pub fn with_controls(mut self, controls: &[MidiCapturedControl]) -> Result<Self, &'static str> {
        if controls.len() > MAX_LIVE_EVENTS_PER_BLOCK || controls.iter().any(|e| !e.valid()) {
            return Err("Contrôleur MIDI invalide");
        }
        self.controls[..controls.len()].copy_from_slice(controls);
        self.cc_count = controls.len() as u8;
        Ok(self)
    }
    pub fn controls(&self) -> &[MidiCapturedControl] {
        &self.controls[..usize::from(self.cc_count)]
    }
    pub fn events(&self) -> &[LiveEvent] {
        &self.events[..usize::from(self.count)]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum MidiCaptureEndReason {
    UserStop = 1,
    Cancelled = 2,
    Seek = 3,
    TransportStopped = 4,
    InvalidEpoch = 5,
    InputLost = 6,
    InvalidInput = 7,
    QueueFull = 8,
    WriterLost = 9,
    WriterIo = 10,
    BackendLost = 11,
    ControlBackpressure = 12,
    DurationLimit = 13,
    LoopChanged = 14,
    ProgramChanged = 15,
    NoteLimit = 16,
}
impl MidiCaptureEndReason {
    pub fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            1 => Self::UserStop,
            2 => Self::Cancelled,
            3 => Self::Seek,
            4 => Self::TransportStopped,
            5 => Self::InvalidEpoch,
            6 => Self::InputLost,
            7 => Self::InvalidInput,
            8 => Self::QueueFull,
            9 => Self::WriterLost,
            10 => Self::WriterIo,
            11 => Self::BackendLost,
            12 => Self::ControlBackpressure,
            13 => Self::DurationLimit,
            14 => Self::LoopChanged,
            15 => Self::ProgramChanged,
            16 => Self::NoteLimit,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiCaptureTerminal {
    pub spec: MidiRecordingSpec,
    pub last_sequence: u64,
    pub events_captured: u64,
    pub engine_end: EngineFrame,
    pub transport_end: TransportPosition,
    pub reason: MidiCaptureEndReason,
    pub first_missing: Option<EngineFrame>,
    pub lost_frames: Option<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiCaptureArmRejection {
    StaleTag,
    WrongRevision,
    Cancelled,
    InvalidSpec,
    Busy,
    Unavailable,
    NotesHeld,
    LoopUnsupported,
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineEpoch, LiveTarget};
    #[test]
    fn midi_spec_deserialization_cannot_bypass_identity_clock_and_unknown_fields() {
        let route = LiveRoute {
            session: 1,
            stream: 2,
            epoch: EngineEpoch(3),
            sample_rate: 48000,
            target: LiveTarget {
                track: 4,
                device: 5,
            },
        };
        let spec = MidiRecordingSpec::new(
            MidiCaptureId(6),
            ProjectRevision(7),
            route,
            1,
            MetronomeProgram::default(),
        )
        .unwrap();
        let original = serde_json::to_value(spec).unwrap();
        let mut legacy = original.clone();
        legacy.as_object_mut().unwrap().remove("options");
        assert_eq!(
            serde_json::from_value::<MidiRecordingSpec>(legacy).unwrap(),
            spec
        );
        for (key, value) in [("count_in", 3), ("channel", 16)] {
            let mut malformed = original.clone();
            malformed["options"][key] = serde_json::json!(value);
            assert!(serde_json::from_value::<MidiRecordingSpec>(malformed).is_err());
        }
        let range = |start, end| CaptureLoop {
            start: TransportPosition(start),
            end: TransportPosition(end),
        };
        assert!(
            spec.with_options(MidiCaptureOptions {
                loop_range: Some(range(100, 200)),
                punch: Some(range(150, 201)),
                ..Default::default()
            })
            .is_err()
        );
        for (key, value) in [
            ("id", serde_json::json!(0)),
            ("cut_serial", serde_json::json!(0)),
            ("unknown", serde_json::json!(true)),
        ] {
            let mut v = original.clone();
            v[key] = value;
            assert!(serde_json::from_value::<MidiRecordingSpec>(v).is_err());
        }
        let mut v = original.clone();
        v["clock"]["denominator"] = serde_json::json!(0);
        assert!(serde_json::from_value::<MidiRecordingSpec>(v).is_err());
        assert_eq!(
            serde_json::from_value::<MidiRecordingSpec>(original).unwrap(),
            spec
        );
    }
}
