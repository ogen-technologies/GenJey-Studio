//! Device scope is explicit: a program belongs to the track, never one clip.
use super::*;
use studio_domain::{DeviceId, SynthParameters};
impl Session {
    pub fn edit_synth(&mut self, device: &str, params: SynthParameters) -> Result<(), String> {
        if self.midi_recording_busy() {
            return Err("Finaliser la prise MIDI avant de modifier l'instrument".into());
        }
        if self.opening || self.closing {
            return Err("Ouverture/fermeture en cours".into());
        }
        if let Some(error) = &self.creation_error {
            return Err(error.clone());
        }
        let device = DeviceId::new(device.parse().map_err(|_| "Identité device invalide")?);
        let admission = self.reserve()?;
        self.controller
            .execute(EditCommand::SetSynthParameters { device, params })
            .map_err(|e| e.to_string())?;
        self.queue_update(admission)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_project_worker::{JobContext, WorkerServices};
    struct FailedIo;
    impl WorkerServices for FailedIo {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("controlled failure".into())
        }
    }
    #[test]
    fn program_admission_rejects_saturation_and_invalid_input_before_mutation() {
        let mut session = Session::new(
            "program-fixture".into(),
            ProjectWorker::with_services(FailedIo),
        );
        session.dispatch("instrument.create", "", 0.0, 0.0).unwrap();
        let device = session.controller.snapshot().document.tracks()[0]
            .device()
            .unwrap()
            .get()
            .to_string();
        let before = session.controller.snapshot().clone();
        let credits: Vec<_> = (0..7).map(|_| session.reserve().unwrap()).collect();
        assert!(
            session
                .edit_synth(&device, SynthParameters::default())
                .is_err()
        );
        assert_eq!(session.controller.snapshot(), &before);
        drop(credits);
        for (id, params) in [
            ("invalid", SynthParameters::default()),
            ("0", SynthParameters::default()),
            (
                &*device,
                SynthParameters {
                    gain: f32::NAN,
                    ..SynthParameters::default()
                },
            ),
        ] {
            assert!(session.edit_synth(id, params).is_err());
            assert_eq!(session.controller.snapshot(), &before);
        }
        let params = SynthParameters {
            cutoff_hz: 1200.25,
            ..SynthParameters::default()
        };
        session.edit_synth(&device, params).unwrap();
        assert_eq!(session.document_revision(), before.revision.0 + 1);
        let projection: serde_json::Value =
            serde_json::from_str(&session.selected_projection()).unwrap();
        assert_eq!(projection["device"], device);
        assert_eq!(projection["synth"]["cutoff_hz"], 1200.25);
        assert_eq!(
            session.controller.snapshot().document.patterns(),
            before.document.patterns()
        );
        assert!(session.controller.undo());
        assert_eq!(session.controller.snapshot().document, before.document);
        let before_close = session.controller.snapshot().clone();
        session.closing = true;
        assert!(session.edit_synth(&device, params).is_err());
        assert_eq!(session.controller.snapshot(), &before_close);
    }
}
