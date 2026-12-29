//! Bounded project I/O executor. No Qt/JACK handles enter this worker.
//!
//! A credit covers a queued/running request and its unconsumed result. Reserve
//! before mutating the document. GUI methods never wait or join. One worker
//! serializes disk operations; cancellation is cooperative between media tasks.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
};
use studio_application::{JournalReceipt, ProjectRepository, RecoveryReceipt, SaveReceipt};
use studio_audio_engine::RenderPlan;
use studio_domain::{MediaAsset, NotePatternInput, ProjectDocument, ProjectSnapshot};
use studio_graph_compiler::RenderReceipt;
pub use studio_midi_file::{
    ExportPrecision, ExportReport, ExportSpec, ImportPolicy, ImportReport, ParsedMidi,
};
pub use studio_project_store::ImportEstimate;
use studio_project_store::{DirectoryRepository, ImportBudget, ProjectLease};
use studio_realtime_contracts::{EngineEpoch, ProjectRevision};
mod audio_import;
mod file_output;
#[cfg(test)]
mod lease_tests;

pub const JOB_CAPACITY: usize = 8;
pub type Waveforms = HashMap<String, Vec<(f32, f32)>>;

/// Mirror the controller's per-asset stereo accounting without media I/O.
/// Saturation leaves a malformed document over budget, never below it.
pub fn existing_decoded_bytes(document: &ProjectDocument) -> u64 {
    document.assets().iter().fold(0_u64, |total, asset| {
        total.saturating_add(asset.frames().0.saturating_mul(8))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobTag {
    pub session: u64,
    pub revision: ProjectRevision,
    pub epoch: EngineEpoch,
    pub sample_rate: u32,
}
impl JobTag {
    /// Prepared plans are usable only for this exact document and engine era.
    pub fn matches(self, current: Self) -> bool {
        self == current
    }
}

pub enum Task {
    AnalyzeMaster {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        request: studio_graph_compiler::mastering::Request,
    },
    RenderMaster {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        plan: Box<studio_graph_compiler::mastering::Plan>,
        options: studio_graph_compiler::RenderOptions,
        output: PathBuf,
    },
    CreateProject {
        parent: PathBuf,
        name: String,
        previous_id: studio_domain::ProjectId,
        identity: Box<dyn studio_application::ProjectIdentitySource + Send>,
    },
    Open {
        dir: PathBuf,
        allow_missing: bool,
    },
    Import {
        dir: PathBuf,
        source: PathBuf,
    },
    /// Finalized capture; validate/copy immutable float WAV without decoding the
    /// complete take into RAM. The controller applies placement after this receipt.
    PublishRecording {
        dir: PathBuf,
        source: PathBuf,
    },
    /// Metadata-only estimate. No project or media files are created.
    EstimateAudioImport {
        dir: PathBuf,
        sources: Vec<PathBuf>,
    },
    ImportAudioBatch {
        dir: PathBuf,
        sources: Vec<PathBuf>,
        existing_decoded_bytes: u64,
    },
    /// An existing track reuses the loaded document's matching media.
    TrackAudioBatch {
        dir: PathBuf,
        sources: Vec<PathBuf>,
        existing_decoded_bytes: u64,
        known_hashes: HashSet<String>,
        estimate: bool,
    },
    ImportAudioFiles {
        dir: PathBuf,
        sources: Vec<PathBuf>,
    },
    ImportSamples {
        dir: PathBuf,
        sources: Vec<PathBuf>,
    },
    ImportMidi {
        source: PathBuf,
        policy: ImportPolicy,
    },
    ExportMidi {
        pattern: NotePatternInput,
        spec: ExportSpec,
        output: PathBuf,
    },
    Save {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
    },
    Update {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        rate: Option<u32>,
        cursor: i64,
        epoch: EngineEpoch,
    },
    Prepare {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        rate: u32,
        epoch: EngineEpoch,
    },
    NormalizeClip {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        clip: studio_domain::ClipId,
        rate: u32,
    },
    Freeze {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        track: studio_domain::TrackId,
        rate: u32,
    },
    RenderConfigured {
        mix_rate: u32,
        stems: bool,
        peak_ceiling: bool,
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        output: PathBuf,
        options: studio_graph_compiler::RenderOptions,
    },
    PreparePortableCopy {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        destination: PathBuf,
    },
    Render {
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        output: PathBuf,
        rate: u32,
    },
}

pub enum JobOutput {
    Master(Box<studio_graph_compiler::mastering::Analysis>),
    /// Only the desktop worker transfers project ownership. An ignored, stale
    /// or rejected result releases the candidate without touching the old one.
    Leased {
        lease: ProjectLease,
        project: Box<JobOutput>,
    },
    ProjectCreated {
        snapshot: Box<ProjectSnapshot>,
        receipt: SaveReceipt,
    },
    Opened {
        // Prepared and dropped on non-RT workers/control only. Keep other
        // results small as the versioned project document grows.
        recovery: Option<Box<RecoveryReceipt>>,
        waveforms: Waveforms,
    },
    Imported {
        asset: MediaAsset,
        waveform: Vec<(f32, f32)>,
    },
    ClipGain(f32),
    ImportEstimated(ImportEstimate),
    AudioFilesImported {
        files: Vec<ImportedSample>,
    },
    SamplesImported {
        samples: Vec<ImportedSample>,
    },
    MidiImported(ParsedMidi),
    MidiExported {
        report: ExportReport,
        output: PathBuf,
    },
    Saved(SaveReceipt),
    Updated {
        journal: Result<JournalReceipt, String>,
        plan: Option<Result<RenderPlan, String>>,
    },
    Prepared(RenderPlan),
    PortableCopyPrepared(studio_project_store::PortableCopyReceipt),
    Frozen(MediaAsset),
    StemsRendered {
        revision: ProjectRevision,
        count: usize,
        output: PathBuf,
    },
    Rendered {
        receipt: RenderReceipt,
        output: PathBuf,
    },
}
/// Validated immutable WAV copies. No document edits occur before the whole batch succeeds.
pub struct ImportedSample {
    pub asset: MediaAsset,
    pub waveform: Vec<(f32, f32)>,
    pub name: String,
}

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
}
#[derive(Clone)]
pub struct JobHandle {
    id: u64,
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    prepare_cancel: Arc<AtomicBool>,
}
impl JobHandle {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        self.prepare_cancel.store(true, Ordering::Release);
    }
    /// (0,0) denotes preparation, never simulated render progress.
    pub fn progress(&self) -> (u64, u64) {
        let total = self.progress.total.load(Ordering::Acquire);
        (self.progress.done.load(Ordering::Acquire).min(total), total)
    }
    pub fn fraction(&self) -> f64 {
        let (done, total) = self.progress();
        if total == 0 {
            0.0
        } else {
            done as f64 / total as f64
        }
    }
}

/// Each admitted job retains its directory even if the GUI is destroyed while
/// the disk operation finishes. No GUI state enters the worker.
pub struct JobContext {
    handle: JobHandle,
    lease: Option<ProjectLease>,
}
impl JobContext {
    pub fn cancellation(&self) -> &AtomicBool {
        &self.handle.cancel
    }
    pub fn preparation_cancellation(&self) -> &AtomicBool {
        &self.handle.prepare_cancel
    }
    pub fn is_cancelled(&self) -> bool {
        self.handle.cancel.load(Ordering::Acquire)
    }
    pub fn report_progress(&self, done: u64, total: u64) {
        self.handle.progress.total.store(total, Ordering::Release);
        self.handle
            .progress
            .done
            .store(done.min(total), Ordering::Release);
    }
}

pub trait WorkerServices: Send + 'static {
    fn execute(&mut self, task: Task, context: &JobContext) -> Result<JobOutput, String>;
}

