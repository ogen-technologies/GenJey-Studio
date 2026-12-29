//! Original synthetic input, prepared clock, durable capture and non-destructive punch comp.
use super::*;
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{AudioEngine, capture_pair};
use studio_domain::RecordedTakeInput;
use studio_realtime_contracts::*;
use studio_recording::{Recording, RecordingIntent, RecordingOutcome};
fn wait(mut predicate: impl FnMut() -> bool) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(10);
    while !predicate() {
        if Instant::now() > end {
            return Err("Writer de démo bloqué ; originaux conservés".into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_ok() {
        return Err("punch-demo exige un dossier nouveau".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::new(
        studio_application::create_document(
            "Décompte et punch — original conservé",
            &LinuxProjectIdentity,
        )
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::CreateAudioTrack {
        name: "Prise et traitements".into(),
    })
    .map_err(|e| e.to_string())?;
    let track = c.snapshot().document.tracks()[0].id();
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let rate = 48000;
    let target = TransportPosition(6000);
    let length = 48000_u64;
    let range = CaptureLoop {
        start: target,
        end: TransportPosition(target.0 + length as i64),
    };
    let spec = CaptureSpec {
        id: CaptureId(15),
        epoch: EngineEpoch(1),
        sample_rate: rate,
        track: track.get(),
        channels: CaptureChannels::Stereo,
        loop_range: Some(range),
    };
    let program = PreparedRecording::new(
        spec,
        c.snapshot().revision,
        MetronomeProgram::default(),
        target,
        None,
        RecordingLeadIn::CountIn { bars: 1 },
    )
    .map_err(|e| format!("Programme : {e:?}"))?;
    let mask = PunchMask::new(SourceFrame(12000), SourceFrame(36000), SourceFrame(length))
        .map_err(|e| format!("Punch : {e:?}"))?;
    let intent =
        RecordingIntent::new(program, Some(mask)).map_err(|e| format!("Intention : {e:?}"))?;
    let mut engine = AudioEngine::new(studio_graph_compiler::compile(
        c.snapshot(),
        dir,
        rate,
        spec.epoch,
    )?);
    engine.set_loop(Some((range.start.0, range.end.0)));
    engine
        .arm_recording(program)
        .map_err(|e| format!("Armement moteur : {e:?}"))?;
    let (mut capture, reader, control) = capture_pair(spec, 8)?;
    let spool = dir.join("recordings/punch-original");
    let mut recording = Recording::spawn_planned(spool.clone(), reader, intent)?;
    let countin = program
        .lead_frames()
        .map_err(|e| format!("Décompte : {e:?}"))?;
    let total_raw = length * 2 + 24000;
    let total = countin + total_raw;
    let mut physical = 0_u64;
    let mut raw = 0_u64;
    let mut block = 0;
    let pattern = [17_usize, 137, 256, 1024, 4096];
    let mut left = [0_f32; MAX_BLOCK_FRAMES];
    let mut right = [0_f32; MAX_BLOCK_FRAMES];
    let mut out_left = [0_f32; MAX_BLOCK_FRAMES];
    let mut out_right = [0_f32; MAX_BLOCK_FRAMES];
    let mut audible_click = false;
    while physical < total {
        let n = pattern[block % pattern.len()].min((total - physical) as usize);
        block += 1;
        // Independent physical input oracle, including preparation. Capture uses
        // the same preview that engine consumes; no arrangement simplification.
        for i in 0..n {
            let t = (physical + i as u64) as f32 / rate as f32;
            left[i] = (TAU * 220.0 * t).sin() * 0.25;
            right[i] = (TAU * 330.0 * t).sin() * 0.2;
        }
        let clock = engine
            .preview_block(n as u32)
            .map_err(|e| format!("Clock : {e:?}"))?;
        let h = clock.held_frames() as usize;
        if h < n {
            let map = CaptureTimeline::for_block(
                clock.transport_start(),
                Some(range),
                (n - h) as u32,
                capture.next_pass(),
            )
            .map_err(|e| format!("Passes : {e:?}"))?;
            capture.process_timeline(
                AudioInput {
                    left: &left[h..n],
                    right: &right[h..n],
                },
                EngineFrame(clock.engine_start().0 + h as u64),
                Some(
                    (u32::MAX - 1000)
                        .wrapping_add(physical as u32)
                        .wrapping_add(h as u32),
                ),
                map,
            );
            raw += (n - h) as u64;
        }
        if engine.process_clocked_input_current(
            &mut out_left[..n],
            &mut out_right[..n],
            None,
            clock,
        ) != ProcessStatus::Ok
        {
            return Err("Clock/render incohérents".into());
        }
        audible_click |= out_left[..h].iter().any(|v| v.abs() > 0.001);
        physical += n as u64;
        // Offline fixture producer only. A real callback never waits on I/O.
        wait(|| recording.status().durable >= raw || control.ended())?;
        if control.ended() {
            return Err("Prise fixture interrompue ; spool conservé".into());
        }
    }
    capture.finish(
        CaptureEndReason::UserStop,
        engine.engine_frame(),
        engine.position(),
        None,
        None,
    );
    let mut outcome = None;
    wait(|| {
        outcome = recording.try_outcome();
        outcome.is_some()
    })?;
    let receipt = match outcome.unwrap()? {
        RecordingOutcome::Completed(r) => r,
        RecordingOutcome::Empty(_) => return Err("Démo vide".into()),
    };
    if !audible_click
        || receipt.frames != total_raw
        || receipt.durable_frames != total_raw
        || studio_recording::load_intent(&spool)? != Some(intent)
    {
        return Err("Décompte, brut ou intention divergent".into());
    }
    let decoded = studio_media::decode_wav(&receipt.wav)?;
    for (i, frame) in decoded.frames.iter().enumerate() {
        let t = (countin + i as u64) as f32 / rate as f32;
        let expected = [
            (TAU * 220.0 * t).sin() * 0.25,
            (TAU * 330.0 * t).sin() * 0.2,
        ];
        for ch in 0..2 {
            if (frame[ch] - expected[ch]).abs() > 0.000016 {
                return Err("Le clic a modifié la prise brute".into());
            }
        }
    }
    let original_hash = studio_media::content_hash(&receipt.wav)?;
    let asset = repo
        .publish_recorded_wav(dir, &receipt.wav)
        .map_err(|e| e.to_string())?;
    let path = dir.join(asset.relative_path());
    c.execute(EditCommand::ImportPunchedLoop {
        track,
        asset,
        start: BeatTime::from_frames(target.0 + mask.start().0 as i64, rate, 120000),
        length: SourceFrame(length),
        punch_start: mask.start(),
        punch_end: mask.end(),
        takes: receipt
            .passes
            .into_iter()
            .map(|p| RecordedTakeInput {
                name: format!("Passage {}", p.pass + 1),
                source_offset: p.source_offset,
                source_length: p.source_length,
                destination_start: p.destination_start,
            })
            .collect(),
    })
    .map_err(|e| e.to_string())?;
    let doc = c.snapshot().document.clone();
    if !c.undo()
        || !c.snapshot().document.clips().is_empty()
        || !path.is_file()
        || !c.redo()
        || c.snapshot().document != doc
    {
        return Err("Punch undo/redo a altéré source ou comp".into());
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
    let output = dir.join("punch-mix.wav");
    let rendered = studio_graph_compiler::render(c.snapshot(), dir, &output, rate)?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    let second = dir.join("punch-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &second, rate)?;
    if rendered.peak < 0.01
        || rendered.clipped
        || studio_media::content_hash(&output)? != studio_media::content_hash(&second)?
        || original_hash != studio_media::content_hash(&path)?
    {
        return Err("Rendu réouvert ou média original divergent".into());
    }
    let report = serde_json::json!({"profile":"CORE_HEADLESS synthetic input, no hardware","countin_frames":countin,"countin_audible":true,"raw_frames":receipt.frames,"durable_frames":receipt.durable_frames,"raw_unchanged_by_click":true,"punch_start":mask.start().0,"punch_end":mask.end().0,"raw_passes":3,"raw_sha256":original_hash,"mix_sha256":studio_media::content_hash(&output)?,"mix_frames":rendered.frames,"peak":rendered.peak,"undo_preserves_media":true,"reopen_identical":true});
    fs::write(
        dir.join("audio-evidence.json"),
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Décompte {countin} frames, punch sur trois passages bruts ({total_raw} frames conservées), export {}",
        output.display()
    );
    Ok(())
}
