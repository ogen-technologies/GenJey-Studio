//! SMF operations use the canonical controller and the bounded I/O worker.
use super::*;
#[cfg(test)]
use studio_domain::NoteInput;
use studio_domain::{NotePatternInput, SynthParameters};
use studio_project_worker::{ExportPrecision, ExportSpec, ImportPolicy, ParsedMidi};

impl Session {
    pub fn export_midi_scoped(
        &mut self,
        output: &str,
        clip: &str,
        generation: &str,
        rounded: bool,
        channel: i32,
    ) -> Result<(), String> {
        let generation = generation
            .parse::<u64>()
            .map_err(|_| "Génération du dialogue MIDI invalide")?;
        if generation != self.generation || clip != self.selected || clip.is_empty() {
            return Err("Sélection ou projet changé depuis le choix d'export MIDI ; rouvrir l'export pour vérifier sa portée".into());
        }
        self.dispatch(
            "clip.exportMidi",
            output,
            if rounded { 1.0 } else { 0.0 },
            channel as f64,
        )
    }
    pub(super) fn import_midi(
        &mut self,
        source: &str,
        start: f64,
        notes_only: f64,
    ) -> Result<(), String> {
        if source.is_empty() || source.len() > 4096 || ![0.0, 1.0].contains(&notes_only) {
            return Err(
                "Chemin MIDI et politique explicite (strict ou notes seules) attendus".into(),
            );
        }
        let start = beat(start)?;
        let policy = if notes_only == 1.0 {
            ImportPolicy::NotesOnly
        } else {
            ImportPolicy::RejectUnsupported
        };
        let admission = self.reserve()?;
        self.queue(
            admission,
            self.tag(),
            Task::ImportMidi {
                source: source.into(),
                policy,
            },
            Intent::ImportMidi { start },
        )?;
        self.midi_report=if notes_only==1.0 {
            "Import MIDI notes seules en cours : contrôleurs, sustain et programmes seront écartés. Tempo et métrique du projet conservés."
        } else {
            "Import MIDI strict en cours. Les contrôleurs et le sustain sont conservés, les programmes refusés. Tempo et métrique du projet conservés."
        }.into();
        self.status = self.midi_report.clone();
        Ok(())
    }
    pub(super) fn accept_midi(&mut self, start: BeatTime, midi: ParsedMidi) -> bool {
        let admission = match self.reserve() {
            Ok(a) => a,
            Err(e) => {
                self.status = e.clone();
                self.midi_report = e;
                return false;
            }
        };
        let parts = midi.patterns.len();
        let cc = midi
            .patterns
            .iter()
            .map(|p| p.controllers.len())
            .sum::<usize>();
        let count = midi.patterns.iter().map(|p| p.notes.len()).sum::<usize>();
        if let Err(e) = self.controller.execute(EditCommand::ImportNotePatterns {
            patterns: midi.patterns,
            start,
            params: SynthParameters::default(),
        }) {
            self.status = e.to_string();
            self.midi_report = self.status.clone();
            return false;
        }
        self.selected = self
            .controller
            .snapshot()
            .document
            .clips()
            .last()
            .map(|c| c.id().get().to_string())
            .unwrap_or_default();
        self.midi_report = format!(
            "Import MIDI de {parts} parties, {count} notes et {cc} CC à PPQ{}. {} événements écartés, {} tempos et {} métriques du fichier non adoptés. Tempo et métrique du projet conservés. Une seule annulation. {}",
            midi.report.ppq,
            midi.report.ignored_events,
            midi.report.tempo_events,
            midi.report.signature_events,
            midi.report.warnings.join(" ")
        );
        if let Err(e) = self.queue_update(admission) {
            self.status = e;
        } else {
            self.status = self.midi_report.clone();
        }
        true
    }
    pub(super) fn export_midi(
        &mut self,
        output: &str,
        rounded: f64,
        channel: f64,
    ) -> Result<(), String> {
        if self.export_active {
            return Err("Un export est déjà actif ; attendre ou annuler".into());
        }
        if output.is_empty()
            || output.len() > 4096
            || ![0.0, 1.0].contains(&rounded)
            || !channel.is_finite()
            || channel.fract() != 0.0
            || !(1.0..=16.0).contains(&channel)
        {
            return Err("Chemin, précision et canal MIDI1 à16 explicites attendus".into());
        }
        let d = &self.controller.snapshot().document;
        let id = ClipId::new(
            self.selected
                .parse()
                .map_err(|_| "Sélectionner un clip de notes")?,
        );
        let pattern = d
            .pattern_for_clip(id)
            .ok_or("Le clip sélectionné ne contient pas de notes")?;
        let input = NotePatternInput::from(pattern);
        let spec = ExportSpec {
            channel: channel as u8 - 1,
            precision: if rounded == 1.0 {
                ExportPrecision::Round
            } else {
                ExportPrecision::Exact
            },
            tempo_milli_bpm: d.tempo_milli_bpm(),
            signature: d.time_signature(),
        };
        let admission = self.reserve()?;
        let handle = self.queue(
            admission,
            self.tag(),
            Task::ExportMidi {
                pattern: input,
                spec,
                output: output.into(),
            },
            Intent::ExportMidi,
        )?;
        self.export_job = Some(handle);
        self.export_active = true;
        self.export_progress = 0.0;
        self.midi_report="Export MIDI figé demandé : contenu du pattern depuis zéro, sans transformations de clip ni device ; aucun arrondi dans le projet.".into();
        self.status = self.midi_report.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_application::ProjectRepository;
    fn fixture() -> Vec<u8> {
        let track = [
            0, 0xff, 0x51, 3, 0x07, 0xa1, 0x20, 0, 0xff, 0x58, 4, 3, 2, 24, 8, 0, 0x90, 60, 100, 0,
            0x91, 67, 80, 0x83, 0x60, 0x80, 60, 0, 0, 0x81, 67, 0, 0, 0xff, 0x2f, 0,
        ];
        let mut b = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk".to_vec();
        b.extend((track.len() as u32).to_be_bytes());
        b.extend(track);
        b
    }
    fn drain(s: &mut Session) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.busy {
            s.poll();
            assert!(std::time::Instant::now() < until);
            std::thread::yield_now();
        }
    }
    #[test]
    fn admitted_midi_finishes_on_close_with_current_tempo_and_one_durable_batch() {
        let root = std::env::temp_dir().join(format!(
            "studio-midi-session-{}-{}",
            std::process::id(),
            Session::fresh_controller()
                .unwrap()
                .snapshot()
                .document
                .id()
                .get()
        ));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("original.mid");
        let bytes = fixture();
        std::fs::write(&source, &bytes).unwrap();
        let project = root.join("project");
        let mut s = Session::new(project.clone(), ProjectWorker::new());
        s.dispatch("project.importMidi", source.to_str().unwrap(), 0.0, 0.0)
            .unwrap();
        s.dispatch("transport.tempo", "", 123.0, 0.0).unwrap();
        s.dispatch("project.close", "", 0.0, 0.0).unwrap();
        drain(&mut s);
        let snapshot = s.controller.snapshot().clone();
        assert_eq!(snapshot.revision, ProjectRevision(2));
        assert_eq!(snapshot.document.tracks().len(), 2);
        assert_eq!(snapshot.document.tempo_milli_bpm(), 123000);
        assert_eq!(snapshot.document.time_signature(), (4, 4));
        assert!(s.midi_report.contains("2 notes"));
        assert!(s.midi_report.contains("1 tempos"));
        assert_eq!(s.journal_revision, Some(snapshot.revision));
        assert_eq!(
            studio_project_store::DirectoryRepository::new()
                .load(&project)
                .unwrap(),
            snapshot
        );
        assert_eq!(std::fs::read(source).unwrap(), bytes);
        assert!(s.controller.undo());
        assert!(s.controller.snapshot().document.tracks().is_empty());
        assert_eq!(s.controller.snapshot().document.tempo_milli_bpm(), 123000);
        assert!(s.controller.redo());
        assert_eq!(s.controller.snapshot().document, snapshot.document);
        drop(s);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn midi_dialog_scope_refuses_selection_or_generation_changes_before_admission() {
        let mut s = Session::new("fixture".into(), ProjectWorker::new());
        s.selected = "42".into();
        let initial = s.controller.snapshot().clone();
        assert!(
            s.export_midi_scoped("fresh.mid", "41", "0", false, 1)
                .is_err()
        );
        assert!(
            s.export_midi_scoped("fresh.mid", "42", "1", false, 1)
                .is_err()
        );
        assert!(
            s.export_midi_scoped("fresh.mid", "42", "invalid", false, 1)
                .is_err()
        );
        assert!(s.jobs.is_empty());
        assert!(!s.busy);
        assert!(!s.export_active);
        assert_eq!(s.controller.snapshot(), &initial);
    }
    #[test]
    fn frozen_midi_export_keeps_project_notes_and_refuses_to_overwrite_source() {
        let root = std::env::temp_dir().join(format!(
            "studio-midi-frozen-{}-{}",
            std::process::id(),
            Session::fresh_controller()
                .unwrap()
                .snapshot()
                .document
                .id()
                .get()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut s = Session::new(root.join("project"), ProjectWorker::new());
        s.controller
            .execute(EditCommand::ImportNotePatterns {
                patterns: vec![NotePatternInput {
                    channel: 0,
                    controllers: vec![],
                    name: "Offgrid".into(),
                    length: BeatTime::from_ticks(TICKS_PER_BEAT),
                    notes: vec![NoteInput {
                        key: 60,
                        velocity: 100,
                        start: BeatTime::from_ticks(49),
                        length: BeatTime::from_ticks(2),
                    }],
                }],
                start: BeatTime::ZERO,
                params: SynthParameters::default(),
            })
            .unwrap();
        s.selected = s.controller.snapshot().document.clips()[0]
            .id()
            .get()
            .to_string();
        let snapshot = s.controller.snapshot().clone();
        let output = root.join("new.mid");
        s.dispatch("clip.exportMidi", output.to_str().unwrap(), 0.0, 1.0)
            .unwrap();
        drain(&mut s);
        assert!(!output.exists());
        assert_eq!(s.controller.snapshot(), &snapshot);
        s.dispatch("clip.exportMidi", output.to_str().unwrap(), 1.0, 1.0)
            .unwrap();
        drain(&mut s);
        assert!(s.midi_report.contains("2 positions arrondies"));
        assert!(s.midi_report.contains("49 ticks"));
        assert_eq!(s.controller.snapshot(), &snapshot);
        let bytes = std::fs::read(&output).unwrap();
        s.dispatch("clip.exportMidi", output.to_str().unwrap(), 1.0, 1.0)
            .unwrap();
        drain(&mut s);
        assert_eq!(std::fs::read(&output).unwrap(), bytes);
        assert_eq!(s.controller.snapshot(), &snapshot);
        drop(s);
        std::fs::remove_dir_all(root).unwrap();
    }
}
