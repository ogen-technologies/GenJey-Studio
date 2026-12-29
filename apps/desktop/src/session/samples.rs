//! Sample imports and parameter forms feed the one canonical Rust controller.
use super::*;
use studio_domain::{DeviceId, DrumPadImport, PadId, SampleParameters};
impl Session {
    pub fn import_samples(&mut self, rack: bool, sources: Vec<PathBuf>) -> Result<(), String> {
        if self.midi_recording_busy() {
            return Err("Finaliser la prise MIDI avant d'importer un instrument".into());
        }
        if self.opening || self.closing {
            return Err("Ouverture/fermeture en cours".into());
        }
        if let Some(error) = &self.creation_error {
            return Err(error.clone());
        }
        if sources.is_empty()
            || sources.len() > 16
            || (!rack && sources.len() != 1)
            || sources.iter().any(|p| p.as_os_str().len() > 4096)
        {
            return Err(
                "Choisir un fichier WAV, MP3 ou FLAC pour le sampler, un à seize pour la batterie"
                    .into(),
            );
        }
        let admission = self.reserve()?;
        self.queue(
            admission,
            self.tag(),
            Task::ImportSamples {
                dir: self.dir.clone(),
                sources,
            },
            Intent::ImportSamples { rack },
        )?;
        self.status = "Import de copies audio immuables en cours…".into();
        Ok(())
    }
    pub fn edit_sample(
        &mut self,
        device: &str,
        pad: &str,
        params: SampleParameters,
    ) -> Result<(), String> {
        if self.midi_recording_busy() {
            return Err("Finaliser la prise MIDI avant de modifier le sampler".into());
        }
        if self.opening || self.closing {
            return Err("Ouverture/fermeture en cours".into());
        }
        if let Some(error) = &self.creation_error {
            return Err(error.clone());
        }
        let device = DeviceId::new(device.parse().map_err(|_| "Identité device invalide")?);
        let edit = if pad.is_empty() {
            EditCommand::SetSamplerParameters { device, params }
        } else {
            EditCommand::SetDrumPadParameters {
                device,
                pad: PadId::new(pad.parse().map_err(|_| "Identité pad invalide")?),
                params,
            }
        };
        let admission = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        self.queue_update(admission)
    }
    pub(super) fn accept_samples(
        &mut self,
        rack: bool,
        samples: Vec<studio_project_worker::ImportedSample>,
    ) -> bool {
        if samples.is_empty() || samples.len() > 16 || (!rack && samples.len() != 1) {
            self.status = "Résultat import samples invalide".into();
            return false;
        }
        let admission = match self.reserve() {
            Ok(a) => a,
            Err(e) => {
                self.status = e;
                return false;
            }
        };
        let waveforms: Vec<_> = samples
            .iter()
            .map(|s| (s.asset.hash().to_string(), s.waveform.clone()))
            .collect();
        let command = if rack {
            EditCommand::CreateDrumRackClip {
                pads: samples
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| DrumPadImport {
                        note: 36 + i as u8,
                        name: s.name,
                        asset: s.asset,
                        params: SampleParameters {
                            root_key: 36 + i as u8,
                            ..SampleParameters::default()
                        },
                    })
                    .collect(),
                name: "Batterie".into(),
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
            }
        } else {
            let sample = samples
                .into_iter()
                .next()
                .expect("bounded nonempty batch checked");
            EditCommand::CreateSamplerClip {
                asset: sample.asset,
                name: sample.name,
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
                params: SampleParameters::default(),
            }
        };
        if let Err(e) = self.controller.execute(command) {
            self.status = e.to_string();
            return false;
        }
        self.waveforms.extend(waveforms);
        self.advance_media_generation();
        self.selected = self
            .controller
            .snapshot()
            .document
            .clips()
            .last()
            .map(|c| c.id().get().to_string())
            .unwrap_or_default();
        if let Err(e) = self.queue_update(admission) {
            self.status = e;
        }
        true
    }
}
