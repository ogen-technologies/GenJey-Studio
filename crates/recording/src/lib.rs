//! Owned, non-real-time recording writer. Durable progress follows PCM and journal fsync.
mod intent;
pub mod midi;
pub use midi::{
    MidiRecordedNote, MidiRecording, MidiRecordingOutcome, MidiRecordingReceipt,
    MidiRecordingStatus, recover_midi,
};
mod intent_store;
pub use intent::{EmptyRecordingReceipt, RecordingIntent, RecordingOutcome};
mod files;
pub use files::SpoolDestination;
mod spool;
mod writer;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
};
use studio_audio_engine::{CaptureControl, CaptureReader};
use studio_realtime_contracts::{CaptureEndReason, CaptureSpec, CaptureTerminal, SourceFrame};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingPass {
    pub pass: u8,
    pub source_offset: SourceFrame,
    pub source_length: SourceFrame,
    pub destination_start: SourceFrame,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct RecordingStatus {
    /// Sample rate fixed when this take was prepared.
    pub sample_rate: u32,
    /// PCM/journal batches acknowledged after both files were synchronized.
    pub committed_batches: u64,
    pub captured: u64,
    pub written: u64,
    pub durable: u64,
    pub finished: bool,
}
#[derive(Debug)]
pub struct RecordingReceipt {
    pub passes: Vec<RecordingPass>,
    pub spec: CaptureSpec,
    pub frames: u64,
    pub durable_frames: u64,
    pub first_transport: i64,
    pub wav: PathBuf,
    pub spool: PathBuf,
    pub terminal: CaptureTerminal,
}
#[derive(Default)]
struct Progress {
    written: AtomicU64,
    durable: AtomicU64,
    committed_batches: AtomicU64,
    finished: AtomicBool,
}
/// GUI/control owner. Drop requests cancellation but never joins the I/O worker.
/// The backend must terminate its RT endpoint before destroying it, including queued starts.
pub struct Recording {
    sample_rate: u32,
    control: CaptureControl,
    progress: Arc<Progress>,
    result: Receiver<Result<RecordingOutcome, String>>,
}
impl Recording {
    pub fn spawn_planned(
        directory: impl Into<SpoolDestination>,
        reader: CaptureReader,
        intent: RecordingIntent,
    ) -> Result<Self, String> {
        intent
            .validate()
            .map_err(|e| format!("Intention de capture invalide : {e:?}"))?;
        if intent.program().spec() != reader.spec() {
            return Err("Intention et endpoint de capture incompatibles".into());
        }
        Self::spawn_inner(directory.into(), reader, Some(intent))
    }
    pub fn try_outcome(&mut self) -> Option<Result<RecordingOutcome, String>> {
        self.result.try_recv().ok()
    }
    pub fn spawn(
        directory: impl Into<SpoolDestination>,
        reader: CaptureReader,
    ) -> Result<Self, String> {
        Self::spawn_inner(directory.into(), reader, None)
    }
    fn spawn_inner(
        directory: SpoolDestination,
        reader: CaptureReader,
        intent: Option<RecordingIntent>,
    ) -> Result<Self, String> {
        reader.spec().validate().map_err(str::to_owned)?;
        let sample_rate = reader.spec().sample_rate;
        let control = reader.control();
        let progress = Arc::new(Progress::default());
        let worker_progress = progress.clone();
        let (sender, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("studio-recording".into())
            .spawn(move || {
                let result = writer::run_planned(directory, reader, &worker_progress, None, intent);
                worker_progress.finished.store(true, Ordering::Release);
                let _ = sender.send(result);
            })
            .map_err(|e| format!("Démarrage du writer de prise : {e}"))?;
        Ok(Self {
            sample_rate,
            control,
            progress,
            result,
        })
    }
    /// Monotone progress observations, not one atomic snapshot of the worker.
    pub fn status(&self) -> RecordingStatus {
        // Read downstream publications first. Acquire-durable also observes the
        // earlier written publication. The endpoint publishes captured *after*
        // enqueueing a block, so the writer can briefly overtake that atomic:
        // a written frame is necessarily accepted and therefore captured.
        let finished = self.progress.finished.load(Ordering::Acquire);
        let committed_batches = self.progress.committed_batches.load(Ordering::Acquire);
        let durable = self.progress.durable.load(Ordering::Acquire);
        let written = self.progress.written.load(Ordering::Acquire);
        let captured = self.control.captured_frames().max(written);
        RecordingStatus {
            sample_rate: self.sample_rate,
            committed_batches,
            captured,
            written,
            durable,
            finished,
        }
    }
    pub fn request_stop(&self, reason: CaptureEndReason) {
        self.control.request_stop(reason);
    }
    pub fn try_result(&mut self) -> Option<Result<RecordingReceipt, String>> {
        self.try_outcome()
            .map(|r| r.and_then(writer::legacy_receipt))
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        self.control.request_stop(CaptureEndReason::Cancelled);
    }
}
pub fn load_intent(directory: &Path) -> Result<Option<RecordingIntent>, String> {
    intent_store::load(directory)
}
/// Reads originals without repairing/truncating them; creates a fresh recovered WAV.
pub fn recover(directory: &Path) -> Result<RecordingReceipt, String> {
    writer::recover(directory)
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_loop;

#[cfg(test)]
mod tests_endpoint;

#[cfg(test)]
mod tests_planned;

#[cfg(test)]
mod tests_batch;
