//! Revision-scoped numerical envelope edits; no parallel UI musical model.
use super::*;
use serde::Deserialize;
mod gestures;
mod mix;
#[cfg(test)]
mod preview_tests;
pub(super) use gestures::Gestures;
use gestures::Mode;
use studio_domain::{
    AutomationInterpolation, AutomationPointId, AutomationPointInput, ParameterAddress,
    TrackControlParameter,
};
use studio_domain::{DeviceId, DeviceKind, EffectControlParameter};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Point {
    id: Option<String>,
    position: f64,
    value: f32,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
enum Parameter {
    Fader(TrackControlParameter),
    Effect(EffectControlParameter),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    track: String,
    parameter: Parameter,
    clip: Option<String>,
    device: Option<String>,
    pass: Option<String>,
    mode: Option<Mode>,
    value: Option<f32>,
    enabled: Option<bool>,
    interpolation: Option<AutomationInterpolation>,
    points: Option<Vec<Point>>,
}
impl Request {
    fn address(&self, document: &ProjectDocument) -> Result<ParameterAddress, String> {
        self.parameter.address(
            document,
            &self.track,
            self.device.as_deref(),
            self.clip.as_deref(),
        )
    }
}
impl Parameter {
    fn address(
        self,
        document: &ProjectDocument,
        track: &str,
        device: Option<&str>,
        clip: Option<&str>,
    ) -> Result<ParameterAddress, String> {
        let track = TrackId::new(track.parse().map_err(|_| "Identité piste invalide")?);
        let owner = document.track(track).ok_or("Piste absente")?;
        match (clip, device, self) {
            (None, None, Parameter::Fader(parameter)) => {
                Ok(ParameterAddress::TrackControl { track, parameter })
            }
            (Some(id), None, Parameter::Fader(parameter)) => {
                let clip = ClipId::new(id.parse().map_err(|_| "Identité clip invalide")?);
                if document.clip_context(clip).map(|p| p.track()) != Some(track)
                    || document
                        .clip(clip)
                        .and_then(|c| c.source_length())
                        .is_none()
                {
                    return Err("Clip audio absent de cette piste".into());
                }
                Ok(ParameterAddress::ClipControl {
                    track,
                    clip,
                    parameter,
                })
            }
            (None, Some(id), Parameter::Effect(parameter)) => {
                let device = DeviceId::new(id.parse().map_err(|_| "Identité insert invalide")?);
                if !owner.effects().contains(&device)
                    || !matches!(document.device(device).map(|d|d.kind()),Some(DeviceKind::Effect{program,..}) if program.automation_parameter()==parameter)
                {
                    return Err("Cet insert ne possède pas ce paramètre sur la piste".into());
                }
                Ok(ParameterAddress::EffectControl {
                    track,
                    device,
                    parameter,
                })
            }
            _ => Err("Cible d’automation ambiguë".into()),
        }
    }
}

impl Session {
    pub(super) fn dispatch_automation(
        &mut self,
        command: &str,
        target: &str,
    ) -> Result<bool, String> {
        if !matches!(
            command,
            "effect.preview"
                | "automation.set"
                | "automation.remove"
                | "automation.arm"
                | "automation.gesture"
                | "automation.end"
                | "automation.cancel"
                | "automation.learn"
                | "automation.unlearn"
        ) {
            return Ok(false);
        }
        let persistent = matches!(command, "automation.set" | "automation.remove");
        let budget = if persistent { 512 * 1024 } else { 1024 };
        if target.len() > budget {
            return Err("Courbe trop volumineuse".into());
        }
        let request: Request = serde_json::from_str(target)
            .map_err(|e| format!("Commande automation invalide : {e}"))?;
        if request.session != self.generation.to_string()
            || request.revision != self.document_revision().to_string()
        {
            if command == "effect.preview" {
                return Err("Le projet a changé. Reprenez le réglage de l’effet.".into());
            }
            return Err("Brouillon périmé ; recharger la courbe avant d’appliquer".into());
        }
        let address = request.address(&self.controller.snapshot().document)?;
        if !persistent {
            self.gesture_command(command, address, &request)?;
            return Ok(true);
        }
        if request.pass.is_some()
            || request.mode.is_some()
            || request.value.is_some()
            || self.gestures.active()
        {
            return Err("Terminez d’abord la passe d’automation".into());
        }
        let edit = if command == "automation.remove" {
            if request.enabled.is_some()
                || request.interpolation.is_some()
                || request.points.is_some()
            {
                return Err("La suppression n’accepte pas de points ni de mode".into());
            }
            EditCommand::RemoveAutomation { address }
        } else {
            let points = request.points.ok_or("Points requis")?;
            if points.len() > studio_domain::MAX_AUTOMATION_POINTS_PER_LANE {
                return Err("Courbe limitée à 4 096 points".into());
            }
            EditCommand::SetAutomation {
                address,
                enabled: request.enabled.ok_or("État Read requis")?,
                interpolation: request.interpolation.ok_or("Interpolation requise")?,
                points: points
                    .into_iter()
                    .map(|p| {
                        Ok(AutomationPointInput {
                            id: p
                                .id
                                .map(|id| {
                                    id.parse()
                                        .map(AutomationPointId::new)
                                        .map_err(|_| "Identité point invalide")
                                })
                                .transpose()?,
                            position: beat(p.position)?,
                            value: p.value,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            }
        };
        let admission = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        self.queue_update(admission)?;
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use studio_project_worker::{JobContext, WorkerServices};
    struct NoIo;
    impl WorkerServices for NoIo {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("fixture".into())
        }
    }
    #[test]
    fn draft_scope_point_identity_unknown_fields_and_invalid_data_never_retarget() {
        let mut s = Session::new("automation-test".into(), ProjectWorker::with_services(NoIo));
        s.controller
            .execute(EditCommand::CreateAudioTrack {
                name: "Sample".into(),
            })
            .unwrap();
        let track = s.controller.snapshot().document.tracks()[0].id();
        let mut p = serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"track":track.get().to_string(),"parameter":"Gain","enabled":true,"interpolation":"Linear","points":[{"id":null,"position":0.0,"value":0.5}]});
        s.dispatch("automation.set", &p.to_string(), 0.0, 0.0)
            .unwrap();
        let before = s.controller.snapshot().clone();
        assert!(
            s.dispatch("automation.set", &p.to_string(), 0.0, 0.0)
                .is_err()
        );
        p["revision"] = serde_json::json!(s.document_revision().to_string());
        p["unexpected"] = serde_json::json!(1);
        assert!(
            s.dispatch("automation.set", &p.to_string(), 0.0, 0.0)
                .is_err()
        );
        p.as_object_mut().unwrap().remove("unexpected");
        p["points"][0]["id"] = serde_json::json!("999");
        assert!(
            s.dispatch("automation.set", &p.to_string(), 0.0, 0.0)
                .is_err()
        );
        assert_eq!(s.controller.snapshot(), &before);
        assert!(
            s.dispatch("automation.remove", &p.to_string(), 0.0, 0.0)
                .is_err()
        );
    }
}
