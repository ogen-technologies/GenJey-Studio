//! MIDI controllers are pattern-local edits. A gesture names its selected
//! instance and originating revision. Linked instances share the same edit.
use super::*;
use studio_domain::{ControllerId, ControllerInput};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    clip: String,
    id: Option<String>,
    position: Option<f64>,
    channel: Option<u8>,
    controller: Option<u8>,
    value: Option<u8>,
}
impl Session {
    pub(super) fn dispatch_controllers(
        &mut self,
        command: &str,
        target: &str,
    ) -> Result<bool, String> {
        if !matches!(command, "controller.set" | "controller.remove") {
            return Ok(false);
        }
        if target.len() > 1024 {
            return Err("Commande de contrôleur trop volumineuse".into());
        }
        let request: Request =
            serde_json::from_str(target).map_err(|_| "Paramètres MIDI invalides")?;
        if self.opening || self.closing || self.midi_recording_busy() {
            return Err(
                "Terminer la prise MIDI ou le changement de projet avant cette édition".into(),
            );
        }
        if request.session != self.generation.to_string()
            || request.revision != self.document_revision().to_string()
            || request.clip != self.selected
        {
            return Err("Sélection ou révision modifiée, recommencez le geste MIDI".into());
        }
        let clip = ClipId::new(request.clip.parse().map_err(|_| "Clip MIDI absent")?);
        let id = request
            .id
            .map(|v| {
                v.parse()
                    .map(ControllerId::new)
                    .map_err(|_| "Identité de contrôleur invalide")
            })
            .transpose()?;
        let edit = if command == "controller.remove" {
            if request.position.is_some()
                || request.channel.is_some()
                || request.controller.is_some()
                || request.value.is_some()
            {
                return Err("La suppression attend uniquement le contrôleur sélectionné".into());
            }
            EditCommand::RemoveController {
                clip,
                id: id.ok_or("Sélectionner un contrôleur")?,
            }
        } else {
            let channel = request
                .channel
                .filter(|v| (1..=16).contains(v))
                .ok_or("Canal attendu de 1 à 16")?;
            let event = ControllerInput {
                position: beat(request.position.ok_or("Position MIDI requise")?)?,
                channel: channel - 1,
                controller: request.controller.ok_or("Numéro CC requis")?,
                value: request.value.ok_or("Valeur CC requise")?,
            };
            EditCommand::SetController { clip, id, event }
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
    use serde_json::{Value, json};
    use studio_project_worker::{JobContext, WorkerServices};
    struct NoIo;
    impl WorkerServices for NoIo {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("test".into())
        }
    }
    fn session() -> Session {
        let mut s = Session::new("cc-fixture".into(), ProjectWorker::with_services(NoIo));
        s.dispatch("instrument.create", "", 0., 0.).unwrap();
        s
    }
    fn request(s: &Session) -> Value {
        json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"clip":s.selected})
    }
    fn cc(s: &Session, channel: u8, value: u8) -> Value {
        let mut r = request(s);
        r["channel"] = json!(channel);
        r["controller"] = json!(64);
        r["position"] = json!(0.125);
        r["value"] = json!(value);
        r
    }
    #[test]
    fn sustain_change_and_deletion_use_stable_id_and_one_undo() {
        let mut s = session();
        let create = cc(&s, 16, 127);
        s.dispatch("controller.set", &create.to_string(), 0., 0.)
            .unwrap();
        let id = s.controller.snapshot().document.patterns()[0].controllers()[0].id();
        let mut update = cc(&s, 16, 0);
        update["id"] = json!(id.get().to_string());
        update["position"] = json!(8.);
        s.dispatch("controller.set", &update.to_string(), 0., 0.)
            .unwrap();
        let event = &s.controller.snapshot().document.patterns()[0].controllers()[0];
        assert_eq!(
            (event.id(), event.channel(), event.value(), event.position()),
            (id, 15, 0, beat(8.).unwrap())
        );
        let mut remove = request(&s);
        remove["id"] = json!(id.get().to_string());
        s.dispatch("controller.remove", &remove.to_string(), 0., 0.)
            .unwrap();
        assert!(
            s.controller.snapshot().document.patterns()[0]
                .controllers()
                .is_empty()
        );
        s.dispatch("edit.undo", "", 0., 0.).unwrap();
        assert_eq!(
            s.controller.snapshot().document.patterns()[0].controllers()[0].id(),
            id
        );
        assert!(
            s.dispatch("controller.set", &create.to_string(), 0., 0.)
                .is_err()
        );
    }
    #[test]
    fn controller_scope_shape_and_ranges_checked_before_mutation() {
        let mut s = session();
        let before = s.controller.snapshot().clone();
        for (k, v) in [
            ("session", json!("0")),
            ("revision", json!("0")),
            ("clip", json!("0")),
            ("id", json!("74")),
            ("position", json!(-1)),
            ("position", json!(8.01)),
            ("position", Value::Null),
            ("channel", json!(0)),
            ("channel", json!(17)),
            ("controller", json!(128)),
            ("value", json!(128)),
            ("value", json!(1.125)),
            ("extra", json!(true)),
        ] {
            let mut r = cc(&s, 1, 80);
            r[k] = v;
            assert!(
                s.dispatch("controller.set", &r.to_string(), 0., 0.)
                    .is_err(),
                "{r}"
            );
            assert_eq!(s.controller.snapshot(), &before);
        }
        let credits: Vec<_> = (0..7).map(|_| s.reserve().unwrap()).collect();
        let r = cc(&s, 1, 80);
        assert!(
            s.dispatch("controller.set", &r.to_string(), 0., 0.)
                .is_err()
        );
        assert_eq!(s.controller.snapshot(), &before);
        drop(credits);
        s.dispatch("controller.set", &r.to_string(), 0., 0.)
            .unwrap();
    }
}
