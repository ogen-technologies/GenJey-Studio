//! GUI-side capture orchestration; native calls and disk operations remain on owners.
use super::*;
use serde::Deserialize;
use studio_audio_engine::{CaptureControl, capture_pair};
use studio_platform_linux::{AudioOutcome, AudioReply, AudioTag, InputSelection};
use studio_realtime_contracts::{
    CaptureChannels, CaptureEndReason, CaptureId, CaptureLoop, CaptureSpec, EngineFrame,
    InputMonitorRoute, TransportPosition,
};
use studio_recording::{Recording, RecordingIntent, RecordingOutcome, RecordingReceipt};
mod program;

#[derive(Clone)]
pub(super) struct Configuration {
    track: TrackId,
    selection: InputSelection,
    channels: CaptureChannels,
}

#[cfg(test)]
mod prepared_tests;
#[cfg(test)]
mod tests;

enum Request {
    Discover,
    Begin,
    Arm(CaptureId),
    Monitor(Option<Configuration>),
}
struct Active {
    intent: Option<RecordingIntent>,
    writer: Recording,
    control: CaptureControl,
    generation: u64,
    track: TrackId,
    tempo: u32,
    spool: PathBuf,
}
struct PendingTake {
    intent: Option<RecordingIntent>,
    receipt: RecordingReceipt,
    generation: u64,
    track: TrackId,
    tempo: u32,
}
#[derive(Default)]
pub(super) struct NativeCapture {
    ports: Vec<String>,
    requests: HashMap<u64, (AudioTag, Request)>,
    active: Option<Active>,
    pending: Option<PendingTake>,
    next_id: u64,
    pub(super) monitor: Option<Configuration>,
    detail: String,
    last_spool: String,
    last_status: studio_recording::RecordingStatus,
    last_terminal: Option<studio_realtime_contracts::CaptureTerminal>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputCommand {
    generation: String,
    track: String,
    left: String,
    right: Option<String>,
    channels: CaptureChannels,
    #[serde(default)]
    preparation: Option<program::PreparationInput>,
}

impl Session {
    fn recording_phase(&self) -> Option<studio_realtime_contracts::RecordingPhase> {
        self.audio
            .control
            .as_ref()
            .and_then(|c| c.cached_status())
            .filter(|c| {
                c.tag.generation == self.generation
                    && c.tag.epoch == self.epoch
                    && Some(c.tag.rate) == self.audio_rate
                    && c.observed_at.elapsed() <= studio_platform_linux::AUDIO_OPERATION_DEADLINE
            })
            .and_then(|c| c.status.recording_phase)
    }
    pub(super) fn recording_diagnostic(&mut self, detail: String) {
        self.capture.detail = detail.clone();
        self.status = detail;
    }
    pub(super) fn recording_memory_admission(
        &self,
        command: &EditCommand,
        rate: u32,
    ) -> Result<(), String> {
        let mut candidate = ProjectController::from_snapshot(self.controller.snapshot().clone())
            .map_err(|e| e.to_string())?;
        candidate
            .execute(command.clone())
            .map_err(|e| e.to_string())?;
        studio_graph_compiler::validate_capture_memory(&candidate.snapshot().document, rate)
    }
    pub(super) fn close_recording_inputs(&mut self) {
        self.stop_midi_recording(studio_realtime_contracts::MidiCaptureEndReason::BackendLost);
        self.stop_recording(CaptureEndReason::BackendLost);
        self.capture.requests.clear();
        self.capture.ports.clear();
        self.capture.monitor = None;
    }
    pub(super) fn capture_busy(&self) -> bool {
        self.midi_recording_busy()
            || self.capture.active.is_some()
            || self.capture.pending.is_some()
            || self
                .jobs
                .values()
                .any(|intent| matches!(intent, Intent::ImportRecording { .. }))
    }
    fn capture_configuration(&self, payload: &str) -> Result<Configuration, String> {
        if payload.len() > 8192 {
            return Err("Commande entrée audio trop grande".into());
        }
        let p: InputCommand =
            serde_json::from_str(payload).map_err(|e| format!("Entrée audio : {e}"))?;
        if p.generation != self.generation.to_string() {
            return Err("Configuration d'un autre projet".into());
        }
        let track = TrackId::new(p.track.parse().map_err(|_| "Piste audio invalide")?);
        if !self
            .controller
            .snapshot()
            .document
            .track(track)
            .is_some_and(|t| t.kind() == studio_domain::TrackKind::Audio)
        {
            return Err("Choisir une piste Audio existante".into());
        }
        for name in std::iter::once(&p.left).chain(p.right.iter()) {
            if name.is_empty()
                || name.len() > 256
                || name.contains('\0')
                || !self.capture.ports.contains(name)
            {
                return Err("Source absente du catalogue JACK ; actualiser les entrées".into());
            }
        }
        if p.channels == CaptureChannels::Stereo && p.right.is_none() {
            return Err("Une prise stéréo exige deux ports choisis".into());
        }
        Ok(Configuration {
            track,
            channels: p.channels,
            selection: InputSelection {
                left: p.left,
                right: p.right,
            },
        })
    }
    pub(super) fn discover_recording_inputs(&mut self) -> Result<(), String> {
        if !self.audio.started {
            return Err("Entrées indisponibles : activer JACK/PipeWire".into());
        }
        if !self.capture.requests.is_empty() {
            return Err("Une commande d'entrée audio attend sa réponse".into());
        }
        let tag = self.audio_tag();
        let id = self
            .audio
            .control
            .as_mut()
            .ok_or("Service audio absent")?
            .try_discover_inputs(tag)?;
        self.capture.requests.insert(id, (tag, Request::Discover));
        self.capture.detail = "Découverte des ports sur le propriétaire JACK…".into();
        self.poll_recording();
        Ok(())
    }
    pub(super) fn recording_destination(
        &self,
        path: PathBuf,
    ) -> Result<studio_recording::SpoolDestination, String> {
        let lease = self
            .worker
            .as_ref()
            .and_then(ProjectWorker::recording_lease)
            .ok_or("Enregistrement impossible. Ouvrez un projet en écriture.")?;
        Ok(studio_recording::SpoolDestination::in_project(
            path,
            move |root| lease.verify_directory(root).map_err(|e| e.to_string()),
        ))
    }
    pub(super) fn start_recording(&mut self, payload: &str) -> Result<(), String> {
        if self.capture_busy() || !self.capture.requests.is_empty() {
            return Err("Prise ou commande audio déjà en cours".into());
        }
        self.require_audio_revision()?;
        if self.audio_transport_pending() {
            return Err("Attendre l'application du transport avant de démarrer la prise".into());
        }
        let input: InputCommand =
            serde_json::from_str(payload).map_err(|e| format!("Programme de prise : {e}"))?;
        if !self.playing && input.preparation.is_none() {
            return Err("Démarrer la lecture ou choisir une prise préparée".into());
        }
        let config = self.capture_configuration(payload)?;
        self.capture.next_id = self
            .capture
            .next_id
            .checked_add(1)
            .ok_or("Identités de capture épuisées")?;
        let spec = CaptureSpec {
            loop_range: self.audio.loop_range.map(|(start, end)| CaptureLoop {
                start: TransportPosition(start),
                end: TransportPosition(end),
            }),
            id: CaptureId(self.capture.next_id),
            epoch: self.epoch,
            sample_rate: self.audio_rate.ok_or("Fréquence audio inconnue")?,
            track: config.track.get(),
            channels: config.channels,
        };
        let doc = &self.controller.snapshot().document;
        let (n, d) = doc.time_signature();
        let clock = studio_realtime_contracts::MetronomeProgram::new(doc.tempo_milli_bpm(), n, d)
            .map_err(|e| format!("Horloge : {e:?}"))?;
        let intent = input
            .preparation
            .map(|p| {
                program::prepare(
                    p,
                    spec,
                    ProjectRevision(self.document_revision()),
                    clock,
                    self.playing,
                )
            })
            .transpose()?;
        let (rt, reader, control) = capture_pair(spec, 32)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let spool = self.dir.join(format!(
            "recordings/take-{}-{nonce}-{}",
            std::process::id(),
            spec.id.0
        ));
        let destination = self.recording_destination(spool.clone())?;
        let writer = match intent {
            Some(i) => Recording::spawn_planned(destination, reader, i)?,
            None => Recording::spawn(destination, reader)?,
        };
        let tag = self.audio_tag();
        let result = match self.audio.control.as_mut() {
            Some(owner) => match intent {
                Some(i) => owner.try_arm_capture(tag, rt, config.selection, i.program()),
                None => owner.try_begin_capture(tag, rt, config.selection),
            },
            None => Err((rt, "Service audio absent".into())),
        };
        self.capture.active = Some(Active {
            intent,
            writer,
            control,
            generation: self.generation,
            track: config.track,
            tempo: self.controller.snapshot().document.tempo_milli_bpm(),
            spool,
        });
        self.capture.last_terminal = None;
        self.capture.last_status = studio_recording::RecordingStatus::default();
        self.busy = true;
        match result {
            Ok(id) => {
                self.capture.requests.insert(
                    id,
                    (
                        tag,
                        if intent.is_some() {
                            Request::Arm(spec.id)
                        } else {
                            Request::Begin
                        },
                    ),
                );
                self.capture.detail =
                    "Capture publiée ; attente des premières frames réellement capturées".into();
            }
            Err((mut endpoint, e)) => {
                endpoint.finish(
                    CaptureEndReason::Cancelled,
                    EngineFrame(0),
                    TransportPosition(0),
                    None,
                    None,
                );
                self.capture.detail = format!("Capture non admise : {e} ; finalisation du spool");
                return Err(e);
            }
        }
        self.poll_recording();
        Ok(())
    }
    pub(super) fn stop_recording(&mut self, reason: CaptureEndReason) {
        if let Some(active) = &self.capture.active {
            active.writer.request_stop(reason);
            self.capture.detail =
                "Arrêt demandé ; drainage et synchronisation de la prise en cours".into();
        }
    }
    pub(super) fn set_recording_monitor(&mut self, payload: &str) -> Result<(), String> {
        if self.capture_busy() || !self.capture.requests.is_empty() {
            return Err("Finaliser la prise/commande avant de changer le monitoring".into());
        }
        self.require_audio_revision()?;
        let config = self.capture_configuration(payload)?;
        let tag = self.audio_tag();
        let id = self
            .audio
            .control
            .as_mut()
            .ok_or("Service audio absent")?
            .try_set_input_monitor(
                tag,
                Some(InputMonitorRoute {
                    track: config.track.get(),
                    channels: config.channels,
                }),
                config.selection.clone(),
            )?;
        self.capture
            .requests
            .insert(id, (tag, Request::Monitor(Some(config))));
        self.capture.detail = "Monitoring demandé ; publication à confirmer".into();
        self.poll_recording();
        Ok(())
    }
    pub(super) fn disable_recording_monitor(&mut self) -> Result<(), String> {
        if !self.capture.requests.is_empty() {
            return Err("Attendre la réponse d'entrée avant de couper le monitoring".into());
        }
        let config = self
            .capture
            .monitor
            .as_ref()
            .ok_or("Aucun monitoring audio publié")?;
        let tag = self.audio_tag();
        let id = self
            .audio
            .control
            .as_mut()
            .ok_or("Service audio absent")?
            .try_set_input_monitor(tag, None, config.selection.clone())?;
        self.capture
            .requests
            .insert(id, (tag, Request::Monitor(None)));
        self.capture.detail = "Coupure du monitoring demandée".into();
        self.poll_recording();
        Ok(())
    }
    pub(super) fn recording_reply(&mut self, reply: &AudioReply) -> bool {
        let Some((tag, request)) = self.capture.requests.remove(&reply.id) else {
            return false;
        };
        if tag != reply.tag || tag.generation != self.generation || tag.epoch != self.epoch {
            self.stop_recording(CaptureEndReason::InvalidEpoch);
            return true;
        }
        if matches!(request, Request::Monitor(_))
            && (self.closing || !self.audio.started || tag != self.audio_tag())
        {
            self.capture.monitor = None;
            self.capture.detail =
                "Ancienne route de monitoring non confirmée ; coupure ou révision dépassée".into();
            return true;
        }
        match (&reply.outcome, request) {
            (AudioOutcome::Inputs(ports), Request::Discover) => {
                self.capture.ports = ports.iter().map(|p| p.name.clone()).collect();
                self.capture.detail = format!(
                    "{} ports audio JACK disponibles ; aucun connecté automatiquement",
                    ports.len()
                );
            }
            (AudioOutcome::RecordingArmed(id), Request::Arm(expected)) if *id == expected => {
                self.recording_playback_ack(reply.id);
                self.capture.detail="Armement appliqué au bloc audio ; décompte/pré-roll avant les premières frames de prise".into();
            }
            (AudioOutcome::RecordingQueued, Request::Begin) => {
                self.capture.detail =
                    "Capture admise ; compteur RT fait foi, pas cette admission".into();
            }
            (AudioOutcome::MonitorQueued, Request::Monitor(config)) => {
                self.capture.monitor = config;
                self.capture.detail = if self.capture.monitor.is_some() {
                    "Route de monitoring publiée ; adoption au bloc audio, aucune mesure physique"
                } else {
                    "Coupure de monitoring publiée ; adoption au prochain bloc audio"
                }
                .into();
            }
            (AudioOutcome::Failed(e), _) => {
                self.stop_recording(CaptureEndReason::Cancelled);
                self.capture.detail = format!("Entrée audio refusée : {e}");
                self.status = self.capture.detail.clone();
            }
            (AudioOutcome::Superseded, _) => {
                self.stop_recording(CaptureEndReason::InvalidEpoch);
                self.capture.detail =
                    "Commande d'entrée dépassée ; aucune activation confirmée".into();
            }
            _ => {
                self.capture.detail = "Réponse d'entrée audio inattendue".into();
            }
        }
        true
    }
    pub(super) fn poll_recording(&mut self) {
        if let Some(active) = &mut self.capture.active
            && let Some(result) = active.writer.try_outcome()
        {
            let active = self.capture.active.take().expect("active receipt owner");
            self.capture.last_status = active.writer.status();
            self.capture.last_spool = active.spool.display().to_string();
            match result {
                Ok(RecordingOutcome::Empty(receipt)) => {
                    self.capture.last_terminal = Some(receipt.terminal);
                    self.capture.detail = format!(
                        "Prise terminée sans audio ({:?}) ; intention et spool conservés, aucun clip créé",
                        receipt.terminal.reason
                    );
                }
                Ok(RecordingOutcome::Completed(receipt)) => {
                    self.capture.last_terminal = Some(receipt.terminal);
                    self.capture.detail = format!(
                        "Prise arrêtée ({:?}) : {} frames durables ; publication média en attente",
                        receipt.terminal.reason, receipt.durable_frames
                    );
                    self.capture.pending = Some(PendingTake {
                        intent: active.intent,
                        receipt,
                        generation: active.generation,
                        track: active.track,
                        tempo: active.tempo,
                    });
                }
                Err(e) => {
                    self.capture.detail = format!(
                        "Capture interrompue. {e} · Dossier prévu pour la prise : {}",
                        self.capture.last_spool
                    );
                    self.status = self.capture.detail.clone();
                }
            }
        }
        if let Some(pending) = &self.capture.pending {
            if pending.generation != self.generation
                || pending.tempo != self.controller.snapshot().document.tempo_milli_bpm()
                || !self
                    .controller
                    .snapshot()
                    .document
                    .track(pending.track)
                    .is_some_and(|t| t.kind() == studio_domain::TrackKind::Audio)
            {
                self.capture.detail = format!(
                    "Destination ou tempo de capture dépassé ; prise préservée : {}",
                    pending.receipt.wav.display()
                );
                self.capture.pending = None;
            } else if let Ok(admission) = self.reserve() {
                let pending = self.capture.pending.take().expect("pending receipt owner");
                let source = pending.receipt.wav;
                let loop_length =
                    pending.receipt.spec.loop_range.map(|r| {
                        studio_realtime_contracts::SourceFrame((r.end.0 - r.start.0) as u64)
                    });
                let punch = pending.intent.and_then(|i| i.punch());
                let start = BeatTime::from_frames(
                    pending
                        .receipt
                        .spec
                        .loop_range
                        .map(|r| r.start.0)
                        .unwrap_or(pending.receipt.first_transport)
                        + punch.map_or(0, |p| p.start().0 as i64),
                    pending.receipt.spec.sample_rate,
                    pending.tempo,
                );
                let result = self.queue(
                    admission,
                    self.tag(),
                    Task::PublishRecording {
                        dir: self.dir.clone(),
                        source: source.clone(),
                    },
                    Intent::ImportRecording {
                        start,
                        track: pending.track,
                        loop_length,
                        punch,
                        takes: pending
                            .receipt
                            .passes
                            .into_iter()
                            .map(|p| studio_domain::RecordedTakeInput {
                                name: format!("Passage {}", u16::from(p.pass) + 1),
                                source_offset: p.source_offset,
                                source_length: p.source_length,
                                destination_start: p.destination_start,
                            })
                            .collect(),
                        tempo: pending.tempo,
                        expected: studio_media::WavExpectation {
                            sample_rate: pending.receipt.spec.sample_rate,
                            channels: pending.receipt.spec.channels.count(),
                            frames: pending.receipt.frames,
                        },
                    },
                );
                self.capture.detail = match result {
                    Ok(_) => format!(
                        "Prise synchronisée ; copie média/placement en cours. Original : {}",
                        source.display()
                    ),
                    Err(e) => format!(
                        "Publication refusée : {e}. Original conservé : {}",
                        source.display()
                    ),
                };
                self.status = self.capture.detail.clone();
            }
        }
        let progress = self
            .capture
            .active
            .as_ref()
            .map(|a| a.writer.status())
            .unwrap_or(self.capture.last_status);
        if self.capture.monitor.as_ref().is_some_and(|m| {
            !self
                .controller
                .snapshot()
                .document
                .track(m.track)
                .is_some_and(|t| t.kind() == studio_domain::TrackKind::Audio)
        }) {
            self.capture.monitor = None;
            self.capture.detail =
                "Destination de monitoring retirée ; le moteur inhibe cette route".into();
        }
        let terminal=self.capture.last_terminal.map(|t|serde_json::json!({"reason":format!("{:?}",t.reason),
            "captureId":t.spec.id.0.to_string(),"epoch":t.spec.epoch.0.to_string(),
            "capturedFrames":t.frames_captured.0,"durableFrames":self.capture.last_status.durable,
            "firstMissingEngineFrame":t.first_missing.map(|f|f.0.to_string()),"lostFrames":t.lost_frames}));
        let targets: Vec<_> = self
            .controller
            .snapshot()
            .document
            .tracks()
            .iter()
            .filter(|t| t.kind() == studio_domain::TrackKind::Audio)
            .map(|t| serde_json::json!({"id":t.id().get().to_string(),"name":t.name()}))
            .collect();
        let monitor=self.capture.monitor.as_ref().map(|c|serde_json::json!({"track":c.track.get().to_string(),"source":c.selection.left,"channels":c.channels}));
        let publishing = self.capture.pending.is_some()
            || self
                .jobs
                .values()
                .any(|i| matches!(i, Intent::ImportRecording { .. }));
        let target = self
            .capture
            .active
            .as_ref()
            .filter(|a| a.generation == self.generation)
            .map(|a| a.track)
            .or_else(|| {
                self.capture
                    .pending
                    .as_ref()
                    .filter(|p| p.generation == self.generation)
                    .map(|p| p.track)
            })
            .or_else(|| {
                self.jobs.values().find_map(|i| match i {
                    Intent::ImportRecording { track, .. } => Some(*track),
                    _ => None,
                })
            });
        let target_track = target.map(|id| {
            serde_json::json!({
                "id":id.get().to_string(),
                "name":self.controller.snapshot().document.track(id)
                    .map(|t|t.name()).unwrap_or("Piste retirée — prise conservée")
            })
        });
        self.capture_projection=serde_json::json!({"generation":self.generation.to_string(),"ports":self.capture.ports,
            "sampleRate":progress.sample_rate,"committedBatches":progress.committed_batches,
            "queuedFrames":progress.captured.saturating_sub(progress.written),
            "pendingDurableFrames":progress.written.saturating_sub(progress.durable),
            "targetTrack":target_track,"publishing":publishing,
            "clock":self.clock_projection(),
            "targets":targets,"canConfigure":self.audio_ready && !self.capture_busy() && self.capture.requests.is_empty(),
            "canRecord":self.audio_ready && self.playing && !self.audio_transport_pending() && !self.capture_busy() && self.capture.requests.is_empty(),
            "canArm":self.audio_ready && !self.audio_transport_pending() && !self.capture_busy() && self.capture.requests.is_empty(),
            "recordingPhase":self.recording_phase().map(|p|format!("{p:?}")),
            "loopStartBeat":self.audio.loop_range.map(|(s,_)|BeatTime::from_frames(s,self.audio_rate.unwrap_or(48000),self.controller.snapshot().document.tempo_milli_bpm()).ticks() as f64/studio_realtime_contracts::TICKS_PER_BEAT as f64),
            "loopLengthBeats":self.audio.loop_range.map(|(s,e)|BeatTime::from_frames(e-s,self.audio_rate.unwrap_or(48000),self.controller.snapshot().document.tempo_milli_bpm()).ticks() as f64/studio_realtime_contracts::TICKS_PER_BEAT as f64),
            "looping":self.looping,"loopRange":self.audio.loop_range.map(|(start,end)|serde_json::json!({"start":start.to_string(),"end":end.to_string()})),
            "canDisableMonitor":self.audio.started && self.capture.monitor.is_some() && self.capture.requests.is_empty(),
            "active":self.capture.active.is_some(),"playing":self.playing,"audioReady":self.audio_ready,"captured":progress.captured,"written":progress.written,"durable":progress.durable,
            "ending":self.capture.active.as_ref().is_some_and(|a|a.control.ended()),
            "monitor":monitor,"lastTerminal":terminal,"detail":self.capture.detail,"lastSpool":self.capture.last_spool}).to_string();
    }
}
