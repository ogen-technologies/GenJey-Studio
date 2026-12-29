//! Original synthetic takes, audible comp, transparent conversion and recovery.
use super::*;
use studio_realtime_contracts::SourceFrame;
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("Dossier démo neuf requis ; aucun contenu existant remplacé".into());
    }
    std::fs::create_dir_all(dir.join("sources")).map_err(|e| e.to_string())?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::new(
        studio_application::create_document(
            "Prises originales — comp non destructif",
            &LinuxProjectIdentity,
        )
        .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let rate = 44100u32;
    let frames = rate as usize * 4;
    let mut sources = Vec::new();
    for (i, name) in ["Prise A", "Prise B"].iter().enumerate() {
        let samples: Vec<_> = (0..frames)
            .map(|n| {
                let t = n as f64 / f64::from(rate);
                let beat = t * 2.0;
                let phase = beat.fract();
                let pitches = if i == 0 {
                    [261.6256, 329.6276, 391.9954, 329.6276]
                } else {
                    [293.6648, 349.2282, 440.0, 349.2282]
                };
                let f = pitches[(beat as usize) % 4];
                let env = (std::f64::consts::PI * phase).sin().powi(2) * 0.22;
                let v = ((std::f64::consts::TAU * f * t).sin()
                    + 0.2 * (std::f64::consts::TAU * f * 2.0 * t).sin())
                    * env;
                [v as f32, (v * 0.85) as f32]
            })
            .collect();
        let path = dir.join("sources").join(format!("take-{}.wav", i + 1));
        studio_media::write_wav(&path, rate, &samples)?;
        sources.push(repo.import_wav(dir, &path).map_err(|e| e.to_string())?);
        if i == 0 {
            c.execute(EditCommand::ImportAudio {
                asset: sources[0].clone(),
                name: (*name).into(),
                start: BeatTime::ZERO,
            })
            .map_err(|e| e.to_string())?;
        }
    }
    let clip = c.snapshot().document.clips()[0].id();
    // A non-zero physical trim must retain its global resampling phase.
    c.execute(EditCommand::TrimClip {
        clip,
        left: BeatTime::from_frames(137, rate, 120000),
        right: BeatTime::ZERO,
    })
    .map_err(|e| e.to_string())?;
    let baseline = dir.join("original-trim.wav");
    studio_graph_compiler::render(c.snapshot(), dir, &baseline, 48000)?;
    c.execute(EditCommand::CreateTakeSet { clip })
        .map_err(|e| e.to_string())?;
    let transparent = dir.join("converted-transparent.wav");
    studio_graph_compiler::render(c.snapshot(), dir, &transparent, 48000)?;
    if studio_media::content_hash(&baseline)? != studio_media::content_hash(&transparent)? {
        return Err("Conversion de prises a changé la phase audio".into());
    }
    let set = c
        .snapshot()
        .document
        .clip(clip)
        .unwrap()
        .take_set()
        .unwrap();
    c.execute(EditCommand::AddTakeLane {
        take_set: set,
        asset: sources[1].clone(),
        name: "Prise B — variation".into(),
        source_offset: SourceFrame(0),
        source_length: SourceFrame(frames as u64),
        destination_start: SourceFrame(0),
    })
    .map_err(|e| e.to_string())?;
    let first = c.snapshot().document.take_set(set).unwrap().regions()[0].id();
    c.execute(EditCommand::SplitCompRegion {
        take_set: set,
        region: first,
        at: SourceFrame(u64::from(rate) * 2),
    })
    .map_err(|e| e.to_string())?;
    let second = c.snapshot().document.take_set(set).unwrap().regions()[1].id();
    let lane = c.snapshot().document.take_set(set).unwrap().lanes()[1].id();
    c.execute(EditCommand::SelectCompRegion {
        take_set: set,
        region: second,
        lane: Some(lane),
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::SetCompCrossfade {
        clip,
        right_region: second,
        frames: SourceFrame(442),
    })
    .map_err(|e| e.to_string())?;
    let edited = c.snapshot().document.clone();
    if !c.undo() || !c.redo() || c.snapshot().document != edited {
        return Err("Undo/redo comp a changé les sources ou les choix".into());
    }
    let mix = dir.join("comp-mix.wav");
    let rendered = studio_graph_compiler::render(c.snapshot(), dir, &mix, 48000)?;
    if rendered.peak < 0.01
        || rendered.clipped
        || studio_media::content_hash(&mix)? == studio_media::content_hash(&baseline)?
    {
        return Err("Comp silencieux, écrêté ou sans variation audible".into());
    }
    repo.append_snapshot(dir, c.snapshot())
        .map_err(|e| e.to_string())?;
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if &reopened != c.snapshot() {
        return Err("Prises changées après réouverture".into());
    }
    let out = dir.join("comp-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &out, 48000)?;
    if studio_media::content_hash(&mix)? != studio_media::content_hash(&out)? {
        return Err("Rendu de comp changé après réouverture".into());
    }
    let portable = dir.join("portable-copy");
    std::fs::create_dir_all(portable.join("media")).map_err(|e| e.to_string())?;
    for asset in reopened.document.assets() {
        std::fs::copy(
            dir.join(asset.relative_path()),
            portable.join(asset.relative_path()),
        )
        .map_err(|e| e.to_string())?;
    }
    repo.save(&portable, &reopened).map_err(|e| e.to_string())?;
    let moved = repo.load(&portable).map_err(|e| e.to_string())?;
    let moved_mix = portable.join("comp-mix.wav");
    studio_graph_compiler::render(&moved, &portable, &moved_mix, 48000)?;
    if studio_media::content_hash(&moved_mix)? != studio_media::content_hash(&mix)? {
        return Err("Copie autonome du comp change le rendu".into());
    }
    for a in reopened.document.assets() {
        if studio_media::content_hash(&dir.join(a.relative_path()))? != a.hash() {
            return Err("Source originale altérée".into());
        }
    }
    let evidence = serde_json::json!({"validation":"CORE_HEADLESS, no hardware listening","sample_rate_source":rate,"sample_rate_render":48000,"take_count":2,"region_count":2,"trim_source_frames":137,"crossfade_source_frames":442,"portable_copy_identical":true,"conversion_identical":true,"reopen_identical":true,"undo_redo_preserves_content":true,"render_frames":rendered.frames,"peak":rendered.peak,"mix_sha256":studio_media::content_hash(&mix)?,"original_sha256":studio_media::content_hash(&baseline)?,"sources_sha256":reopened.document.assets().iter().map(|a|a.hash()).collect::<Vec<_>>()});
    std::fs::write(
        dir.join("audio-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Comp : deux prises 44,1 kHz, trim137, frontière2s, fondu442frames ; conversion et réouverture identiques ; export {}",
        mix.display()
    );
    Ok(())
}
