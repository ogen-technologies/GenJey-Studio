//! Control-only pass selection. Recovery accepts a project-local recording
//! name, never an arbitrary external path, and runs on a separate reader.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use studio_realtime_contracts::{
    CaptureLoop, MidiCaptureOptions, MidiCapturedControl, TransportPosition,
};
use studio_recording::midi::MidiPass;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Options {
    target: String,
    #[serde(default)]
    count_in: u8,
    punch_start: Option<f64>,
    punch_end: Option<f64>,
}

pub(super) struct Review {
    spec: MidiRecordingSpec,
    generation: u64,
    revision: u64,
    passes: Vec<MidiPass>,
    projection: Vec<serde_json::Value>,
}
pub(super) struct Recovery {
    generation: u64,
    revision: u64,
    rx: Receiver<Result<MidiRecordingReceipt, String>>,
}
fn recording_dir(root: &std::path::Path, raw: &str) -> Result<PathBuf, String> {
    let path = std::path::Path::new(raw);
    let path = if path.file_name().and_then(|f| f.to_str()) == Some("midi.journal") {
        path.parent().ok_or("Chemin de journal incomplet")?
    } else {
        path
    };
    let name = path
        .file_name()
        .and_then(|f| f.to_str())
        .filter(|f| {
            f.starts_with("midi-")
                && f.len() <= 128
                && f.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        .ok_or("Indiquer le nom midi-… du dossier de prise")?;
    let expected = root.join("recordings").join(name);
    if path != expected
        && path != std::path::Path::new(name)
        && path != PathBuf::from("recordings").join(name)
    {
        return Err("Choisir un journal MIDI du projet courant".into());
    }
    Ok(expected)
}
impl Session {
    pub(super) fn midi_options(
        &self,
        id: MidiCaptureId,
        raw: &str,
    ) -> Result<(MidiRecordingSpec, bool), String> {
        if raw.len() > 4096 || self.midi_recording.review.is_some() {
            return Err("Valider ou écarter la prise MIDI précédente".into());
        }
        let review = raw.trim_start().starts_with('{') || self.looping;
        let parsed: Options = if raw.trim_start().starts_with('{') {
            serde_json::from_str(raw)
                .map_err(|e| format!("Réglages de prise MIDI invalides ({e})"))?
        } else {
            Options {
                target: raw.to_owned(),
                count_in: 0,
                punch_start: None,
                punch_end: None,
            }
        };
        if parsed.count_in > 0 && self.playing {
            return Err("Arrêter la lecture avant un décompte MIDI".into());
        }
        let spec = self.live_recording_spec(id, &parsed.target)?;
        let frame = |pos: f64| -> Result<TransportPosition, String> {
            Ok(TransportPosition(beat(pos)?.to_frames(
                spec.route().sample_rate,
                spec.clock().tempo_milli_bpm(),
            )))
        };
        let punch = match (parsed.punch_start, parsed.punch_end) {
            (Some(start), Some(end)) => Some(CaptureLoop {
                start: frame(start)?,
                end: frame(end)?,
            }),
            (None, None) => None,
            _ => return Err("Renseigner les deux bornes du punch MIDI".into()),
        };
        let loop_range = if self.looping {
            let (start, end) = self
                .audio
                .loop_range
                .ok_or("Attendre la confirmation des bornes de boucle")?;
            Some(CaptureLoop {
                start: TransportPosition(start),
                end: TransportPosition(end),
            })
        } else {
            None
        };
        let spec = spec.with_options(MidiCaptureOptions {
            loop_range,
            punch,
            count_in: parsed.count_in,
            channel: self.midi_input_channel().unwrap_or(0),
        })?;
        Ok((spec, review))
    }
    pub(in crate::session) fn record_cc(&mut self, channel: u8, controller: u8, value: u8) {
        if let Some(active) = &self.midi_recording.active
            && !active.control.ended()
            && active.control.requested_stop().is_none()
            && let Err(error) = active.control.send_cc(MidiCapturedControl {
                channel,
                controller,
                value,
            })
        {
            self.midi_recording.detail = error.into();
        }
    }
    pub(super) fn show_midi_review(
        &mut self,
        receipt: MidiRecordingReceipt,
    ) -> Result<String, String> {
        let spec = receipt.spec;
        let d = &self.controller.snapshot().document;
        let target = spec.route().target;
        if d.tempo_milli_bpm() != spec.clock().tempo_milli_bpm()
            || d.time_signature() != spec.clock().time_signature()
            || d.track(TrackId::new(target.track))
                .and_then(|t| t.device())
                .is_none_or(|id| id.get() != target.device)
        {
            return Err(
                "Retrouver la piste, l’instrument, le tempo et la métrique de cette prise".into(),
            );
        }
        let passes = receipt.passes();
        if passes.is_empty() {
            return Err("Aucun événement dans la zone enregistrée, journal MIDI conservé".into());
        }
        let beat = |at: TransportPosition| {
            BeatTime::from_frames(
                at.0,
                spec.route().sample_rate,
                spec.clock().tempo_milli_bpm(),
            )
            .ticks() as f64
                / TICKS_PER_BEAT as f64
        };
        let projection=passes.iter().enumerate().map(|(index,p)|serde_json::json!({"index":index,"number":p.number,"notes":p.notes.len(),"controllers":p.controllers.len(),"start":beat(p.start),"end":beat(p.end),"partial":p.partial})).collect();
        let detail = format!(
            "{} passe(s) à vérifier • {} • valider une passe ou conserver le journal",
            passes.len(),
            if receipt.incomplete {
                "journal interrompu"
            } else {
                "prise terminée"
            }
        );
        self.midi_recording.last_journal = receipt.journal.display().to_string();
        self.midi_recording.review = Some(Review {
            generation: self.generation,
            revision: self.document_revision(),
            spec,
            passes,
            projection,
        });
        Ok(detail)
    }
    pub(super) fn poll_midi_recovery(&mut self) {
        if self
            .midi_recording
            .review
            .as_ref()
            .is_some_and(|r| r.generation != self.generation || self.closing)
        {
            self.midi_recording.review = None;
        }
        let Some(work) = self.midi_recording.recovery.as_ref() else {
            return;
        };
        let result = match work.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Lecture du journal MIDI interrompue".into()),
            Ok(r) => r,
        };
        let current = work.generation == self.generation
            && work.revision == self.document_revision()
            && !self.closing
            && !self.opening;
        self.midi_recording.recovery = None;
        self.midi_recording.detail = if current {
            result
                .and_then(|r| self.show_midi_review(r))
                .unwrap_or_else(|e| e)
        } else {
            "Contexte modifié, reprise du journal MIDI annulée".into()
        };
        self.status = self.midi_recording.detail.clone();
    }
    pub(super) fn midi_passes(&self) -> &[serde_json::Value] {
        self.midi_recording
            .review
            .as_ref()
            .map_or(&[], |r| r.projection.as_slice())
    }
    pub(in crate::session) fn review_midi_recording(
        &mut self,
        command: &str,
        target: &str,
    ) -> Result<(), String> {
        if self.capture_busy() || self.closing || self.opening {
            return Err("Finaliser les prises avant cette commande MIDI".into());
        }
        match command {
            "midi.record_recover" => {
                if self.midi_recording.review.is_some() {
                    return Err("Écarter la prise précédente avant la récupération".into());
                }
                let path = recording_dir(&self.dir, target.trim())?;
                let (tx, rx) = mpsc::sync_channel(1);
                std::thread::Builder::new()
                    .name("studio-midi-recover".into())
                    .spawn(move || {
                        let _ = tx.send(studio_recording::recover_midi(&path));
                    })
                    .map_err(|e| e.to_string())?;
                self.midi_recording.recovery = Some(Recovery {
                    generation: self.generation,
                    revision: self.document_revision(),
                    rx,
                });
                self.midi_recording.detail = "Lecture du préfixe MIDI valide…".into();
            }
            "midi.record_discard" => {
                self.midi_recording.review = None;
                self.midi_recording.detail = "Prise MIDI écartée, journal conservé".into();
            }
            "midi.record_apply" => {
                let review = self
                    .midi_recording
                    .review
                    .as_ref()
                    .ok_or("Aucune passe MIDI en attente")?;
                if review.generation != self.generation
                    || review.revision != self.document_revision()
                {
                    return Err(
                        "Le projet a changé, récupérer le journal pour vérifier les passes".into(),
                    );
                }
                let index = target
                    .parse::<usize>()
                    .map_err(|_| "Numéro de passe invalide")?;
                let pass = review.passes.get(index).ok_or("Passe absente")?;
                let (edit, _) = pass_command(review.spec, pass)?;
                self.recording_memory_admission(&edit, review.spec.route().sample_rate)?;
                let track = review.spec.route().target.track;
                let detail = format!(
                    "Passe MIDI {} importée • {} notes et {} contrôleurs",
                    pass.number,
                    pass.notes.len(),
                    pass.controllers.len()
                );
                let admission = self.reserve()?;
                self.controller.execute(edit).map_err(|e| e.to_string())?;
                self.selected_track = track.to_string();
                self.selected = self
                    .controller
                    .snapshot()
                    .document
                    .clips()
                    .last()
                    .map(|c| c.id().get().to_string())
                    .unwrap_or_default();
                self.midi_recording.review = None;
                self.midi_recording.detail = detail;
                self.queue_update(admission)?;
            }
            _ => return Err("Commande de prise MIDI inconnue".into()),
        }
        self.status = self.midi_recording.detail.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn midi_recovery_rejects_foreign_paths_even_when_the_take_exists() {
        let root = std::path::Path::new("/local/project");
        let expected = root.join("recordings/midi-23-90-1");
        for raw in [
            "midi-23-90-1",
            "recordings/midi-23-90-1",
            "/local/project/recordings/midi-23-90-1/midi.journal",
        ] {
            assert_eq!(recording_dir(root, raw).unwrap(), expected);
        }
        for raw in [
            "",
            "../midi-23-90-1",
            "/foreign/project/recordings/midi-23-90-1/midi.journal",
            "../../midi.journal",
            "audio-23-90-1",
        ] {
            assert!(recording_dir(root, raw).is_err());
        }
    }
}
