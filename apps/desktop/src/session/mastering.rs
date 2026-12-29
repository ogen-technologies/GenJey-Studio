//! An analysis belongs to one immutable mix. The GUI cannot submit DSP
//! coefficients, replace a preview buffer or promote a stale result.
mod audition;
use super::*;
use audition::{Mixer, Player, Range};
use serde::Deserialize;
use std::sync::Arc;
use studio_graph_compiler::{
    RenderOptions,
    mastering::{Analysis, Profile, Request},
};
use studio_media::{Dither, WavEncoding};

#[derive(Default)]
pub(super) struct State {
    current: Option<(JobTag, u64, Box<Analysis>)>,
    update: Option<String>,
    pub(super) player: Option<Arc<Player>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Input {
    session: String,
    revision: String,
    id: Option<String>,
    profile: Option<String>,
    target: Option<f64>,
    ceiling: Option<f64>,
    rate: Option<u32>,
    output: Option<String>,
    encoding: Option<String>,
    dither: Option<bool>,
    original: Option<bool>,
    matched: Option<bool>,
    frame: Option<usize>,
    looping: Option<bool>,
    loop_start: Option<usize>,
    loop_end: Option<usize>,
}

impl Session {
    pub fn master_stage(&self) -> u8 {
        match self
            .export_job
            .as_ref()
            .and_then(|j| self.jobs.get(&j.id()))
        {
            Some(Intent::AnalyzeMaster) => 1,
            Some(Intent::ExportMaster) => 2,
            _ => 0,
        }
    }
    pub fn take_master_update(&mut self) -> Option<String> {
        if self
            .master
            .current
            .as_ref()
            .is_some_and(|(tag, _, analysis)| {
                tag.session != self.generation
                    || tag.revision != self.tag().revision
                    || analysis.plan.mix_rate() != self.output_rate()
            })
        {
            self.master.current = None;
            self.master.update = Some("{}".into());
            if self.master.player.is_some() {
                self.stop_mix_preview();
            }
        }
        // Keep the large analysis JSON frozen. Only the tiny transport
        // receipt changes with the PCM clock or an explicit seek.
        if let Some(player) = &self.master.player {
            self.transition_state = serde_json::json!({
                "stage": "masterPreview", "frame": player.position()
            })
            .to_string();
        }
        self.master.update.take()
    }
    pub(super) fn accept_master(&mut self, id: u64, tag: JobTag, mut analysis: Box<Analysis>) {
        if tag.session != self.generation
            || tag.revision != self.tag().revision
            || analysis.plan.mix_rate() != self.output_rate()
            || self.closing
        {
            self.status = "Le mix a changé pendant l’analyse. Relancez le mastering.".into();
            return;
        }
        let report = &mut analysis.report;
        report["id"] = id.to_string().into();
        report["session"] = tag.session.to_string().into();
        report["revision"] = tag.revision.0.to_string().into();
        self.master.update = Some(report.to_string());
        self.master.current = Some((tag, id, analysis));
        self.export_progress = 1.;
        self.status = "Master prêt · comparez les deux versions avant d’exporter".into();
    }

