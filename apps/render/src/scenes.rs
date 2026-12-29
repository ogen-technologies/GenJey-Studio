//! Reproducible scene control script using the playback engine. Not a gesture capture.
use super::*;
use studio_audio_engine::AudioEngine;
use studio_realtime_contracts::{
    LaunchQuantization, PlaybackAction, PlaybackBatchRequest, PlaybackRejection,
    TrackPlaybackAuthority, TransportPosition,
};

pub(super) fn demo(dir: &Path) -> Result<(), String> {
    launcher::demo(dir)?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::from_snapshot(repo.load(dir).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let scene = c.snapshot().document.scenes()[0].id();
    let stop_track = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .filter(|t| t.kind() == studio_domain::TrackKind::Audio)
        .nth(1)
        .ok_or("Piste Stop absente")?
        .id();
    c.execute(EditCommand::SetStopSlot {
        track: stop_track,
        scene,
    })
    .map_err(|e| e.to_string())?;
    let snapshot = c.snapshot().clone();
    let receipt = repo.save(dir, &snapshot).map_err(|e| e.to_string())?;
    if !receipt.durable {
        return Err("Scène non durable".into());
    }
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if reopened != snapshot {
        return Err("Scène différente après réouverture".into());
    }
    let (audio, receipts) = preview(&snapshot, dir, 137)?;
    let (again, reopened_receipts) = preview(&reopened, dir, 257)?;
    if audio != again || receipts != reopened_receipts {
        return Err("Scènes différentes selon quantum/réouverture".into());
    }
    studio_media::write_wav(&dir.join("scenes-preview.wav"), 48000, &audio)?;
    let arrangement =
        studio_graph_compiler::render(&reopened, dir, &dir.join("scenes-arrangement.wav"), 48000)?;
    let peak = audio
        .iter()
        .flatten()
        .copied()
        .map(f32::abs)
        .fold(0.0, f32::max);
    if !(0.01..1.0).contains(&peak) {
        return Err(format!("Scènes silencieuses ou écrêtées : {peak}"));
    }
    for asset in snapshot.document.assets() {
        if studio_media::content_hash(&dir.join(asset.relative_path()))? != asset.hash() {
            return Err("Média original modifié".into());
        }
    }
    let evidence = serde_json::json!({"profile":"CORE_HEADLESS","schema":snapshot.document.version(),"revision":snapshot.revision.0,"sample_rate":48000,"tempo_milli_bpm":137125,
        "frames":audio.len(),"peak":peak,"quanta":[137,257],"reopen_bit_identical":true,"receipts":receipts,
        "arrangement_frames":arrangement.frames,"arrangement_sha256":studio_media::content_hash(&dir.join("scenes-arrangement.wav"))?,
        "preview_sha256":studio_media::content_hash(&dir.join("scenes-preview.wav"))?,
        "scope":"Script de contrôle du moteur commun ; pas capture durable des gestes ni qualification matérielle"});
    std::fs::write(
        dir.join("scenes-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "SCENES_DEMO_PASS : {} • {} frames • pic {:.6} • scène Audio/Notes/Stop/vide, annulation, arrêt/reprise atomiques",
        dir.display(),
        audio.len(),
        peak
    );
    Ok(())
}
fn preview(
    snapshot: &studio_domain::ProjectSnapshot,
    dir: &Path,
    quantum: usize,
) -> Result<(Vec<[f32; 2]>, Vec<serde_json::Value>), String> {
    let doc = &snapshot.document;
    let scene = doc.scenes()[0].id();
    let scene_actions: Vec<_> = doc
        .tracks()
        .iter()
        .filter_map(|track| {
            doc.slot_at(track.id(), scene)
                .map(|slot| match slot.clip() {
                    Some(clip) => PlaybackAction::Launch {
                        track: track.id().get(),
                        slot: slot.id().get(),
                        clip: clip.get(),
                    },
                    None => PlaybackAction::StopClip {
                        track: track.id().get(),
                    },
                })
        })
        .collect();
    let sequenced: Vec<_> = doc
        .tracks()
        .iter()
        .filter(|t| {
            matches!(
                t.kind(),
                studio_domain::TrackKind::Audio | studio_domain::TrackKind::Instrument
            )
        })
        .map(|t| t.id().get())
        .collect();
    if scene_actions.len() != 3 || sequenced.len() != 4 {
        return Err("Démo sans les quatre portées exigées".into());
    }
    let mut engine = AudioEngine::new(studio_graph_compiler::compile(
        snapshot,
        dir,
        48000,
        EngineEpoch(1),
    )?);
    let start = engine.playback_snapshot();
    let pending = PlaybackBatchRequest::new(
        90,
        engine.playback_scope(),
        &scene_actions,
        LaunchQuantization::Bar,
    )
    .map_err(|e| format!("{e:?}"))?;
    engine
        .request_playback_batch(pending)
        .map_err(|e| format!("{e:?}"))?;
    engine.process(&mut [], &mut []);
    if engine.try_playback_receipt().is_some()
        || !engine.cancel_playback_request(90, PlaybackRejection::Cancelled)
    {
        return Err("Annulation en pause non confirmée".into());
    }
    let cancelled = engine
        .try_playback_receipt()
        .and_then(|r| r.as_batch())
        .ok_or("Reçu annulation absent")?;
    if cancelled.result != Err(PlaybackRejection::Cancelled)
        || engine.playback_snapshot().tracks != start.tracks
    {
        return Err("Annulation a modifié une source".into());
    }
    engine.seek(TransportPosition(1));
    engine.play(true);
    let beat_frames = |n: i64| {
        BeatTime::from_ticks(n * studio_realtime_contracts::TICKS_PER_BEAT)
            .to_frames(48000, doc.tempo_milli_bpm()) as usize
    };
    let stops: Vec<_> = sequenced
        .iter()
        .map(|&track| PlaybackAction::StopClip { track })
        .collect();
    let resumes: Vec<_> = sequenced
        .iter()
        .map(|&track| PlaybackAction::ResumeArrangement { track })
        .collect();
    let script = [
        (0, scene_actions.as_slice(), LaunchQuantization::Quarter),
        (
            beat_frames(4),
            stops.as_slice(),
            LaunchQuantization::Immediate,
        ),
        (
            beat_frames(6),
            resumes.as_slice(),
            LaunchQuantization::Immediate,
        ),
    ];
    let end = beat_frames(10) + 96000;
    let mut audio = Vec::with_capacity(end);
    let mut receipts = Vec::with_capacity(script.len());
    let mut next = 0;
    let mut left = vec![0.0; quantum];
    let mut right = vec![0.0; quantum];
    while audio.len() < end {
        while next < script.len() && script[next].0 == audio.len() {
            let (_, actions, quantization) = script[next];
            engine
                .request_playback_batch(
                    PlaybackBatchRequest::new(
                        next as u64 + 1,
                        engine.playback_scope(),
                        actions,
                        quantization,
                    )
                    .map_err(|e| format!("{e:?}"))?,
                )
                .map_err(|e| format!("{e:?}"))?;
            next += 1;
        }
        let boundary = script.get(next).map_or(end, |entry| entry.0);
        let frames = quantum.min(boundary - audio.len()).min(end - audio.len());
        engine.process(&mut left[..frames], &mut right[..frames]);
        audio.extend((0..frames).map(|i| [left[i], right[i]]));
        while let Some(receipt) = engine.try_playback_receipt() {
            let ack = receipt.as_batch().ok_or("Reçu simple inattendu")?;
            let applied = ack.result.map_err(|e| format!("Scène refusée : {e:?}"))?;
            let transitions: Vec<_> = applied.transitions.iter().flatten().map(|t|serde_json::json!({"track":t.track,"before":format!("{:?}", t.before),"after":format!("{:?}",t.after)})).collect();
            if ack.serial == 1 {
                if applied.transport.0 != 21003
                    || applied.engine_frame.0 != 21002
                    || transitions.len() != 3
                {
                    return Err("Scène hors frontière commune21003".into());
                }
                let omitted = sequenced
                    .iter()
                    .find(|&&track| !scene_actions.iter().any(|action| action.track() == track))
                    .ok_or("Piste vide absente")?;
                if engine
                    .playback_snapshot()
                    .tracks
                    .iter()
                    .flatten()
                    .find(|t| t.track == *omitted)
                    .is_none_or(|t| t.authority != TrackPlaybackAuthority::Arrangement)
                {
                    return Err("Cellule vide a modifié sa piste".into());
                }
            }
            receipts.push(serde_json::json!({"serial":ack.serial,"engine_frame":applied.engine_frame.0,"transport_frame":applied.transport.0,"transitions":transitions}));
        }
    }
    if receipts.len() != script.len()
        || engine.metrics().invalid_blocks != 0
        || engine.metrics().effect_failures != 0
        || engine.metrics().sequence_overflows != 0
    {
        return Err("Script incomplet ou erreur DSP".into());
    }
    Ok((audio, receipts))
}
