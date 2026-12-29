use crate::{
    EmptyRecordingReceipt, Progress, RecordingIntent, RecordingOutcome, RecordingReceipt,
    SpoolDestination,
    files::Directory,
    intent_store,
    spool::{self, Prefix},
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use studio_audio_engine::CaptureReader;
use studio_realtime_contracts::{
    CaptureEndReason, CaptureTerminal, EngineFrame, MAX_BLOCK_FRAMES, MAX_CAPTURE_SPANS,
    SourceFrame, TransportPosition,
};
static RECOVERY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    IntentBefore,
    IntentCreated,
    IntentPartialWritten,
    IntentWritten,
    IntentSynced,
    IntentDirectorySynced,
    HeaderSynced,
    PcmWritten,
    BeforePcmSync,
    PcmSynced,
    JournalWritten,
    JournalSynced,
    TerminalSynced,
    WavFinalized,
    WavSynced,
    DirectorySynced,
}
/// The production observer only injects the existing explicitly requested fault.
/// Test observers additionally inspect ownership/order and control the deadline clock.
pub(crate) trait Observer {
    fn checkpoint(&mut self, stage: Stage) -> Result<(), String>;
    fn now(&self) -> Instant {
        Instant::now()
    }
}
struct FaultObserver(Option<Stage>);
impl Observer for FaultObserver {
    fn checkpoint(&mut self, stage: Stage) -> Result<(), String> {
        if Some(stage) == self.0 {
            Err(format!("Faute I/O injectée à {stage:?}"))
        } else {
            Ok(())
        }
    }
}
const BATCH_BLOCKS: usize = 16;
const BATCH_PCM_BYTES: usize = 512 * 1024;
const BATCH_JOURNAL_BYTES: usize = BATCH_BLOCKS * (144 + 24 * MAX_CAPTURE_SPANS);
const BATCH_DELAY: Duration = Duration::from_millis(20);

struct PendingBatch {
    records: Vec<u8>,
    blocks: usize,
    pcm_bytes: usize,
    started: Option<Instant>,
}
impl PendingBatch {
    fn new() -> Self {
        Self {
            records: Vec::with_capacity(BATCH_JOURNAL_BYTES),
            blocks: 0,
            pcm_bytes: 0,
            started: None,
        }
    }
    fn due(&self, now: Instant) -> bool {
        self.blocks >= BATCH_BLOCKS
            || self.pcm_bytes >= BATCH_PCM_BYTES
            || self
                .started
                .is_some_and(|start| now.duration_since(start) >= BATCH_DELAY)
    }
    fn clear(&mut self) {
        self.records.clear();
        self.blocks = 0;
        self.pcm_bytes = 0;
        self.started = None;
    }
}
fn commit_batch(
    pcm: &File,
    journal: &mut File,
    pending: &mut PendingBatch,
    frames: u64,
    progress: &Progress,
    observer: &mut impl Observer,
) -> Result<(), String> {
    if pending.blocks == 0 {
        return Ok(());
    }
    // Every RT block has already been returned before reaching this point.
    observer.checkpoint(Stage::BeforePcmSync)?;
    pcm.sync_all()
        .map_err(|e| format!("Synchronisation PCM : {e}"))?;
    observer.checkpoint(Stage::PcmSynced)?;
    journal
        .write_all(&pending.records)
        .map_err(|e| format!("Écriture journal de prise : {e}"))?;
    observer.checkpoint(Stage::JournalWritten)?;
    journal
        .sync_all()
        .map_err(|e| format!("Synchronisation journal : {e}"))?;
    observer.checkpoint(Stage::JournalSynced)?;
    progress.durable.store(frames, Ordering::Release);
    progress.committed_batches.fetch_add(1, Ordering::Release);
    pending.clear();
    Ok(())
}

