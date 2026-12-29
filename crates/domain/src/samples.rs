//! Durable programs reference immutable project media; DSP banks are not domain state.
use crate::{AssetId, DomainError, MediaAsset, PadId};
use serde::{Deserialize, Serialize};

pub const MAX_DRUM_PADS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SampleParameters {
    pub root_key: u8,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub gain: f32,
    pub pan: f32,
    pub looping: bool,
}
impl Default for SampleParameters {
    fn default() -> Self {
        Self {
            root_key: 60,
            attack_ms: 1.0,
            release_ms: 30.0,
            gain: 1.0,
            pan: 0.0,
            looping: false,
        }
    }
}
impl SampleParameters {
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.root_key > 127
            || ![self.attack_ms, self.release_ms, self.gain, self.pan]
                .iter()
                .all(|v| v.is_finite())
            || !(0.5..=5000.0).contains(&self.attack_ms)
            || !(0.5..=10000.0).contains(&self.release_ms)
            || !(0.0..=1.0).contains(&self.gain)
            || !(-1.0..=1.0).contains(&self.pan)
        {
            return Err(DomainError(
                "Paramètres du sample hors limites ou non finis".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SamplerProgram {
    pub(crate) asset: AssetId,
    pub(crate) params: SampleParameters,
}
impl SamplerProgram {
    pub fn new(asset: AssetId, params: SampleParameters) -> Result<Self, DomainError> {
        params.validate()?;
        if asset.get() == 0 {
            return Err(DomainError("Identité média absente".into()));
        }
        Ok(Self { asset, params })
    }
    pub fn asset(&self) -> AssetId {
        self.asset
    }
    pub fn params(&self) -> SampleParameters {
        self.params
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrumPad {
    pub(crate) id: PadId,
    pub(crate) note: u8,
    pub(crate) name: String,
    pub(crate) program: SamplerProgram,
}
impl DrumPad {
    pub fn new(
        id: PadId,
        note: u8,
        name: String,
        program: SamplerProgram,
    ) -> Result<Self, DomainError> {
        if id.get() == 0 || note > 127 || name.len() > 64 {
            return Err(DomainError("Pad hors limites".into()));
        }
        program.params.validate()?;
        Ok(Self {
            id,
            note,
            name,
            program,
        })
    }
    pub fn id(&self) -> PadId {
        self.id
    }
    pub fn note(&self) -> u8 {
        self.note
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn program(&self) -> &SamplerProgram {
        &self.program
    }
}
/// An import command allocates project AssetId/PadId atomically, never trusts
/// an external asset's temporary identity or modifies its original file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrumPadImport {
    pub note: u8,
    pub name: String,
    pub asset: MediaAsset,
    pub params: SampleParameters,
}
