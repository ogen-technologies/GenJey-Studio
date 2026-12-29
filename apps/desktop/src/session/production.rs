//! Frozen output jobs. A worker owns I/O, cancellation and durable publication.
use super::*;
use serde::Deserialize;
use studio_graph_compiler::{RenderOptions, RenderTail, RenderWindow};
use studio_media::{Dither, WavEncoding};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportRequest {
    session: String,
    revision: String,
    output: String,
    #[serde(default)]
    stems: bool,
    #[serde(default)]
    peak_ceiling: bool,
    sample_rate: u32,
    encoding: String,
    dither: bool,
    start: Option<f64>,
    end: Option<f64>,
    tail_seconds: Option<f64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableRequest {
    session: String,
    revision: String,
    destination: String,
}
impl Session {
    fn output_scope(&self, session: &str, revision: &str) -> Result<(), String> {
        if self.export_active {
            return Err("Une sortie est déjà active ; attendre ou annuler".into());
        }
        if session != self.generation.to_string()
            || revision != self.document_revision().to_string()
        {
            return Err(
                "Options périmées ; rouvrir le dialogue pour figer la bonne révision".into(),
            );
        }
        Ok(())
    }
    pub(super) fn dispatch_production(
        &mut self,
        command: &str,
        target: &str,
    ) -> Result<bool, String> {
        if !matches!(
            command,
            "project.exportConfigured" | "project.previewMix" | "project.portableCopy"
        ) {
            return Ok(false);
        }
        if target.len() > 16384 {
            return Err("Options de sortie trop volumineuses".into());
        }
        let task = if command != "project.portableCopy" {
            let p: ExportRequest =
                serde_json::from_str(target).map_err(|e| format!("Options export : {e}"))?;
            self.output_scope(&p.session, &p.revision)?;
            let encoding = match p.encoding.as_str() {
                "Pcm16" => WavEncoding::Pcm16,
                "Pcm24" => WavEncoding::Pcm24,
                "Float32" => WavEncoding::Float32,
                _ => return Err("Choisir PCM16/24 ou float32".into()),
            };
            let frame = |v: f64| -> Result<u64, String> {
                beat(v)?
                    .to_frames(
                        p.sample_rate,
                        self.controller.snapshot().document.tempo_milli_bpm(),
                    )
                    .try_into()
                    .map_err(|_| "Position hors limites".into())
            };
            let window = match (p.start, p.end) {
                (None, None) => None,
                (Some(start), Some(end)) => Some(RenderWindow {
                    start_frame: frame(start)?,
                    end_frame: frame(end)?,
                }),
                _ => return Err("Début et fin requis ensemble".into()),
            };
            let tail = match p.tail_seconds {
                None => RenderTail::Natural,
                Some(v)
                    if v.is_finite()
                        && (0.0..=f64::from(studio_realtime_contracts::MAX_RELEASE_SECONDS))
                            .contains(&v) =>
                {
                    RenderTail::FixedFrames((v * f64::from(p.sample_rate)).round() as u64)
                }
                _ => return Err("La résonance doit durer entre 0 et 60 secondes".into()),
            };
            let options = RenderOptions {
                sample_rate: p.sample_rate,
                encoding,
                dither: if p.dither {
                    Dither::Tpdf {
                        seed: 0x53545544494f0026,
                    }
                } else {
                    Dither::None
                },
                window,
                tail,
            };
            options.validate()?;
            if command == "project.previewMix" {
                if p.stems {
                    return Err("La préécoute est réservée au mix stéréo".into());
                }
                if self.playing || self.capture_busy() || self.audio_transport_pending() {
                    return Err("Mettez la lecture ou la prise en pause avant la préécoute".into());
                }
                if std::env::var_os("STUDIO_NO_AUDIO").is_some() {
                    return Err(
                        "Préécoute désactivée en mode sans audio. L’export reste disponible."
                            .into(),
                    );
                }
                let cursor = frame(self.position.max(0.))?;
                let mix_rate = self.output_rate();
                let snapshot = self.controller.snapshot().clone();
                let dir = self.dir.clone();
                self.transition_job("mixPreview", move |cancel| {
                    let buffer = studio_graph_compiler::render_excerpt(
                        &snapshot, &dir, mix_rate, &options, cursor, cancel,
                    )?;
                    if !cancel.load(std::sync::atomic::Ordering::Acquire) {
                        transition::play_loop(&buffer, options.sample_rate, cancel)?;
                    }
                    Ok(serde_json::json!({}))
                })?;
                self.status = "Préécoute du mix avant plafond, quantification et dither".into();
                return Ok(true);
            }
            if p.output.is_empty() {
                return Err("Destination WAV requise".into());
            }
            if p.stems && encoding != WavEncoding::Float32 {
                return Err("Pistes séparées en float32 uniquement".into());
            }
            if p.stems && p.peak_ceiling {
                return Err("Le plafond de crête est réservé au mix stéréo".into());
            }
            Task::RenderConfigured {
                mix_rate: self.output_rate(),
                stems: p.stems,
                peak_ceiling: p.peak_ceiling,
                dir: self.dir.clone(),
                snapshot: self.controller.snapshot().clone(),
                output: PathBuf::from(p.output),
                options,
            }
        } else {
            let p: PortableRequest =
                serde_json::from_str(target).map_err(|e| format!("Options copie : {e}"))?;
            self.output_scope(&p.session, &p.revision)?;
            if p.destination.is_empty() {
                return Err("Nouveau dossier autonome requis".into());
            }
            Task::PreparePortableCopy {
                dir: self.dir.clone(),
                snapshot: self.controller.snapshot().clone(),
                destination: PathBuf::from(p.destination),
            }
        };
        self.stop_mix_preview();
        let portable = matches!(task, Task::PreparePortableCopy { .. });
        let separate = matches!(task, Task::RenderConfigured { stems: true, .. });
        let admission = self.reserve()?;
        let handle = self.queue(
            admission,
            self.tag(),
            task,
            if portable {
                Intent::PortableCopy
            } else {
                Intent::Export
            },
        )?;
        self.export_job = Some(handle);
        self.export_active = true;
        self.export_progress = 0.0;
        self.status = if portable {
            "Copie autonome en cours de vérification"
        } else if separate {
            "Préparation des pistes séparées et contrôle de l’espace libre"
        } else {
            "Export figé ; préparation du moteur indépendant"
        }
        .into();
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
            Err("controlled unavailable directory".into())
        }
    }
    #[test]
    fn failed_open_publishes_fresh_scope_and_retains_original_document_and_edits() {
        let mut s = Session::new("original".into(), ProjectWorker::with_services(NoIo));
        let before = s.controller.snapshot().clone();
        let old = s.generation;
        s.request_open("missing".into(), false).unwrap();
        let loading = s.generation;
        let id = *s.jobs.keys().next().unwrap();
        assert!(
            s.handle_result(JobResult {
                id,
                tag: s.tag(),
                output: Err("directory missing".into())
            }),
            "bridge must republish changed scope"
        );
        assert!(!s.opening);
        assert!(s.generation > loading && loading > old);
        assert_eq!(s.controller.snapshot(), &before);
        let p: serde_json::Value = serde_json::from_str(&s.projection()).unwrap();
        assert_eq!(p["session"], s.generation.to_string());
        let old_payload = serde_json::json!({"session":loading.to_string(),"revision":"0","destination":"unwanted"});
        assert!(
            s.dispatch_production("project.portableCopy", &old_payload.to_string())
                .is_err()
        );
        s.dispatch(
            "track.create_audio",
            &serde_json::json!({"session":s.generation.to_string(),"name":"After failure"})
                .to_string(),
            0.0,
            0.0,
        )
        .unwrap();
        assert_eq!(s.controller.snapshot().document.tracks().len(), 1);
    }
    #[test]
    fn draft_captured_while_opening_cannot_target_adopted_document_with_same_revision() {
        let mut s = Session::new("old".into(), ProjectWorker::with_services(NoIo));
        s.request_open("new".into(), false).unwrap();
        let loading = s.generation;
        let id = *s.jobs.keys().next().unwrap();
        let snapshot = ProjectController::new(ProjectDocument::new("New project same revision"))
            .unwrap()
            .snapshot()
            .clone();
        s.closing = true; // Do not probe hardware in this controller contract test.
        assert!(s.handle_result(JobResult {
            id,
            tag: s.tag(),
            output: Ok(JobOutput::Opened {
                recovery: Some(Box::new(studio_application::RecoveryReceipt {
                    snapshot,
                    sequence: 0,
                    recovered: false,
                    incomplete_tail: false
                })),
                waveforms: Waveforms::new()
            })
        }));
        assert!(s.generation > loading);
        assert_eq!(s.document_revision(), 0);
        let p = serde_json::json!({"session":loading.to_string(),"revision":"0","destination":"unwanted"});
        assert!(
            s.dispatch_production("project.portableCopy", &p.to_string())
                .is_err()
        );
    }
}
