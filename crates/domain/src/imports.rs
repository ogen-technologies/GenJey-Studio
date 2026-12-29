//! Control-thread import payloads. IDs are allocated by the canonical document.
use serde::{Deserialize, Serialize};
use studio_realtime_contracts::{BeatTime, SourceFrame};

/// A validated recording receipt is still checked by the document before import.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedTakeInput {
    pub name: String,
    pub source_offset: SourceFrame,
    pub source_length: SourceFrame,
    pub destination_start: SourceFrame,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteInput {
    pub key: u8,
    pub velocity: u8,
    pub start: BeatTime,
    pub length: BeatTime,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotePatternInput {
    pub channel: u8,
    pub controllers: Vec<ControllerInput>,
    pub name: String,
    pub length: BeatTime,
    pub notes: Vec<NoteInput>,
}

/// A pattern-local MIDI 1.0 control change. Channel is zero-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerInput {
    pub position: BeatTime,
    pub channel: u8,
    pub controller: u8,
    pub value: u8,
}
impl ControllerInput {
    /// A release on the last tick belongs to the ending pattern.
    pub fn valid_for(self, length: BeatTime) -> bool {
        self.channel < 16
            && self.controller < 128
            && self.value < 128
            && self.position >= BeatTime::ZERO
            && self.position <= length
    }
}

impl From<&crate::NotePattern> for NotePatternInput {
    fn from(pattern: &crate::NotePattern) -> Self {
        Self {
            channel: pattern.channel(),
            name: pattern.name().to_owned(),
            length: pattern.length(),
            notes: pattern
                .notes()
                .iter()
                .map(|n| NoteInput {
                    key: n.key(),
                    velocity: n.velocity(),
                    start: n.start(),
                    length: n.length(),
                })
                .collect(),
            controllers: pattern.controllers().iter().map(|c| c.input()).collect(),
        }
    }
}