#[cfg(test)]
pub(crate) fn run(
    path: std::path::PathBuf,
    reader: CaptureReader,
    progress: &Progress,
    injected: Option<Stage>,
) -> Result<RecordingReceipt, String> {
    run_planned(path, reader, progress, injected, None).and_then(legacy_receipt)
}
pub(crate) fn legacy_receipt(outcome: RecordingOutcome) -> Result<RecordingReceipt, String> {
    match outcome {
        RecordingOutcome::Completed(receipt) => Ok(receipt),
        RecordingOutcome::Empty(receipt) => Err(format!(
            "Prise vide ({:?}) : aucun média/clip publié ; spool conservé : {}",
            receipt.terminal.reason,
            receipt.spool.display()
        )),
    }
}
pub(crate) fn run_planned(
    path: impl Into<SpoolDestination>,
    reader: CaptureReader,
    progress: &Progress,
    injected: Option<Stage>,
    intent: Option<RecordingIntent>,
) -> Result<RecordingOutcome, String> {
    run_with_observer(
        path.into(),
        reader,
        progress,
        &mut FaultObserver(injected),
        intent,
    )
}
#[cfg(test)]
pub(crate) fn run_observed(
    path: std::path::PathBuf,
    reader: CaptureReader,
    progress: &Progress,
    observer: &mut impl Observer,
) -> Result<RecordingReceipt, String> {
    run_with_observer(path.into(), reader, progress, observer, None).and_then(legacy_receipt)
}
fn run_with_observer(
    path: SpoolDestination,
    mut reader: CaptureReader,
    progress: &Progress,
    observer: &mut impl Observer,
    intent: Option<RecordingIntent>,
) -> Result<RecordingOutcome, String> {
    let control = reader.control();
    let result = run_inner(&path, &mut reader, progress, observer, intent)
        .and_then(|receipt| path.check_receipt(receipt));
    if result.is_err() {
        control.request_stop(CaptureEndReason::WriterIo);
    }
    // Errors preserve every file. Drain/recycle accepted audio until the owner
    // publishes terminal; never destroy buffers on its callback or fake capture ACK.
    if result.is_err() {
        loop {
            while let Some(block) = reader.try_block() {
                let _ = reader.recycle(block);
            }
            let _ = reader.try_terminal();
            // No receipt on error. A release-ended endpoint cannot publish new
            // audio; all previously accepted blocks above have been recycled.
            if control.ended() {
                // The acquire-ended observation publishes all final producer
                // writes; re-read after it before retiring the reader queues.
                while let Some(block) = reader.try_block() {
                    let _ = reader.recycle(block);
                }
                let _ = reader.try_terminal();
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    result
}
fn run_inner(
    path: &SpoolDestination,
    reader: &mut CaptureReader,
    progress: &Progress,
    observer: &mut impl Observer,
    intent: Option<RecordingIntent>,
) -> Result<RecordingOutcome, String> {
    let spec = reader.spec();
    if let Some(intent) = intent {
        intent
            .validate()
            .map_err(|e| format!("Intention de capture invalide : {e:?}"))?;
        if intent.program().spec() != spec {
            return Err("Intention et endpoint de capture incompatibles".into());
        }
    }
    let control = reader.control();
    let directory = Directory::create_new(path)?;
    let mut pcm = directory.create_file("capture.pcm")?;
    let mut journal = directory.create_file("capture.journal")?;
    spool::write_header(&mut journal, spec)?;
    pcm.sync_all().map_err(|e| e.to_string())?;
    directory.sync()?;
    observer.checkpoint(Stage::HeaderSynced)?;
    if let Some(intent) = intent {
        write_intent(&directory, intent, observer)?;
    }
    let mut sequence = 0;
    let mut frames = 0;
    let mut next_engine = None;
    let mut next_transport = None;
    let mut next_device = None;
    let mut terminal = None;
    let mut next_pass = 0;
    let mut journal_bytes = spool::HEADER_BYTES;
    let mut bytes = Vec::with_capacity(MAX_BLOCK_FRAMES * 8);
    let mut pending = PendingBatch::new();
    loop {
        while let Some(block) = reader.try_block() {
            let stamp = block.stamp();
            let write_result: Result<(), String> = (|| {
                spool::validate_stamp(
                    stamp,
                    spec,
                    sequence,
                    frames,
                    next_engine,
                    next_transport,
                    next_device,
                )?;
                let timeline = spool::validate_map(stamp, block.spans(), next_pass)?;
                let record_bytes = spool::chunk_bytes(block.spans())?;
                if journal_bytes + record_bytes + 104 > spool::MAX_JOURNAL_BYTES {
                    control.request_stop(CaptureEndReason::DurationLimit);
                    return Err("Journal de prise dépassant 128 MiB ; préfixe conservé".into());
                }
                bytes.clear();
                for frame in block.samples() {
                    for sample in frame.iter().take(spec.channels.count() as usize) {
                        if !sample.is_finite() {
                            return Err("Sample de prise non fini".into());
                        }
                        bytes.extend_from_slice(&sample.to_le_bytes());
                    }
                }
                if pending.blocks >= BATCH_BLOCKS
                    || pending.records.len() + record_bytes as usize > BATCH_JOURNAL_BYTES
                    || pending.pcm_bytes + bytes.len() > BATCH_PCM_BYTES
                {
                    return Err("Capacité du lot de prise dépassée ; préfixe conservé".into());
                }
                pending.started.get_or_insert_with(|| observer.now());
                pcm.write_all(&bytes)
                    .map_err(|e| format!("Écriture PCM : {e}"))?;
                spool::append_chunk(
                    &mut pending.records,
                    stamp,
                    frames * u64::from(spec.channels.count()) * 4,
                    &bytes,
                    block.spans(),
                )?;
                pending.blocks += 1;
                pending.pcm_bytes += bytes.len();
                sequence = stamp.sequence;
                frames += u64::from(stamp.frames);
                next_engine = Some(stamp.engine_start.0 + u64::from(stamp.frames));
                next_transport = Some(timeline.next_transport().0);
                next_pass = timeline.next_pass();
                journal_bytes += record_bytes;
                next_device = stamp.device_frame32.map(|n| n.wrapping_add(stamp.frames));
                progress.written.store(frames, Ordering::Release);
                Ok(())
            })();
            let _ = reader.recycle(block);
            write_result?;
            observer.checkpoint(Stage::PcmWritten)?;
            // Check inside the drain too: a continuously fed queue must not
            // indefinitely postpone the 20 ms commit initiation target.
            if pending.due(observer.now()) {
                commit_batch(&pcm, &mut journal, &mut pending, frames, progress, observer)?;
            }
        }
        if terminal.is_none() {
            terminal = reader.try_terminal();
        }
        if let Some(end) = terminal {
            if end.spec != spec || end.last_sequence < sequence {
                return Err("Terminal de prise incohérent".into());
            }
            if end.last_sequence == sequence {
                if end.frames_captured.0 != frames {
                    return Err("Terminal : nombre de frames incohérent".into());
                }
                commit_batch(&pcm, &mut journal, &mut pending, frames, progress, observer)?;
                spool::append_terminal(&mut journal, end)?;
                journal
                    .sync_all()
                    .map_err(|e| format!("Synchronisation terminal : {e}"))?;
                observer.checkpoint(Stage::TerminalSynced)?;
                journal
                    .seek(SeekFrom::Start(0))
                    .map_err(|e| e.to_string())?;
                let prefix = spool::scan(&mut journal, &mut pcm)?;
                if prefix.frames != frames || prefix.terminal != Some(end) {
                    return Err("Spool modifié avant finalisation".into());
                }
                if frames == 0 {
                    return Ok(RecordingOutcome::Empty(EmptyRecordingReceipt {
                        spool: directory.location.clone(),
                        terminal: end,
                        intent,
                    }));
                }
                return finalize(&directory, &mut pcm, prefix, "recording.wav", observer)
                    .map(RecordingOutcome::Completed);
            }
        }
        // An empty queue alone is not a commit trigger.
        if pending.due(observer.now()) || control.requested_stop().is_some() {
            commit_batch(&pcm, &mut journal, &mut pending, frames, progress, observer)?;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn write_intent(
    directory: &Directory,
    intent: RecordingIntent,
    observer: &mut impl Observer,
) -> Result<(), String> {
    let bytes = intent_store::encode(intent)?;
    observer.checkpoint(Stage::IntentBefore)?;
    let mut file = directory.create_file(intent_store::NAME)?;
    observer.checkpoint(Stage::IntentCreated)?;
    let middle = 16 + (bytes.len() - 48) / 2;
    file.write_all(&bytes[..middle])
        .map_err(|e| format!("Écriture intention : {e}"))?;
    observer.checkpoint(Stage::IntentPartialWritten)?;
    file.write_all(&bytes[middle..])
        .map_err(|e| format!("Écriture intention : {e}"))?;
    observer.checkpoint(Stage::IntentWritten)?;
    file.sync_all()
        .map_err(|e| format!("Synchronisation intention : {e}"))?;
    observer.checkpoint(Stage::IntentSynced)?;
    if intent_store::read(&mut file)? != intent {
        return Err("Intention modifiée pendant écriture".into());
    }
    directory.sync()?;
    observer.checkpoint(Stage::IntentDirectorySynced)?;
    Ok(())
}
fn finalize(
    directory: &Directory,
    pcm: &mut File,
    prefix: Prefix,
    name: &str,
    observer: &mut impl Observer,
) -> Result<RecordingReceipt, String> {
    let file = directory.create_file(name)?;
    let mut output = BufWriter::with_capacity(32768, file);
    let mut wav = hound::WavWriter::new(
        &mut output,
        hound::WavSpec {
            channels: prefix.spec.channels.count(),
            sample_rate: prefix.spec.sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .map_err(|e| e.to_string())?;
    pcm.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut remaining = prefix.frames * u64::from(prefix.spec.channels.count()) * 4;
    let mut buffer = [0; 32768];
    let mut hash = Sha256::new();
    while remaining > 0 {
        let n = remaining.min(buffer.len() as u64) as usize;
        pcm.read_exact(&mut buffer[..n])
            .map_err(|e| format!("PCM incomplet lors de finalisation : {e}"))?;
        hash.update(&buffer[..n]);
        for bytes in buffer[..n].as_chunks::<4>().0 {
            let sample = f32::from_le_bytes(*bytes);
            if !sample.is_finite() {
                return Err("PCM altéré/non fini pendant finalisation".into());
            }
            wav.write_sample(sample)
                .map_err(|e| format!("Écriture WAV : {e}"))?;
        }
        remaining -= n as u64;
    }
    if hash.finalize()[..] != prefix.hash {
        return Err("PCM modifié pendant finalisation ; spool original conservé".into());
    }
    wav.finalize()
        .map_err(|e| format!("Finalisation WAV : {e}"))?;
    output.flush().map_err(|e| e.to_string())?;
    observer.checkpoint(Stage::WavFinalized)?;
    output
        .get_ref()
        .sync_all()
        .map_err(|e| format!("Synchronisation WAV : {e}"))?;
    observer.checkpoint(Stage::WavSynced)?;
    directory.sync()?;
    observer.checkpoint(Stage::DirectorySynced)?;
    let terminal = prefix.terminal.unwrap_or(CaptureTerminal {
        spec: prefix.spec,
        last_sequence: prefix.sequence,
        frames_captured: SourceFrame(prefix.frames),
        engine_end: EngineFrame(prefix.engine_end),
        transport_end: TransportPosition(prefix.transport_end),
        reason: CaptureEndReason::WriterIo,
        first_missing: Some(EngineFrame(prefix.engine_end)),
        lost_frames: None,
    });
    Ok(RecordingReceipt {
        passes: prefix.passes,
        spec: prefix.spec,
        frames: prefix.frames,
        durable_frames: prefix.frames,
        first_transport: prefix.first_transport,
        wav: directory.location.join(name),
        spool: directory.location.clone(),
        terminal,
    })
}
pub(crate) fn recover(path: &Path) -> Result<RecordingReceipt, String> {
    let directory = Directory::open(path)?;
    let mut journal = directory.read_file("capture.journal", spool::MAX_JOURNAL_BYTES)?;
    let mut pcm = directory.read_file("capture.pcm", spool::MAX_PCM_BYTES)?;
    let prefix = spool::scan(&mut journal, &mut pcm)?;
    if prefix.frames == 0 {
        return Err("Aucun préfixe audio complet et vérifié à récupérer".into());
    }
    for _ in 0..64 {
        let n = RECOVERY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!("recovered-{}-{n}.wav", std::process::id());
        if std::fs::symlink_metadata(directory.child(&name)).is_ok() {
            continue;
        }
        return finalize(
            &directory,
            &mut pcm,
            prefix,
            &name,
            &mut FaultObserver(None),
        );
    }
    Err("Trop de collisions de fichiers de récupération ; originaux conservés".into())
}
