use super::*;
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use studio_domain::{ClipId, NoteInput, NotePatternInput, SynthParameters};
use studio_project_worker::{
    ExportPrecision, ExportSpec, ImportPolicy, JobOutput, JobTag, ProjectWorker, Task,
};
use studio_realtime_contracts::{ProjectRevision, TICKS_PER_BEAT};

fn execute(task: Task, revision: ProjectRevision) -> Result<JobOutput, String> {
    let mut worker = ProjectWorker::new()?;
    let tag = JobTag {
        session: 1,
        revision,
        epoch: EngineEpoch(1),
        sample_rate: 0,
    };
    let h = worker.submit(worker.reserve()?, tag, task)?;
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(result) = worker.try_recv() {
            return result.output;
        }
        if Instant::now() >= until {
            h.cancel();
            return Err(
                "Délai I/O dépassé : annulation demandée, vérifier la sortie éventuelle".into(),
            );
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
pub(super) fn import(dir: &Path, source: &Path, notes_only: bool) -> Result<(), String> {
    let repository = DirectoryRepository::new();
    let recovered = repository.recover(dir).map_err(|e| e.to_string())?;
    let mut controller =
        ProjectController::from_snapshot(recovered.snapshot).map_err(|e| e.to_string())?;
    println!(
        "Tempo et métrique du projet conservés ; {}",
        if notes_only {
            "notes seules : contrôleurs/sustain/programmes écartés"
        } else {
            "notes, contrôleurs et sustain conservés. Programmes refusés"
        }
    );
    let JobOutput::MidiImported(midi) = execute(
        Task::ImportMidi {
            source: source.into(),
            policy: if notes_only {
                ImportPolicy::NotesOnly
            } else {
                ImportPolicy::RejectUnsupported
            },
        },
        controller.snapshot().revision,
    )?
    else {
        return Err("Résultat MIDI incompatible".into());
    };
    let parts = midi.patterns.len();
    let cc = midi
        .patterns
        .iter()
        .map(|p| p.controllers.len())
        .sum::<usize>();
    let notes = midi.patterns.iter().map(|p| p.notes.len()).sum::<usize>();
    controller
        .execute(EditCommand::ImportNotePatterns {
            patterns: midi.patterns,
            start: BeatTime::ZERO,
            params: SynthParameters::default(),
        })
        .map_err(|e| e.to_string())?;
    repository
        .append_snapshot(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    let receipt = repository
        .save(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    println!(
        "Import durable, révision {} · {parts} parties / {notes} notes / {cc} CC · PPQ{}. {} événements écartés, {} tempos et {} métriques non adoptés. {}",
        receipt.revision.0,
        midi.report.ppq,
        midi.report.ignored_events,
        midi.report.tempo_events,
        midi.report.signature_events,
        midi.report.warnings.join(" ")
    );
    Ok(())
}
pub(super) fn export(
    dir: &Path,
    clip: u64,
    output: &Path,
    rounded: bool,
    channel: u8,
) -> Result<(), String> {
    if !(1..=16).contains(&channel) {
        return Err("Canal MIDI1 à16 attendu".into());
    }
    let snapshot = DirectoryRepository::new()
        .load(dir)
        .map_err(|e| e.to_string())?;
    let d = &snapshot.document;
    let pattern = d
        .pattern_for_clip(ClipId::new(clip))
        .ok_or("Clip de notes absent ; inspect affiche les identités exportables")?;
    let input = NotePatternInput::from(pattern);
    let spec = ExportSpec {
        channel: channel - 1,
        precision: if rounded {
            ExportPrecision::Round
        } else {
            ExportPrecision::Exact
        },
        tempo_milli_bpm: d.tempo_milli_bpm(),
        signature: d.time_signature(),
    };
    let JobOutput::MidiExported { report, output } = execute(
        Task::ExportMidi {
            pattern: input,
            spec,
            output: output.into(),
        },
        snapshot.revision,
    )?
    else {
        return Err("Résultat export MIDI incompatible".into());
    };
    println!(
        "{} · révision figée {}, {} notes, {} CC, {} positions arrondies, erreur maximale {} ticks internes (durée ±100 au plus), tempo {}µs/quart. Contenu entier depuis zéro, sans transformations de clip ni device.",
        output.display(),
        snapshot.revision.0,
        report.note_count,
        report.controller_count,
        report.rounded_positions,
        report.max_error_ticks,
        report.tempo_microseconds
    );
    Ok(())
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    std::fs::create_dir(dir)
        .map_err(|e| format!("Le dossier MIDI démo doit être nouveau : {e}"))?;
    let cancel = AtomicBool::new(false);
    let mut parts = Vec::new();
    for (voice, keys) in [
        [60, 64, 67, 72, 67, 64, 62, 67],
        [36, 36, 43, 43, 38, 38, 43, 43],
        [55, 59, 62, 59, 57, 60, 64, 60],
    ]
    .iter()
    .enumerate()
    {
        let pattern = NotePatternInput {
            channel: voice as u8,
            controllers: vec![],
            name: ["Mélodie", "Basse", "Contrechant"][voice].into(),
            length: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
            notes: keys
                .iter()
                .enumerate()
                .map(|(i, key)| NoteInput {
                    key: *key,
                    velocity: [90, 100, 70][voice],
                    start: BeatTime::from_ticks(i as i64 * TICKS_PER_BEAT),
                    length: BeatTime::from_ticks(TICKS_PER_BEAT * 3 / 4),
                })
                .collect(),
        };
        parts.push(pattern);
    }
    let smf =
        studio_midi_file::encode_patterns(&parts, ExportPrecision::Exact, 120000, (4, 4), &cancel)?
            .bytes;
    let source = dir.join("original.mid");
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&source)
        .map_err(|e| e.to_string())?;
    file.write_all(&smf).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    let controller = ProjectController::new(
        studio_application::create_document("Composition MIDI originale", &LinuxProjectIdentity)
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    DirectoryRepository::new()
        .save(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    import(dir, &source, false)?;
    let snapshot = DirectoryRepository::new()
        .load(dir)
        .map_err(|e| e.to_string())?;
    let audio = studio_graph_compiler::render(&snapshot, dir, &dir.join("midi-mix.wav"), 48000)?;
    if snapshot.document.tracks().len() != 3
        || snapshot
            .document
            .patterns()
            .iter()
            .map(|p| p.notes().len())
            .sum::<usize>()
            != 24
        || audio.frames != 192000
        || !(0.01..1.0).contains(&audio.peak)
    {
        return Err("Assertion composition MIDI/rendu échouée".into());
    }
    export(
        dir,
        snapshot.document.clips()[0].id().get(),
        &dir.join("melodie.mid"),
        false,
        1,
    )?;
    println!(
        "Démo MIDI : {}frames48kHz, pic{:.6},24notes/3pistes, originalSMF1 et exportSMF0 préservés",
        audio.frames, audio.peak
    );
    Ok(())
}
