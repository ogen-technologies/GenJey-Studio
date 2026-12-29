//! Scoped instance edits. No implicit selected target and no media deletion.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    clip: String,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    session: String,
    revision: String,
    first: String,
    second: String,
    #[serde(rename = "sequenceSeconds")]
    sequence_seconds: Option<f64>,
    #[serde(default)]
    power: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    session: String,
    revision: String,
    ids: Vec<String>,
    operation: String,
    delta: f64,
}

impl Session {
    fn edit_group(&mut self, json: &str) -> Result<(), String> {
        use studio_domain::SelectionEdit;
        if json.len() > 65536 {
            return Err("Sélection trop grande".into());
        }
        let request: Selection = serde_json::from_str(json).map_err(|_| "Sélection invalide")?;
        if request.session != self.generation.to_string()
            || request.revision != self.document_revision().to_string()
            || (request.operation != "paste" && !request.ids.contains(&self.selected))
        {
            return Err("La sélection a changé. Recommencez le geste.".into());
        }
        let clips = request
            .ids
            .iter()
            .map(|id| {
                let raw = id.parse::<u64>().map_err(|_| "Identité clip invalide")?;
                if raw == 0 || raw.to_string() != *id {
                    return Err("Identité clip invalide");
                }
                Ok(ClipId::new(raw))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if request.operation == "paste" {
            let at = beat(request.delta)?;
            let (frozen, clips) = self
                .clipboard
                .as_ref()
                .ok_or("Copiez d’abord une sélection")?;
            let a = self.reserve()?;
            let before = self.controller.snapshot().document.clips().len();
            self.controller
                .execute(EditCommand::PasteSelection {
                    frozen: frozen.clone(),
                    clips: clips.clone(),
                    at,
                })
                .map_err(|e| e.to_string())?;
            self.selected = self.controller.snapshot().document.clips()[before]
                .id()
                .get()
                .to_string();
            return self.queue_update(a);
        }
        if matches!(request.operation.as_str(), "cut" | "clipboard") {
            let d = &self.controller.snapshot().document;
            if clips.is_empty()
                || clips.iter().any(|id| d.placement(*id).is_none())
                || clips.iter().collect::<std::collections::HashSet<_>>().len() != clips.len()
            {
                return Err("Sélection à copier invalide".into());
            }
            let saved = (Box::new(d.clone()), clips.clone());
            if request.operation == "cut" {
                let a = self.reserve()?;
                self.controller
                    .execute(EditCommand::EditSelection {
                        clips,
                        edit: SelectionEdit::Remove,
                    })
                    .map_err(|e| e.to_string())?;
                self.clipboard = Some(saved);
                return self.queue_update(a);
            }
            self.clipboard = Some(saved);
            self.status = format!(
                "{} clip(s) copié(s) · Ctrl+V pour coller au curseur",
                clips.len()
            );
            return Ok(());
        }
        let amount = beat(request.delta.abs())?.ticks();
        let delta = BeatTime::from_ticks(if request.delta < 0. { -amount } else { amount });
        let edit = match request.operation.as_str() {
            "move" => SelectionEdit::MoveBy(delta),
            "copy" => SelectionEdit::CopyBy(delta),
            "duplicate" if request.delta == 0. => SelectionEdit::DuplicateAfter,
            "remove" if request.delta == 0. => SelectionEdit::Remove,
            "split" if request.delta >= 0. => SelectionEdit::SplitAt(delta),
            _ => return Err("Opération de montage invalide".into()),
        };
        let before = self.controller.snapshot().document.clips().len();
        let admission = self.reserve()?;
        self.controller
            .execute(EditCommand::EditSelection { clips, edit })
            .map_err(|e| e.to_string())?;
        // Added clips are appended in the selection order. The first is
        // the new primary, even when some lanes do not intersect a cut.
        if let Some(copy) = self.controller.snapshot().document.clips().get(before) {
            self.selected = copy.id().get().to_string();
        }
        self.queue_update(admission)
    }

    pub(super) fn dispatch_clip_editing(
        &mut self,
        command: &str,
        json: &str,
        value: f64,
    ) -> Result<bool, String> {
        if command == "clip.group" {
            self.edit_group(json)?;
            return Ok(true);
        }
        if command == "clip.crossfade" {
            if json.len() > 1024 {
                return Err("Cibles de fondu hors limites".into());
            }
            let pair: Pair = serde_json::from_str(json).map_err(|_| "Cibles de fondu invalides")?;
            if pair.session != self.generation.to_string()
                || pair.revision != self.document_revision().to_string()
            {
                return Err("Projet modifié, choisissez à nouveau le fondu".into());
            }
            let first = ClipId::new(pair.first.parse().map_err(|_| "Premier clip invalide")?);
            let second = ClipId::new(pair.second.parse().map_err(|_| "Second clip invalide")?);
            let edit = if let Some(seconds) = pair.sequence_seconds {
                let tempo = self.controller.snapshot().document.tempo_milli_bpm();
                let overlap = beat(seconds * f64::from(tempo) / 60_000.)?;
                if seconds > 0. && overlap == BeatTime::ZERO {
                    return Err("Durée de fondu trop courte".into());
                }
                EditCommand::Transition {
                    first,
                    second,
                    overlap: Some(overlap),
                    equal_power: pair.power,
                }
            } else {
                EditCommand::Transition {
                    first,
                    second,
                    overlap: None,
                    equal_power: pair.power,
                }
            };
            let a = self.reserve()?;
            self.controller.execute(edit).map_err(|e| e.to_string())?;
            self.queue_update(a)?;
            return Ok(true);
        }
        if !matches!(
            command,
            "clip.rename"
                | "clip.remove"
                | "clip.splitScoped"
                | "clip.duplicateScoped"
                | "clip.isolateScoped"
                | "clip.duplicateLinkedScoped"
                | "clip.makeIndependentScoped"
                | "clip.check"
        ) {
            return Ok(false);
        }
        if json.len() > 8192 {
            return Err("Demande de clip hors limites".into());
        }
        let request: Request =
            serde_json::from_str(json).map_err(|_| "Demande de clip invalide")?;
        if request.session != self.generation.to_string()
            || request.revision != self.controller.snapshot().revision.0.to_string()
        {
            return Err("Projet modifié depuis l’ouverture du menu ; recommencer l’action".into());
        }
        let clip = ClipId::new(request.clip.parse().map_err(|_| "Identité clip invalide")?);
        self.controller
            .snapshot()
            .document
            .clip(clip)
            .ok_or("Clip absent")?;
        if command == "clip.remove" && request.name.is_some() {
            return Err("La suppression n’accepte pas de nouveau nom".into());
        }
        if command == "clip.check" {
            return Ok(true);
        }
        let admission = self.reserve()?;
        let edit = match command {
            "clip.rename" => EditCommand::SetClipName {
                clip,
                name: request.name,
            },
            "clip.remove" => EditCommand::RemoveClip { clip },
            "clip.splitScoped" => EditCommand::SplitClip {
                clip,
                at: beat(value)?,
            },
            "clip.isolateScoped" => EditCommand::IsolateAudioClip { clip },
            "clip.makeIndependentScoped" => EditCommand::MakeClipIndependent { clip },
            _ => {
                let d = &self.controller.snapshot().document;
                let start = match d.clip_context(clip).ok_or("Contexte de clip absent")? {
                    studio_domain::ClipContext::Arrangement { start, .. } => BeatTime::from_ticks(
                        start
                            .ticks()
                            .checked_add(d.clip(clip).ok_or("Clip absent")?.length().ticks())
                            .ok_or("Position hors limites")?,
                    ),
                    studio_domain::ClipContext::Launcher { .. } => beat(self.position)?,
                };
                if command == "clip.duplicateLinkedScoped" {
                    EditCommand::DuplicateClipLinked { clip, start }
                } else {
                    EditCommand::DuplicateClip { clip, start }
                }
            }
        };
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        if matches!(
            command,
            "clip.duplicateScoped" | "clip.duplicateLinkedScoped"
        ) {
            self.selected = self
                .controller
                .snapshot()
                .document
                .clips()
                .last()
                .map(|c| c.id().get().to_string())
                .unwrap_or_default();
        }
        if command == "clip.isolateScoped" {
            self.selected = clip.get().to_string();
        }
        self.queue_update(admission)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
