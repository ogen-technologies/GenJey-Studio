//! Canonical musical events and the first internal instrument program.
use crate::{DeviceId, DomainError, DrumPad, MAX_DRUM_PADS, NoteId, PatternId, SamplerProgram};
use serde::{Deserialize, Serialize};
use studio_realtime_contracts::BeatTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SynthWaveform {
    Sine,
    Saw,
    Square,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SynthParameters {
    pub waveform: SynthWaveform,
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    pub release_ms: f32,
    pub cutoff_hz: f32,
    pub gain: f32,
}
impl Default for SynthParameters {
    fn default() -> Self {
        Self {
            waveform: SynthWaveform::Saw,
            attack_ms: 5.0,
            decay_ms: 150.0,
            sustain: 0.65,
            release_ms: 120.0,
            cutoff_hz: 1800.0,
            gain: 0.2,
        }
    }
}
impl SynthParameters {
    pub(crate) fn validate(&self) -> Result<(), DomainError> {
        if ![
            self.attack_ms,
            self.decay_ms,
            self.sustain,
            self.release_ms,
            self.cutoff_hz,
            self.gain,
        ]
        .iter()
        .all(|v| v.is_finite())
            || !(0.5..=5000.0).contains(&self.attack_ms)
            || !(0.5..=5000.0).contains(&self.decay_ms)
            || !(0.0..=1.0).contains(&self.sustain)
            || !(0.5..=10000.0).contains(&self.release_ms)
            || !(20.0..=20000.0).contains(&self.cutoff_hz)
            || !(0.0..=1.0).contains(&self.gain)
        {
            return Err(DomainError(
                "Paramètres du synthétiseur hors limites ou non finis".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "state", deny_unknown_fields)]
pub enum DeviceKind {
    Effect {
        program: studio_realtime_contracts::EffectProgram,
        bypassed: bool,
    },
    SubtractiveSynth(SynthParameters),
    Sampler(SamplerProgram),
    DrumRack(Vec<DrumPad>),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceInstance {
    pub(crate) id: DeviceId,
    pub(crate) kind: DeviceKind,
}
impl DeviceInstance {
    pub fn id(&self) -> DeviceId {
        self.id
    }
    pub fn kind(&self) -> &DeviceKind {
        &self.kind
    }
    pub(crate) fn validate(&self) -> Result<(), DomainError> {
        match &self.kind {
            DeviceKind::Effect { program, .. } => {
                program.validate().map_err(|e| DomainError(e.into()))
            }
            DeviceKind::SubtractiveSynth(p) => p.validate(),
            DeviceKind::Sampler(program) => {
                program.params.validate()?;
                if program.asset.get() == 0 {
                    return Err(DomainError("Identité média du sampler absente".into()));
                }
                Ok(())
            }
            DeviceKind::DrumRack(pads) => {
                if pads.is_empty() || pads.len() > MAX_DRUM_PADS {
                    return Err(DomainError("Le drum rack exige 1 à 16 pads".into()));
                }
                let mut mapped = [false; 128];
                for pad in pads {
                    if pad.id.get() == 0 || pad.note > 127 || pad.name.len() > 64 {
                        return Err(DomainError("Pad hors limites".into()));
                    }
                    if mapped[usize::from(pad.note)] {
                        return Err(DomainError("Mapping de note du drum rack dupliqué".into()));
                    }
                    mapped[usize::from(pad.note)] = true;
                    pad.program.params.validate()?;
                    if pad.program.asset.get() == 0 {
                        return Err(DomainError("Identité média du pad absente".into()));
                    }
                }
                Ok(())
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub(crate) id: NoteId,
    pub(crate) key: u8,
    pub(crate) velocity: u8,
    pub(crate) start: BeatTime,
    pub(crate) length: BeatTime,
}
impl Note {
    pub fn id(&self) -> NoteId {
        self.id
    }
    pub fn key(&self) -> u8 {
        self.key
    }
    pub fn velocity(&self) -> u8 {
        self.velocity
    }
    pub fn start(&self) -> BeatTime {
        self.start
    }
    pub fn length(&self) -> BeatTime {
        self.length
    }
    pub(crate) fn validate_values(
        key: u8,
        velocity: u8,
        start: BeatTime,
        length: BeatTime,
        pattern_length: BeatTime,
    ) -> Result<(), DomainError> {
        if key > 127
            || !(1..=127).contains(&velocity)
            || start.ticks() < 0
            || length.ticks() <= 0
            || start
                .ticks()
                .checked_add(length.ticks())
                .is_none_or(|end| end > pattern_length.ticks())
        {
            return Err(DomainError(
                "Note hors du pattern, hauteur/vélocité/durée invalide".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotePattern {
    pub(crate) channel: u8,
    pub(crate) controllers: Vec<ControllerEvent>,
    pub(crate) id: PatternId,
    pub(crate) name: String,
    pub(crate) length: BeatTime,
    pub(crate) notes: Vec<Note>,
}
impl NotePattern {
    /// Default MIDI channel of the notes, numbered 0..15.
    pub fn channel(&self) -> u8 {
        self.channel
    }
    /// Ordered by position. Ties keep their original sequence.
    pub fn controllers(&self) -> &[ControllerEvent] {
        &self.controllers
    }
    pub fn id(&self) -> PatternId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn length(&self) -> BeatTime {
        self.length
    }
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }
}

pub const MAX_PATTERN_CONTROLLERS: usize = 4096;
pub const MAX_PROJECT_CONTROLLERS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerEvent {
    pub(crate) id: crate::ControllerId,
    pub(crate) input: crate::ControllerInput,
}
impl ControllerEvent {
    pub fn id(&self) -> crate::ControllerId {
        self.id
    }
    pub fn input(&self) -> crate::ControllerInput {
        self.input
    }
    pub fn position(&self) -> BeatTime {
        self.input.position
    }
    pub fn channel(&self) -> u8 {
        self.input.channel
    }
    pub fn controller(&self) -> u8 {
        self.input.controller
    }
    pub fn value(&self) -> u8 {
        self.input.value
    }
}
