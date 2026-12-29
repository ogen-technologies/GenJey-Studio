//! Original project and a reproducible control script using the real engine.
//! This preview is not a durable capture of launcher gestures into arrangement.
use super::*;
use studio_audio_engine::AudioEngine;
use studio_domain::{ClipId, SlotId, TrackId};
use studio_realtime_contracts::{
    EffectProgram, LaunchQuantization, PlaybackAction, PlaybackRequest, TICKS_PER_BEAT,
    TransportPosition,
};
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn edit(c: &mut ProjectController, command: EditCommand) -> Result<(), String> {
    c.execute(command).map_err(|e| e.to_string())
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    super::demo(dir)?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::from_snapshot(repo.load(dir).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    edit(&mut c, EditCommand::SetTempo { milli_bpm: 137_125 })?;
    let sample = c.snapshot().document.clips()[0].id();
    let track = c
        .snapshot()
        .document
        .placement(sample)
        .ok_or("Placement absent")?
        .track();
    for program in [
        EffectProgram::Delay {
            time_ms: 90.0,
            feedback: 0.4,
            mix: 0.35,
        },
        EffectProgram::Reverb {
            room_size: 0.55,
            damping: 0.5,
            mix: 0.3,
        },
    ] {
        edit(&mut c, EditCommand::AddEffect { track, program })?;
    }
    edit(
        &mut c,
        EditCommand::CreateInstrumentClip {
            name: "Mélodie · source unique".into(),
            start: BeatTime::ZERO,
            length: beat(4),
            params: studio_domain::SynthParameters::default(),
        },
    )?;
    let melody = c
        .snapshot()
        .document
        .clips()
        .last()
        .ok_or("Mélodie absente")?
        .id();
    let melody_track = c
        .snapshot()
        .document
        .placement(melody)
        .ok_or("Piste mélodie absente")?
        .track();
    for (step, key) in [60, 64, 67, 62].into_iter().enumerate() {
        edit(
            &mut c,
            EditCommand::AddNote {
                clip: melody,
                key,
                velocity: 85,
                start: BeatTime::from_ticks(step as i64 * TICKS_PER_BEAT + 11_337),
                length: BeatTime::from_ticks(TICKS_PER_BEAT * 3 / 4),
            },
        )?;
    }
    for (name, quantization) in [
        ("Couplet", LaunchQuantization::Quarter),
        ("Variation", LaunchQuantization::Bar),
        ("Arrêt explicite", LaunchQuantization::Quarter),
    ] {
        edit(
            &mut c,
            EditCommand::CreateScene {
                name: name.into(),
                quantization,
            },
        )?;
    }
    let scenes: Vec<_> = c
        .snapshot()
        .document
        .scenes()
        .iter()
        .map(|s| s.id())
        .collect();
    for (clip, track) in [(sample, track), (melody, melody_track)] {
        for scene in &scenes[..2] {
            edit(
                &mut c,
                EditCommand::DuplicateClipToLauncher {
                    clip,
                    track,
                    scene: *scene,
                },
            )?;
        }
        edit(
            &mut c,
            EditCommand::SetStopSlot {
                track,
                scene: scenes[2],
            },
        )?;
    }
    let document = &c.snapshot().document;
    let source = |track, scene| -> Result<(SlotId, ClipId), String> {
        let slot = document.slot_at(track, scene).ok_or("Slot absent")?;
        Ok((slot.id(), slot.clip().ok_or("Source absente")?))
    };
    let (first, first_clip) = source(track, scenes[0])?;
    let (variation, variation_clip) = source(track, scenes[1])?;
    let (notes, notes_clip) = source(melody_track, scenes[0])?;
    edit(
        &mut c,
        EditCommand::SetClipProperties {
            clip: variation_clip,
            gain: 0.65,
            reverse: true,
        },
    )?;
    let snapshot = c.snapshot().clone();
    let saved = repo.save(dir, &snapshot).map_err(|e| e.to_string())?;
    if !saved.durable {
        return Err("Démo non durable".into());
    }
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if reopened != snapshot {
        return Err("Scènes différentes après réouverture".into());
    }
    let arrangement = studio_graph_compiler::render(
        &reopened,
        dir,
        &dir.join("launcher-arrangement.wav"),
        48000,
    )?;
    let script = Script {
        sample_track: track,
        first,
        first_clip,
        variation,
        variation_clip,
        melody_track,
        notes,
        notes_clip,
    };
    let (audio, receipts) = preview(&snapshot, dir, &script, 137)?;
    let (again, reopened_receipts) = preview(&reopened, dir, &script, 257)?;
    if audio != again || receipts != reopened_receipts {
        return Err("Le script de lecture dépend du quantum ou de la réouverture".into());
    }
    studio_media::write_wav(&dir.join("launcher-preview.wav"), 48000, &audio)?;
    let peak = audio
        .iter()
        .flatten()
        .copied()
        .map(f32::abs)
        .fold(0.0, f32::max);
    if !(0.01..1.0).contains(&peak) {
        return Err(format!("Preview silencieux ou écrêté : {peak}"));
    }
    for asset in snapshot.document.assets() {
        if studio_media::content_hash(&dir.join(asset.relative_path()))? != asset.hash() {
            return Err("Média original modifié".into());
        }
    }
    let evidence = serde_json::json!({"profile":"CORE_HEADLESS", "schema":snapshot.document.version(),
        "revision":snapshot.revision.0, "sample_rate":48000,"tempo_milli_bpm":137125,
        "frames":audio.len(),"peak":peak,"quanta":[137,257],"reopen_bit_identical":true,
        "arrangement_frames":arrangement.frames,"arrangement_sha256":studio_media::content_hash(&dir.join("launcher-arrangement.wav"))?,
        "preview_sha256":studio_media::content_hash(&dir.join("launcher-preview.wav"))?,"receipts":receipts,
        "scope":"Script de contrôle hors ligne ; pas capture des gestes ni qualification du matériel"});
    std::fs::write(
        dir.join("launcher-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "LAUNCHER_DEMO_PASS : {} • {} frames • pic {:.6} • ACK sample exacts • arrangement et preview distincts",
        dir.display(),
        audio.len(),
        peak
    );
    Ok(())
}
struct Script {
    sample_track: TrackId,
    first: SlotId,
    first_clip: ClipId,
    variation: SlotId,
    variation_clip: ClipId,
    melody_track: TrackId,
    notes: SlotId,
    notes_clip: ClipId,
}
fn preview(
    snapshot: &studio_domain::ProjectSnapshot,
    dir: &Path,
    script: &Script,
    quantum: usize,
) -> Result<(Vec<[f32; 2]>, Vec<serde_json::Value>), String> {
    let rate = 48000;
    let tempo = snapshot.document.tempo_milli_bpm();
    let at = |n| beat(n).to_frames(rate, tempo) as usize;
    let mut engine = AudioEngine::new(studio_graph_compiler::compile(
        snapshot,
        dir,
        rate,
        EngineEpoch(1),
    )?);
    engine.seek(TransportPosition(1));
    engine.play(true);
    let actions = [
        (
            0,
            PlaybackAction::Launch {
                track: script.sample_track.get(),
                slot: script.first.get(),
                clip: script.first_clip.get(),
            },
            LaunchQuantization::Quarter,
        ),
        (
            0,
            PlaybackAction::Launch {
                track: script.melody_track.get(),
                slot: script.notes.get(),
                clip: script.notes_clip.get(),
            },
            LaunchQuantization::Quarter,
        ),
        (
            at(2),
            PlaybackAction::Launch {
                track: script.sample_track.get(),
                slot: script.variation.get(),
                clip: script.variation_clip.get(),
            },
            LaunchQuantization::Bar,
        ),
        (
            at(4),
            PlaybackAction::StopClip {
                track: script.sample_track.get(),
            },
            LaunchQuantization::Quarter,
        ),
        (
            at(6),
            PlaybackAction::ResumeArrangement {
                track: script.sample_track.get(),
            },
            LaunchQuantization::Immediate,
        ),
        (
            at(7),
            PlaybackAction::StopClip {
                track: script.melody_track.get(),
            },
            LaunchQuantization::Immediate,
        ),
    ];
    let end = at(10) + 96000;
    let mut audio = Vec::with_capacity(end);
    let mut receipts = Vec::with_capacity(actions.len());
    let mut next = 0;
    let mut left = vec![0.0; quantum];
    let mut right = vec![0.0; quantum];
    while audio.len() < end {
        while next < actions.len() && actions[next].0 == audio.len() {
            let (_, action, quantization) = actions[next];
            let request = PlaybackRequest::new(
                next as u64 + 1,
                engine.playback_scope(),
                action,
                quantization,
            )
            .map_err(|r| format!("Script invalide : {r:?}"))?;
            engine
                .request_playback(request)
                .map_err(|r| format!("Script non admis : {r:?}"))?;
            next += 1;
        }
        let stop = actions.get(next).map_or(end, |a| a.0);
        let frames = quantum.min(stop - audio.len()).min(end - audio.len());
        engine.process(&mut left[..frames], &mut right[..frames]);
        audio.extend((0..frames).map(|i| [left[i], right[i]]));
        while let Some(ack) = engine.try_playback_ack() {
            let applied = ack.result.map_err(|r| format!("Script refusé : {r:?}"))?;
            // Block offset varies with quantum; actual signal time must not.
            receipts.push(serde_json::json!({"serial":ack.serial,"track":ack.track,
                "engine_frame":applied.engine_frame.0,"transport_frame":applied.transport.0,
                "before":format!("{:?}",applied.before),"after":format!("{:?}",applied.after)}));
        }
    }
    if receipts.len() != actions.len()
        || engine.metrics().invalid_blocks != 0
        || engine.metrics().effect_failures != 0
        || engine.metrics().sequence_overflows != 0
    {
        return Err("Script incomplet ou erreur DSP".into());
    }
    Ok((audio, receipts))
}
