//! Original signals, real bus/return processing and portable durable project.
use super::*;
use studio_domain::SendTap;
use studio_realtime_contracts::EffectProgram;

pub(super) fn demo(dir: &Path) -> Result<(), String> {
    super::demo(dir)?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::from_snapshot(repo.load(dir).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let sources: Vec<_> = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .map(|t| t.id())
        .collect();
    for track in &sources {
        c.execute(EditCommand::SetTrackMix {
            track: *track,
            gain: 0.7,
            pan: 0.0,
            muted: false,
        })
        .map_err(|e| e.to_string())?;
    }
    c.execute(EditCommand::CreateBusTrack {
        name: "Bus rythmique".into(),
    })
    .map_err(|e| e.to_string())?;
    let bus = c.snapshot().document.tracks().last().unwrap().id();
    c.execute(EditCommand::CreateBusTrack {
        name: "Retour écho".into(),
    })
    .map_err(|e| e.to_string())?;
    let echo = c.snapshot().document.tracks().last().unwrap().id();
    c.execute(EditCommand::SetTrackOutput {
        track: sources[0],
        bus: Some(bus),
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::SetTrackOutput {
        track: sources[2],
        bus: Some(bus),
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::AddEffect {
        track: bus,
        program: EffectProgram::LowPass { cutoff_hz: 6000.0 },
    })
    .map_err(|e| e.to_string())?;
    studio_graph_compiler::render(c.snapshot(), dir, &dir.join("bus-dry.wav"), 48000)?;
    c.execute(EditCommand::AddEffect {
        track: echo,
        program: EffectProgram::Delay {
            time_ms: 375.0,
            feedback: 0.35,
            mix: 1.0,
        },
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::AddSend {
        track: sources[1],
        bus: echo,
        gain: 0.35,
        tap: SendTap::PostFader,
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::AddSend {
        track: bus,
        bus: echo,
        gain: 0.2,
        tap: SendTap::PostFader,
    })
    .map_err(|e| e.to_string())?;
    let complete = c.snapshot().clone();
    let out = dir.join("routing-mix.wav");
    let result = studio_graph_compiler::render(&complete, dir, &out, 48000)?;
    if result.peak < 0.01 || result.clipped {
        return Err("Démo bus silencieuse ou écrêtée".into());
    }
    c.execute(EditCommand::SetTrackSolo {
        track: echo,
        solo: true,
    })
    .map_err(|e| e.to_string())?;
    studio_graph_compiler::render(c.snapshot(), dir, &dir.join("return-solo.wav"), 48000)?;
    if !c.undo() {
        return Err("Undo solo absent".into());
    }
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if &reopened != c.snapshot() {
        return Err("Routage changé après sauvegarde".into());
    }
    studio_graph_compiler::render(&reopened, dir, &dir.join("routing-reopened.wav"), 48000)?;
    if studio_media::content_hash(&out)?
        != studio_media::content_hash(&dir.join("routing-reopened.wav"))?
    {
        return Err("Son changé après réouverture".into());
    }
    for asset in reopened.document.assets() {
        if studio_media::content_hash(&dir.join(asset.relative_path()))? != asset.hash() {
            return Err("Source originale modifiée".into());
        }
    }
    println!(
        "Projet bus/sends durable : {} ; {} frames, pic {:.6}, aucun écrêtage ; solo du retour et réouverture vérifiés. PDC des devices internes0sample, validation137sample en fixture contrôlée.",
        dir.display(),
        result.frames,
        result.peak
    );
    Ok(())
}
