//! Original input fixture through the actual pool/writer/store/render pipeline.
use super::*;
use std::{
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::capture_pair;
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureEndReason, CaptureId, CaptureSpec, EffectProgram,
    EngineFrame, TransportPosition,
};

pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("La démo de capture exige un dossier nouveau".into());
    }
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::new(
        studio_application::create_document(
            "Prise originale — fixture stéréo",
            &LinuxProjectIdentity,
        )
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::CreateAudioTrack {
        name: "Prise stéréo".into(),
    })
    .map_err(|e| e.to_string())?;
    let track = c.snapshot().document.tracks()[0].id();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let spec = CaptureSpec {
        loop_range: None,
        id: CaptureId(1),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
        track: track.get(),
        channels: CaptureChannels::Stereo,
    };
    let (mut rt, reader, control) = capture_pair(spec, 8)?;
    let mut recording = studio_recording::Recording::spawn(dir.join("recordings/take-1"), reader)?;
    let total = 96000_u64;
    let start = 12000_i64;
    let mut position = 0_u64;
    while position < total {
        let count = (total - position).min(256) as usize;
        let mut left = [0_f32; 256];
        let mut right = [0_f32; 256];
        for i in 0..count {
            let t = (position + i as u64) as f32 / spec.sample_rate as f32;
            let env = (std::f32::consts::PI * t / 2.0).sin().max(0.0);
            left[i] = (TAU * 220.0 * t).sin() * env * 0.3;
            right[i] = (TAU * 330.0 * t).sin() * env * 0.2;
        }
        rt.process(
            AudioInput {
                left: &left[..count],
                right: &right[..count],
            },
            EngineFrame(1000 + position),
            TransportPosition(start + position as i64),
            Some((u32::MAX - 1000).wrapping_add(position as u32)),
        );
        position += count as u64;
        // This is an offline producer, never the audio callback. Limit its rate
        // so filesystem speed does not deliberately overrun the fixture pool.
        let deadline = Instant::now() + Duration::from_secs(10);
        while recording.status().written < position && !control.ended() {
            if Instant::now() > deadline {
                return Err("Writer démo bloqué".into());
            }
            thread::sleep(Duration::from_millis(1));
        }
        if control.ended() {
            return Err("Prise fixture interrompue avant sa fin".into());
        }
    }
    rt.finish(
        CaptureEndReason::UserStop,
        EngineFrame(1000 + total),
        TransportPosition(start + total as i64),
        None,
        None,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let receipt = loop {
        if let Some(result) = recording.try_result() {
            break result?;
        }
        if Instant::now() > deadline {
            return Err("Finalisation démo bloquée".into());
        }
        thread::sleep(Duration::from_millis(1));
    };
    if receipt.frames != total
        || receipt.durable_frames != total
        || receipt.first_transport != start
    {
        return Err("Dimensions/durabilité de prise incorrectes".into());
    }
    let raw_hash = studio_media::content_hash(&receipt.wav)?;
    let asset = repo
        .publish_recorded_wav(dir, &receipt.wav)
        .map_err(|e| e.to_string())?;
    let asset_path = dir.join(asset.relative_path());
    let raw = studio_media::decode_wav(&asset_path)?;
    if raw.frames.len() != total as usize || raw.frames.iter().all(|v| v[0] == v[1]) {
        return Err("Prise stéréo fusionnée ou tronquée".into());
    }
    c.execute(EditCommand::ImportAudioToTrack {
        track,
        asset,
        start: BeatTime::from_frames(start, 48000, c.snapshot().document.tempo_milli_bpm()),
    })
    .map_err(|e| e.to_string())?;
    if !c.undo() || !c.snapshot().document.clips().is_empty() || !asset_path.is_file() || !c.redo()
    {
        return Err("Undo prise a perdu le média ou le placement".into());
    }
    c.execute(EditCommand::AddEffect {
        track,
        program: EffectProgram::ParametricEq {
            frequency_hz: 220.0,
            q: 1.0,
            gain_db: -6.0,
        },
    })
    .map_err(|e| e.to_string())?;
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let output = dir.join("capture-mix.wav");
    let rendered = studio_graph_compiler::render(c.snapshot(), dir, &output, 48000)?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    let second = dir.join("capture-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &second, 48000)?;
    if studio_media::content_hash(&output)? != studio_media::content_hash(&second)?
        || raw_hash != studio_media::content_hash(&asset_path)?
        || rendered.peak < 0.01
        || rendered.clipped
    {
        return Err("Rendu réouvert ou source de capture altéré".into());
    }
    let evidence = serde_json::json!({"validation":"CORE_HEADLESS input fixture, no hardware",
        "capture_frames":receipt.frames,"durable_frames":receipt.durable_frames,
        "first_transport_frame":start,"sample_rate":48000,"channels":2,
        "device_clock_wrap_tested":true,"raw_sha256":raw_hash,"mix_sha256":studio_media::content_hash(&output)?,
        "render_frames":rendered.frames,"peak":rendered.peak,"undo_preserves_media":true,
        "reopened_mix_identical":true});
    std::fs::write(
        dir.join("audio-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Capture fixture : {total} frames stéréo à48kHz, durable et réouverte ; export {}",
        output.display()
    );
    Ok(())
}
