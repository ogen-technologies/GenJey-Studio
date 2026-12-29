//! GUI/controller orchestration. Native admission and disk journaling have
//! separate owners; importing the result is one canonical project command.
use super::*;
use studio_audio_engine::{MidiCaptureControl, midi_capture_pair};
use studio_domain::DeviceId;
use studio_platform_linux::{AudioOutcome, AudioReply, AudioTag};
use studio_realtime_contracts::{MidiCaptureEndReason, MidiCaptureId, MidiRecordingSpec};
use studio_recording::{
    MidiRecording, MidiRecordingOutcome, MidiRecordingReceipt, MidiRecordingStatus,
};
struct Active {
    review: bool,
    writer: MidiRecording,
    control: MidiCaptureControl,
    spec: MidiRecordingSpec,
    journal: PathBuf,
}
#[derive(Default)]
pub(super) struct NativeMidiRecording {
    active: Option<Active>,
    pending: Option<MidiRecordingReceipt>,
    review: Option<review::Review>,
    recovery: Option<review::Recovery>,
    requests: HashMap<u64, (AudioTag, MidiCaptureId)>,
    next_id: u64,
    detail: String,
    last_journal: String,
    last_status: MidiRecordingStatus,
}
mod review;
fn command(receipt: &MidiRecordingReceipt) -> Result<(EditCommand, u32), String> {
    let pass = receipt
        .passes()
        .into_iter()
        .next()
        .ok_or("Aucun événement MIDI sur la plage enregistrée")?;
    let (edit, zero) = pass_command(receipt.spec, &pass)?;
    Ok((edit, zero + receipt.zero_duration_notes))
}
fn pass_command(
    spec: MidiRecordingSpec,
    pass: &studio_recording::midi::MidiPass,
) -> Result<(EditCommand, u32), String> {
    spec.validate().map_err(str::to_owned)?;
    let rate = spec.route().sample_rate;
    let tempo = spec.clock().tempo_milli_bpm();
    let time =
        |t: studio_realtime_contracts::TransportPosition| BeatTime::from_frames(t.0, rate, tempo);
    let name = format!("Prise MIDI {}", pass.number);
    let (start, mut pattern, dropped) = if pass.notes.is_empty() {
        let start = time(pass.start);
        let length = BeatTime::from_ticks(time(pass.end).ticks() - start.ticks());
        (
            start,
            studio_domain::NotePatternInput {
                name,
                length,
                notes: Vec::new(),
                controllers: Vec::new(),
                channel: 0,
            },
            0,
        )
    } else {
        studio_application::recorded_note_pattern(
            name,
            pass.start,
            pass.end,
            rate,
            tempo,
            pass.notes
                .iter()
                .map(|n| (n.key, n.velocity, n.start, n.end)),
        )
        .map_err(|e| e.to_string())?
    };
    pattern.channel = spec.options().channel;
    pattern.controllers = pass
        .controllers
        .iter()
        .map(|c| studio_domain::ControllerInput {
            position: BeatTime::from_ticks(time(c.at).ticks() - start.ticks()),
            channel: c.message.channel,
            controller: c.message.controller,
            value: c.message.value,
        })
        .collect();
    Ok((
        EditCommand::ImportRecordedNotesToTrack {
            track: TrackId::new(spec.route().target.track),
            device: DeviceId::new(spec.route().target.device),
            start,
            pattern,
        },
        dropped,
    ))
}
impl Session {
    pub(super) fn midi_recording_busy(&self) -> bool {
        self.midi_recording.active.is_some()
            || self.midi_recording.recovery.is_some()
            || self.midi_recording.pending.is_some()
            || !self.midi_recording.requests.is_empty()
    }
    pub(super) fn stop_midi_recording(&mut self, reason: MidiCaptureEndReason) {
        if let Some(active) = &self.midi_recording.active {
            active.control.request_stop(reason);
            self.midi_recording.detail =
                "Fin de prise MIDI demandée ; monitoring indépendant".into();
        }
    }
    pub(super) fn start_midi_recording(&mut self, target: &str) -> Result<(), String> {
        if self.capture_busy() || !self.jobs.is_empty() {
            return Err("Finaliser les opérations du projet avant la prise MIDI".into());
        }
        self.require_audio_revision()?;
        if self.audio_transport_pending() {
            return Err("Attendre la confirmation du transport avant la prise MIDI".into());
        }
        let id = self
            .midi_recording
            .next_id
            .checked_add(1)
            .ok_or("Identités de prise MIDI épuisées")?;
        let (spec, review) = self.midi_options(MidiCaptureId(id), target)?;
        let (endpoint, reader, control) = midi_capture_pair(spec, 64).map_err(str::to_owned)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let journal = self.dir.join(format!(
            "recordings/midi-{}-{nonce}-{id}",
            std::process::id()
        ));
        let writer = MidiRecording::spawn(self.recording_destination(journal.clone())?, reader)?;
        let tag = self.audio_tag();
        let result = match self.audio.control.as_mut() {
            Some(owner) => owner.try_arm_midi_capture(tag, endpoint),
            None => Err((endpoint, "Service audio absent".into())),
        };
        self.midi_recording.next_id = id;
        self.midi_recording.last_journal = journal.display().to_string();
        self.midi_recording.last_status = MidiRecordingStatus::default();
        self.midi_recording.active = Some(Active {
            review,
            writer,
            control,
            spec,
            journal,
        });
        match result {
            Ok(request) => {
                self.midi_recording
                    .requests
                    .insert(request, (tag, spec.id()));
                self.midi_recording.detail =
                    "Armement MIDI demandé ; attente de la frontière audio".into();
                self.status = self.midi_recording.detail.clone();
                Ok(())
            }
            Err((endpoint, error)) => {
                self.stop_midi_recording(MidiCaptureEndReason::Cancelled);
                drop(endpoint);
                self.midi_recording.detail = error.clone();
                Err(error)
            }
        }
    }
    pub(super) fn midi_recording_reply(&mut self, reply: &AudioReply) -> bool {
        let Some((tag, expected)) = self.midi_recording.requests.remove(&reply.id) else {
            return false;
        };
        match &reply.outcome {
            AudioOutcome::MidiRecordingArmed { id, start }
                if *id == expected
                    && reply.tag == tag
                    && tag == self.audio_tag()
                    && !self.closing =>
            {
                self.recording_playback_ack(reply.id);
                self.midi_recording.detail = format!(
                    "Prise MIDI confirmée au moteur à frame{} / transport{} ; durabilité distincte",
                    start.engine_frame.0, start.transport.0
                );
            }
            _ => {
                self.stop_midi_recording(MidiCaptureEndReason::Cancelled);
                self.midi_recording.detail = match &reply.outcome {
                    AudioOutcome::Failed(error) => error.clone(),
                    _ => "Armement MIDI dépassé ou non confirmé ; journal préservé".into(),
                };
            }
        }
        self.status = self.midi_recording.detail.clone();
        true
    }
    pub(super) fn poll_midi_recording(&mut self) -> bool {
        self.poll_midi_recovery();
        let result = self.midi_recording.active.as_mut().and_then(|active| {
            self.midi_recording.last_status = active.writer.status();
            active.writer.try_outcome()
        });
        if let Some(result) = result {
            let active = self
                .midi_recording
                .active
                .take()
                .expect("active writer completed");
            self.midi_recording.last_journal = active.journal.display().to_string();
            match result {
                Ok(MidiRecordingOutcome::Completed(receipt))
                    if receipt.spec == active.spec && !self.closing =>
                {
                    if active.review || receipt.incomplete {
                        self.midi_recording.detail = if receipt.spec.route().session
                            != self.generation
                            || receipt.spec.revision() != self.controller.snapshot().revision
                            || receipt.spec.route().epoch != self.epoch
                        {
                            "Contexte modifié, récupérer le journal pour vérifier les passes".into()
                        } else {
                            self.show_midi_review(receipt).unwrap_or_else(|e| e)
                        };
                    } else {
                        self.midi_recording.pending = Some(receipt);
                        self.midi_recording.detail =
                            "Journal MIDI finalisé, publication du motif en cours".into();
                    }
                }
                Ok(MidiRecordingOutcome::Empty(receipt)) => {
                    self.midi_recording.detail = format!(
                        "Prise MIDI sans note de durée positive ; {} occurrences nulles ; aucun clip créé. Journal : {}",
                        receipt.zero_duration_notes,
                        receipt.journal.display()
                    );
                }
                Ok(_) => {
                    self.midi_recording.detail =
                        "Projet fermé ou receipt incompatible ; journal MIDI conservé sans import"
                            .into()
                }
                Err(error) => {
                    self.midi_recording.detail = format!(
                        "Prise MIDI interrompue. {error} · Dossier prévu pour la prise : {}",
                        active.journal.display()
                    )
                }
            }
            self.status = self.midi_recording.detail.clone();
        }
        let Some(receipt) = self.midi_recording.pending.take() else {
            return false;
        };
        if self.closing {
            self.midi_recording.detail = "Journal MIDI conservé à la fermeture".into();
            return false;
        }
        let spec = receipt.spec;
        let d = &self.controller.snapshot().document;
        let error = if spec.revision() != self.controller.snapshot().revision
            || spec.route().session != self.generation
            || spec.route().epoch != self.epoch
            || Some(spec.route().sample_rate) != self.audio_rate
            || spec.clock().tempo_milli_bpm() != d.tempo_milli_bpm()
        {
            Some("Contexte de prise MIDI modifié ; import refusé et journal conservé".to_string())
        } else {
            None
        };
        if let Some(error) = error {
            self.midi_recording.detail = error.clone();
            self.status = error;
            return false;
        }
        let (edit, dropped) = match command(&receipt) {
            Ok(value) => value,
            Err(error) => {
                self.status = error.clone();
                self.midi_recording.detail = error;
                return false;
            }
        };
        let admission = match self.reserve() {
            Ok(value) => value,
            Err(_) => {
                self.midi_recording.pending = Some(receipt);
                return false;
            }
        };
        if let Err(error) = self.recording_memory_admission(&edit, spec.route().sample_rate) {
            self.status = error.clone();
            self.midi_recording.detail = error;
            return false;
        }
        if let Err(error) = self.controller.execute(edit) {
            self.status = error.to_string();
            self.midi_recording.detail = self.status.clone();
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
        self.selected_track = spec.route().target.track.to_string();
        self.midi_recording.detail = format!(
            "{} notes MIDI importées, {} durées nulles exclues ; {}. Journal : {}",
            receipt.notes.len() - ((dropped - receipt.zero_duration_notes) as usize),
            dropped,
            if receipt.incomplete {
                "préfixe interrompu, vérifier la prise"
            } else {
                "prise complète"
            },
            receipt.journal.display()
        );
        self.midi_report = self.midi_recording.detail.clone();
        self.status = self.midi_report.clone();
        if let Err(error) = self.queue_update(admission) {
            self.status = error;
        }
        true
    }
    pub(super) fn midi_recording_projection(&self) -> serde_json::Value {
        let s = self
            .midi_recording
            .active
            .as_ref()
            .map(|a| a.writer.status())
            .unwrap_or(self.midi_recording.last_status);
        serde_json::json!({"busy":self.midi_recording_busy(),"active":self.midi_recording.active.is_some(),
            "awaitingAck":!self.midi_recording.requests.is_empty(),"detail":self.midi_recording.detail,
            "journal":self.midi_recording.last_journal,"capturedBlocks":s.captured_blocks.to_string(),
            "writtenSequence":s.written_sequence.to_string(),"durableSequence":s.durable_sequence.to_string(),
            "loopActive":self.looping,"review":self.midi_recording.review.is_some(),"recovering":self.midi_recording.recovery.is_some(),"passes":self.midi_passes(),
            "canArm":self.midi_recording.review.is_none() && self.audio.started && self.audio_ready && self.live_midi.audio_linked
                && !self.capture_busy() && !self.opening && !self.closing
                && self.jobs.is_empty() && !self.audio_transport_pending()})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use studio_project_worker::{JobContext, JobOutput, WorkerServices};
    use studio_realtime_contracts::{
        EngineFrame, LiveNoteHandle, LiveRoute, LiveTarget, MetronomeProgram, MidiCaptureStart,
        TransportPosition,
    };
    use studio_recording::MidiRecordedNote;
    struct NoDisk;
    impl WorkerServices for NoDisk {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("unused".into())
        }
    }
    fn receipt() -> MidiRecordingReceipt {
        let spec = MidiRecordingSpec::new(
            MidiCaptureId(1),
            ProjectRevision(0),
            LiveRoute {
                session: 1,
                stream: 2,
                epoch: EngineEpoch(1),
                sample_rate: 44100,
                target: LiveTarget {
                    track: 3,
                    device: 4,
                },
            },
            1,
            MetronomeProgram::new(137123, 7, 8).unwrap(),
        )
        .unwrap();
        MidiRecordingReceipt {
            spec,
            start: Some(MidiCaptureStart {
                engine_frame: EngineFrame(100),
                transport: TransportPosition(137),
            }),
            end: TransportPosition(1743),
            notes: vec![MidiRecordedNote {
                id: LiveNoteHandle {
                    stream: 2,
                    occurrence: 1,
                },
                start: TransportPosition(743),
                end: TransportPosition(1743),
                key: 60,
                velocity: 100,
                closed_by_terminal: true,
            }],
            controllers: Vec::new(),
            zero_duration_notes: 1,
            terminal: None,
            journal: PathBuf::from("immutable-fixture/midi.journal"),
            durable_sequence: 7,
            incomplete: true,
        }
    }
    #[test]
    fn midi_recorded_note_conversion_rounds_absolute_endpoints_once_and_keeps_initial_silence() {
        let r = receipt();
        let (edit, dropped) = command(&r).unwrap();
        assert_eq!(dropped, 1);
        let EditCommand::ImportRecordedNotesToTrack {
            track,
            device,
            start,
            pattern,
        } = edit
        else {
            panic!("canonical command");
        };
        assert_eq!(track.get(), 3);
        assert_eq!(device.get(), 4);
        let absolute = |f| BeatTime::from_frames(f, 44100, 137123).ticks();
        assert_eq!(start.ticks(), absolute(137));
        assert_eq!(pattern.length.ticks(), absolute(1743) - absolute(137));
        assert_eq!(
            pattern.notes[0].start.ticks(),
            absolute(743) - absolute(137)
        );
        assert_eq!(
            pattern.notes[0].length.ticks(),
            absolute(1743) - absolute(743)
        );
        assert!(pattern.notes[0].start.ticks() > 0);
    }
    #[test]
    fn midi_review_selects_one_pass_with_channel_cc_and_one_undo() {
        use studio_realtime_contracts::{CaptureLoop, MidiCaptureOptions, MidiCapturedControl};
        use studio_recording::midi::MidiRecordedControl;
        let mut s = Session::new("test-midi".into(), ProjectWorker::with_services(NoDisk));
        let mut d = ProjectDocument::new("Prise");
        let clip = d
            .create_instrument_clip(
                "Synth".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(TICKS_PER_BEAT),
                Default::default(),
            )
            .unwrap();
        let track = d.placement(clip).unwrap().track();
        let device = d.track(track).unwrap().device().unwrap();
        s.controller = ProjectController::new(d).unwrap();
        let before = s.controller.snapshot().document.clone();
        let mut r = receipt();
        let mut route = r.spec.route();
        route.target = LiveTarget {
            track: track.get(),
            device: device.get(),
        };
        r.spec = MidiRecordingSpec::new(
            MidiCaptureId(1),
            ProjectRevision(0),
            route,
            1,
            MetronomeProgram::default(),
        )
        .unwrap()
        .with_options(MidiCaptureOptions {
            loop_range: Some(CaptureLoop {
                start: TransportPosition(137),
                end: TransportPosition(1137),
            }),
            channel: 4,
            ..Default::default()
        })
        .unwrap();
        r.controllers.push(MidiRecordedControl {
            at: TransportPosition(1200),
            message: MidiCapturedControl {
                channel: 4,
                controller: 74,
                value: 110,
            },
        });
        s.show_midi_review(r.clone()).unwrap();
        assert_eq!(
            s.midi_recording_projection()["passes"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(s.review_midi_recording("midi.record_apply", "3").is_err());
        s.review_midi_recording("midi.record_discard", "").unwrap();
        assert_eq!(s.controller.snapshot().document, before);
        assert!(!s.controller.can_undo());
        s.show_midi_review(r).unwrap();
        s.review_midi_recording("midi.record_apply", "1").unwrap();
        let after = &s.controller.snapshot().document;
        assert_eq!(after.clips().len(), 2);
        let id = after.clips().last().unwrap().id();
        let pattern = after.pattern_for_clip(id).unwrap();
        assert_eq!(pattern.channel(), 4);
        assert_eq!(pattern.notes().len(), 1);
        assert_eq!(pattern.notes()[0].start(), BeatTime::ZERO);
        assert_eq!(pattern.controllers()[0].controller(), 74);
        assert_eq!(pattern.controllers()[0].value(), 110);
        assert_eq!(pattern.controllers()[0].channel(), 4);
        assert!(s.controller.undo());
        // History restores musical content, reserving consumed identities.
        let restored = &s.controller.snapshot().document;
        assert_eq!(restored.clips(), before.clips());
        assert_eq!(restored.patterns(), before.patterns());
        assert_eq!(restored.placements(), before.placements());
        assert_eq!(restored.devices(), before.devices());
        assert!(!s.controller.can_undo());
    }
    #[test]
    fn midi_stale_context_and_missing_source_do_not_mutate_project_or_history() {
        let mut s = Session::new(
            "midi-refusal-fixture".into(),
            ProjectWorker::with_services(NoDisk),
        );
        let before = s.controller.snapshot().clone();
        assert!(s.start_midi_recording("1@3/4").is_err());
        assert_eq!(s.controller.snapshot(), &before);
        assert!(!s.controller.can_undo());
        let mut r = receipt();
        r.spec = MidiRecordingSpec::new(
            MidiCaptureId(1),
            ProjectRevision(999),
            r.spec.route(),
            1,
            r.spec.clock(),
        )
        .unwrap();
        s.midi_recording.pending = Some(r);
        assert!(!s.poll_midi_recording());
        assert_eq!(s.controller.snapshot(), &before);
        assert!(s.midi_recording.pending.is_none());
        assert!(s.status.contains("Contexte"));
        assert!(!s.controller.can_undo());
    }
}
