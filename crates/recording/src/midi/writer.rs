use super::{MidiRecordingOutcome, MidiRecordingReceipt, Progress, spool};
use crate::files::Directory;
use std::{io::Write, path::Path, sync::atomic::Ordering, time::Duration};
use studio_audio_engine::MidiCaptureReader;
use studio_realtime_contracts::MidiCaptureEndReason;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    HeaderWritten,
    HeaderSynced,
    DirectorySynced,
    RecordWritten,
    RecordSynced,
    TerminalWritten,
    TerminalSynced,
}
fn fault(stage: Stage, selected: Option<Stage>) -> Result<(), String> {
    if Some(stage) == selected {
        Err(format!("Faute I/O MIDI injectée à {stage:?}"))
    } else {
        Ok(())
    }
}
pub(super) fn run(
    path: impl Into<crate::SpoolDestination>,
    mut reader: MidiCaptureReader,
    progress: &Progress,
    injected: Option<Stage>,
) -> Result<MidiRecordingOutcome, String> {
    let control = reader.control();
    let path = path.into();
    let result = run_inner(&path, &mut reader, progress, injected)
        .and_then(|receipt| path.check_receipt(receipt));
    if result.is_err() {
        control.request_stop(MidiCaptureEndReason::WriterIo);
        loop {
            while reader.try_block().is_some() {}
            let _ = reader.try_terminal();
            if control.ended() || reader.is_abandoned() {
                while reader.try_block().is_some() {}
                let _ = reader.try_terminal();
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    result
}
fn run_inner(
    path: &crate::SpoolDestination,
    reader: &mut MidiCaptureReader,
    progress: &Progress,
    injected: Option<Stage>,
) -> Result<MidiRecordingOutcome, String> {
    let directory = Directory::create_new(path)?;
    let mut journal = directory.create_file(spool::NAME)?;
    journal
        .write_all(&spool::header(reader.spec())?)
        .map_err(|e| format!("En-tête MIDI : {e}"))?;
    fault(Stage::HeaderWritten, injected)?;
    journal
        .sync_all()
        .map_err(|e| format!("Synchronisation en-tête MIDI : {e}"))?;
    fault(Stage::HeaderSynced, injected)?;
    directory.sync()?;
    fault(Stage::DirectorySynced, injected)?;
    let control = reader.control();
    let mut prefix = spool::Prefix::new(reader.spec());
    let mut written_bytes = spool::HEADER_BYTES;
    let mut terminal = None;
    let mut observed_quiescent = false;
    loop {
        while let Some(block) = reader.try_block() {
            prefix.validate_block(block)?;
            let bytes = spool::block_record(block);
            if written_bytes + bytes.len() as u64 + 96 > spool::MAX_BYTES {
                control.request_stop(MidiCaptureEndReason::DurationLimit);
                return Err("Limite du journal MIDI 128 MiB atteinte ; préfixe conservé".into());
            }
            written_bytes = spool::write_record(&mut journal, &bytes, written_bytes)?;
            progress
                .written
                .store(block.stamp().sequence, Ordering::Release);
            fault(Stage::RecordWritten, injected)?;
            journal
                .sync_all()
                .map_err(|e| format!("Synchronisation record MIDI : {e}"))?;
            fault(Stage::RecordSynced, injected)?;
            prefix.apply_block(block);
            progress.durable.store(prefix.sequence, Ordering::Release);
        }
        if terminal.is_none() {
            terminal = reader.try_terminal();
        }
        if let Some(end) = terminal {
            if end.last_sequence < prefix.sequence {
                return Err("Terminal MIDI antérieur aux blocs du writer".into());
            }
            if end.last_sequence == prefix.sequence {
                prefix.validate_terminal(end)?;
                journal
                    .write_all(&spool::terminal_record(end))
                    .map_err(|e| format!("Écriture terminal MIDI : {e}"))?;
                fault(Stage::TerminalWritten, injected)?;
                journal
                    .sync_all()
                    .map_err(|e| format!("Synchronisation terminal MIDI : {e}"))?;
                fault(Stage::TerminalSynced, injected)?;
                prefix.terminal = Some(end);
                return Ok(outcome(
                    prefix.receipt(directory.location.join(spool::NAME)),
                ));
            }
        }
        if control.ended() || reader.is_abandoned() {
            // Re-read after the acquire-ended observation: producer writes may
            // have become visible just after the first queue pass.
            if observed_quiescent {
                if terminal.is_some() {
                    return Err("Blocs MIDI annoncés au terminal absents".into());
                }
                return Ok(outcome(
                    prefix.receipt(directory.location.join(spool::NAME)),
                ));
            }
            observed_quiescent = true;
            continue;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn outcome(receipt: MidiRecordingReceipt) -> MidiRecordingOutcome {
    if receipt.notes.is_empty() && receipt.controllers.is_empty() {
        MidiRecordingOutcome::Empty(receipt)
    } else {
        MidiRecordingOutcome::Completed(receipt)
    }
}
pub(super) fn recover(path: &Path) -> Result<MidiRecordingReceipt, String> {
    let directory = Directory::open(path)?;
    let mut journal = directory.read_file(spool::NAME, spool::MAX_BYTES)?;
    let prefix = spool::scan(&mut journal)?;
    Ok(prefix.receipt(directory.location.join(spool::NAME)))
}
