//! GUI-controller boundary. Numeric forms and piano gestures use the same commands.
use super::*;
use studio_domain::NoteId;

fn midi(value: f64, minimum: u8) -> Result<u8, String> {
    if !value.is_finite() || value.fract() != 0.0 || value < f64::from(minimum) || value > 127.0 {
        return Err(format!(
            "Valeur MIDI entière attendue entre {minimum} et 127"
        ));
    }
    Ok(value as u8)
}
impl Session {
    pub fn note_command(
        &mut self,
        command: &str,
        clip: &str,
        note: &str,
        values: [f64; 4],
    ) -> Result<(), String> {
        let [key, velocity, start, length] = values;
        if self.midi_recording_busy() {
            return Err("Finaliser la prise MIDI avant d'éditer les notes".into());
        }
        if self.opening || self.closing {
            return Err("Ouverture/fermeture en cours".into());
        }
        if let Some(e) = &self.creation_error {
            return Err(e.clone());
        }
        let clip = ClipId::new(clip.parse().map_err(|_| "Identité clip invalide")?);
        let edit = match command {
            "note.add" => EditCommand::AddNote {
                clip,
                key: midi(key, 0)?,
                velocity: midi(velocity, 1)?,
                start: beat(start)?,
                length: beat(length)?,
            },
            "note.set" => EditCommand::SetNote {
                clip,
                note: NoteId::new(note.parse().map_err(|_| "Identité note invalide")?),
                key: midi(key, 0)?,
                velocity: midi(velocity, 1)?,
                start: beat(start)?,
                length: beat(length)?,
            },
            "note.remove" => EditCommand::RemoveNote {
                clip,
                note: NoteId::new(note.parse().map_err(|_| "Identité note invalide")?),
            },
            _ => return Err("Commande de note inconnue".into()),
        };
        let admission = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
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
            Err("controlled I/O failure".into())
        }
    }
    fn instrument() -> Session {
        let mut session = Session::new(
            "notes-fixture".into(),
            ProjectWorker::with_services(FailedIo),
        );
        session.dispatch("instrument.create", "", 0.0, 0.0).unwrap();
        session
    }
    #[test]
    fn invalid_note_forms_preserve_project_history_and_exact_notes() {
        let mut session = instrument();
        let clip = session.selected.clone();
        session
            .note_command("note.add", &clip, "", [60.0, 90.0, 0.125, 0.375])
            .unwrap();
        let snapshot = session.controller.snapshot().clone();
        for values in [
            [60.5, 90.0, 0.0, 0.25],
            [60.0, 0.0, 0.0, 0.25],
            [128.0, 90.0, 0.0, 0.25],
            [60.0, 90.0, f64::NAN, 0.25],
            [60.0, 90.0, 7.9, 0.25],
            [60.0, 90.0, 0.0, 0.0],
        ] {
            assert!(session.note_command("note.add", &clip, "", values).is_err());
            assert_eq!(session.controller.snapshot(), &snapshot);
        }
        assert!(
            session
                .note_command("note.set", &clip, "99999", [60.0, 90.0, 0.0, 0.25])
                .is_err()
        );
        assert_eq!(session.controller.snapshot(), &snapshot);
        session.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
        assert!(
            session.controller.snapshot().document.patterns()[0]
                .notes()
                .is_empty()
        );
        assert!(session.document_revision() > snapshot.revision.0);
    }
    #[test]
    fn saturated_note_submission_is_rejected_before_music_mutation() {
        let mut session = instrument();
        let clip = session.selected.clone();
        let credits: Vec<_> = (0..7).map(|_| session.reserve().unwrap()).collect();
        let snapshot = session.controller.snapshot().clone();
        assert!(
            session
                .note_command("note.add", &clip, "", [60.0, 90.0, 0.0, 0.25])
                .is_err()
        );
        assert_eq!(session.controller.snapshot(), &snapshot);
        drop(credits);
        session
            .note_command("note.add", &clip, "", [60.0, 90.0, 0.0, 0.25])
            .unwrap();
    }
}