pub struct LocalServices {
    repository: DirectoryRepository,
    exclusive: bool,
}
impl Default for LocalServices {
    fn default() -> Self {
        Self {
            repository: DirectoryRepository::new(),
            exclusive: false,
        }
    }
}
// Full resolution is projected only for the selected audio clip.
const WAVEFORM_BINS: usize = 4096;
impl WorkerServices for LocalServices {
    fn execute(&mut self, task: Task, context: &JobContext) -> Result<JobOutput, String> {
        if context.is_cancelled() {
            return Err("Opération annulée".into());
        }
        if self.exclusive {
            match &task {
                Task::CreateProject { .. } => {} // locked before publication
                Task::Open { dir, allow_missing } => {
                    let lease = ProjectLease::acquire(dir, *allow_missing, context.lease.as_ref())
                        .map_err(|e| e.to_string())?;
                    let project =
                        if *allow_missing && !lease.has_project().map_err(|e| e.to_string())? {
                            JobOutput::Opened {
                                recovery: None,
                                waveforms: Waveforms::new(),
                            }
                        } else {
                            self.run(
                                Task::Open {
                                    dir: dir.clone(),
                                    allow_missing: false,
                                },
                                context,
                            )?
                        };
                    lease.verify(dir).map_err(|e| e.to_string())?;
                    return Ok(JobOutput::Leased {
                        lease,
                        project: Box::new(project),
                    });
                }
                Task::ImportMidi { .. } | Task::ExportMidi { .. } => {}
                Task::Import { dir, .. }
                | Task::PublishRecording { dir, .. }
                | Task::EstimateAudioImport { dir, .. }
                | Task::ImportAudioBatch { dir, .. }
                | Task::TrackAudioBatch { dir, .. }
                | Task::ImportAudioFiles { dir, .. }
                | Task::ImportSamples { dir, .. }
                | Task::Save { dir, .. }
                | Task::Update { dir, .. }
                | Task::Prepare { dir, .. }
                | Task::NormalizeClip { dir, .. }
                | Task::Freeze { dir, .. }
                | Task::AnalyzeMaster { dir, .. }
                | Task::RenderMaster { dir, .. }
                | Task::RenderConfigured { dir, .. }
                | Task::PreparePortableCopy { dir, .. }
                | Task::Render { dir, .. } => {
                    let lease = context
                        .lease
                        .as_ref()
                        .ok_or("Aucun projet ouvert en écriture")?;
                    if let Err(e) = lease.verify(dir) {
                        if matches!(task, Task::Update { .. }) {
                            return Ok(JobOutput::Updated {
                                journal: Err(e.to_string()),
                                plan: None,
                            });
                        }
                        return Err(e.to_string());
                    }
                }
            }
        }
        self.run(task, context)
    }
}
impl LocalServices {
    fn run(&mut self, task: Task, context: &JobContext) -> Result<JobOutput, String> {
        match task {
            Task::CreateProject {
                parent,
                name,
                previous_id,
                identity,
            } => {
                // Both the platform entropy source and disk access stay off the GUI.
                let document = studio_application::create_document(name, identity.as_ref())
                    .map_err(|e| e.to_string())?;
                if document.id() == previous_id {
                    return Err("Nouvelle identité de projet indisponible".into());
                }
                let snapshot = ProjectSnapshot {
                    revision: ProjectRevision(0),
                    document,
                };
                let (receipt, lease) = self
                    .repository
                    .create_empty_project_leased(&parent, &snapshot, context.cancellation())
                    .map_err(|e| e.to_string())?;
                let project = JobOutput::ProjectCreated {
                    snapshot: Box::new(snapshot),
                    receipt,
                };
                if self.exclusive {
                    Ok(JobOutput::Leased {
                        lease,
                        project: Box::new(project),
                    })
                } else {
                    Ok(project)
                }
            }
            Task::Open { dir, allow_missing } => {
                if allow_missing
                    && !dir
                        .join("project.json")
                        .try_exists()
                        .map_err(|e| e.to_string())?
                    && !dir
                        .join("journal.bin")
                        .try_exists()
                        .map_err(|e| e.to_string())?
                {
                    return Ok(JobOutput::Opened {
                        recovery: None,
                        waveforms: Waveforms::new(),
                    });
                }
                let recovery = self.repository.recover(&dir).map_err(|e| e.to_string())?;
                let mut waveforms = Waveforms::new();
                for asset in recovery.snapshot.document.assets() {
                    if context.is_cancelled() {
                        return Err("Opération annulée".into());
                    }
                    if let Ok(path) = studio_graph_compiler::checked_media_path(&dir, asset)
                        && let Ok(mut file) = std::os::unix::fs::OpenOptionsExt::custom_flags(
                            std::fs::OpenOptions::new().read(true),
                            0x20000 | 0x800,
                        )
                        .open(path)
                        && let Ok(scan) =
                            studio_media::inspect_import_wav(&mut file, WAVEFORM_BINS, &|| {
                                context.is_cancelled()
                            })
                        && scan.hash == asset.hash()
                    {
                        waveforms.insert(asset.hash().into(), scan.waveform);
                    }
                    if context.is_cancelled() {
                        return Err("Opération annulée".into());
                    }
                }
                Ok(JobOutput::Opened {
                    recovery: Some(Box::new(recovery)),
                    waveforms,
                })
            }
            Task::Import { dir, source } => {
                let mut files = audio_import::clips(
                    &self.repository,
                    &dir,
                    &[source],
                    ImportBudget::PerItem(0),
                    context,
                )?;
                let ImportedSample {
                    asset, waveform, ..
                } = files.remove(0);
                Ok(JobOutput::Imported { asset, waveform })
            }
            Task::PublishRecording { dir, source } => {
                let asset = self
                    .repository
                    .publish_recorded_wav(&dir, &source)
                    .map_err(|e| e.to_string())?;
                let waveform = studio_media::waveform_wav_expected(
                    &dir.join(asset.relative_path()),
                    studio_media::WavExpectation {
                        sample_rate: asset.sample_rate(),
                        channels: asset.channels(),
                        frames: asset.frames().0,
                    },
                    WAVEFORM_BINS,
                    context.cancellation(),
                )?;
                Ok(JobOutput::Imported { asset, waveform })
            }
            Task::EstimateAudioImport { dir, sources } => self
                .repository
                .estimate_audio_import(&dir, &sources, &|| context.is_cancelled())
                .map(JobOutput::ImportEstimated)
                .map_err(|e| e.to_string()),
            Task::ImportAudioBatch {
                dir,
                sources,
                existing_decoded_bytes,
            } => audio_import::clips(
                &self.repository,
                &dir,
                &sources,
                ImportBudget::PerItem(existing_decoded_bytes),
                context,
            )
            .map(|files| JobOutput::AudioFilesImported { files }),
            Task::TrackAudioBatch {
                dir,
                sources,
                existing_decoded_bytes,
                known_hashes,
                estimate,
            } => {
                if estimate {
                    self.repository
                        .estimate_track_audio_import(&dir, &sources, &known_hashes, &|| {
                            context.is_cancelled()
                        })
                        .map(JobOutput::ImportEstimated)
                        .map_err(|e| e.to_string())
                } else {
                    audio_import::clips(
                        &self.repository,
                        &dir,
                        &sources,
                        ImportBudget::ExistingTrack {
                            existing: existing_decoded_bytes,
                            known: &known_hashes,
                        },
                        context,
                    )
                    .map(|files| JobOutput::AudioFilesImported { files })
                }
            }
            Task::ImportAudioFiles { dir, sources } => audio_import::clips(
                &self.repository,
                &dir,
                &sources,
                ImportBudget::PerItem(0),
                context,
            )
            .map(|files| JobOutput::AudioFilesImported { files }),
            Task::ImportSamples { dir, sources } => {
                audio_import::samples(&self.repository, &dir, &sources, context)
                    .map(|samples| JobOutput::SamplesImported { samples })
            }
            Task::ImportMidi { source, policy } => {
                let bytes = studio_media::read_small_source(
                    &source,
                    studio_midi_file::MAX_SMF_BYTES,
                    context.cancellation(),
                )?;
                studio_midi_file::parse_smf(&bytes, policy, context.cancellation())
                    .map(JobOutput::MidiImported)
            }
            Task::ExportMidi {
                pattern,
                spec,
                output,
            } => {
                let encoded =
                    studio_midi_file::encode_pattern(&pattern, spec, context.cancellation())?;
                file_output::write_new_bytes(
                    &output,
                    &encoded.bytes,
                    context.cancellation(),
                    |done, total| context.report_progress(done, total),
                )?;
                Ok(JobOutput::MidiExported {
                    report: encoded.report,
                    output,
                })
            }
            Task::Save { dir, snapshot } => self
                .repository
                .save(&dir, &snapshot)
                .map(JobOutput::Saved)
                .map_err(|e| e.to_string()),
            Task::Update {
                dir,
                snapshot,
                rate,
                cursor,
                epoch,
            } => {
                let journal = self
                    .repository
                    .append_snapshot(&dir, &snapshot)
                    .map_err(|e| e.to_string());
                // A failed journal does not discard the visible edit or suppress
                // an independent audio preparation. Its durability stays unconfirmed.
                let plan = if context.preparation_cancellation().load(Ordering::Acquire) {
                    None
                } else {
                    rate.map(|rate| {
                        let mut plan = studio_graph_compiler::compile_with_cancel(
                            &snapshot,
                            &dir,
                            rate,
                            epoch,
                            context.preparation_cancellation(),
                        )?;
                        plan.prime_cursor(cursor, context.preparation_cancellation())?;
                        Ok(plan)
                    })
                };
                Ok(JobOutput::Updated { journal, plan })
            }
            Task::Prepare {
                dir,
                snapshot,
                rate,
                epoch,
            } => studio_graph_compiler::compile_with_cancel(
                &snapshot,
                &dir,
                rate,
                epoch,
                context.preparation_cancellation(),
            )
            .map(JobOutput::Prepared),
            Task::PreparePortableCopy {
                dir,
                snapshot,
                destination,
            } => self
                .repository
                .prepare_portable_copy(
                    &dir,
                    &snapshot,
                    &destination,
                    context.cancellation(),
                    |done, total| context.report_progress(done, total),
                )
                .map(JobOutput::PortableCopyPrepared)
                .map_err(|e| e.to_string()),
            Task::NormalizeClip {
                dir,
                snapshot,
                clip,
                rate,
            } => studio_graph_compiler::clip_peak_gain(
                &snapshot.document,
                clip,
                &dir,
                rate,
                context.cancellation(),
            )
            .map(JobOutput::ClipGain),
            Task::Freeze {
                dir,
                snapshot,
                track,
                rate,
            } => studio_graph_compiler::freeze_track(
                &snapshot,
                &dir,
                track,
                rate,
                context.cancellation(),
                |done, total| context.report_progress(done, total),
                |temp| {
                    self.repository
                        .publish_recorded_wav(&dir, temp)
                        .map_err(|e| e.to_string())
                },
            )
            .map(JobOutput::Frozen),
            Task::AnalyzeMaster {
                dir,
                snapshot,
                request,
            } => {
                let analysis = studio_graph_compiler::mastering::analyze(
                    &snapshot,
                    &dir,
                    request,
                    context.cancellation(),
                    |done, total| context.report_progress(done, total),
                )?;
                Ok(JobOutput::Master(Box::new(analysis)))
            }
            Task::RenderMaster {
                dir,
                snapshot,
                plan,
                options,
                output,
            } => {
                let receipt = studio_graph_compiler::mastering::render(
                    &snapshot,
                    &dir,
                    &output,
                    &options,
                    &plan,
                    context.cancellation(),
                    |done, total| context.report_progress(done, total),
                )?;
                Ok(JobOutput::Rendered { receipt, output })
            }
            Task::RenderConfigured {
                mix_rate,
                stems,
                peak_ceiling,
                dir,
                snapshot,
                output,
                options,
            } => {
                if stems {
                    if peak_ceiling {
                        return Err("Le plafond de crête est réservé au mix stéréo".into());
                    }
                    let count = studio_graph_compiler::render_stems_at_rate(
                        &snapshot,
                        &dir,
                        &output,
                        mix_rate,
                        &options,
                        context.cancellation(),
                        |done, total| context.report_progress(done, total),
                    )?;
                    return Ok(JobOutput::StemsRendered {
                        revision: snapshot.revision,
                        count,
                        output,
                    });
                }
                let progress = |done, total| context.report_progress(done, total);
                let render = if peak_ceiling {
                    studio_graph_compiler::render_with_peak_ceiling_at_rate
                } else {
                    studio_graph_compiler::render_at_rate
                };
                let receipt = render(
                    &snapshot,
                    &dir,
                    &output,
                    mix_rate,
                    &options,
                    context.cancellation(),
                    progress,
                )?;
                Ok(JobOutput::Rendered { receipt, output })
            }
            Task::Render {
                dir,
                snapshot,
                output,
                rate,
            } => {
                let receipt = studio_graph_compiler::render_with_control(
                    &snapshot,
                    &dir,
                    &output,
                    rate,
                    context.cancellation(),
                    |done, total| context.report_progress(done, total),
                )?;
                // The renderer's successful commit wins over a late cancel.
                Ok(JobOutput::Rendered { receipt, output })
            }
        }
    }
}

