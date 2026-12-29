//! Project meter edits and audio-confirmed listening controls. No second clock
//! or musical model is stored in the GUI.
use super::*;
use studio_realtime_contracts::MetronomeControl;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    session: String,
}

fn integer(value: f64, max: u16) -> Result<u16, String> {
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 || value > f64::from(max) {
        return Err("Valeur entière hors limites".into());
    }
    Ok(value as u16)
}

impl Session {
    pub(super) fn clock_projection(&self) -> serde_json::Value {
        let (numerator, denominator) = self.controller.snapshot().document.time_signature();
        serde_json::json!({"numerator":numerator,"denominator":denominator,
            "enabled":self.audio.metronome.enabled(),"levelMilli":self.audio.metronome.level_milli(),
            "pending":self.audio_transport_pending(),"canListen":self.audio_ready && !self.audio_transport_pending(),
            "canToggle":!self.audio_transport_pending() && if self.audio.metronome.enabled() { self.audio.started } else { self.audio_ready },
            "canEditMeter":!self.capture_busy() && !self.opening && !self.closing})
    }
    pub(super) fn dispatch_clock(
        &mut self,
        command: &str,
        target: &str,
        value: f64,
        second: f64,
    ) -> Result<bool, String> {
        if !matches!(
            command,
            "transport.meter" | "transport.metronome" | "transport.metronome_level"
        ) {
            return Ok(false);
        }
        if target.len() > 128 {
            return Err("Portée d'horloge hors limites".into());
        }
        let scope: Scope = serde_json::from_str(target).map_err(|_| "Portée d'horloge invalide")?;
        if scope.session != self.generation.to_string() {
            return Err("Ancien projet : réouvrir le panneau d'horloge".into());
        }
        if command == "transport.meter" {
            if self.capture_busy() {
                return Err("Finaliser la prise avant de modifier la métrique".into());
            }
            let numerator = integer(value, 32)? as u8;
            let denominator = integer(second, 32)? as u8;
            let admission = self.reserve()?;
            self.controller
                .execute(EditCommand::SetTimeSignature {
                    numerator,
                    denominator,
                })
                .map_err(|e| e.to_string())?;
            self.queue_update(admission)?;
        } else {
            let old = self.audio.metronome;
            let (enabled, level) = if command == "transport.metronome" {
                (!old.enabled(), old.level_milli())
            } else {
                (old.enabled(), integer(value, 1000)?)
            };
            let control = MetronomeControl::new(enabled, level)
                .map_err(|_| "Niveau hors limites".to_string())?;
            self.metronome_audio(control)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_scope_and_numbers_preserve_document_and_listening_state() {
        let mut s = Session::new("fixture".into(), ProjectWorker::new());
        let before = serde_json::to_vec(s.controller.snapshot()).unwrap();
        let target = format!("{{\"session\":\"{}\"}}", s.generation);
        for (scope, n, d) in [
            ("{\"session\":\"old\"}", 7.0, 8.0),
            (&target, f64::NAN, 4.0),
            (&target, 4.5, 4.0),
            (&target, 7.0, 3.0),
        ] {
            assert!(s.dispatch("transport.meter", scope, n, d).is_err());
            assert_eq!(serde_json::to_vec(s.controller.snapshot()).unwrap(), before);
        }
        assert!(
            s.dispatch("transport.metronome_level", &target, 1001.0, 0.0)
                .is_err()
        );
        assert!(
            s.dispatch("transport.metronome", &target, 0.0, 0.0)
                .is_err()
        );
        assert_eq!(s.audio.metronome, MetronomeControl::default());
        assert_eq!(serde_json::to_vec(s.controller.snapshot()).unwrap(), before);
    }
}
