//! Scoped comp forms. Media copying stays on the project worker; the original
//! target is retained while the user changes selection during an import.
use super::*;
use serde::Deserialize;
use studio_domain::{CompRegionId, MediaAsset, TakeLaneId, TakeSetId};
use studio_realtime_contracts::SourceFrame;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    session: String,
    clip: String,
    region: Option<String>,
    lane: Option<String>,
    frame: Option<String>,
    frames: Option<String>,
    start: Option<f64>,
    source: Option<String>,
    name: Option<String>,
    source_offset: Option<String>,
    source_length: Option<String>,
    destination_start: Option<String>,
}
fn frame(value: Option<&str>, fallback: Option<u64>) -> Result<u64, String> {
    match value {
        Some(s) if !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()) => s
            .parse()
            .map_err(|_| "Nombre de frames hors limites".into()),
        None => fallback.ok_or_else(|| "Saisir une position en frames".into()),
        _ => Err("Entier positif en frames attendu".into()),
    }
}
impl Session {
    pub(super) fn dispatch_take(&mut self, command: &str, payload: &str) -> Result<bool, String> {
        if !matches!(
            command,
            "take.create"
                | "take.add"
                | "comp.split"
                | "comp.select"
                | "comp.crossfade"
                | "clip.duplicateLinked"
                | "clip.makeIndependent"
        ) {
            return Ok(false);
        }
        if payload.len() > 8192 {
            return Err("Formulaire de prise trop grand".into());
        }
        let target: Target =
            serde_json::from_str(payload).map_err(|_| "Formulaire de prise invalide".to_owned())?;
        if target.session != self.generation.to_string() {
            return Err("Formulaire d'un autre projet : rouvrir l'éditeur de prises".into());
        }
        let clip = ClipId::new(target.clip.parse().map_err(|_| "Identité clip invalide")?);
        let c = self
            .controller
            .snapshot()
            .document
            .clip(clip)
            .ok_or("Clip absent")?;
        let set = c.take_set();
        if command == "take.add" {
            let take_set = set.ok_or("Convertir le clip en prises avant l'import")?;
            let source = target.source.ok_or("Choisir un fichier WAV")?;
            if source.is_empty() || source.len() > 4096 || source.contains('\0') {
                return Err("Chemin WAV invalide".into());
            }
            let name = target.name.unwrap_or_else(|| {
                PathBuf::from(&source)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Prise".into())
            });
            let source_offset = frame(target.source_offset.as_deref(), Some(0))?;
            let source_length = target
                .source_length
                .as_deref()
                .map(|s| frame(Some(s), None))
                .transpose()?;
            let destination_start = frame(target.destination_start.as_deref(), Some(0))?;
            let a = self.reserve()?;
            self.queue(
                a,
                self.tag(),
                Task::Import {
                    dir: self.dir.clone(),
                    source: source.into(),
                },
                Intent::ImportTake {
                    clip,
                    take_set,
                    name,
                    source_offset,
                    source_length,
                    destination_start,
                },
            )?;
            self.status =
                "Copie de prise en cours ; cible conservée, choix audible inchangé".into();
            return Ok(true);
        }
        let take_set = || set.ok_or("Ce clip ne contient pas de jeu de prises");
        let region = || {
            target
                .region
                .as_ref()
                .ok_or("Choisir une région")?
                .parse::<u64>()
                .map(CompRegionId::new)
                .map_err(|_| "Identité région invalide")
        };
        let edit = match command {
            "take.create" => EditCommand::CreateTakeSet { clip },
            "comp.split" => EditCommand::SplitCompRegion {
                take_set: take_set()?,
                region: region()?,
                at: SourceFrame(frame(target.frame.as_deref(), None)?),
            },
            "comp.select" => EditCommand::SelectCompRegion {
                take_set: take_set()?,
                region: region()?,
                lane: match target
                    .lane
                    .as_deref()
                    .ok_or("Choisir une prise ou le silence")?
                {
                    "" => None,
                    id => Some(TakeLaneId::new(
                        id.parse().map_err(|_| "Identité prise invalide")?,
                    )),
                },
            },
            "comp.crossfade" => EditCommand::SetCompCrossfade {
                clip,
                right_region: region()?,
                frames: SourceFrame(frame(target.frames.as_deref(), None)?),
            },
            "clip.duplicateLinked" => EditCommand::DuplicateClipLinked {
                clip,
                start: beat(target.start.ok_or("Position de copie absente")?)?,
            },
            "clip.makeIndependent" => EditCommand::MakeClipIndependent { clip },
            _ => return Err("Commande de prise inconnue".into()),
        };
        let admission = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        self.queue_update(admission)?;
        Ok(true)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn accept_take_import(
        &mut self,
        clip: ClipId,
        take_set: TakeSetId,
        name: String,
        source_offset: u64,
        source_length: Option<u64>,
        destination_start: u64,
        asset: MediaAsset,
        waveform: Vec<(f32, f32)>,
    ) -> bool {
        if self
            .controller
            .snapshot()
            .document
            .clip(clip)
            .and_then(|c| c.take_set())
            != Some(take_set)
        {
            self.status =
                "La cible de prises a changé ; média copié conservé, aucune affectation appliquée"
                    .into();
            return false;
        }
        let remaining = asset.frames().0.checked_sub(source_offset);
        let set_remaining = self
            .controller
            .snapshot()
            .document
            .take_set(take_set)
            .and_then(|t| t.length().0.checked_sub(destination_start));
        let Some(length) =
            source_length.or_else(|| remaining.zip(set_remaining).map(|(a, b)| a.min(b)))
        else {
            self.status = "Offset hors prise ; média conservé".into();
            return false;
        };
        let admission = match self.reserve() {
            Ok(a) => a,
            Err(e) => {
                self.status = e;
                return false;
            }
        };
        let hash = asset.hash().to_owned();
        let edit = EditCommand::AddTakeLane {
            take_set,
            asset,
            name,
            source_offset: SourceFrame(source_offset),
            source_length: SourceFrame(length),
            destination_start: SourceFrame(destination_start),
        };
        if let Err(e) = self.controller.execute(edit) {
            self.status = format!("Prise non affectée : {e}. Média copié conservé.");
            return false;
        }
        self.waveforms.insert(hash, waveform);
        self.advance_media_generation();
        if let Err(e) = self.queue_update(admission) {
            self.status = e;
        }
        true
    }
}

#[cfg(test)]
mod tests;