pub struct Admission {
    credits: Arc<AtomicUsize>,
}
impl Drop for Admission {
    fn drop(&mut self) {
        self.credits.fetch_sub(1, Ordering::AcqRel);
    }
}
struct Request {
    tag: JobTag,
    task: Task,
    context: JobContext,
    admission: Admission,
}
struct Completed {
    result: JobResult,
    _admission: Admission,
}
pub struct JobResult {
    pub id: u64,
    pub tag: JobTag,
    pub output: Result<JobOutput, String>,
}

pub struct ProjectWorker {
    requests: Option<SyncSender<Request>>,
    results: Receiver<Completed>,
    credits: Arc<AtomicUsize>,
    handles: Vec<JobHandle>,
    next_id: u64,
    lease: Option<ProjectLease>,
}
impl ProjectWorker {
    /// Asynchronous GUI shutdown finishes admitted I/O/journals and skips DSP preparation.
    pub fn cancel_preparations(&self) {
        for handle in &self.handles {
            handle.prepare_cancel.store(true, Ordering::Release);
        }
    }
    pub fn new() -> Result<Self, String> {
        Self::with_services(LocalServices::default())
    }
    /// Interactive editor. A successful Open/Create returns a candidate lease.
    pub fn new_exclusive() -> Result<Self, String> {
        Self::with_services(LocalServices {
            exclusive: true,
            ..LocalServices::default()
        })
    }
    /// Called only after the session has validated and adopted the document.
    pub fn adopt_lease(&mut self, lease: ProjectLease) {
        self.lease = Some(lease);
    }
    /// Retain the same ownership until an independent recording writer ends.
    pub fn recording_lease(&self) -> Option<ProjectLease> {
        self.lease.clone()
    }
    pub fn with_services(mut services: impl WorkerServices) -> Result<Self, String> {
        let (requests, receiver) = mpsc::sync_channel::<Request>(JOB_CAPACITY);
        let (sender, results) = mpsc::sync_channel::<Completed>(JOB_CAPACITY);
        thread::Builder::new().name("studio-project-worker".into()).spawn(move || {
            while let Ok(request) = receiver.recv() {
                let Request { tag, task, context, admission } = request;
                let output = if context.is_cancelled() { Err("Opération annulée".into()) }
                    else { std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| services.execute(task, &context)))
                        .unwrap_or_else(|_| Err("Échec interne du worker ; édition conservée, durabilité non confirmée".into())) };
                let result = JobResult { id: context.handle.id, tag, output };
                drop(context);
                // <=8 credits include results, therefore the result queue has
                // room for this completion. Only this non-RT thread may block.
                if sender.send(Completed { result, _admission: admission }).is_err() { break; }
            }
        }).map_err(|e| format!("Création worker : {e}"))?;
        Ok(Self {
            requests: Some(requests),
            results,
            credits: Arc::new(AtomicUsize::new(0)),
            handles: Vec::with_capacity(JOB_CAPACITY),
            next_id: 1,
            lease: None,
        })
    }
    pub fn outstanding(&self) -> usize {
        self.credits.load(Ordering::Acquire)
    }
    /// Reserve before editing. The result queue also consumes these credits.
    pub fn reserve(&self) -> Result<Admission, String> {
        if self.requests.is_none() {
            return Err("Worker arrêté".into());
        }
        self.credits
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < JOB_CAPACITY).then_some(n + 1)
            })
            .map_err(|_| {
                "File de projets pleine : action refusée avant modification".to_string()
            })?;
        Ok(Admission {
            credits: Arc::clone(&self.credits),
        })
    }
    pub fn submit(
        &mut self,
        admission: Admission,
        tag: JobTag,
        task: Task,
    ) -> Result<JobHandle, String> {
        if !Arc::ptr_eq(&admission.credits, &self.credits) {
            return Err("Admission d'un autre worker refusée".into());
        }
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or("Identifiants de tâches épuisés")?;
        let preparing = matches!(
            &task,
            Task::Update { rate: Some(_), .. } | Task::Prepare { .. }
        );
        let handle = JobHandle {
            id,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Progress::default()),
            prepare_cancel: Arc::new(AtomicBool::new(false)),
        };
        let request = Request {
            tag,
            task,
            context: JobContext {
                handle: handle.clone(),
                lease: self.lease.clone(),
            },
            admission,
        };
        let sender = self.requests.as_ref().ok_or("Worker arrêté")?;
        match sender.try_send(request) {
            Ok(()) => {
                if preparing {
                    for previous in &self.handles {
                        previous.prepare_cancel.store(true, Ordering::Release);
                    }
                }
                self.handles.push(handle.clone());
                Ok(handle)
            }
            Err(TrySendError::Full(_)) => {
                Err("File de projets pleine ; édition conservée, relancer la préparation".into())
            }
            Err(TrySendError::Disconnected(_)) => {
                Err("Worker indisponible ; édition conservée".into())
            }
        }
    }
    /// Consume one completion and release its admission before GUI handling,
    /// so an imported asset can reserve the follow-up edit/journal/plan job.
    pub fn try_recv(&mut self) -> Option<JobResult> {
        let Completed { result, _admission } = self.results.try_recv().ok()?;
        drop(_admission);
        self.handles.retain(|handle| handle.id != result.id);
        Some(result)
    }
    pub fn cancel_all(&self) {
        for handle in &self.handles {
            handle.cancel();
        }
    }
}
impl Drop for ProjectWorker {
    fn drop(&mut self) {
        self.cancel_all();
        self.requests.take();
        // Deliberately no join: callbacks/GUI destruction never await decoder or
        // fsync. Worker owns native-free resources and releases them off RT.
    }
}
