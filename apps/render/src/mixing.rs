//! A real drum/bass detector and an original reverb return, same live/offline graph.
use super::*;
use studio_domain::{DeviceKind, SendTap};
use studio_realtime_contracts::EffectProgram;
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    super::demo(dir)?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::from_snapshot(repo.load(dir).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let source: Vec<_> = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .map(|t| t.id())
        .collect();
    for track in &source {
        c.execute(EditCommand::SetTrackMix {
            track: *track,
            gain: 0.65,
            pan: 0.0,
            muted: false,
        })
        .map_err(|e| e.to_string())?;
    }
    c.execute(EditCommand::AddEffect {
        track: source[2],
        program: EffectProgram::ParametricEq {
            frequency_hz: 90.0,
            q: 0.8,
            gain_db: -3.0,
        },
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::AddEffect {
        track: source[2],
        program: EffectProgram::Compressor {
            threshold_db: -24.0,
            ratio: 6.0,
            attack_ms: 1.0,
            release_ms: 140.0,
            makeup_db: 0.0,
            lookahead_ms: 5.0,
            mix: 1.0,
        },
    })
    .map_err(|e| e.to_string())?;
    let device = c.snapshot().document.track(source[2]).unwrap().effects()[1];
    c.execute(EditCommand::SetSidechain {
        device,
        source: Some(source[0]),
        gain: 1.0,
        tap: SendTap::PreFader,
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::CreateBusTrack {
        name: "Retour réverbération".into(),
    })
    .map_err(|e| e.to_string())?;
    let reverb = c.snapshot().document.tracks().last().unwrap().id();
    c.execute(EditCommand::AddEffect {
        track: reverb,
        program: EffectProgram::Reverb {
            room_size: 0.6,
            damping: 0.4,
            mix: 1.0,
        },
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::AddSend {
        track: source[1],
        bus: reverb,
        gain: 0.3,
        tap: SendTap::PostFader,
    })
    .map_err(|e| e.to_string())?;
    let plan = studio_graph_compiler::compile(c.snapshot(), dir, 48000, EngineEpoch(1))?;
    if plan.master_latency_frames() != 240 {
        return Err("Lookahead de démo non compensé à240samples".into());
    }
    let out = dir.join("mixing-mix.wav");
    let result = studio_graph_compiler::render(c.snapshot(), dir, &out, 48000)?;
    if result.clipped || result.peak < 0.01 {
        return Err("Mix silencieux ou écrêté".into());
    }
    c.execute(EditCommand::SetTrackSolo {
        track: source[2],
        solo: true,
    })
    .map_err(|e| e.to_string())?;
    let duck = dir.join("bass-ducked.wav");
    studio_graph_compiler::render(c.snapshot(), dir, &duck, 48000)?;
    let DeviceKind::Effect { program, .. } = *c.snapshot().document.device(device).unwrap().kind()
    else {
        return Err("Compresseur absent".into());
    };
    c.execute(EditCommand::SetEffect {
        device,
        program,
        bypassed: true,
    })
    .map_err(|e| e.to_string())?;
    let dry = dir.join("bass-bypass.wav");
    studio_graph_compiler::render(c.snapshot(), dir, &dry, 48000)?;
    let rms = |path: &Path| -> Result<f64, String> {
        let a = studio_media::decode_wav(path)?;
        let energy: f64 = a
            .frames
            .iter()
            .flatten()
            .map(|v| f64::from(*v).powi(2))
            .sum();
        Ok((energy / (a.frames.len() * 2) as f64).sqrt())
    };
    let dry_rms = rms(&dry)?;
    let duck_rms = rms(&duck)?;
    if duck_rms >= dry_rms * 0.85 {
        return Err("Sidechain ne réduit pas la basse selon le scénario fixé".into());
    }
    if !c.undo() || !c.undo() {
        return Err("Undo comparaisons absent".into());
    }
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if &reopened != c.snapshot() {
        return Err("Programme ou détecteur changé après réouverture".into());
    }
    let second = dir.join("mixing-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &second, 48000)?;
    if studio_media::content_hash(&out)? != studio_media::content_hash(&second)? {
        return Err("Mix changé après réouverture".into());
    }
    for a in reopened.document.assets() {
        if studio_media::content_hash(&dir.join(a.relative_path()))? != a.hash() {
            return Err("Source originale altérée".into());
        }
    }
    println!(
        "Démo EQ/sidechain/réverbération : {} ; {}frames, pic{:.6}, RMS basse bypass{:.6} / duckée{:.6}, PDC240samples à48kHz. Mix/réouverture identiques, sources immuables.",
        dir.display(),
        result.frames,
        result.peak,
        dry_rms,
        duck_rms
    );
    Ok(())
}
