//! Reproducible original input through preview, RT pool, durable writer and comp.
use super::*;
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{AudioEngine, capture_pair};
use studio_domain::RecordedTakeInput;
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, CaptureEndReason, CaptureId, CaptureLoop, CaptureSpec,
    InputMonitorRoute, MAX_BLOCK_FRAMES, SourceFrame, TransportPosition,
};

const SAMPLE_RATE: u32 = 48000;
const BLOCK_PATTERN: [usize; 5] = [17, 137, 256, 1024, MAX_BLOCK_FRAMES];
// Float input -> rounded PCM16 output: at most one half quantisation step.
const PCM_TOLERANCE: f64 = 0.5001 / 32768.0;

pub(super) fn command(args: &[String]) -> Result<(), String> {
    if !(1..=2).contains(&args.len())
        || args[0].starts_with("--")
        || args.get(1).is_some_and(|option| option != "--short")
    {
        return Err("loop-capture-demo DOSSIER_NOUVEAU [--short]".into());
    }
    demo(Path::new(&args[0]), args.len() == 2)
}

pub(super) fn demo(dir: &Path, short: bool) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_ok() {
        return Err(
            "La démo de boucle exige un dossier nouveau ; contenu existant conservé".into(),
        );
    }
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    fs::create_dir(dir).map_err(|e| e.to_string())?;
    let length = if short { 960_u64 } else { 48000_u64 };
    let loop_start = if short { 0_i64 } else { 6000_i64 };
    let quarter = length / 4;
    let total = length * 3;
    let range = CaptureLoop {
        start: TransportPosition(loop_start),
        end: TransportPosition(loop_start + length as i64),
    };
    let first_transport = loop_start + quarter as i64;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::new(
        studio_application::create_document(
            "Capture originale en boucle — quatre passages",
            &LinuxProjectIdentity,
        )
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::CreateAudioTrack {
        name: "Capture en boucle".into(),
    })
    .map_err(|e| e.to_string())?;
    let track = c.snapshot().document.tracks()[0].id();
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let mut before_import = c.snapshot().document.clone();
    let spec = CaptureSpec {
        id: CaptureId(1),
        epoch: EngineEpoch(1),
        sample_rate: SAMPLE_RATE,
        track: track.get(),
        channels: CaptureChannels::Stereo,
        loop_range: Some(range),
    };
    let mut engine = AudioEngine::new(studio_graph_compiler::compile(
        c.snapshot(),
        dir,
        SAMPLE_RATE,
        spec.epoch,
    )?);
    engine.set_loop(Some((range.start.0, range.end.0)));
    engine.seek(TransportPosition(first_transport));
    engine.set_input_monitor(Some(InputMonitorRoute {
        track: track.get(),
        channels: spec.channels,
    }))?;
    engine.play(true);
    let (mut capture, reader, control) = capture_pair(spec, 8)?;
    let mut recording =
        studio_recording::Recording::spawn(dir.join("recordings/loop-take-1"), reader)?;
    // This bounded fixture is generated independently from CaptureTimeline, so a
    // bad mapping cannot silently change which original signal is expected.
    let input: Vec<[f32; 2]> = (0..total).map(|n| original_frame(n, length)).collect();
    let mut left = [0.; MAX_BLOCK_FRAMES];
    let mut right = [0.; MAX_BLOCK_FRAMES];
    let mut monitor_left = [0.; MAX_BLOCK_FRAMES];
    let mut monitor_right = [0.; MAX_BLOCK_FRAMES];
    let device_origin = u32::MAX - 1000;
    let mut produced = 0_u64;
    let mut block = 0_usize;
    while produced < total {
        let count = BLOCK_PATTERN[block % BLOCK_PATTERN.len()].min((total - produced) as usize);
        for n in 0..count {
            [left[n], right[n]] = input[produced as usize + n];
        }
        let timeline = engine
            .capture_timeline(count as u32, capture.next_pass())
            .map_err(|e| format!("Prévisualisation capture : {e:?}"))?;
        capture.process_timeline(
            AudioInput {
                left: &left[..count],
                right: &right[..count],
            },
            engine.engine_frame(),
            Some(device_origin.wrapping_add(produced as u32)),
            timeline,
        );
        engine.process_input_current(
            &mut monitor_left[..count],
            &mut monitor_right[..count],
            Some(AudioInput {
                left: &left[..count],
                right: &right[..count],
            }),
        );
        if engine.position() != timeline.next_transport()
            || monitor_left[..count] != left[..count]
            || monitor_right[..count] != right[..count]
        {
            return Err("Preview/rendu ou monitoring brut divergent".into());
        }
        produced += count as u64;
        block += 1;
        // ONLY the offline producer waits. The production callback never waits
        // for durable I/O; its existing saturation tests remain independent.
        let deadline = Instant::now() + Duration::from_secs(10);
        while recording.status().durable < produced && !control.ended() {
            if Instant::now() > deadline {
                return Err("Writer de boucle démo bloqué ; spool conservé".into());
            }
            thread::sleep(Duration::from_millis(1));
        }
        if control.ended() {
            return Err("Capture de boucle interrompue avant la fin ; spool conservé".into());
        }
    }
    if !control.request_stop(CaptureEndReason::UserStop) {
        return Err("Arrêt de fixture refusé".into());
    }
    let empty = engine
        .capture_timeline(0, capture.next_pass())
        .map_err(|e| format!("Arrêt capture : {e:?}"))?;
    capture.process_timeline(
        AudioInput {
            left: &[],
            right: &[],
        },
        engine.engine_frame(),
        Some(device_origin.wrapping_add(total as u32)),
        empty,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let receipt = loop {
        if let Some(result) = recording.try_result() {
            break result?;
        }
        if Instant::now() > deadline {
            return Err("Finalisation de boucle bloquée ; spool conservé".into());
        }
        thread::sleep(Duration::from_millis(1));
    };
    let expected_passes = [
        (0, 0, 3 * quarter, quarter),
        (1, 3 * quarter, length, 0),
        (2, 7 * quarter, length, 0),
        (3, 11 * quarter, quarter, 0),
    ];
    let pass_map: Vec<_> = receipt
        .passes
        .iter()
        .map(|p| {
            (
                p.pass,
                p.source_offset.0,
                p.source_length.0,
                p.destination_start.0,
            )
        })
        .collect();
    if receipt.spec != spec
        || receipt.frames != total
        || receipt.durable_frames != total
        || receipt.first_transport != first_transport
        || pass_map != expected_passes
        || receipt.terminal.last_sequence != block as u64
        || receipt.terminal.reason != CaptureEndReason::UserStop
        || receipt.terminal.engine_end != engine.engine_frame()
        || receipt.terminal.transport_end != engine.position()
        || receipt.terminal.first_missing.is_some()
        || receipt.terminal.lost_frames.is_some()
    {
        return Err("Reçu durable ou plages des quatre passages incorrects".into());
    }
    let journal = receipt.spool.join("capture.journal");
    let pcm = receipt.spool.join("capture.pcm");
    if fs::read(&journal).map_err(|e| e.to_string())?.get(..8) != Some(b"STUCAP02") {
        return Err("La fixture n'a pas produit de spool v2".into());
    }
    let raw_hash = studio_media::content_hash(&receipt.wav)?;
    let journal_hash = studio_media::content_hash(&journal)?;
    let pcm_hash = studio_media::content_hash(&pcm)?;
    let asset = repo
        .publish_recorded_wav(dir, &receipt.wav)
        .map_err(|e| e.to_string())?;
    let asset_path = dir.join(asset.relative_path());
    let raw = studio_media::decode_wav(&asset_path)?;
    if raw.frames != input
        || raw.channels != 2
        || raw.frames.iter().all(|frame| frame[0] == frame[1])
        || raw.sample_rate != SAMPLE_RATE
        || raw_hash != studio_media::content_hash(&asset_path)?
    {
        return Err("Le média capturé n'est pas le signal stéréo original".into());
    }
    let takes = receipt
        .passes
        .iter()
        .map(|p| RecordedTakeInput {
            name: format!(
                "Passage {}{}",
                p.pass + 1,
                if p.destination_start.0 != 0 || p.source_length.0 != length {
                    " — partiel"
                } else {
                    " — complet"
                }
            ),
            source_offset: p.source_offset,
            source_length: p.source_length,
            destination_start: p.destination_start,
        })
        .collect();
    c.execute(EditCommand::ImportRecordedLoop {
        track,
        asset,
        start: BeatTime::from_frames(
            loop_start,
            SAMPLE_RATE,
            c.snapshot().document.tempo_milli_bpm(),
        ),
        length: SourceFrame(length),
        takes,
    })
    .map_err(|e| e.to_string())?;
    let imported = c.snapshot().document.clone();
    let set = imported.take_sets().first().ok_or("TakeSet non créé")?;
    if imported.clips().len() != 1
        || set.lanes().len() != 4
        || set.regions().len() != 1
        || set.regions()[0].lane() != Some(set.lanes()[2].id())
        || imported
            .placement(imported.clips()[0].id())
            .ok_or("Placement absent")?
            .start()
            .to_frames(SAMPLE_RATE, imported.tempo_milli_bpm())
            != loop_start
    {
        return Err("Import atomique ou choix de dernière prise complète incorrect".into());
    }
    let selected_lane = set.lanes()[2].id();
    // Undo restores content while retaining the stable-ID high-water mark.
    before_import.retain_identifier_high_water(&imported);
    if !c.undo()
        || c.snapshot().document != before_import
        || !asset_path.is_file()
        || raw_hash != studio_media::content_hash(&receipt.wav)?
        || raw_hash != studio_media::content_hash(&asset_path)?
        || !c.redo()
        || c.snapshot().document != imported
    {
        return Err("Undo/redo de la boucle a perdu des prises ou le média".into());
    }
    let live_state = (
        engine.position(),
        engine.engine_frame(),
        engine.revision(),
        engine.input_monitor(),
        engine.is_playing(),
    );
    let output = dir.join("loop-mix.wav");
    let rendered = studio_graph_compiler::render(c.snapshot(), dir, &output, SAMPLE_RATE)?;
    let exported = studio_media::decode_wav(&output)?;
    let expected_frames = loop_start as u64 + length;
    if rendered.frames as u64 != expected_frames
        || rendered.peak < 0.01
        || rendered.clipped
        || exported.frames.len() as u64 != expected_frames
        || exported.frames[..loop_start as usize]
            .iter()
            .any(|frame| *frame != [0.; 2])
    {
        return Err("Durée, silence initial ou niveau du rendu incorrect".into());
    }
    let selected_offset = (7 * quarter) as usize;
    let chosen = &raw.frames[selected_offset..selected_offset + length as usize];
    let audible = &exported.frames[loop_start as usize..];
    let max_error = audible
        .iter()
        .zip(chosen)
        .flat_map(|(a, b)| (0..2).map(move |ch| (f64::from(a[ch]) - f64::from(b[ch])).abs()))
        .fold(0., f64::max);
    let previous = &raw.frames[(3 * quarter) as usize..(3 * quarter + length) as usize];
    let differs = audible
        .iter()
        .zip(previous)
        .flat_map(|(a, b)| (0..2).map(move |ch| (f64::from(a[ch]) - f64::from(b[ch])).abs()))
        .fold(0., f64::max);
    if max_error > PCM_TOLERANCE || differs < 0.02 {
        return Err(format!(
            "Rendu du passage choisi incorrect : erreur {max_error}, distinction {differs}"
        ));
    }
    repo.append_snapshot(dir, c.snapshot())
        .map_err(|e| e.to_string())?;
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if &reopened != c.snapshot() {
        return Err("Projet de boucle changé après réouverture".into());
    }
    let reopened_output = dir.join("loop-capture-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &reopened_output, SAMPLE_RATE)?;
    let mix_hash = studio_media::content_hash(&output)?;
    if mix_hash != studio_media::content_hash(&reopened_output)? {
        return Err("Rendu réouvert différent".into());
    }
    let portable = dir.join("portable-copy");
    fs::create_dir_all(portable.join("media")).map_err(|e| e.to_string())?;
    for a in reopened.document.assets() {
        fs::copy(
            dir.join(a.relative_path()),
            portable.join(a.relative_path()),
        )
        .map_err(|e| e.to_string())?;
    }
    repo.save(&portable, &reopened).map_err(|e| e.to_string())?;
    // The only original media directory is temporarily inaccessible. Restore
    // its name before propagating any portable load/render error.
    let original_media = dir.join("media");
    let parked_media = dir.join("media-unavailable-during-portability-check");
    fs::rename(&original_media, &parked_media).map_err(|e| e.to_string())?;
    let portable_result = (|| {
        let moved = repo.load(&portable).map_err(|e| e.to_string())?;
        if moved != reopened
            || !repo
                .missing_media(&portable, &moved)
                .map_err(|e| e.to_string())?
                .is_empty()
        {
            return Err("Copie autonome incomplète".into());
        }
        let moved_output = portable.join("loop-mix.wav");
        studio_graph_compiler::render(&moved, &portable, &moved_output, SAMPLE_RATE)?;
        if mix_hash != studio_media::content_hash(&moved_output)? {
            return Err("Rendu portable différent".into());
        }
        Ok::<(), String>(())
    })();
    fs::rename(&parked_media, &original_media)
        .map_err(|e| format!("Restauration du dossier média démo : {e}"))?;
    portable_result?;
    let recovered = studio_recording::recover(&receipt.spool)?;
    if recovered.passes != receipt.passes
        || recovered.durable_frames != total
        || raw_hash != studio_media::content_hash(&recovered.wav)?
        || journal_hash != studio_media::content_hash(&journal)?
        || pcm_hash != studio_media::content_hash(&pcm)?
        || raw_hash != studio_media::content_hash(&receipt.wav)?
        || raw_hash != studio_media::content_hash(&asset_path)?
        || live_state
            != (
                engine.position(),
                engine.engine_frame(),
                engine.revision(),
                engine.input_monitor(),
                engine.is_playing(),
            )
    {
        return Err("Recovery, originaux ou moteur de lecture changés par le rendu".into());
    }
    let evidence = serde_json::json!({
        "validation":"CORE_HEADLESS original input fixture; no physical device/listening",
        "short":short,"sample_rate":SAMPLE_RATE,"channels":2,"spool_version":2,
        "loop_start_frame":loop_start,"loop_end_frame":range.end.0,"loop_length_frames":length,
        "first_transport_frame":first_transport,"capture_frames":total,"durable_frames":receipt.durable_frames,
        "terminal_reason":"UserStop","engine_end_frame":receipt.terminal.engine_end.0,
        "transport_end_frame":receipt.terminal.transport_end.0,"lost_frames":null,
        "passes":receipt.passes.iter().map(|p|serde_json::json!({"pass":p.pass,"source_offset":p.source_offset.0,"source_length":p.source_length.0,"destination_start":p.destination_start.0})).collect::<Vec<_>>(),
        "selected_pass":2,"selected_lane_id":selected_lane.get(),"selected_source_offset":selected_offset,
        "captured_blocks":block,"block_pattern_frames":BLOCK_PATTERN,"device_clock_wrap_tested":true,
        "raw_equals_generated_input":true,"monitoring_once":true,"offline_waits_for_durable_writer":true,
        "undo_preserves_media":true,"redo_preserves_content":true,"reopened_identical":true,
        "portable_copy_identical":true,"portable_without_original_media":true,"recovery_identical":true,
        "live_engine_unchanged_by_export":true,"pcm16_tolerance":PCM_TOLERANCE,"selected_audio_max_error":max_error,
        "previous_complete_max_difference":differs,"render_frames":rendered.frames,"peak":rendered.peak,
        "raw_sha256":raw_hash,"mix_sha256":mix_hash,"pcm_sha256":pcm_hash,"journal_sha256":journal_hash,
    });
    fs::write(
        dir.join("audio-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::write(dir.join("README.txt"),format!("Démo originale de capture audio en boucle à 48 kHz, stéréo.\nBoucle [{loop_start}, {}), départ {first_transport}, {total} frames capturées.\nQuatre passages : premier 0,75 boucle, deux complets, dernier 0,25.\nLe passage 3 (index2) est choisi par défaut ; les autres restent éditables dans Prises / comp.\nOuvrir ce dossier avec Studio puis sélectionner le clip.\nloop-mix.wav et portable-copy/loop-mix.wav proviennent du moteur réel et sont identiques.\nrecordings/loop-take-1/ conserve le WAV brut float32 et le spool v2 ; undo ne les supprime pas.\nSource synthétique originale, générée par studio-render loop-capture-demo DOSSIER_NOUVEAU{}.\nLes attentes du writer appartiennent au producteur offline ; aucune qualification matérielle ou écoute réelle.\n",range.end.0,if short {" --short"} else {""})).map_err(|e|e.to_string())?;
    println!(
        "Boucle fixture : {total} frames stéréo durables, quatre passages conservés ; passage 3 choisi ; export {}",
        output.display()
    );
    Ok(())
}

fn original_frame(frame: u64, loop_length: u64) -> [f32; 2] {
    let first = loop_length * 3 / 4;
    let (pass, destination) = if frame < first {
        (0, loop_length / 4 + frame)
    } else {
        (
            1 + (frame - first) / loop_length,
            (frame - first) % loop_length,
        )
    };
    let t = destination as f64 / f64::from(SAMPLE_RATE);
    let env = (std::f64::consts::PI * destination as f64 / loop_length as f64)
        .sin()
        .powi(2);
    let left_hz = [220., 261.6256, 329.6276, 391.9954][pass as usize];
    let right_hz = [330., 391.9954, 493.8833, 587.3295][pass as usize];
    let amplitude = 0.12 + pass as f64 * 0.03;
    [
        ((std::f64::consts::TAU * left_hz * t).sin() * env * amplitude) as f32,
        ((std::f64::consts::TAU * right_hz * t).sin() * env * amplitude * 0.8) as f32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "studio-loop-demo-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn short_loop_pipeline_keeps_partial_passes_and_exports_selected_complete_audio() {
        let temp = Temp::new();
        let dir = temp.0.join("project");
        demo(&dir, true).unwrap();
        let evidence: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("audio-evidence.json")).unwrap()).unwrap();
        assert_eq!(evidence["capture_frames"], 2880);
        assert_eq!(evidence["render_frames"], 960);
        assert_eq!(evidence["selected_pass"], 2);
        assert_eq!(evidence["loop_start_frame"], 0);
        assert_eq!(evidence["passes"][0]["destination_start"], 240);
        assert_eq!(evidence["passes"][3]["source_length"], 240);
        let snapshot = DirectoryRepository::new().load(&dir).unwrap();
        assert_eq!(snapshot.document.take_sets()[0].lanes().len(), 4);
        let source =
            studio_media::decode_wav(&dir.join(snapshot.document.assets()[0].relative_path()))
                .unwrap();
        let output = studio_media::decode_wav(&dir.join("loop-mix.wav")).unwrap();
        assert_eq!(source.frames.len(), 2880);
        assert_eq!(output.frames.len(), 960);
        for (n, sample) in output.frames.iter().enumerate() {
            let expected = original_frame(1680 + n as u64, 960);
            for channel in 0..2 {
                assert!(
                    (f64::from(sample[channel]) - f64::from(expected[channel])).abs()
                        <= PCM_TOLERANCE
                );
            }
        }
        assert!(
            !dir.join("media-unavailable-during-portability-check")
                .exists()
        );
    }
    #[test]
    fn long_loop_pipeline_keeps_initial_silence_and_original_media_after_recovery() {
        let temp = Temp::new();
        let dir = temp.0.join("project");
        demo(&dir, false).unwrap();
        let evidence: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("audio-evidence.json")).unwrap()).unwrap();
        assert_eq!(evidence["capture_frames"], 144000);
        assert_eq!(evidence["durable_frames"], 144000);
        assert_eq!(evidence["render_frames"], 54000);
        assert_eq!(evidence["first_transport_frame"], 18000);
        assert_eq!(evidence["passes"][0]["source_length"], 36000);
        assert_eq!(evidence["passes"][2]["source_offset"], 84000);
        assert_eq!(evidence["passes"][3]["source_offset"], 132000);
        let output = studio_media::decode_wav(&dir.join("loop-mix.wav")).unwrap();
        assert!(output.frames[..6000].iter().all(|frame| *frame == [0.; 2]));
        assert_eq!(
            studio_media::content_hash(&dir.join("loop-mix.wav")).unwrap(),
            studio_media::content_hash(&dir.join("portable-copy/loop-mix.wav")).unwrap()
        );
        assert!(dir.join("recordings/loop-take-1/capture.pcm").is_file());
        assert_eq!(
            fs::read(dir.join("recordings/loop-take-1/capture.journal"))
                .unwrap()
                .get(..8),
            Some(b"STUCAP02".as_slice())
        );
    }
    #[test]
    fn missing_directory_and_unknown_options_cannot_create_a_fixture() {
        let temp = Temp::new();
        let directory = temp.0.join("not-created").display().to_string();
        assert!(command(&[]).is_err());
        assert!(command(&["--short".into()]).is_err());
        assert!(command(&[directory.clone(), "--unknown".into()]).is_err());
        assert!(command(&[directory, "--short".into(), "extra".into()]).is_err());
        assert!(!temp.0.join("not-created").exists());
    }
    #[test]
    fn existing_directory_and_symlink_are_refused_without_writing_through_them() {
        let temp = Temp::new();
        fs::write(temp.0.join("sentinel"), b"keep").unwrap();
        assert!(demo(&temp.0, true).is_err());
        assert_eq!(fs::read(temp.0.join("sentinel")).unwrap(), b"keep");
        let link = temp.0.join("link");
        std::os::unix::fs::symlink(&temp.0, &link).unwrap();
        assert!(demo(&link, false).is_err());
        assert!(!temp.0.join("project.json").exists());
        let dangling = temp.0.join("dangling");
        std::os::unix::fs::symlink(temp.0.join("absent"), &dangling).unwrap();
        assert!(demo(&dangling, true).is_err());
        assert!(!temp.0.join("absent").exists());
    }
}