    pub(super) fn dispatch_master(&mut self, command: &str, target: &str) -> Result<(), String> {
        if target.len() > 16384 {
            return Err("Options du master trop volumineuses".into());
        }
        let p: Input = serde_json::from_str(target).map_err(|_| "Options du master invalides")?;
        if self.export_active {
            return Err("Une analyse ou une sortie est déjà en cours".into());
        }
        if p.session != self.generation.to_string()
            || p.revision != self.document_revision().to_string()
        {
            return Err("Le projet a changé. Relancez le mastering.".into());
        }
        if self.capture_busy() || self.midi_recording_busy() || self.gestures.active() {
            return Err("Terminez la prise ou la passe d’automation avant le mastering.".into());
        }
        let (task, intent, status) = if command == "master.analyze" {
            let rate = p.rate.ok_or("Fréquence requise")?;
            let profile = match p.profile.as_deref() {
                Some("Natural") => Profile::Natural,
                Some("Balanced") => Profile::Balanced,
                Some("Dense") => Profile::Dense,
                _ => return Err("Profil du master inconnu".into()),
            };
            let mut request = Request {
                mix_rate: self.output_rate(),
                rate,
                profile,
                target: p.target.ok_or("Cible requise")?,
                ceiling: p.ceiling.ok_or("Plafond requis")?,
                cursor: 0,
            };
            request.validate()?;
            request.cursor = beat(self.position.max(0.))?
                .to_frames(rate, self.controller.snapshot().document.tempo_milli_bpm())
                .max(0) as u64;
            (
                Task::AnalyzeMaster {
                    dir: self.dir.clone(),
                    snapshot: self.controller.snapshot().clone(),
                    request,
                },
                Intent::AnalyzeMaster,
                "Analyse des sources et du mix en cours",
            )
        } else {
            let (tag, id, analysis) = self
                .master
                .current
                .as_ref()
                .ok_or("Analysez d’abord le morceau")?;
            if tag.session != self.generation
                || tag.revision != self.tag().revision
                || analysis.plan.mix_rate() != self.output_rate()
                || p.id != Some(id.to_string())
            {
                return Err("Master périmé. Relancez l’analyse.".into());
            }
            if matches!(command, "master.listen" | "master.select" | "master.seek") {
                let samples = &analysis.preview;
                let rate = analysis.plan.rate();
                if samples.is_empty() {
                    return Err(
                        "Préécoute indisponible. Le master peut toujours être exporté.".into(),
                    );
                }
                let index = usize::from(!p.original.unwrap_or(false));
                let mut gains = [0.; 2];
                gains[index] = if p.matched.unwrap_or(true) {
                    analysis.audition[index]
                } else {
                    1.
                };
                if command != "master.listen" {
                    let player = self
                        .master
                        .player
                        .as_ref()
                        .ok_or("La préécoute est terminée")?;
                    if command == "master.select" {
                        player.select(gains)?;
                    } else if let Some(frame) = p.frame {
                        player.seek(Range::from_input(&p, frame, samples.len(), rate)?)?;
                    } else if p.looping.is_some() {
                        player.set_loop(&p, samples.len(), rate)?;
                    } else {
                        return Err("Position de préécoute manquante".into());
                    }
                    return Ok(());
                }
                if self.playing || self.audio_transport_pending() {
                    return Err("Mettez le projet en pause pour comparer les versions.".into());
                }
                if std::env::var_os("STUDIO_NO_AUDIO").is_some()
                    && std::env::var_os("STUDIO_TEST_PRIVATE_PREVIEW").is_none()
                {
                    return Err(
                        "Préécoute désactivée en mode sans audio. Le WAV reste disponible.".into(),
                    );
                }
                let start = p.frame.unwrap_or_else(|| {
                    analysis.report["start"].as_u64().unwrap_or_default() as usize
                });
                let range = Range::from_input(&p, start, samples.len(), rate)?;
                let samples = samples.clone();
                let player = Arc::new(Player::new(range, gains));
                let control = player.clone();
                self.transition_job("masterPreview", move |cancel| {
                    let mut mixer = Mixer::new(gains, rate);
                    transition::play_stream(rate, None, cancel, |block| {
                        mixer.fill(&control, block, |i, dst| samples.read(i, dst))
                    })?;
                    Ok(serde_json::json!({}))
                })?;
                self.master.player = Some(player);
                self.status = "Comparaison du master · Espace pour arrêter".into();
                return Ok(());
            }
            if command != "master.export" {
                return Err("Action de mastering inconnue".into());
            }
            let encoding = match p.encoding.as_deref() {
                Some("Pcm16") => WavEncoding::Pcm16,
                Some("Pcm24") => WavEncoding::Pcm24,
                Some("Float32") => WavEncoding::Float32,
                _ => return Err("Format du master invalide".into()),
            };
            let dither = if p.dither.unwrap_or(false) {
                Dither::Tpdf {
                    seed: 0x53545544494f0026,
                }
            } else {
                Dither::None
            };
            let options = RenderOptions {
                sample_rate: analysis.plan.rate(),
                encoding,
                dither,
                ..Default::default()
            };
            options.validate()?;
            let path = p
                .output
                .filter(|v| !v.trim().is_empty())
                .ok_or("Choisissez la destination du master")?;
            (
                Task::RenderMaster {
                    dir: self.dir.clone(),
                    snapshot: self.controller.snapshot().clone(),
                    plan: Box::new(analysis.plan.clone()),
                    options,
                    output: path.into(),
                },
                Intent::ExportMaster,
                "Export du master vérifié en cours",
            )
        };
        let admission = self.reserve()?;
        self.stop_mix_preview();
        let handle = self.queue(admission, self.tag(), task, intent)?;
        if command == "master.analyze" {
            self.master.current = None;
            self.master.update = Some("{}".into());
        }
        self.export_job = Some(handle);
        self.export_active = true;
        self.export_progress = 0.;
        self.status = status.into();
        Ok(())
    }
}
