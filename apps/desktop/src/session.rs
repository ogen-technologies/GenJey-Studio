use std::{cell::RefCell, collections::HashMap, path::PathBuf};
use studio_application::{COMMAND_REGISTRY, EditCommand, ProjectController, create_document};
use studio_domain::{ClipId, ProjectDocument, TrackId};
use studio_platform_linux::LinuxProjectIdentity;
use studio_project_store::ProjectLease;
use studio_project_worker::{
    Admission, JobHandle, JobOutput, JobResult, JobTag, ProjectWorker, Task, Waveforms,
};
use studio_realtime_contracts::{BeatTime, EngineEpoch, ProjectRevision, TICKS_PER_BEAT};
use studio_ui_model::{PresentationContext, Presenter, projection::CanonicalPresenter};
mod audio;
pub(crate) mod audio_import;
mod automation;
mod clip_editing;
mod clock;
mod controllers;
mod freeze;
mod launcher;
mod live_midi;
mod mastering;
mod midi;
mod midi_recording;
mod new_project;
mod note_commands;
mod performance;
#[cfg(test)]
mod presentation_tests;
mod production;
mod program;
mod recording;
mod samples;
mod takes;
mod tracks;
mod transition;
mod wave_preview;

enum Intent {
    CreateProject {
        dir: PathBuf,
        skip_save: bool,
    },
    Open {
        dir: PathBuf,
        skip_save: bool,
    },
    Import {
        name: String,
        start: BeatTime,
        track: Option<TrackId>,
    },
    Freeze(TrackId),
    NormalizeClip(ClipId),
    EstimateFiles,
    ImportFiles {
        start: BeatTime,
        track: Option<TrackId>,
    },
    ImportTake {
        clip: ClipId,
        take_set: studio_domain::TakeSetId,
        name: String,
        source_offset: u64,
        source_length: Option<u64>,
        destination_start: u64,
    },
    ImportRecording {
        track: TrackId,
        start: BeatTime,
        loop_length: Option<studio_realtime_contracts::SourceFrame>,
        punch: Option<studio_realtime_contracts::PunchMask>,
        takes: Vec<studio_domain::RecordedTakeInput>,
        tempo: u32,
        expected: studio_media::WavExpectation,
    },
    ImportSamples {
        rack: bool,
    },
    ImportMidi {
        start: BeatTime,
    },
    Save,
    Update,
    Prepare,
    Export,
    AnalyzeMaster,
    ExportMaster,
    ExportMidi,
    PortableCopy,
}
pub struct Session {
    controller: ProjectController,
    master: mastering::State,
    transition_job: Option<transition::Background>,
    pub transition_state: String,
    clipboard: Option<(Box<ProjectDocument>, Vec<ClipId>)>,
    dir: PathBuf,
    audio: audio::NativeAudio,
    gestures: automation::Gestures,
    performance: performance::Performance,
    live_midi: live_midi::NativeMidi,
    midi_recording: midi_recording::NativeMidiRecording,
    capture: recording::NativeCapture,
    worker: Option<ProjectWorker>,
    jobs: HashMap<u64, Intent>,
    pub import_estimate: String,
    pub import_job: Option<JobHandle>,
    generation: u64,
    epoch: EngineEpoch,
    audio_rate: Option<u32>,
    opening: bool,
    closing: bool,
    creation_error: Option<String>,
    loaded_revision: Option<ProjectRevision>,
    saved_revision: Option<ProjectRevision>,
    journal_revision: Option<ProjectRevision>,
    journal_error: Option<String>,
    export_job: Option<JobHandle>,
    pub busy: bool,
    pub export_active: bool,
    pub export_progress: f64,
    pub durability_status: String,
    pub status: String,
    pub engine_status: String,
    audio_ready: bool,
    pub selected: String,
    pub selected_track: String,
    pub playing: bool,
    pub looping: bool,
    pub dirty: bool,
    pub last_export: String,
    pub midi_report: String,
    pub live_midi_projection: String,
    pub live_midi_summary: String,
    pub capture_projection: String,
    pending: Option<studio_audio_engine::RenderPlan>,
    pub position: f64,
    pub peak: f32,
    waveforms: Waveforms,
    preview: wave_preview::Preview,
    media_generation: u64,
    presenter: RefCell<CanonicalPresenter>,
    commands: serde_json::Value,
}
impl Default for Session {
    fn default() -> Self {
        let dir = std::env::args()
            .skip(1)
            .find(|x| !x.starts_with('-'))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("studio-project"));
        Self::start_project(dir)
    }
}
fn beat(value: f64) -> Result<BeatTime, String> {
    if !value.is_finite() || !(0.0..=32_000.0).contains(&value) {
        return Err("Position attendue entre 0 et 32 000 beats".into());
    }
    Ok(BeatTime::from_ticks(
        (value * TICKS_PER_BEAT as f64).round() as i64,
    ))
}
impl Session {
    fn startup_path(dir: PathBuf) -> PathBuf {
        // Preserve the component-wise storage checks, including parents and links.
        std::path::absolute(&dir).unwrap_or(dir)
    }
    pub fn can_bookmark(&self) -> bool {
        !self.opening
            && self.creation_error.is_none()
            && self.dir.is_absolute()
            && (self.loaded_revision.is_some()
                || self.saved_revision.is_some()
                || self.journal_revision.is_some())
    }
    fn start_project(dir: PathBuf) -> Self {
        let dir = Self::startup_path(dir);
        let mut session = Self::new(dir.clone(), ProjectWorker::new_exclusive());
        // The placeholder is never writable, even when the initial directory
        // is locked, unreadable, corrupt, or the worker cannot accept a job.
        session.creation_error = Some("En attente de l’ouverture du projet".into());
        if let Err(error) = session.request_open(dir, true) {
            session.creation_error = Some(error.clone());
            session.status = error;
        }
        session
    }
    fn new(dir: PathBuf, worker: Result<ProjectWorker, String>) -> Self {
        let (worker, status) = match worker {
            Ok(w) => (
                Some(w),
                "Projet prêt ; opérations disque asynchrones".into(),
            ),
            Err(e) => (None, e),
        };
        let (controller, creation_error) = match Self::fresh_controller() {
            Ok(c) => (c, None),
            Err(e) => (
                // A read-only presentation placeholder. It can never be saved or edited.
                ProjectController::new(ProjectDocument::new("Projet indisponible"))
                    .expect("empty invariant"),
                Some(e),
            ),
        };
        let status = creation_error.clone().unwrap_or(status);
        Self {
            controller,
            clipboard:None,
            master: mastering::State::default(),
            transition_job:None,
            transition_state:"{}".into(),
            dir,
            audio: audio::NativeAudio::default(),
            gestures:Default::default(),
            performance:Default::default(),
            live_midi: live_midi::NativeMidi::default(),
            midi_recording: midi_recording::NativeMidiRecording::default(),
            capture: recording::NativeCapture::default(),
            worker,
            jobs: HashMap::new(),
            import_estimate: String::new(),
            import_job: None,
            generation: 1,
            epoch: EngineEpoch(1),
            audio_rate: None,
            opening: false,
            closing: false,
            creation_error,
            loaded_revision: None,
            saved_revision: None,
            journal_revision: None,
            journal_error: None,
            export_job: None,
            busy: false,
            export_active: false,
            export_progress: 0.0,
            durability_status: "Aucune modification confirmée durable".into(),
            status,
            engine_status: "Aucune sortie active — mode sans périphérique".into(),
            audio_ready: false,
            selected: String::new(),
            selected_track: String::new(),
            playing: false,
            looping: false,
            dirty: false,
            last_export: String::new(),
            midi_report: String::new(),
            live_midi_projection: "{}".into(),
            live_midi_summary: "Monitoring MIDI désactivé".into(),
            capture_projection: "{}".into(),
            pending: None,
            position: 0.0,
            peak: 0.0,
            waveforms: Waveforms::new(),
            preview: wave_preview::Preview::default(),
            media_generation: 0,
            presenter: RefCell::new(CanonicalPresenter::with_wave_windows()),
            commands: serde_json::Value::Array(COMMAND_REGISTRY.iter().map(|c|serde_json::json!({"id":c.id,"label":c.label,"shortcut":c.shortcut,"category":c.category,"explanation":c.explanation})).collect()),
        }
    }
    fn fresh_controller() -> Result<ProjectController, String> {
        let document =
            create_document("Nouveau projet", &LinuxProjectIdentity).map_err(|e| e.to_string())?;
        ProjectController::new(document).map_err(|e| e.to_string())
    }
    fn tag(&self) -> JobTag {
        JobTag {
            session: self.generation,
            revision: self.controller.snapshot().revision,
            epoch: self.epoch,
            sample_rate: self.audio_rate.unwrap_or(0),
        }
    }
    pub fn document_revision(&self) -> u64 {
        self.controller.snapshot().revision.0
    }
    fn reserve(&self) -> Result<Admission, String> {
        self.worker
            .as_ref()
            .ok_or("Worker indisponible : action refusée avant modification")?
            .reserve()
    }
    fn queue(
        &mut self,
        admission: Admission,
        tag: JobTag,
        task: Task,
        intent: Intent,
    ) -> Result<JobHandle, String> {
        let h = self
            .worker
            .as_mut()
            .ok_or("Worker indisponible")?
            .submit(admission, tag, task)?;
        self.jobs.insert(h.id(), intent);
        self.busy = true;
        Ok(h)
    }
    fn request_open(&mut self, dir: PathBuf, allow_missing: bool) -> Result<(), String> {
        self.begin_project_change(
            Task::Open {
                dir: dir.clone(),
                allow_missing,
            },
            Intent::Open {
                dir,
                skip_save: false,
            },
        )
    }
    fn begin_project_change(&mut self, task: Task, intent: Intent) -> Result<(), String> {
        if self.capture_busy() {
            return Err("Arrêter et finaliser la prise avant de changer de projet".into());
        }
        if self.opening {
            return Err("Ouverture déjà en cours".into());
        }
        // The current controller, history and recovery journal survive any
        // failed switch. Only scoped explicit requests can skip Save.
        if self.dirty
            && !matches!(
                intent,
                Intent::Open {
                    skip_save: true,
                    ..
                } | Intent::CreateProject {
                    skip_save: true,
                    ..
                }
            )
        {
            return Err(
                "Modifications non sauvées : attendre le reçu durable avant de changer de projet"
                    .into(),
            );
        }
        if self.export_active {
            return Err("Attendre ou annuler l'export avant de changer de projet".into());
        }
        if !self.jobs.is_empty() || self.performance_busy() {
            return Err(
                "Opération en cours : attendre son résultat avant de changer de projet".into(),
            );
        }
        let a = self.reserve()?;
        // Reserve distinct identities for loading and for the adopted document.
        // Drafts created while loading can never target the incoming document.
        let g = self
            .generation
            .checked_add(2)
            .ok_or("Générations épuisées")?
            - 1;
        let mut tag = self.tag();
        tag.session = g;
        let creating = matches!(intent, Intent::CreateProject { .. });
        self.queue(a, tag, task, intent)?;
        self.gestures.cancel_preview();
        self.generation = g;
        self.stop_transition();
        self.transition_state = "{}".into();
        self.clipboard = None;
        self.preview = wave_preview::Preview::default();
        self.opening = true;
        self.close_audio();
        self.pending = None;
        self.audio_ready = false;
        self.audio_rate = None;
        self.playing = false;
        self.looping = false;
        self.peak = 0.0;
        self.engine_status = "Aucune sortie active — ouverture/récupération en cours".into();
        self.status = if creating {
            "Création du dossier et du manifeste en cours…"
        } else {
            "Ouverture/récupération en cours…"
        }
        .into();
        Ok(())
    }
    // Reserve a fresh generation even on failure. Drafts created while
    // opening must never be able to target the retained/adopted document.
    fn finish_project_change(
        &mut self,
        result: Result<(PathBuf, Waveforms, Option<ProjectLease>), String>,
    ) -> bool {
        self.opening = false;
        self.generation = self.generation.saturating_add(1);
        match result {
            Ok((dir, waveforms, lease)) => {
                if let Some(lease) = lease {
                    self.worker
                        .as_mut()
                        .expect("admitted project")
                        .adopt_lease(lease);
                }
                self.creation_error = None;
                self.midi_report.clear();
                self.last_export.clear();
                self.export_progress = 0.0;
                self.dir = dir;
                self.selected.clear();
                self.selected_track.clear();
                self.waveforms = waveforms;
                self.advance_media_generation();
                self.journal_error = None;
                self.start_audio();
                self.refresh_durability();
            }
            Err(error) => {
                if self.creation_error.is_some() {
                    self.creation_error = Some(error.clone());
                }
                // A failed switch also closed the former audio lifecycle.
                // Re-probe its existing service on the retained revision.
                if self.audio.control.is_some() {
                    self.start_audio();
                } else {
                    self.engine_status = "Aucune sortie active — mode sans périphérique".into();
                }
                self.status = error;
            }
        }
        true
    }
    fn queue_update(&mut self, a: Admission) -> Result<(), String> {
        self.gestures.cancel_preview();
        self.reconcile_mix_commit();
        if !self.selected.is_empty()
            && self
                .selected
                .parse::<u64>()
                .ok()
                .and_then(|id| self.controller.snapshot().document.clip(ClipId::new(id)))
                .is_none()
        {
            self.selected.clear();
        }
        self.reconcile_track_selection();
        self.stop_transition();
        self.dirty = true;
        self.pending = None;
        self.audio_ready = false;
        self.sync_audio_tag();
        self.queue(
            a,
            self.tag(),
            Task::Update {
                dir: self.dir.clone(),
                snapshot: self.controller.snapshot().clone(),
                rate: self.audio_rate,
                cursor: beat(self.position).map_or(0, |time| {
                    time.to_frames(
                        self.output_rate(),
                        self.controller.snapshot().document.tempo_milli_bpm(),
                    )
                }),
                epoch: self.epoch,
            },
            Intent::Update,
        )?;
        self.status = "Édition visible ; journal/préparation en attente du worker".into();
        self.refresh_durability();
        Ok(())
    }
    fn refresh_durability(&mut self) {
        self.durability_status = format!(
            "Document {} • manifeste durable {} • journal durable {}{}{}",
            self.controller.snapshot().revision.0,
            self.saved_revision
                .map(|r| r.0.to_string())
                .unwrap_or_else(|| "non confirmé".into()),
            self.journal_revision
                .map(|r| r.0.to_string())
                .unwrap_or_else(|| "non confirmé".into()),
            self.loaded_revision
                .map(|r| format!(" • révision chargée {}", r.0))
                .unwrap_or_default(),
            self.journal_error
                .as_ref()
                .map(|e| format!(" • {e}"))
                .unwrap_or_default()
        );
    }
    fn handle_result(&mut self, r: JobResult) -> bool {
        let Some(intent) = self.jobs.remove(&r.id) else {
            return false;
        };
        if self.import_job.as_ref().is_some_and(|job| job.id() == r.id) {
            self.import_job = None;
        }
        if r.tag.session != self.generation {
            return false;
        }
        let current = r.tag.matches(self.tag());
        if matches!(
            intent,
            Intent::Export
                | Intent::AnalyzeMaster
                | Intent::ExportMaster
                | Intent::ExportMidi
                | Intent::PortableCopy
                | Intent::Freeze(_)
        ) {
            self.export_job = None;
            self.export_active = false;
        }
        let output = match r.output {
            Ok(o) => o,
            Err(e) => {
                if matches!(intent, Intent::ImportMidi { .. } | Intent::ExportMidi) {
                    self.midi_report = e.clone();
                }
                if matches!(intent, Intent::Open { .. } | Intent::CreateProject { .. }) {
                    return self.finish_project_change(Err(e));
                }
                if matches!(intent, Intent::Prepare | Intent::Update) && current {
                    self.audio_error(e);
                } else if !matches!(intent, Intent::Prepare | Intent::Update) {
                    self.status = e;
                }
                return false;
            }
        };
        let (output, lease) = match output {
            JobOutput::Leased { lease, project } => (*project, Some(lease)),
            other => (other, None),
        };
        match (intent, output) {
            (
                Intent::CreateProject { dir, .. },
                JobOutput::ProjectCreated { snapshot, receipt },
            ) => {
                let result = self
                    .accept_created_project(dir, *snapshot, receipt)
                    .map(|(dir, waves)| (dir, waves, lease));
                self.finish_project_change(result)
            }
            (
                Intent::Open { dir, .. },
                JobOutput::Opened {
                    recovery,
                    waveforms,
                },
            ) => {
                if let Some(recovery) = recovery {
                    match ProjectController::from_snapshot(recovery.snapshot) {
                        Ok(c) => self.controller = c,
                        Err(e) => return self.finish_project_change(Err(e.to_string())),
                    }
                    self.dirty = recovery.recovered;
                    self.loaded_revision = Some(self.controller.snapshot().revision);
                    self.saved_revision = None;
                    // Reading a complete record does not prove it was fsynced.
                    // Only an append/fsync receipt advances journal durability.
                    self.journal_revision = None;
                    self.status = if recovery.incomplete_tail {
                        "Projet récupéré ; fin du journal incomplète signalée".into()
                    } else if recovery.recovered {
                        "Révision récupérée du journal ; durabilité à reconfirmer par sauvegarde"
                            .into()
                    } else {
                        "Projet ouvert".into()
                    };
                } else {
                    match Self::fresh_controller() {
                        Ok(c) => self.controller = c,
                        Err(e) => return self.finish_project_change(Err(e)),
                    }
                    self.dirty = false;
                    self.loaded_revision = None;
                    self.saved_revision = None;
                    self.journal_revision = None;
                    self.status = "Nouveau projet local".into();
                }
                self.finish_project_change(Ok((dir, waveforms, lease)))
            }
            (Intent::Open { .. } | Intent::CreateProject { .. }, _) => self.finish_project_change(
                Err("Résultat d’ouverture incohérent, projet conservé".into()),
            ),
            (Intent::Freeze(track), JobOutput::Frozen(asset)) => {
                self.accept_freeze(track, asset, current)
            }
            (Intent::NormalizeClip(clip), JobOutput::ClipGain(gain)) => {
                if !current
                    || self.opening
                    || self.closing
                    || self.midi_recording_busy()
                    || self.capture_busy()
                {
                    self.status = "Contexte modifié, normalisation abandonnée".into();
                    return false;
                }
                let Some(instance) = self.controller.snapshot().document.clip(clip) else {
                    return false;
                };
                if (instance.gain() - gain).abs() < 1e-6 {
                    self.status = "Crête déjà réglée à −1 dBFS".into();
                    return false;
                }
                let edit = EditCommand::SetClipProperties {
                    clip,
                    gain,
                    reverse: instance.reverse(),
                };
                if let Err(e) = self.reserve().and_then(|a| {
                    self.controller.execute(edit).map_err(|e| e.to_string())?;
                    self.queue_update(a)
                }) {
                    self.status = e;
                    return false;
                }
                true
            }
            (Intent::EstimateFiles, JobOutput::ImportEstimated(estimate)) => {
                if r.tag.revision == self.controller.snapshot().revision && !self.closing {
                    self.publish_estimate(estimate);
                } else {
                    self.status = "Le projet a changé, recommencez l’import".into();
                }
                false
            }
            (Intent::ImportFiles { start, track }, JobOutput::AudioFilesImported { files }) => {
                self.accept_audio_files(files, start, track)
            }
            (Intent::Import { name, start, track }, JobOutput::Imported { asset, waveform }) => {
                let a = match self.reserve() {
                    Ok(a) => a,
                    Err(e) => {
                        self.status = e;
                        return false;
                    }
                };
                let hash = asset.hash().to_string();
                if let Err(e) = self.controller.execute(EditCommand::ImportAudioBatch {
                    items: vec![studio_application::AudioImportItem { asset, name }],
                    track,
                    start,
                }) {
                    self.status = e.to_string();
                    return false;
                }
                self.waveforms.insert(hash, waveform);
                self.advance_media_generation();
                self.selected = self
                    .controller
                    .snapshot()
                    .document
                    .clips()
                    .last()
                    .map(|c| c.id().get().to_string())
                    .unwrap_or_default();
                if let Err(e) = self.queue_update(a) {
                    self.status = e;
                }
                true
            }
            (
                Intent::ImportRecording {
                    track,
                    start,
                    loop_length,
                    punch,
                    takes,
                    tempo,
                    expected,
                },
                JobOutput::Imported { asset, waveform },
            ) => {
                if asset.sample_rate() != expected.sample_rate
                    || asset.channels() != expected.channels
                    || asset.frames().0 != expected.frames
                {
                    self.status = format!(
                        "Dimensions de capture modifiées ; publication refusée, fichiers préservés : {}",
                        self.dir.join(asset.relative_path()).display()
                    );
                    self.recording_diagnostic(self.status.clone());
                    return false;
                }
                if tempo != self.controller.snapshot().document.tempo_milli_bpm() {
                    self.status = format!(
                        "Tempo de capture dépassé ; prise préservée : {}",
                        self.dir.join(asset.relative_path()).display()
                    );
                    return false;
                }
                let admission = match self.reserve() {
                    Ok(a) => a,
                    Err(e) => {
                        self.status = e;
                        return false;
                    }
                };
                let hash = asset.hash().to_owned();
                let command = match loop_length {
                    Some(length) if punch.is_some() => {
                        let p = punch.expect("guarded punch");
                        EditCommand::ImportPunchedLoop {
                            track,
                            asset,
                            start,
                            length,
                            punch_start: p.start(),
                            punch_end: p.end(),
                            takes,
                        }
                    }
                    Some(length) => EditCommand::ImportRecordedLoop {
                        track,
                        asset,
                        start,
                        length,
                        takes,
                    },
                    None => EditCommand::ImportAudioToTrack {
                        track,
                        asset,
                        start,
                    },
                };
                if loop_length.is_some() {
                    let rate = self.audio_rate.unwrap_or(expected.sample_rate);
                    if let Err(e) = self.recording_memory_admission(&command, rate) {
                        self.status =
                            format!("Publication de prise refusée : {e} ; source conservée");
                        self.recording_diagnostic(self.status.clone());
                        return false;
                    }
                }
                if let Err(e) = self.controller.execute(command) {
                    self.status = format!("Publication de prise refusée : {e} ; source conservée");
                    return false;
                }
                self.waveforms.insert(hash, waveform);
                self.advance_media_generation();
                self.selected = self
                    .controller
                    .snapshot()
                    .document
                    .clips()
                    .last()
                    .map(|c| c.id().get().to_string())
                    .unwrap_or_default();
                self.reconcile_track_selection();
                if let Err(e) = self.queue_update(admission) {
                    self.status = e;
                }
                true
            }
            (
                Intent::ImportTake {
                    clip,
                    take_set,
                    name,
                    source_offset,
                    source_length,
                    destination_start,
                },
                JobOutput::Imported { asset, waveform },
            ) => self.accept_take_import(
                clip,
                take_set,
                name,
                source_offset,
                source_length,
                destination_start,
                asset,
                waveform,
            ),
            (Intent::ImportSamples { rack }, JobOutput::SamplesImported { samples }) => {
                self.accept_samples(rack, samples)
            }
            (Intent::ImportMidi { start }, JobOutput::MidiImported(midi)) => {
                self.accept_midi(start, midi)
            }
            (Intent::ExportMidi, JobOutput::MidiExported { report, output }) => {
                self.last_export = output.display().to_string();
                self.export_progress = 1.0;
                self.midi_report = format!(
                    "Export MIDI révision {} : {} notes ; {} positions arrondies, erreur maximale {} ticks internes (durée ±100 ticks au plus). Tempo exporté : {} µs/quart. Contenu du pattern depuis zéro, sans device ni transformations de clip. {}",
                    r.tag.revision.0,
                    report.note_count,
                    report.rounded_positions,
                    report.max_error_ticks,
                    report.tempo_microseconds,
                    output.display()
                );
                self.status = self.midi_report.clone();
                false
            }
            (Intent::Save, JobOutput::Saved(receipt)) => {
                if receipt.durable && receipt.revision == r.tag.revision {
                    self.saved_revision = Some(
                        self.saved_revision
                            .map(|v| v.max(receipt.revision))
                            .unwrap_or(receipt.revision),
                    );
                    if receipt.revision == self.controller.snapshot().revision {
                        self.dirty = false;
                    }
                    self.status = format!(
                        "Révision {} durablement sauvegardée ; document courant {}",
                        receipt.revision.0,
                        self.controller.snapshot().revision.0
                    );
                } else {
                    self.status =
                        "Reçu de sauvegarde non durable/incohérent ; modifications conservées"
                            .into();
                }
                self.refresh_durability();
                true
            }
            (Intent::Update, JobOutput::Updated { journal, plan }) => {
                let receipt_is_new = self.journal_revision.is_none_or(|v| r.tag.revision >= v);
                match journal {
                    Ok(receipt) if receipt.durable && receipt.revision == r.tag.revision => {
                        self.journal_revision = Some(
                            self.journal_revision
                                .map(|v| v.max(receipt.revision))
                                .unwrap_or(receipt.revision),
                        );
                        if receipt_is_new {
                            self.journal_error = None;
                        }
                        if current {
                            self.status = format!(
                                "Révision {} journalisée durablement ; manifeste inchangé",
                                receipt.revision.0
                            );
                        }
                    }
                    Ok(_) if receipt_is_new => {
                        self.journal_error = Some("Journal non confirmé durable".into())
                    }
                    Err(e) if receipt_is_new => {
                        if current {
                            self.status = format!("Édition conservée ; journal non durable : {e}");
                        }
                        self.journal_error = Some(format!("Journal non durable : {e}"));
                    }
                    _ => {}
                }
                self.refresh_durability();
                if current && let Some(plan) = plan {
                    match plan {
                        Ok(plan) => self.accept_plan(r.tag, plan),
                        Err(e) => self.audio_error(e),
                    }
                }
                false
            }
            (Intent::Prepare, JobOutput::Prepared(plan)) => {
                self.accept_plan(r.tag, plan);
                false
            }
            (Intent::PortableCopy, JobOutput::PortableCopyPrepared(receipt)) => {
                if receipt.revision == r.tag.revision {
                    self.export_progress = 1.0;
                    self.status = format!(
                        "Copie autonome durable révision{} : {} médias, {} octets → {} ; projet courant conservé",
                        receipt.revision.0,
                        receipt.media_files,
                        receipt.media_bytes,
                        receipt.destination.display()
                    );
                } else {
                    self.status = "Reçu de copie autonome incohérent".into();
                }
                false
            }
            (
                Intent::Export,
                JobOutput::StemsRendered {
                    revision,
                    count,
                    output,
                },
            ) => {
                if revision == r.tag.revision {
                    self.export_progress = 1.0;
                    self.status = format!(
                        "{count} pistes séparées exportées en WAV float32 dans {}",
                        output.display()
                    );
                } else {
                    self.status = "Reçu de pistes séparées incohérent".into();
                }
                false
            }
            (Intent::AnalyzeMaster, JobOutput::Master(analysis)) => {
                self.accept_master(r.id, r.tag, analysis);
                false
            }
            (Intent::ExportMaster, JobOutput::Rendered { receipt, output }) => {
                self.last_export = output.display().to_string();
                self.export_progress = 1.0;
                self.status = format!(
                    "Master WAV enregistré · {} Hz · {:?} · {}",
                    receipt.sample_rate, receipt.encoding, self.last_export
                );
                false
            }
            (Intent::Export, JobOutput::Rendered { receipt, output }) => {
                if receipt.revision == r.tag.revision.0 {
                    self.last_export = output.display().to_string();
                    self.export_progress = 1.0;
                    let peak = if receipt.peak > 0.0 {
                        format!("{:.2} dBFS", 20.0 * receipt.peak.log10())
                    } else {
                        "silence".into()
                    };
                    let level = if receipt.clipped {
                        " · Écrêtage PCM. Baissez le niveau ou activez le plafond de crête.".into()
                    } else if receipt.gain_db < 0.0 {
                        format!(" · Gain appliqué {:+.2} dB", receipt.gain_db)
                    } else {
                        String::new()
                    };
                    self.status = format!(
                        "Export figé révision {} · Crête {peak}{level} · {} trames, {} Hz, {:?}",
                        receipt.revision, receipt.frames, receipt.sample_rate, receipt.encoding,
                    );
                } else {
                    self.status = "Reçu d'export incohérent".into();
                }
                false
            }
            _ => {
                self.status = "Résultat worker incompatible ; projet conservé".into();
                false
            }
        }
    }
    /// At most eight completions per timer; a projection changes only on a model/cache edit.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..studio_project_worker::JOB_CAPACITY {
            let Some(r) = self.worker.as_mut().and_then(ProjectWorker::try_recv) else {
                break;
            };
            changed |= self.handle_result(r);
        }
        if let Some(h) = &self.export_job {
            self.export_progress = h.fraction();
        }
        self.poll_audio();
        self.poll_loop_range();
        self.poll_transition();
        changed |= self.poll_midi_recording();
        self.poll_live_midi();
        for _ in 0..1024 {
            let Some(cc) = self.take_midi_cc() else {
                break;
            };
            self.record_cc(cc.channel, cc.controller, cc.value);
            self.gesture_cc(cc.channel, cc.controller, cc.value);
        }
        self.poll_gestures();
        self.poll_performance();
        self.poll_recording();
        self.busy = !self.jobs.is_empty() || self.capture_busy() || self.performance_busy();
        changed
    }
    // GUI/control only. The presenter owns projections, never a second editable
    // document. Polling transport/meter state does not call either projection.
    fn advance_media_generation(&mut self) {
        self.media_generation = self
            .media_generation
            .checked_add(1)
            .expect("media presentation generation exhausted");
    }
    fn presentation_context<'a>(&'a self, dir: &'a str) -> PresentationContext<'a> {
        PresentationContext {
            generation: self.generation,
            project_dir: if self.creation_error.is_none() {
                dir
            } else {
                ""
            },
            can_undo: self.controller.can_undo(),
            can_redo: self.controller.can_redo(),
            commands: &self.commands,
            media_generation: self.media_generation,
        }
    }
    pub fn output_rate(&self) -> u32 {
        self.audio_rate.unwrap_or(48000)
    }
    pub fn projection(&self) -> String {
        let dir = self.dir.display().to_string();
        self.presenter
            .borrow_mut()
            .project(
                self.controller.snapshot(),
                &self.waveforms,
                &self.presentation_context(&dir),
            )
            .to_owned()
    }
    pub fn selected_projection(&self) -> String {
        let dir = self.dir.display().to_string();
        let clip = self
            .selected
            .parse::<u64>()
            .ok()
            .filter(|id| *id != 0)
            .map(ClipId::new);
        self.presenter
            .borrow_mut()
            .selected(
                self.controller.snapshot(),
                clip,
                &self.waveforms,
                &self.presentation_context(&dir),
            )
            .to_owned()
    }
    pub fn dispatch(
        &mut self,
        command: &str,
        target: &str,
        value: f64,
        second: f64,
    ) -> Result<(), String> {
        match command {
            "midi.record_stop" => {
                self.stop_midi_recording(studio_realtime_contracts::MidiCaptureEndReason::UserStop);
                return Ok(());
            }
            "capture.stop" => {
                self.stop_recording(studio_realtime_contracts::CaptureEndReason::UserStop);
                return Ok(());
            }
            "midi.disable" | "midi.panic" => {
                self.stop_midi_recording(
                    studio_realtime_contracts::MidiCaptureEndReason::InputLost,
                );
                self.live_midi_cut(command == "midi.panic");
                return Ok(());
            }
            "sync.stop" => {
                self.stop_transition();
                return Ok(());
            }
            "project.close" => {
                self.gestures.cancel_preview();
                self.stop_transition();
                self.stop_midi_recording(studio_realtime_contracts::MidiCaptureEndReason::UserStop);
                self.stop_recording(studio_realtime_contracts::CaptureEndReason::UserStop);
                self.closing = true;
                self.preview = wave_preview::Preview::default();
                if let Some(worker) = &self.worker {
                    worker.cancel_preparations();
                }
                if let Some(import) = &self.import_job {
                    import.cancel();
                }
                if let Some(export) = &self.export_job {
                    export.cancel();
                }
                self.close_audio();
                self.pending = None;
                self.audio_rate = None;
                self.playing = false;
                self.status =
                    "Fermeture : attente des opérations admises et du nettoyage d'export".into();
                return Ok(());
            }
            _ if self.closing => {
                return Err("Fermeture en cours ; aucune nouvelle opération admise".into());
            }
            "track.gain" | "track.pan" | "effect.set" if self.gestures.active() => {
                return Err("Terminez la passe d’automation avant ce réglage".into());
            }
            "select" => {
                self.selected = target.into();
                self.reconcile_track_selection();
                return Ok(());
            }
            "project.cancelExport" => {
                self.export_job
                    .as_ref()
                    .ok_or("Aucun export actif")?
                    .cancel();
                self.status = "Annulation demandée ; attente de la frontière sûre d'export".into();
                return Ok(());
            }
            _ if self.opening => {
                return Err("Ouverture en cours ; édition disponible au résultat".into());
            }
            "clip.waveform" => return self.request_wave(target, value, second),
            "project.open" => return self.request_open(PathBuf::from(target), false),
            "project.openConfirmed" => return self.request_open_confirmed(target),
            "project.new" => return self.request_new_project(target),
            _ if self.creation_error.is_some() => {
                return Err(self.creation_error.clone().unwrap_or_default());
            }
            "midi.output.activate" => return self.activate_midi_output(target, value, second),
            "midi.output.disable" => {
                self.disable_midi_output();
                return Ok(());
            }
            "midi.discover" => return self.discover_live_midi(),
            "midi.activate" => return self.activate_live_midi(target, value, second),
            "midi.record_apply" | "midi.record_discard" | "midi.record_recover" => {
                return self.review_midi_recording(command, target);
            }
            "midi.record_start" => {
                self.start_midi_recording(target)?;
                self.gestures.cancel_preview();
                return Ok(());
            }
            "capture.discover" => return self.discover_recording_inputs(),
            "capture.start" => return self.start_recording(target),
            "capture.monitor" => return self.set_recording_monitor(target),
            "capture.disable" => return self.disable_recording_monitor(),
            "project.save" => {
                let a = self.reserve()?;
                self.queue(
                    a,
                    self.tag(),
                    Task::Save {
                        dir: self.dir.clone(),
                        snapshot: self.controller.snapshot().clone(),
                    },
                    Intent::Save,
                )?;
                self.status =
                    "Sauvegarde demandée ; modifications conservées jusqu'au reçu durable".into();
                if self.saved_revision != Some(self.controller.snapshot().revision) {
                    self.dirty = true;
                }
                return Ok(());
            }
            "project.estimateFiles" => return self.request_audio_files(target, true),
            "project.cancelImport" => {
                self.import_job
                    .as_ref()
                    .ok_or("Aucun import en cours")?
                    .cancel();
                self.status = "Annulation de l’import demandée".into();
                return Ok(());
            }
            "project.importFiles" => return self.request_audio_files(target, false),
            "project.import" => {
                let start = beat(value)?;
                let a = self.reserve()?;
                let source = audio_import::local_audio_path(target)?;
                let name = source
                    .file_stem()
                    .map(|x| x.to_string_lossy().into_owned())
                    .unwrap_or("Audio".into());
                self.queue(
                    a,
                    self.tag(),
                    Task::Import {
                        dir: self.dir.clone(),
                        source,
                    },
                    Intent::Import {
                        name,
                        start,
                        track: None,
                    },
                )?;
                self.status =
                    "Import/copie du média en cours ; aucune édition encore appliquée".into();
                return Ok(());
            }
            "project.importMidi" => return self.import_midi(target, value, second),
            "clip.exportMidi" => return self.export_midi(target, value, second),
            "project.export" => {
                self.stop_mix_preview();
                if self.export_active {
                    return Err("Un export est déjà actif ; attendre ou annuler".into());
                }
                let a = self.reserve()?;
                let h = self.queue(
                    a,
                    self.tag(),
                    Task::RenderConfigured {
                        mix_rate: self.output_rate(),
                        stems: false,
                        peak_ceiling: false,
                        dir: self.dir.clone(),
                        snapshot: self.controller.snapshot().clone(),
                        output: PathBuf::from(target),
                        options: studio_graph_compiler::RenderOptions::default(),
                    },
                    Intent::Export,
                )?;
                self.export_job = Some(h);
                self.export_active = true;
                self.export_progress = 0.0;
                self.status = "Export figé demandé ; préparation en attente du worker".into();
                return Ok(());
            }
            "transport.space" => {
                self.stop_mix_preview();
                self.space_audio()?;
                if self.playing {
                    self.gestures.cancel_preview();
                }
                return Ok(());
            }
            "transport.toggle" => {
                self.stop_mix_preview();
                self.toggle_audio()?;
                if self.playing {
                    self.gestures.cancel_preview();
                }
                return Ok(());
            }
            "transport.stop" => {
                self.stop_mix_preview();
                self.stop_audio()?;
                self.gestures.cancel_preview();
                self.send_midi_output(0, studio_platform_linux::MidiOutputMessage::Panic)?;
                return Ok(());
            }
            "transport.loop" => {
                self.loop_audio()?;
                return Ok(());
            }
            "transport.loopRange" => {
                return self.request_loop_range(target, beat(value)?, beat(second)?);
            }
            "transport.loopSelection" => {
                let clip = ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?);
                return self.loop_selection(clip, beat(value)?, beat(second)?);
            }
            "transport.seek" => {
                let p = beat(value)?;
                self.seek_audio(p)?;
                self.gestures.cancel_preview();
                return Ok(());
            }
            _ => {}
        }
        if command.starts_with("master.") {
            return self.dispatch_master(command, target);
        }
        if self.dispatch_production(command, target)? {
            return Ok(());
        }
        if self.dispatch_performance(command, target)? {
            return Ok(());
        }
        if self.dispatch_launcher(command, target)? {
            return Ok(());
        }
        if self.midi_recording_busy() {
            return Err("Finaliser la prise MIDI avant de modifier le contenu sonore".into());
        }
        if self.capture_busy()
            && matches!(
                command,
                "transport.tempo" | "transport.meter" | "track.remove" | "edit.undo" | "edit.redo"
            )
        {
            return Err(
                "Finaliser la prise avant de modifier le tempo ou la métrique, supprimer une piste ou annuler"
                    .into(),
            );
        }
        if self.dispatch_transition(command, target, value)? {
            return Ok(());
        }
        if self.dispatch_clock(command, target, value, second)? {
            return Ok(());
        }
        if command == "mix.gesture" {
            if value != 0.0 || second != 0.0 {
                return Err("Le geste de mixage attend une seule commande JSON".into());
            }
            return self.dispatch_mix(target);
        }
        if self.dispatch_automation(command, target)? {
            return Ok(());
        }
        if self.dispatch_take(command, target)? {
            return Ok(());
        }
        if self.dispatch_clip_editing(command, target, value)? {
            return Ok(());
        }
        if self.dispatch_freeze(command, target)? {
            return Ok(());
        }
        if self.dispatch_controllers(command, target)? {
            return Ok(());
        }
        if self.dispatch_track(command, target)? {
            return Ok(());
        }
        let a = self.reserve()?; // Before any structural mutation, including undo.
        match command {
            "clip.normalize" => {
                let clip = ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?);
                if self.capture_busy()
                    || self
                        .jobs
                        .values()
                        .any(|i| matches!(i, Intent::NormalizeClip(_)))
                {
                    return Err("Une prise ou une analyse de crête est en cours".into());
                }
                self.queue(
                    a,
                    self.tag(),
                    Task::NormalizeClip {
                        dir: self.dir.clone(),
                        snapshot: self.controller.snapshot().clone(),
                        clip,
                        rate: self.audio_rate.unwrap_or(48000),
                    },
                    Intent::NormalizeClip(clip),
                )?;
                self.status = "Mesure de la crête avant fondus et effets…".into();
                return Ok(());
            }
            "instrument.create" => {
                self.controller
                    .execute(EditCommand::CreateInstrumentClip {
                        name: "Synthétiseur".into(),
                        start: BeatTime::ZERO,
                        length: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
                        params: studio_domain::SynthParameters::default(),
                    })
                    .map_err(|e| e.to_string())?;
                self.selected = self
                    .controller
                    .snapshot()
                    .document
                    .clips()
                    .last()
                    .map(|c| c.id().get().to_string())
                    .unwrap_or_default();
            }
            "note.quantize" => self
                .controller
                .execute(EditCommand::QuantizeNotes {
                    clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                    grid: beat(value)?,
                    swing: second as f32,
                })
                .map_err(|e| e.to_string())?,
            "edit.undo" => {
                if !self.controller.undo() {
                    return Err("Rien à annuler".into());
                }
            }
            "edit.redo" => {
                if !self.controller.redo() {
                    return Err("Rien à rétablir".into());
                }
            }
            "clip.move" => self
                .controller
                .execute(EditCommand::MoveClip {
                    clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                    start: beat(value)?,
                })
                .map_err(|e| e.to_string())?,
            "clip.split" => self
                .controller
                .execute(EditCommand::SplitClip {
                    clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                    at: beat(value)?,
                })
                .map_err(|e| e.to_string())?,
            "clip.resize" => {
                let cut = |v: f64| {
                    let ticks = beat(v.abs())?.ticks();
                    Ok::<_, String>(BeatTime::from_ticks(if v < 0.0 { -ticks } else { ticks }))
                };
                self.controller
                    .execute(EditCommand::ResizeAudioClip {
                        clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                        left: cut(value)?,
                        right: cut(second)?,
                    })
                    .map_err(|e| e.to_string())?;
            }
            "clip.keepRange" | "clip.splitRange" | "clip.removeRange" => {
                use studio_application::RangeEdit;
                let clip = ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?);
                let from = beat(value)?;
                let edit = match command {
                    "clip.keepRange" => RangeEdit::Keep,
                    "clip.splitRange" => RangeEdit::Split,
                    _ => RangeEdit::Remove,
                };
                self.controller
                    .execute(EditCommand::EditAudioRange {
                        clip,
                        from,
                        to: beat(second)?,
                        edit,
                    })
                    .map_err(|e| e.to_string())?;
                // Right boundary first, so the final new clip is the selection.
                if edit == RangeEdit::Split
                    && from != BeatTime::ZERO
                    && let Some(part) = self.controller.snapshot().document.clips().last()
                {
                    self.selected = part.id().get().to_string();
                }
            }
            "clip.fades" => self
                .controller
                .execute(EditCommand::SetFades {
                    clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                    fade_in: beat(value)?,
                    fade_out: beat(second)?,
                })
                .map_err(|e| e.to_string())?,
            "clip.trim" => self
                .controller
                .execute(EditCommand::TrimClip {
                    clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                    left: beat(value)?,
                    right: beat(second)?,
                })
                .map_err(|e| e.to_string())?,
            "clip.duplicate" => {
                self.controller
                    .execute(EditCommand::DuplicateClip {
                        clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                        start: beat(value)?,
                    })
                    .map_err(|e| e.to_string())?;
                self.selected = self
                    .controller
                    .snapshot()
                    .document
                    .clips()
                    .last()
                    .map(|c| c.id().get().to_string())
                    .unwrap_or_default();
            }
            "clip.properties" => {
                if second != 0.0 && second != 1.0 {
                    return Err("Reverse attend 0 ou 1".into());
                }
                self.controller
                    .execute(EditCommand::SetClipProperties {
                        clip: ClipId::new(target.parse().map_err(|_| "Identité clip invalide")?),
                        gain: value as f32,
                        reverse: second == 1.0,
                    })
                    .map_err(|e| e.to_string())?;
            }
            "track.gain" | "track.pan" | "track.mute" => {
                let id = TrackId::new(target.parse().map_err(|_| "Identité piste invalide")?);
                let t = self
                    .controller
                    .snapshot()
                    .document
                    .track(id)
                    .ok_or("Piste absente")?;
                self.controller
                    .execute(EditCommand::SetTrackMix {
                        track: id,
                        gain: if command == "track.gain" {
                            value as f32
                        } else {
                            t.gain()
                        },
                        pan: if command == "track.pan" {
                            value as f32
                        } else {
                            t.pan()
                        },
                        muted: if command == "track.mute" {
                            !t.muted()
                        } else {
                            t.muted()
                        },
                    })
                    .map_err(|e| e.to_string())?;
            }
            "transport.tempo" => {
                if self.capture_busy() {
                    return Err(
                        "Terminer la capture et sa publication avant de changer le tempo".into(),
                    );
                }
                if !value.is_finite() {
                    return Err("Tempo non fini".into());
                }
                let milli_bpm = (value * 1000.).round() as u32;
                self.controller
                    .execute(if target == "seconds" {
                        EditCommand::SetTempoKeepingAudio { milli_bpm }
                    } else {
                        EditCommand::SetTempo { milli_bpm }
                    })
                    .map_err(|e| e.to_string())?;
            }
            _ => return Err(format!("Commande inconnue : {command}")),
        }
        self.queue_update(a)
    }
    fn selected_clip_info(&self) -> String {
        let d = &self.controller.snapshot().document;
        let Some(c) = self
            .selected
            .parse::<u64>()
            .ok()
            .and_then(|n| d.clip(ClipId::new(n)))
        else {
            return "Sélectionner un clip. Sélection, armement et audition sont indépendants."
                .into();
        };
        let track = match d.clip_context(c.id()) {
            Some(studio_domain::ClipContext::Arrangement { track, .. })
            | Some(studio_domain::ClipContext::Launcher { track, .. }) => track,
            None => return "Contexte du clip absent".into(),
        };
        let authority = self
            .audio
            .launcher_snapshot
            .and_then(|c| {
                c.snapshot
                    .tracks
                    .into_iter()
                    .flatten()
                    .find(|s| s.track == track.get())
            })
            .map(|s| match s.authority {
                studio_realtime_contracts::TrackPlaybackAuthority::Arrangement => {
                    "arrangement".to_string()
                }
                studio_realtime_contracts::TrackPlaybackAuthority::Launcher { slot, clip } => {
                    format!("lanceur slot #{slot}, clip #{clip}")
                }
                studio_realtime_contracts::TrackPlaybackAuthority::LauncherSilent => {
                    "lanceur silencieux".to_string()
                }
            })
            .unwrap_or_else(|| "lecture non confirmée".into());
        let Some(t) = d.track(track) else {
            return "Piste absente".into();
        };
        let rounding = match (self.audio_rate, c.source_offset(), d.clip_context(c.id())) {
            (Some(rate), Some(_), Some(context)) if self.audio_ready => {
                let source = c
                    .asset()
                    .and_then(|id| d.asset(id))
                    .map(|a| (a.sample_rate(), a.frames()))
                    .or_else(|| {
                        c.take_set()
                            .and_then(|id| d.take_set(id))
                            .map(|t| (t.sample_rate(), t.length()))
                    });
                let start = match context {
                    studio_domain::ClipContext::Arrangement { start, .. } => start,
                    studio_domain::ClipContext::Launcher { .. } => BeatTime::ZERO,
                };
                source
                    .and_then(|(source_rate, frames)| {
                        studio_graph_compiler::audio_clip_placement_frame(
                            start,
                            c,
                            source_rate,
                            frames,
                            rate,
                            d.tempo_milli_bpm(),
                        )
                        .ok()
                    })
                    .map(|frame| {
                        format!(
                            "Arrondi de placement sur la grille du média : {:+} frame à {rate} Hz",
                            frame - start.to_frames(rate, d.tempo_milli_bpm())
                        )
                    })
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        if let Some(pattern) = d.pattern_for_clip(c.id()) {
            let device = t.device().and_then(|id| d.device(id));
            let source = device
                .map(|device| match device.kind() {
                    studio_domain::DeviceKind::Effect { .. } => {
                        "Source instrument incompatible : effet".into()
                    }
                    studio_domain::DeviceKind::SubtractiveSynth(params) => format!(
                        "Synthétiseur {:?} #{} • filtre {:.0} Hz • ADSR {:.1}/{:.1}/{:.2}/{:.1}",
                        params.waveform,
                        device.id().get(),
                        params.cutoff_hz,
                        params.attack_ms,
                        params.decay_ms,
                        params.sustain,
                        params.release_ms
                    ),
                    studio_domain::DeviceKind::Sampler(program) => format!(
                        "Sampler #{} • source {} • root MIDI {} • {}",
                        device.id().get(),
                        d.asset(program.asset())
                            .map(|a| a.relative_path())
                            .unwrap_or("absente"),
                        program.params().root_key,
                        if program.params().looping {
                            "boucle jusqu'à fin de note"
                        } else {
                            "lecture unique"
                        }
                    ),
                    studio_domain::DeviceKind::DrumRack(pads) => format!(
                        "Batterie #{} • {} pads • {} notes non mappées\n{}",
                        device.id().get(),
                        pads.len(),
                        pattern
                            .notes()
                            .iter()
                            .filter(|n| !pads.iter().any(|p| p.note() == n.key()))
                            .count(),
                        pads.iter()
                            .map(|p| format!(
                                "{} : MIDI {} → {}",
                                p.name(),
                                p.note(),
                                d.asset(p.program().asset())
                                    .map(|a| a.relative_path())
                                    .unwrap_or("absente")
                            ))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ),
                })
                .unwrap_or_else(|| "Device absent".into());
            return format!(
                "Clip #{} • pattern indépendant #{}\n{} : {} notes • autorité {}\n{}\nVélocité × gain clip {:.2} → {} → gain piste {:.2} / pan {:.2}{} → Master stéréo\n{}",
                c.id().get(),
                pattern.id().get(),
                pattern.name(),
                pattern.notes().len(),
                authority,
                source,
                c.gain(),
                t.name(),
                t.gain(),
                t.pan(),
                if t.muted() { " • MUET" } else { "" },
                self.live_midi_summary
            );
        }
        if let Some(id) = c.take_set()
            && let Some(set) = d.take_set(id)
        {
            let shared = d
                .clips()
                .iter()
                .filter(|clip| clip.take_set() == Some(id))
                .map(|clip| format!("#{}", clip.id().get()))
                .collect::<Vec<_>>();
            return format!(
                "Clip #{} • comp #{} : {} prises / {} régions à {} Hz\nPortée des choix : {}. Fondus, gain, trim et reverse locaux à cette instance.\nSources immuables → comp → fondus → gain clip {:.2} → {} et ses inserts\n{}",
                c.id().get(),
                id.get(),
                set.lanes().len(),
                set.regions().len(),
                set.sample_rate(),
                shared.join(", "),
                c.gain(),
                t.name(),
                rounding
            );
        }
        format!(
            "Clip #{} • édition locale indépendante\nSource : {}\nOffset {} • {} frames à {} Hz\nGain clip {:.2}{} → fondus → {} → gain piste {:.2} / pan {:.2}{} → Master stéréo\nFondus entrée {:.3} / sortie {:.3} beats\n{}",
            c.id().get(),
            c.asset()
                .and_then(|id| d.asset(id))
                .map(|a| a.relative_path())
                .unwrap_or("absente"),
            c.source_offset().map(|f| f.0).unwrap_or(0),
            c.source_length().map(|f| f.0).unwrap_or(0),
            c.asset()
                .and_then(|id| d.asset(id))
                .map(|a| a.sample_rate())
                .unwrap_or(0),
            c.gain(),
            if c.reverse() {
                " • lecture inversée"
            } else {
                ""
            },
            t.name(),
            t.gain(),
            t.pan(),
            if t.muted() { " • MUET" } else { "" },
            c.fade_in().ticks() as f64 / TICKS_PER_BEAT as f64,
            c.fade_out().ticks() as f64 / TICKS_PER_BEAT as f64,
            rounding
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_application::{JournalReceipt, SaveReceipt};
    use studio_project_worker::{JobContext, WorkerServices};
    struct Fake;
    impl WorkerServices for Fake {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("fake independent fixture".into())
        }
    }
    fn session() -> Session {
        Session::new("fixture".into(), ProjectWorker::with_services(Fake))
    }
    fn saved(s: &mut Session, id: u64, revision: u64, durable: bool) -> bool {
        s.jobs.insert(id, Intent::Save);
        let mut tag = s.tag();
        tag.revision = ProjectRevision(revision);
        s.handle_result(JobResult {
            id,
            tag,
            output: Ok(JobOutput::Saved(SaveReceipt {
                revision: ProjectRevision(revision),
                manifest_path: "manifest".into(),
                durable,
            })),
        })
    }
    #[test]
    fn older_save_cannot_clear_newer_dirty_document_or_move_receipt_backwards() {
        let mut s = session();
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 121000 })
            .unwrap();
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 122000 })
            .unwrap();
        s.dirty = true;
        saved(&mut s, 1, 1, true);
        assert!(s.dirty);
        assert_eq!(s.saved_revision, Some(ProjectRevision(1)));
        saved(&mut s, 2, 2, false);
        assert!(s.dirty);
        saved(&mut s, 3, 2, true);
        assert!(!s.dirty);
        saved(&mut s, 4, 1, true);
        assert_eq!(s.saved_revision, Some(ProjectRevision(2)));
    }
    #[test]
    fn stale_session_does_not_replace_project_or_apply_save_receipt() {
        let mut s = session();
        s.dirty = true;
        s.generation = 7;
        s.jobs.insert(1, Intent::Save);
        let mut tag = s.tag();
        tag.session = 6;
        s.handle_result(JobResult {
            id: 1,
            tag,
            output: Ok(JobOutput::Saved(SaveReceipt {
                revision: ProjectRevision(0),
                manifest_path: "manifest".into(),
                durable: true,
            })),
        });
        assert!(s.dirty);
        assert_eq!(s.saved_revision, None);
        assert_eq!(s.controller.snapshot().document.name(), "Nouveau projet");
    }
    #[test]
    fn stale_epoch_and_revision_never_activate_or_publish_plan() {
        let mut s = session();
        s.audio_rate = Some(48000);
        s.epoch = EngineEpoch(4);
        for tag in [
            JobTag {
                epoch: EngineEpoch(3),
                ..s.tag()
            },
            JobTag {
                revision: ProjectRevision(1),
                ..s.tag()
            },
            JobTag {
                session: 1,
                ..s.tag()
            },
            JobTag {
                sample_rate: 44100,
                ..s.tag()
            },
        ] {
            let p = studio_audio_engine::RenderPlan::new(
                tag.revision,
                tag.epoch,
                tag.sample_rate,
                vec![],
            )
            .unwrap();
            s.accept_plan(tag, p);
            assert!(s.audio.control.is_none());
            assert!(!s.audio_ready);
        }
    }
    #[test]
    fn saturation_rejects_command_before_domain_undo_or_dirty_mutation() {
        let mut s = session();
        let reservations: Vec<_> = (0..8).map(|_| s.reserve().unwrap()).collect();
        let before = s.controller.snapshot().clone();
        assert!(s.dispatch("transport.tempo", "", 123.0, 0.0).is_err());
        assert_eq!(s.controller.snapshot(), &before);
        assert!(!s.controller.can_undo());
        assert!(!s.dirty);
        drop(reservations);
        s.dispatch("transport.tempo", "", 123.0, 0.0).unwrap();
        assert!(s.dirty);
        assert_eq!(s.document_revision(), 1);
    }
    #[test]
    fn reversed_journal_receipts_keep_monotone_durable_watermark() {
        let mut s = session();
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 121000 })
            .unwrap();
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 122000 })
            .unwrap();
        s.dirty = true;
        for revision in [2, 1] {
            let id = revision;
            s.jobs.insert(id, Intent::Update);
            let mut tag = s.tag();
            tag.revision = ProjectRevision(revision);
            s.handle_result(JobResult {
                id,
                tag,
                output: Ok(JobOutput::Updated {
                    journal: Ok(JournalReceipt {
                        revision: ProjectRevision(revision),
                        sequence: revision,
                        durable: true,
                    }),
                    plan: None,
                }),
            });
        }
        assert_eq!(s.journal_revision, Some(ProjectRevision(2)));
        assert!(s.dirty);
        assert_eq!(s.saved_revision, None);
    }
    #[test]
    fn selection_keeps_project_revision_and_projection_identical() {
        let mut s = session();
        let mut d = studio_domain::ProjectDocument::new("Exact large identity");
        d.create_instrument_clip(
            "Notes".into(),
            BeatTime::ZERO,
            BeatTime::from_ticks(4 * TICKS_PER_BEAT),
            studio_domain::SynthParameters::default(),
        )
        .unwrap();
        let mut value = serde_json::to_value(d).unwrap();
        let large = u64::MAX - 20; // Leave the domain’s identifier reservation headroom.
        value["clips"][0]["id"] = serde_json::json!(large);
        value["placements"][0]["clip"] = serde_json::json!(large);
        value["next_id"] = serde_json::json!(large + 1);
        s.controller = ProjectController::new(serde_json::from_value(value).unwrap()).unwrap();
        let before = s.projection();
        s.dispatch("select", &large.to_string(), 0.0, 0.0).unwrap();
        assert_eq!(s.selected, large.to_string());
        assert_eq!(s.projection(), before);
        assert_eq!(s.document_revision(), 0);
        // An absent identity is cleared, never retargeted to this valid clip.
        s.dispatch("select", &(large - 1).to_string(), 0.0, 0.0)
            .unwrap();
        assert!(s.selected.is_empty());
        assert_eq!(s.projection(), before);
        assert_eq!(s.document_revision(), 0);
    }
    #[test]
    fn worker_failure_after_edit_keeps_document_history_and_dirty() {
        let mut s = session();
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 121000 })
            .unwrap();
        s.dirty = true;
        let before = s.controller.snapshot().clone();
        s.jobs.insert(1, Intent::Update);
        s.handle_result(JobResult {
            id: 1,
            tag: s.tag(),
            output: Err("disk full fixture".into()),
        });
        assert_eq!(s.controller.snapshot(), &before);
        assert!(s.controller.can_undo());
        assert!(s.dirty);
        assert!(s.status.contains("Édition conservée"));
        assert_eq!(s.journal_revision, None);
    }
    #[test]
    fn opening_cannot_discard_a_pending_import_without_a_visible_edit_yet() {
        let mut s = session();
        s.dispatch("project.import", "source.wav", 0.0, 0.0)
            .unwrap();
        let generation = s.generation;
        assert!(!s.dirty);
        assert!(s.request_open("another-project".into(), false).is_err());
        assert_eq!(s.generation, generation);
        assert_eq!(s.jobs.len(), 1);
    }
    #[test]
    fn clip_commands_change_only_the_selected_instance_and_invalid_numbers_do_not_edit() {
        let mut s = session();
        let asset = studio_domain::MediaAsset::new(
            studio_domain::AssetId::new(1),
            "a".repeat(64),
            format!("media/{}.wav", "a".repeat(64)),
            48000,
            2,
            studio_realtime_contracts::SourceFrame(192000),
        )
        .unwrap();
        s.controller
            .execute(EditCommand::ImportAudio {
                asset,
                name: "Original".into(),
                start: BeatTime::ZERO,
            })
            .unwrap();
        let id = s.controller.snapshot().document.clips()[0]
            .id()
            .get()
            .to_string();
        let initial = s.controller.snapshot().clone();
        for (command, first, second) in [
            ("clip.move", f64::NAN, 0.0),
            ("clip.trim", f64::NAN, 0.0),
            ("clip.properties", f64::NAN, 0.0),
            ("clip.properties", 1.0, f64::NAN),
        ] {
            assert!(s.dispatch(command, &id, first, second).is_err());
            assert_eq!(s.controller.snapshot(), &initial);
        }
        s.dispatch("clip.duplicate", &id, 8.0, 0.0).unwrap();
        let copied = s.selected.clone();
        assert_ne!(copied, id);
        s.dispatch("clip.trim", &copied, 0.25, 0.0).unwrap();
        s.dispatch("clip.properties", &copied, 0.5, 1.0).unwrap();
        let d = &s.controller.snapshot().document;
        assert_eq!(&d.clips()[0], &initial.document.clips()[0]);
        assert_eq!(d.clips()[1].source_offset().unwrap().0, 6000);
        assert_eq!(d.clips()[1].gain(), 0.5);
        assert!(d.clips()[1].reverse());
        s.dispatch("edit.undo", "", 0.0, 0.0).unwrap();
        assert!(!s.controller.snapshot().document.clips()[1].reverse());
        s.dispatch("edit.redo", "", 0.0, 0.0).unwrap();
        assert!(s.controller.snapshot().document.clips()[1].reverse());
    }
    #[test]
    fn failed_identity_source_cannot_write_a_placeholder_project() {
        let mut s = session();
        s.creation_error = Some("identité indisponible".into());
        let initial = s.controller.snapshot().clone();
        for command in [
            "project.save",
            "project.import",
            "project.export",
            "transport.tempo",
        ] {
            assert!(s.dispatch(command, "fixture", 123.0, 0.0).is_err());
        }
        assert_eq!(s.controller.snapshot(), &initial);
        assert!(s.jobs.is_empty());
    }
    #[test]
    fn asynchronous_close_finishes_pending_import_and_journal_before_allowing_exit() {
        use studio_application::ProjectRepository;
        let root = std::env::temp_dir().join(format!(
            "studio-session-close-{}-{}",
            std::process::id(),
            session().controller.snapshot().document.id().get()
        ));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.wav");
        studio_media::write_wav(&source, 48000, &vec![[0.2, -0.2]; 4800]).unwrap();
        let project = root.join("project");
        let mut s = Session::new(project.clone(), ProjectWorker::new());
        s.dispatch("project.import", source.to_str().unwrap(), 0.0, 0.0)
            .unwrap();
        s.dispatch("project.close", "", 0.0, 0.0).unwrap();
        assert!(s.busy);
        assert!(s.dispatch("transport.tempo", "", 124.0, 0.0).is_err());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.busy {
            s.poll();
            assert!(std::time::Instant::now() < deadline, "shutdown timeout");
            std::thread::yield_now();
        }
        assert_eq!(s.controller.snapshot().document.clips().len(), 1);
        assert_eq!(s.journal_revision, Some(ProjectRevision(1)));
        let recovered = studio_project_store::DirectoryRepository::new()
            .load(&project)
            .unwrap();
        assert_eq!(&recovered, s.controller.snapshot());
        assert_eq!(
            std::fs::read(&source).unwrap(),
            std::fs::read(project.join(recovered.document.assets()[0].relative_path())).unwrap()
        );
        drop(s);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn close_finishes_atomic_rack_import_and_preserves_pad_media_and_durable_undo() {
        use studio_application::ProjectRepository;
        let root = std::env::temp_dir().join(format!(
            "studio-session-rack-close-{}-{}",
            std::process::id(),
            session().controller.snapshot().document.id().get()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut sources = Vec::new();
        for i in 0..3 {
            let path = root.join(format!("pad-{i}.wav"));
            studio_media::write_wav(&path, 44100, &vec![[0.1 * (i + 1) as f32; 2]; 128]).unwrap();
            sources.push(path);
        }
        let project = root.join("project");
        let mut s = Session::new(project.clone(), ProjectWorker::new());
        s.import_samples(true, sources.clone()).unwrap();
        assert_eq!(s.document_revision(), 0);
        assert!(s.request_open("other-project".into(), false).is_err());
        s.dispatch("project.close", "", 0.0, 0.0).unwrap();
        assert!(
            s.edit_sample("1", "", studio_domain::SampleParameters::default())
                .is_err()
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.busy {
            s.poll();
            assert!(
                std::time::Instant::now() < deadline,
                "rack shutdown timeout"
            );
            std::thread::yield_now();
        }
        let recovered = studio_project_store::DirectoryRepository::new()
            .load(&project)
            .unwrap();
        assert_eq!(&recovered, s.controller.snapshot());
        assert_eq!(s.journal_revision, Some(ProjectRevision(1)));
        assert_eq!(recovered.document.tracks().len(), 1);
        assert_eq!(recovered.document.patterns().len(), 1);
        let studio_domain::DeviceKind::DrumRack(pads) = recovered.document.devices()[0].kind()
        else {
            panic!("rack")
        };
        assert_eq!(pads.len(), 3);
        for (i, pad) in pads.iter().enumerate() {
            assert_eq!(pad.note(), 36 + i as u8);
            let asset = recovered.document.asset(pad.program().asset()).unwrap();
            assert_eq!(
                std::fs::read(&sources[i]).unwrap(),
                std::fs::read(project.join(asset.relative_path())).unwrap()
            );
        }
        assert!(s.controller.undo());
        assert!(s.controller.snapshot().document.tracks().is_empty());
        for asset in recovered.document.assets() {
            assert!(project.join(asset.relative_path()).is_file());
        }
        assert!(s.controller.redo());
        assert_eq!(s.controller.snapshot().document, recovered.document);
        drop(s);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn initial_save_failure_retains_unsaved_state_until_a_durable_receipt() {
        let mut s = session();
        assert!(!s.dirty);
        s.dispatch("project.save", "", 0.0, 0.0).unwrap();
        assert!(s.dirty);
        let id = *s.jobs.keys().next().unwrap();
        s.handle_result(JobResult {
            id,
            tag: s.tag(),
            output: Err("disk full fixture".into()),
        });
        assert!(s.dirty);
        assert_eq!(s.saved_revision, None);
    }
    #[test]
    fn opening_a_valid_record_does_not_invent_a_new_durable_acknowledgement() {
        for recovered in [false, true] {
            let mut s = session();
            s.closing = true; // This unit case does not start a hardware backend.
            let mut snapshot = s.controller.snapshot().clone();
            snapshot.revision = ProjectRevision(5);
            s.jobs.insert(
                1,
                Intent::Open {
                    dir: "fixture".into(),
                    skip_save: false,
                },
            );
            assert!(s.handle_result(JobResult {
                id: 1,
                tag: s.tag(),
                output: Ok(JobOutput::Opened {
                    recovery: Some(Box::new(studio_application::RecoveryReceipt {
                        snapshot,
                        sequence: 1,
                        recovered,
                        incomplete_tail: false,
                    })),
                    waveforms: Waveforms::new(),
                }),
            }));
            assert_eq!(s.loaded_revision, Some(ProjectRevision(5)));
            assert_eq!(s.saved_revision, None);
            assert_eq!(s.journal_revision, None);
            assert_eq!(s.dirty, recovered);
        }
    }
}
