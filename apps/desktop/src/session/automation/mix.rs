//! A mix gesture edits one base value. No automation point, worker task or
//! document revision is produced until an explicit, current commit.
use super::*;
use studio_realtime_contracts::{EQ_BANDS, EffectProgram, EqBand};

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct EqPoint {
    pub slot: usize,
    pub band: EqBand,
}

impl EqPoint {
    pub(super) fn matches(self, program: EffectProgram) -> bool {
        match program {
            EffectProgram::MultiEq { bands } => bands.get(self.slot) == Some(&Some(self.band)),
            EffectProgram::ParametricEq {
                frequency_hz,
                gain_db,
                q,
            } => {
                self.slot == 0
                    && self.band
                        == EqBand {
                            shape: studio_realtime_contracts::EqShape::Bell,
                            frequency_hz,
                            gain_db,
                            q,
                            enabled: true,
                        }
            }
            _ => false,
        }
    }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Begin,
    Update,
    Cancel,
    Commit,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Motion {
    session: String,
    revision: String,
    track: String,
    #[serde(default, deserialize_with = "present")]
    device: Option<String>,
    parameter: Parameter,
    token: String,
    phase: Phase,
    #[serde(default, deserialize_with = "present")]
    value: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    eq: Option<EqPoint>,
}

// Omitted fields are allowed. A supplied identity or value must be typed.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

impl Session {
    pub(in crate::session) fn dispatch_mix(&mut self, target: &str) -> Result<(), String> {
        if target.len() > 1024 {
            return Err("Geste de mixage trop volumineux".into());
        }
        let m: Motion =
            serde_json::from_str(target).map_err(|e| format!("Geste de mixage invalide ({e})"))?;
        if m.session != self.generation.to_string()
            || m.revision != self.document_revision().to_string()
        {
            return Err("Le projet a changé. Reprenez le réglage.".into());
        }
        if m.token.trim().is_empty() {
            return Err("Identifiant de geste requis".into());
        }
        let address = m.parameter.address(
            &self.controller.snapshot().document,
            &m.track,
            m.device.as_deref(),
            None,
        )?;
        let owns = self.gestures.preview_matches(address, Some(&m.token));
        if m.phase == Phase::Cancel {
            if m.value.is_some() || m.eq.is_some() {
                return Err("L’annulation du geste ne prend pas de valeur".into());
            }
            // A delayed Escape or focus loss must never touch a new gesture.
            if owns {
                self.gestures.cancel_preview();
            }
            return Ok(());
        }
        if (m.phase == Phase::Begin && self.gestures.preview_token() == Some(m.token.as_str()))
            || (m.phase != Phase::Begin && !owns)
        {
            return Err("Geste de mixage absent, remplacé ou déjà commencé".into());
        }
        let commit = m.phase == Phase::Commit;
        let result = (|| {
            let (lo, hi) = address.range();
            let value = m
                .value
                .filter(|v| (f64::from(lo)..=f64::from(hi)).contains(v))
                .ok_or("Valeur de mixage absente ou hors plage")? as f32;
            if let Some(point) = m.eq {
                // A scalar commit cannot capture the rest of the curve. The graph
                // submits effect.set for the whole insert after the last motion.
                if commit
                    || !matches!(
                        m.parameter,
                        Parameter::Effect(EffectControlParameter::EqGainDb)
                    )
                    || point.slot >= EQ_BANDS
                    || !point.band.enabled
                    || point.band.gain_db != value
                {
                    return Err("Geste d’égalisation invalide".into());
                }
                let mut bands = [None; EQ_BANDS];
                bands[point.slot] = Some(point.band);
                EffectProgram::MultiEq { bands }.validate()?;
            }
            self.preview_motion(address, Some(m.token), value, m.eq)?;
            if commit {
                self.commit_mix(address, value)?;
            }
            Ok(())
        })();
        if result.is_err() && commit {
            self.gestures.cancel_preview();
        }
        result
    }

    fn commit_mix(&mut self, address: ParameterAddress, value: f32) -> Result<(), String> {
        let document = &self.controller.snapshot().document;
        let (base, edit) = match address {
            ParameterAddress::TrackControl { track, parameter } => {
                let t = document.track(track).ok_or("Piste absente")?;
                let (base, gain, pan) = match parameter {
                    TrackControlParameter::Gain => (t.gain(), value, t.pan()),
                    TrackControlParameter::Pan => (t.pan(), t.gain(), value),
                };
                (
                    base,
                    EditCommand::SetTrackMix {
                        track,
                        gain,
                        pan,
                        muted: t.muted(),
                    },
                )
            }
            ParameterAddress::EffectControl { device, .. } => {
                let DeviceKind::Effect {
                    program,
                    bypassed: false,
                } = document.device(device).ok_or("Insert absent")?.kind()
                else {
                    return Err("Insert indisponible".into());
                };
                let base = program.automation_value();
                let mut program = *program;
                let field = match &mut program {
                    EffectProgram::LowPass { cutoff_hz } => cutoff_hz,
                    EffectProgram::ParametricEq { gain_db, .. } => gain_db,
                    EffectProgram::MultiEq { bands } => {
                        &mut bands[0]
                            .as_mut()
                            .ok_or("Ajoutez la bande 1 pour automatiser son gain")?
                            .gain_db
                    }
                    EffectProgram::Compressor { threshold_db, .. } => threshold_db,
                    EffectProgram::Reverb2(p) => &mut p.mix,
                    EffectProgram::Drive { mix, .. }
                    | EffectProgram::Delay { mix, .. }
                    | EffectProgram::Reverb { mix, .. }
                    | EffectProgram::Chorus { mix, .. }
                    | EffectProgram::Phaser { mix, .. }
                    | EffectProgram::PingPong { mix, .. }
                    | EffectProgram::Space { mix, .. } => mix,
                };
                *field = value;
                (
                    base,
                    EditCommand::SetEffect {
                        device,
                        program,
                        bypassed: false,
                    },
                )
            }
            ParameterAddress::ClipControl { .. } => return Err("Cible de mixage invalide".into()),
        };
        if base == value {
            self.gestures.cancel_preview();
            return Ok(());
        }
        let admission = self.reserve()?;
        self.gestures.send_final_motion()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        self.gestures.hold_preview(self.tag(), Some(base));
        if let Err(message) = self.queue_update(admission) {
            self.gestures.release_commit();
            return Err(message);
        }
        Ok(())
    }
}
