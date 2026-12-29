//! Public non-RT recording result, expressed in consumed transport frames.
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver},
};
use studio_audio_engine::{MidiCaptureControl, MidiCaptureReader};
use studio_realtime_contracts::{
    LiveNoteHandle, MidiCaptureEndReason, MidiCaptureStart, MidiCaptureTerminal, MidiRecordingSpec,
    TransportPosition,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiRecordedNote {
    pub id: LiveNoteHandle,
    pub start: TransportPosition,
    pub end: TransportPosition,
    pub key: u8,
    pub velocity: u8,
    pub closed_by_terminal: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiRecordedControl {
    pub at: TransportPosition,
    pub message: studio_realtime_contracts::MidiCapturedControl,
}
/// After a count-in, the first admitted frame is at start.transport.
/// Looping receipts keep an unfolded timeline until a pass is selected.
#[derive(Clone, Debug)]
pub struct MidiRecordingReceipt {
    pub spec: MidiRecordingSpec,
    pub start: Option<MidiCaptureStart>,
    pub end: TransportPosition,
    pub notes: Vec<MidiRecordedNote>,
    pub controllers: Vec<MidiRecordedControl>,
    pub zero_duration_notes: u32,
    pub terminal: Option<MidiCaptureTerminal>,
    pub journal: PathBuf,
    pub durable_sequence: u64,
    pub incomplete: bool,
}
#[derive(Debug)]
pub enum MidiRecordingOutcome {
    Completed(MidiRecordingReceipt),
    Empty(MidiRecordingReceipt),
}
#[derive(Clone, Copy, Debug, Default)]
pub struct MidiRecordingStatus {
    pub captured_blocks: u64,
    pub written_sequence: u64,
    pub durable_sequence: u64,
    pub finished: bool,
}
mod passes;
pub use passes::MidiPass;
mod spool;
#[cfg(test)]
mod tests;
mod writer;

#[derive(Default)]
struct Progress {
    written: AtomicU64,
    durable: AtomicU64,
    finished: AtomicBool,
}
/// Control-thread owner. Drop requests cancellation and never joins the writer.
/// The audio owner must finish its endpoint before retiring either queue.
pub struct MidiRecording {
    control: MidiCaptureControl,
    progress: Arc<Progress>,
    result: Receiver<Result<MidiRecordingOutcome, String>>,
}
impl MidiRecording {
    pub fn spawn(
        directory: impl Into<crate::SpoolDestination>,
        reader: MidiCaptureReader,
    ) -> Result<Self, String> {
        let directory = directory.into();
        reader.spec().validate().map_err(str::to_owned)?;
        let control = reader.control();
        let progress = Arc::new(Progress::default());
        let worker_progress = progress.clone();
        let (sender, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("studio-midi-recording".into())
            .spawn(move || {
                let result = writer::run(directory, reader, &worker_progress, None);
                worker_progress.finished.store(true, Ordering::Release);
                let _ = sender.send(result);
            })
            .map_err(|e| format!("Démarrage du writer MIDI : {e}"))?;
        Ok(Self {
            control,
            progress,
            result,
        })
    }
    pub fn status(&self) -> MidiRecordingStatus {
        MidiRecordingStatus {
            captured_blocks: self.control.blocks_captured(),
            written_sequence: self.progress.written.load(Ordering::Acquire),
            durable_sequence: self.progress.durable.load(Ordering::Acquire),
            finished: self.progress.finished.load(Ordering::Acquire),
        }
    }
    pub fn request_stop(&self, reason: MidiCaptureEndReason) {
        self.control.request_stop(reason);
    }
    pub fn try_outcome(&mut self) -> Option<Result<MidiRecordingOutcome, String>> {
        self.result.try_recv().ok()
    }
}
impl Drop for MidiRecording {
    fn drop(&mut self) {
        self.control.request_stop(MidiCaptureEndReason::Cancelled);
    }
}
/// Read the last complete valid prefix without modifying or truncating originals.
pub fn recover_midi(directory: &Path) -> Result<MidiRecordingReceipt, String> {
    writer::recover(directory)
}
