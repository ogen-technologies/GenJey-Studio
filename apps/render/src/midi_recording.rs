//! Reproducible original performance through the real admission observer,
//! durable journal and canonical pattern. No ALSA device is required.
use super::*;
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{
    AudioEngine, LiveInputSender, LiveSafety, live_input_pair, midi_capture_pair,
};
use studio_realtime_contracts::*;
use studio_recording::{MidiRecording, MidiRecordingOutcome};
fn wait(mut ready: impl FnMut() -> bool) -> Result<(), String> {
    let limit = Instant::now() + Duration::from_secs(10);
    while !ready() {
        if Instant::now() >= limit {
            return Err("Writer MIDI de démo bloqué ; journal conservé".into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}
fn send(
    sender: &mut LiveInputSender,
    safety: &LiveSafety,
    route: LiveRoute,
    message: LiveMessage,
) -> Result<(), String> {
    sender
        .try_push(LivePacket {
            route,
            cut_serial: safety.serial(),
            message,
        })
        .map_err(|_| "Ingress de démo saturé".into())
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_ok() {
        return Err("midi-recording-demo exige un nouveau dossier".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut c = ProjectController::new(
        studio_application::create_document(
            "Performance MIDI originale — notes et journal",
            &LinuxProjectIdentity,
        )
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::SetTempo { milli_bpm: 137123 })
        .map_err(|e| e.to_string())?;
    c.execute(EditCommand::CreateInstrumentClip {
        name: "Synthé joué puis éditable".into(),
        start: BeatTime::ZERO,
        length: BeatTime::from_ticks(2 * TICKS_PER_BEAT),
        params: studio_domain::SynthParameters::default(),
    })
    .map_err(|e| e.to_string())?;
    let track = c.snapshot().document.tracks()[0].id();
    let device = c.snapshot().document.tracks()[0]
        .device()
        .ok_or("Device synth absent")?;
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::ParametricEq {
            frequency_hz: 880.0,
            q: 0.7,
            gain_db: -3.0,
        },
    })
    .map_err(|e| e.to_string())?;
    let rate = 48000;
    let quantum = 257;
    let epoch = EngineEpoch(1);
    let generation = 1;
    let mut engine = AudioEngine::new(studio_graph_compiler::compile(
        c.snapshot(),
        dir,
        rate,
        epoch,
    )?);
    let safety = LiveSafety::default();
    let (mut sender, input) = live_input_pair(safety.clone(), generation, epoch, rate);
    engine
        .attach_live_input(input)
        .map_err(|_| "Attachement live refusé")?;
    let route = LiveRoute {
        session: generation,
        stream: 1,
        epoch,
        sample_rate: rate,
        target: LiveTarget {
            track: track.get(),
            device: device.get(),
        },
    };
    send(&mut sender, &safety, route, LiveMessage::Activate)?;
    let mut left = [0.0; 257];
    let mut right = [0.0; 257];
    engine.process(&mut left, &mut right);
    if safety.active_stream() != route.stream {
        return Err("Activation live non confirmée".into());
    }
    engine.seek(TransportPosition(137));
    let clock = c.snapshot().document.time_signature();
    let spec = MidiRecordingSpec::new(
        MidiCaptureId(1),
        c.snapshot().revision,
        route,
        safety.serial(),
        MetronomeProgram::new(137123, clock.0, clock.1).map_err(|e| format!("Horloge : {e:?}"))?,
    )
    .map_err(str::to_owned)?;
    let (mut endpoint, reader, control) = midi_capture_pair(spec, 64).map_err(str::to_owned)?;
    let spool = dir.join("recordings/performance-originale");
    let mut writer = MidiRecording::spawn(spool.clone(), reader)?;
    let admitted = engine
        .arm_midi_capture(spec)
        .map_err(|e| format!("Arm MIDI : {e:?}"))?;
    let handle = |occurrence| LiveNoteHandle {
        stream: route.stream,
        occurrence,
    };
    let mut peak = 0.0_f32;
    for block in 0..128_u64 {
        let changes: &[LiveMessage] = match block {
            4 => &[LiveMessage::NoteOn {
                id: handle(1),
                key: 60,
                velocity: 100,
            }],
            24 => &[LiveMessage::NoteOff { id: handle(1) }],
            32 => &[LiveMessage::NoteOn {
                id: handle(2),
                key: 64,
                velocity: 92,
            }],
            52 => &[LiveMessage::NoteOff { id: handle(2) }],
            64 => &[LiveMessage::NoteOn {
                id: handle(3),
                key: 67,
                velocity: 108,
            }],
            84 => &[LiveMessage::NoteOff { id: handle(3) }],
            96 => &[
                LiveMessage::NoteOn {
                    id: handle(4),
                    key: 72,
                    velocity: 84,
                },
                LiveMessage::NoteOff { id: handle(4) },
            ],
            104 => &[LiveMessage::NoteOn {
                id: handle(5),
                key: 55,
                velocity: 100,
            }],
            _ => &[],
        };
        for message in changes {
            send(&mut sender, &safety, route, *message)?;
        }
        let timing = engine
            .preview_block(quantum)
            .map_err(|e| format!("Bloc : {e:?}"))?;
        let status = engine.process_clocked_input_current_with_midi_capture(
            &mut left,
            &mut right,
            None,
            timing,
            Some(&mut endpoint),
        );
        if status != ProcessStatus::Ok {
            return Err("DSP live de démo invalide".into());
        }
        peak = left
            .iter()
            .chain(right.iter())
            .fold(peak, |p, v| p.max(v.abs()));
        // Offline producer may wait; this wait never belongs to a callback.
        wait(|| writer.status().durable_sequence > block)?;
    }
    if !control.request_stop(MidiCaptureEndReason::UserStop) {
        return Err("Stop MIDI refusé".into());
    }
    let timing = engine
        .preview_block(quantum)
        .map_err(|e| format!("Fin : {e:?}"))?;
    engine.process_clocked_input_current_with_midi_capture(
        &mut left,
        &mut right,
        None,
        timing,
        Some(&mut endpoint),
    );
    let mut outcome = None;
    wait(|| {
        outcome = writer.try_outcome();
        outcome.is_some()
    })?;
    let receipt = match outcome.ok_or("Receipt absent")?? {
        MidiRecordingOutcome::Completed(receipt) => receipt,
        MidiRecordingOutcome::Empty(_) => return Err("Prise de démo vide".into()),
    };
    let start = receipt.start.ok_or("Origine absente")?;
    if start != admitted
        || receipt.notes.len() != 4
        || receipt.zero_duration_notes != 1
        || receipt.durable_sequence != 128
        || receipt.end.0 != 137 + 128 * 257
        || !receipt.notes.last().is_some_and(|n| n.closed_by_terminal)
        || safety.active_stream() != route.stream
        || !engine.is_playing()
        || peak < 0.01
    {
        return Err("Oracle MIDI admission/FIFO/temps/held/monitoring incorrect".into());
    }
    let original_hash = studio_media::content_hash(&receipt.journal)?;
    let recovered = studio_recording::recover_midi(&spool)?;
    if recovered.notes != receipt.notes
        || recovered.start != receipt.start
        || recovered.end != receipt.end
        || recovered.incomplete
        || receipt.incomplete
    {
        return Err("Recovery MIDI non identique".into());
    }
    let (position, pattern, dropped) = studio_application::recorded_note_pattern(
        "Prise MIDI originale".into(),
        start.transport,
        receipt.end,
        rate,
        spec.clock().tempo_milli_bpm(),
        receipt
            .notes
            .iter()
            .map(|n| (n.key, n.velocity, n.start, n.end)),
    )
    .map_err(|e| e.to_string())?;
    if dropped != 0 {
        return Err("Arrondi MIDI inattendu".into());
    }
    let mut before = c.snapshot().document.clone();
    c.execute(EditCommand::ImportRecordedNotesToTrack {
        track,
        device,
        start: position,
        pattern,
    })
    .map_err(|e| e.to_string())?;
    let after = c.snapshot().document.clone();
    // Undo restores musical content while keeping the identifier high-water.
    before.retain_identifier_high_water(&after);
    if !c.undo()
        || c.snapshot().document != before
        || !c.redo()
        || c.snapshot().document != after
        || studio_media::content_hash(&receipt.journal)? != original_hash
    {
        return Err("Undo MIDI a modifié la source ou le device".into());
    }
    let repo = DirectoryRepository::new();
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let output = dir.join("midi-performance.wav");
    let rendered = studio_graph_compiler::render(c.snapshot(), dir, &output, rate)?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    let second = dir.join("midi-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &second, rate)?;
    let hash = studio_media::content_hash(&output)?;
    if rendered.peak < 0.01 || rendered.clipped || hash != studio_media::content_hash(&second)? {
        return Err("Rendu MIDI silencieux, écrêté ou round-trip différent".into());
    }
    let evidence = serde_json::json!({"profile":"CORE_HEADLESS admitted live events, no physical MIDI/audio device",
        "sample_rate":rate,"quantum":quantum,"tempo_milli_bpm":137123,
        "timestamp_precision":"engine consumption, block offsets currently zero",
        "durable_blocks":receipt.durable_sequence,"notes":receipt.notes.len(),
        "zero_duration_notes":receipt.zero_duration_notes,"terminal_held_note_closed":true,
        "recording_start":start.transport.0,"recording_end":receipt.end.0,
        "journal_sha256":original_hash,"live_peak":peak,"render_peak":rendered.peak,
        "mix_frames":rendered.frames,"mix_sha256":hash,"reopen_identical":true,
        "monitoring_survives_stop":true,"undo_preserves_source_device":true,
        "limitation":"Live FIFO and sequencer Off-before-On differ for equal-time voice stealing; no universal live/render identity asserted"});
    fs::write(
        dir.join("audio-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "MIDI_RECORDING_DEMO_PASS: {} ; 4 notes, zero-duration raw preserved, held closure, undo/source, recovery/reopen/common render",
        dir.display()
    );
    Ok(())
}
