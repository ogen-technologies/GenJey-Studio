use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use studio_domain::{NoteInput, NotePatternInput};
use studio_project_worker::*;
use studio_realtime_contracts::{BeatTime, EngineEpoch, ProjectRevision, TICKS_PER_BEAT};
static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn receive(worker: &mut ProjectWorker) -> JobResult {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(r) = worker.try_recv() {
            return r;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}
#[test]
fn real_midi_file_jobs_preserve_sources_reject_losses_and_export_frozen_notes() {
    let dir = std::env::temp_dir().join(format!(
        "studio-midi-worker-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).unwrap();
    let _fixture = Fixture(dir.clone());
    let mut worker = ProjectWorker::new().unwrap();
    let tag = JobTag {
        session: 5,
        revision: ProjectRevision(17),
        epoch: EngineEpoch(4),
        sample_rate: 0,
    };
    // Independent fixture: control64(sustain), note-on, 480ticks note-off, EOT.
    let track = [
        0, 0xb0, 64, 127, 0, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 0, 0, 0xff, 0x2f, 0,
    ];
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk".to_vec();
    bytes.extend((track.len() as u32).to_be_bytes());
    bytes.extend(track);
    let source = dir.join("source.mid");
    std::fs::write(&source, &bytes).unwrap();
    worker
        .submit(
            worker.reserve().unwrap(),
            tag,
            Task::ImportMidi {
                source: source.clone(),
                policy: ImportPolicy::RejectUnsupported,
            },
        )
        .unwrap();
    let JobOutput::MidiImported(full) = receive(&mut worker).output.unwrap() else {
        panic!("strict MIDI import");
    };
    assert_eq!(full.report.ignored_events, 0);
    assert_eq!(full.patterns[0].controllers.len(), 1);
    assert_eq!(full.patterns[0].controllers[0].controller, 64);
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    worker
        .submit(
            worker.reserve().unwrap(),
            tag,
            Task::ImportMidi {
                source: source.clone(),
                policy: ImportPolicy::NotesOnly,
            },
        )
        .unwrap();
    let r = receive(&mut worker);
    assert_eq!(r.tag, tag);
    let JobOutput::MidiImported(midi) = r.output.unwrap() else {
        panic!("MIDI import");
    };
    assert_eq!(midi.patterns.len(), 1);
    assert_eq!(midi.report.ignored_events, 1);
    assert_eq!(midi.patterns[0].notes[0].length.ticks(), TICKS_PER_BEAT);
    let pattern = NotePatternInput {
        channel: 0,
        controllers: full.patterns[0].controllers.clone(),
        name: "frozen".into(),
        length: BeatTime::from_ticks(TICKS_PER_BEAT),
        notes: vec![NoteInput {
            key: 72,
            velocity: 90,
            start: BeatTime::ZERO,
            length: BeatTime::from_ticks(TICKS_PER_BEAT / 2),
        }],
    };
    let spec = || ExportSpec {
        channel: 15,
        precision: ExportPrecision::Exact,
        tempo_milli_bpm: 123456,
        signature: (7, 8),
    };
    let output = dir.join("new.mid");
    worker
        .submit(
            worker.reserve().unwrap(),
            tag,
            Task::ExportMidi {
                pattern: pattern.clone(),
                spec: spec(),
                output: output.clone(),
            },
        )
        .unwrap();
    let r = receive(&mut worker);
    assert_eq!(r.tag, tag);
    let JobOutput::MidiExported { report, .. } = r.output.unwrap() else {
        panic!("MIDI export");
    };
    assert_eq!(report.note_count, 1);
    assert_eq!(report.controller_count, 1);
    assert_eq!(report.rounded_positions, 0);
    let export = std::fs::read(&output).unwrap();
    assert!(export.starts_with(b"MThd"));
    assert!(export.windows(4).any(|w| w == [0, 0x9f, 72, 90]));
    worker
        .submit(
            worker.reserve().unwrap(),
            tag,
            Task::ImportMidi {
                source: output.clone(),
                policy: ImportPolicy::RejectUnsupported,
            },
        )
        .unwrap();
    let JobOutput::MidiImported(parsed) = receive(&mut worker).output.unwrap() else {
        panic!("reread");
    };
    assert_eq!(parsed.patterns[0].notes, pattern.notes);
    assert_eq!(parsed.patterns[0].controllers[0].channel, 15);
    assert_eq!(parsed.patterns[0].controllers[0].controller, 64);
    assert_eq!(parsed.report.tempo_events, 1);
    assert_eq!(parsed.report.signature_events, 1);
    worker
        .submit(
            worker.reserve().unwrap(),
            tag,
            Task::ExportMidi {
                pattern,
                spec: spec(),
                output: source.clone(),
            },
        )
        .unwrap();
    assert!(receive(&mut worker).output.is_err());
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    assert_eq!(worker.outstanding(), 0);
    assert!(
        std::fs::read_dir(&dir).unwrap().all(|p| !p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("partial"))
    );
}
