//! Original grouped sample mix, preserving media and reversible processing.
use super::*;
use studio_domain::{GroupRouting, TrackKind};
use studio_realtime_contracts::EffectProgram;

pub(super) fn demo(dir: &Path) -> Result<(), String> {
    super::mixing::demo(dir)?;
    let repo = DirectoryRepository::new();
    let mut c = ProjectController::from_snapshot(repo.load(dir).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let source: Vec<_> = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .filter(|t| t.kind() == TrackKind::Audio)
        .map(|t| t.id())
        .collect();
    if source.len() != 3 {
        return Err("Corpus groupes attendu : trois sources audio originales".into());
    }
    let existing_routing = c.snapshot().document.routing().clone();
    c.execute(EditCommand::CreateTrackGroup {
        name: "Sources · routage conservé".into(),
        members: source.clone(),
        routing: GroupRouting::Preserve,
    })
    .map_err(|e| e.to_string())?;
    let preserve = dir.join("group-preserve.wav");
    studio_graph_compiler::render(c.snapshot(), dir, &preserve, 48000)?;
    if studio_media::content_hash(&preserve)?
        != studio_media::content_hash(&dir.join("mixing-mix.wav"))?
    {
        return Err("Regroupement visuel a modifié le rendu".into());
    }
    if !c.undo() || c.snapshot().document.routing() != &existing_routing {
        return Err("Undo du regroupement a modifié les connexions".into());
    }
    c.execute(EditCommand::CreateTrackGroup {
        name: "Sources · bus traité".into(),
        members: source,
        routing: GroupRouting::RouteMemberMains { group_output: None },
    })
    .map_err(|e| e.to_string())?;
    let group = c
        .snapshot()
        .document
        .tracks()
        .iter()
        .find(|t| t.kind() == TrackKind::Group)
        .ok_or("Groupe absent")?
        .id();
    c.execute(EditCommand::AddEffect {
        track: group,
        program: EffectProgram::ParametricEq {
            frequency_hz: 900.0,
            q: 0.8,
            gain_db: -6.0,
        },
    })
    .map_err(|e| e.to_string())?;
    c.execute(EditCommand::AddEffect {
        track: group,
        program: EffectProgram::Compressor {
            threshold_db: -16.0,
            ratio: 2.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            makeup_db: 0.0,
            lookahead_ms: 7.0,
            mix: 0.8,
        },
    })
    .map_err(|e| e.to_string())?;
    let plan = studio_graph_compiler::compile(c.snapshot(), dir, 48000, EngineEpoch(1))?;
    let pdc = plan.master_latency_frames();
    if pdc != 576 {
        return Err(format!(
            "PDC attendue576samples (lookahead source240 + groupe336), observée{pdc}"
        ));
    }
    let output = dir.join("group-mix.wav");
    let rendered = studio_graph_compiler::render(c.snapshot(), dir, &output, 48000)?;
    if rendered.clipped || rendered.peak < 0.01 {
        return Err("Rendu du groupe silencieux ou écrêté".into());
    }
    if studio_media::content_hash(&output)? == studio_media::content_hash(&preserve)? {
        return Err("Les inserts du bus n’ont pas changé le son".into());
    }
    let routing = c.snapshot().document.routing().clone();
    let inserts = c
        .snapshot()
        .document
        .track(group)
        .ok_or("Groupe absent")?
        .effects()
        .to_vec();
    c.execute(EditCommand::DissolveTrackGroup { group })
        .map_err(|e| e.to_string())?;
    if c.snapshot().document.routing() != &routing
        || c.snapshot()
            .document
            .track(group)
            .ok_or("Bus absent")?
            .effects()
            != inserts
    {
        return Err("Dissolution a perdu les connexions ou inserts".into());
    }
    let dissolved = dir.join("group-dissolved.wav");
    studio_graph_compiler::render(c.snapshot(), dir, &dissolved, 48000)?;
    if studio_media::content_hash(&dissolved)? != studio_media::content_hash(&output)? {
        return Err("Dissolution inactive a changé le son".into());
    }
    if !c.undo() {
        return Err("Undo dissolution absent".into());
    }
    repo.save(dir, c.snapshot()).map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    let second = dir.join("group-reopened.wav");
    studio_graph_compiler::render(&reopened, dir, &second, 48000)?;
    let hash = studio_media::content_hash(&output)?;
    if hash != studio_media::content_hash(&second)? {
        return Err("Réouverture du groupe a changé le son".into());
    }
    for a in reopened.document.assets() {
        if studio_media::content_hash(&dir.join(a.relative_path()))? != a.hash() {
            return Err("Média original modifié".into());
        }
    }
    let evidence = serde_json::json!({"profile":"CORE_HEADLESS, no hardware listening","schema":reopened.document.version(),"group_id":group.get(),"visual_preserve_identical":true,"dissolve_preserves_inserts_routing_and_audio":true,"reopen_identical":true,"sources_immutable":true,"sample_rate":48000,"pdc_frames":pdc,"render_frames":rendered.frames,"peak":rendered.peak,"mix_sha256":hash});
    std::fs::write(
        dir.join("group-evidence.json"),
        serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "GROUPS_DEMO_PASS : {} ; hiérarchie/routage explicites, EQ/compresseur du groupe, PDC576samples, dissolution transparente, undo/save/reopen et sources conservées",
        dir.display()
    );
    Ok(())
}
