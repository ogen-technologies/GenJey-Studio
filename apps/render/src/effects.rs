//! Reproducible comparison files produced by the same engine as playback.
use super::*;
use studio_realtime_contracts::EffectProgram;
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    super::demo(dir)?;
    let repo = DirectoryRepository::new();
    let mut base = ProjectController::from_snapshot(repo.load(dir).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let track = base
        .snapshot()
        .document
        .tracks()
        .first()
        .ok_or("Piste absente")?
        .id();
    // Leave headroom for the nonlinear insert. Every comparison uses this same
    // base mix; gain staging never rewrites the imported source waveform.
    base.execute(EditCommand::SetTrackMix {
        track,
        gain: 0.65,
        pan: 0.0,
        muted: false,
    })
    .map_err(|e| e.to_string())?;
    let dry = base.snapshot().clone();
    studio_graph_compiler::render(&dry, dir, &dir.join("compare-dry.wav"), 48000)?;
    let original: Vec<_> = dry
        .document
        .assets()
        .iter()
        .map(|a| (a.relative_path().to_owned(), a.hash().to_owned()))
        .collect();
    let programs = [
        ("filtre", EffectProgram::LowPass { cutoff_hz: 800.0 }),
        (
            "saturation",
            EffectProgram::Drive {
                amount: 4.0,
                mix: 0.65,
            },
        ),
        (
            "delay",
            EffectProgram::Delay {
                time_ms: 250.0,
                feedback: 0.4,
                mix: 0.35,
            },
        ),
    ];
    for (name, program) in programs {
        let mut c = ProjectController::from_snapshot(dry.clone()).map_err(|e| e.to_string())?;
        c.execute(EditCommand::AddEffect { track, program })
            .map_err(|e| e.to_string())?;
        let output = dir.join(format!("compare-{name}.wav"));
        let r = studio_graph_compiler::render(c.snapshot(), dir, &output, 48000)?;
        if r.peak < 0.01 || r.clipped {
            return Err(format!("Démo effet {name} silencieuse ou écrêtée"));
        }
        println!(
            "{} : {} frames, pic {:.6}, {}",
            name,
            r.frames,
            r.peak,
            output.display()
        );
    }
    let mut c = ProjectController::from_snapshot(dry).map_err(|e| e.to_string())?;
    for (_, program) in programs {
        c.execute(EditCommand::AddEffect { track, program })
            .map_err(|e| e.to_string())?;
    }
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if &reopened != c.snapshot() {
        return Err("Projet effets différent après réouverture".into());
    }
    let out = dir.join("effects-mix.wav");
    let r = studio_graph_compiler::render(&reopened, dir, &out, 48000)?;
    for (path, hash) in original {
        if studio_media::content_hash(&dir.join(path))? != hash {
            return Err("Média original modifié par effet".into());
        }
    }
    println!(
        "Projet effets durable : {} ; {} frames, pic {:.6}, écrêtage {} ; source originale inchangée",
        dir.display(),
        r.frames,
        r.peak,
        r.clipped
    );
    Ok(())
}
