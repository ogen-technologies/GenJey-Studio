//! Scoped track commands. Selection is presentation state; edits go through
//! the one controller and reserve persistence capacity before mutation.
use super::*;
use serde::Deserialize;
use studio_domain::{ConnectionId, DeviceId, DeviceKind, GroupRouting, PortId, SendTap};
use studio_realtime_contracts::EffectProgram;

// A chain only transfers base settings. Accepting a source ID or a routing
// reference here would make a copied preset depend on the originating project.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChainInsert {
    program: EffectProgram,
    #[serde(default)]
    bypassed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReverbReturn {
    session: String,
    revision: String,
    track: String,
    device: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    session: String,
    revision: Option<String>,
    track: Option<String>,
    device: Option<String>,
    before: Option<String>,
    clip: Option<String>,
    name: Option<String>,
    color: Option<String>,
    source: Option<String>,
    start: Option<f64>,
    program: Option<EffectProgram>,
    effects: Option<Vec<ChainInsert>>,
    bypassed: Option<bool>,
    destination: Option<String>,
    connection: Option<String>,
    gain: Option<f32>,
    tap: Option<SendTap>,
    members: Option<Vec<String>>,
    replace_inputs: Option<bool>,
    parent: Option<String>,
    routing: Option<String>,
}

impl Target {
    fn parent(&self) -> Result<Option<TrackId>, String> {
        let parent = self
            .parent
            .as_ref()
            .ok_or("Choisir un groupe ou la racine")?;
        if parent.is_empty() {
            return Ok(None);
        }
        parent
            .parse()
            .map(TrackId::new)
            .map(Some)
            .map_err(|_| "Identité groupe invalide".into())
    }
    fn members(&self) -> Result<Vec<TrackId>, String> {
        let members = self
            .members
            .as_ref()
            .ok_or("Choisir explicitement les membres")?;
        if members.is_empty() || members.len() > studio_realtime_contracts::MAX_TRACKS {
            return Err(format!(
                "Choisir de 1 à {} pistes membres",
                studio_realtime_contracts::MAX_TRACKS
            ));
        }
        members
            .iter()
            .map(|id| {
                id.parse()
                    .map(TrackId::new)
                    .map_err(|_| "Identité membre invalide".into())
            })
            .collect()
    }
    fn group_routing(&self) -> Result<GroupRouting, String> {
        match self.routing.as_deref() {
            Some("Preserve") => Ok(GroupRouting::Preserve),
            Some("RouteMemberMains") => Ok(GroupRouting::RouteMemberMains {
                group_output: self.destination()?,
            }),
            _ => Err("Choisir conserver les connexions ou router les principales".into()),
        }
    }
    fn destination(&self) -> Result<Option<TrackId>, String> {
        let s = self.destination.as_ref().ok_or("Choisir une sortie")?;
        if s.is_empty() {
            return Ok(None);
        }
        Ok(Some(TrackId::new(
            s.parse().map_err(|_| "Identité bus invalide")?,
        )))
    }
    fn send(&self, d: &studio_domain::ProjectDocument) -> Result<ConnectionId, String> {
        let id = ConnectionId::Send(
            self.connection
                .as_ref()
                .ok_or("Choisir un send")?
                .parse()
                .map_err(|_| "Identité send invalide")?,
        );
        let track = self.track()?;
        if !d
            .routing()
            .connections()
            .iter()
            .any(|c| c.id() == id && c.source() == PortId::TrackOutput(track))
        {
            return Err("Ce send appartient à une autre piste ou est absent".into());
        }
        Ok(id)
    }
    fn track(&self) -> Result<TrackId, String> {
        Ok(TrackId::new(
            self.track
                .as_ref()
                .ok_or("Choisir une piste")?
                .parse()
                .map_err(|_| "Identité piste invalide")?,
        ))
    }
    fn device(&self) -> Result<DeviceId, String> {
        Ok(DeviceId::new(
            self.device
                .as_ref()
                .ok_or("Choisir un effet")?
                .parse()
                .map_err(|_| "Identité effet invalide")?,
        ))
    }
    fn clip(&self) -> Result<ClipId, String> {
        Ok(ClipId::new(
            self.clip
                .as_ref()
                .ok_or("Choisir un clip")?
                .parse()
                .map_err(|_| "Identité clip invalide")?,
        ))
    }
}
impl Session {
    pub fn selected_info(&self) -> String {
        let mut info = self.selected_clip_info();
        let d = &self.controller.snapshot().document;
        if let Some(track) = self
            .selected_track
            .parse::<u64>()
            .ok()
            .and_then(|id| d.track(TrackId::new(id)))
        {
            let chain: Vec<_> = track
                .effects()
                .iter()
                .filter_map(|id| match d.device(*id)?.kind() {
                    DeviceKind::Effect { program, bypassed } => Some(format!(
                        "{} #{}{}",
                        match program {
                            EffectProgram::LowPass { .. } => "Filtre",
                            EffectProgram::Drive { .. } => "Saturation",
                            EffectProgram::Delay { .. } => "Delay",
                            EffectProgram::ParametricEq { .. } | EffectProgram::MultiEq { .. } =>
                                "EQ paramétrique",
                            EffectProgram::Compressor { .. } => "Compresseur",
                            EffectProgram::Reverb { .. } => "Réverbération",
                            EffectProgram::Reverb2(_) => "Reverb 2",
                            EffectProgram::Chorus { .. } => "Chorus",
                            EffectProgram::Phaser { .. } => "Phaser",
                            EffectProgram::PingPong { .. } => "Écho ping-pong",
                            EffectProgram::Space { .. } => "Réverbération Space",
                        },
                        id.get(),
                        if *bypassed { " (bypass)" } else { "" }
                    )),
                    _ => None,
                })
                .collect();
            info.push_str(&format!("\n\nPiste {} #{} : {} clips.\nInserts : {}.\n{}\nPortée des inserts : toute la piste.",track.name(),track.id().get(),d.placements().iter().filter(|p|p.track()==track.id()).count(),if chain.is_empty(){"aucun".into()}else{chain.join(" → ")}, studio_ui_model::sound_path(d, track.id())));
        }
        info
    }

    pub(super) fn reconcile_track_selection(&mut self) {
        let d = &self.controller.snapshot().document;
        if let Some(context) = self
            .selected
            .parse::<u64>()
            .ok()
            .and_then(|id| d.clip_context(ClipId::new(id)))
        {
            self.selected_track = context.track().get().to_string();
        } else {
            self.selected.clear();
            if !d
                .tracks()
                .iter()
                .any(|t| t.id().get().to_string() == self.selected_track)
            {
                self.selected_track = d
                    .tracks()
                    .first()
                    .map(|t| t.id().get().to_string())
                    .unwrap_or_default();
            }
        }
    }
    fn select_track(&mut self, id: TrackId) -> Result<(), String> {
        let d = &self.controller.snapshot().document;
        d.track(id).ok_or("Piste absente")?;
        if !self
            .selected
            .parse::<u64>()
            .ok()
            .and_then(|clip| d.clip_context(ClipId::new(clip)))
            .is_some_and(|context| context.track() == id)
        {
            self.selected.clear();
        }
        self.selected_track = id.get().to_string();
        Ok(())
    }
    pub(super) fn dispatch_track(&mut self, command: &str, target: &str) -> Result<bool, String> {
        if !matches!(
            command,
            "track.select"
                | "track.create_audio"
                | "track.create_instrument"
                | "track.create_bus"
                | "track.create_group"
                | "track.group_parent"
                | "track.dissolve_group"
                | "routing.batch"
                | "routing.output"
                | "routing.add_send"
                | "routing.set_send"
                | "routing.remove_send"
                | "effect.sidechain"
                | "track.rename"
                | "track.solo"
                | "track.move"
                | "track.duplicate"
                | "track.remove"
                | "clip.moveTrack"
                | "clip.copyTo"
                | "clip.isolate"
                | "track.importAudio"
                | "instrument.addClip"
                | "effect.add"
                | "effect.appendChain"
                | "effect.bypassAll"
                | "effect.reverbReturn"
                | "effect.set"
                | "effect.bypass"
                | "effect.move"
                | "effect.remove"
        ) {
            return Ok(false);
        }
        if target.len() > 8192 {
            return Err("Commande piste hors limites".into());
        }
        if command == "effect.reverbReturn" {
            if !target.trim_start().starts_with('{') {
                return Err("Cible de réverbération invalide".into());
            }
            let request: ReverbReturn =
                serde_json::from_str(target).map_err(|_| "Cible de réverbération invalide")?;
            if request.session != self.generation.to_string()
                || request.revision != self.document_revision().to_string()
            {
                return Err(
                    "Le projet a changé. Vérifiez la réverbération avant de relancer.".into(),
                );
            }
            if self.capture_busy() || self.performance_busy() {
                return Err("Terminez la prise avant de créer le retour.".into());
            }
            let edit = EditCommand::MoveReverbToReturn {
                track: TrackId::new(
                    request
                        .track
                        .parse()
                        .map_err(|_| "Identité piste invalide")?,
                ),
                device: DeviceId::new(
                    request
                        .device
                        .parse()
                        .map_err(|_| "Identité effet invalide")?,
                ),
            };
            let admission = self.reserve()?;
            self.controller.execute(edit).map_err(|e| e.to_string())?;
            self.queue_update(admission)?;
            return Ok(true);
        }
        let p: Target = serde_json::from_str(target).map_err(|_| "Cible piste invalide")?;
        if p.session != self.generation.to_string() {
            return Err("Commande issue d'un ancien projet : réouvrir le panneau".into());
        }
        if p.revision
            .as_ref()
            .is_some_and(|r| r != &self.document_revision().to_string())
        {
            return Err("Projet modifié pendant le geste, recommencez l’opération".into());
        }
        if p.effects.is_some() && command != "effect.appendChain" {
            return Err("Cette commande n’accepte pas de chaîne d’effets".into());
        }
        if matches!(command, "effect.appendChain" | "effect.bypassAll") {
            if p.revision.is_none() {
                return Err("Révision de la piste requise".into());
            }
            if p.program.is_some() || p.device.is_some() {
                return Err("Choisissez une chaîne ou un effet individuel".into());
            }
            if self.capture_busy() || self.performance_busy() {
                return Err("Terminez la prise avant de modifier la chaîne d’effets".into());
            }
        }
        if command == "track.select" {
            self.select_track(p.track()?)?;
            return Ok(true);
        }
        if self.capture_busy()
            && matches!(
                command,
                "track.create_group" | "track.group_parent" | "track.dissolve_group"
            )
        {
            return Err("Finaliser la prise avant de modifier les groupes".into());
        }
        if command == "track.importAudio" {
            let track = p.track()?;
            if self
                .controller
                .snapshot()
                .document
                .track(track)
                .ok_or("Piste absente")?
                .kind()
                != studio_domain::TrackKind::Audio
            {
                return Err("Choisir une piste audio pour importer un fichier".into());
            }
            let source =
                super::audio_import::local_audio_path(&p.source.ok_or("Fichier audio absent")?)?;
            let name = source
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or("Audio".into());
            let start = beat(p.start.unwrap_or(0.0))?;
            let a = self.reserve()?;
            self.queue(
                a,
                self.tag(),
                Task::Import {
                    dir: self.dir.clone(),
                    source,
                },
                Intent::Import {
                    name,
                    start,
                    track: Some(track),
                },
            )?;
            self.status = "Import dans la piste choisie, fichier d’origine préservé".into();
            return Ok(true);
        }
        let old_ids: Vec<_> = self
            .controller
            .snapshot()
            .document
            .tracks()
            .iter()
            .map(|t| t.id())
            .collect();
        let batch_bus = if command == "routing.batch" {
            p.destination()?
        } else {
            None
        };
        let create_bus = command == "routing.batch" && p.name.is_some();
        let edit = match command {
            "track.create_group" => EditCommand::CreateTrackGroup {
                name: p.name.clone().ok_or("Nom du groupe requis")?,
                members: p.members()?,
                routing: p.group_routing()?,
            },
            "track.group_parent" => EditCommand::SetTrackGroupParent {
                track: p.track()?,
                parent: p.parent()?,
            },
            "track.dissolve_group" => EditCommand::DissolveTrackGroup { group: p.track()? },
            "effect.sidechain" => {
                let device = p.device()?;
                let track = p.track()?;
                if !self
                    .controller
                    .snapshot()
                    .document
                    .track(track)
                    .ok_or("Piste absente")?
                    .effects()
                    .contains(&device)
                {
                    return Err("Ce compresseur appartient à une autre piste".into());
                }
                let source = p.source.as_ref().ok_or("Choisir une source de détecteur")?;
                EditCommand::SetSidechain {
                    device,
                    source: if source.is_empty() {
                        None
                    } else {
                        Some(TrackId::new(
                            source
                                .parse()
                                .map_err(|_| "Identité piste détecteur invalide")?,
                        ))
                    },
                    gain: p.gain.ok_or("Gain de détecteur requis")?,
                    tap: p.tap.ok_or("Tap du détecteur requis")?,
                }
            }
            "track.create_bus" => EditCommand::CreateBusTrack {
                name: p.name.ok_or("Nom requis")?,
            },
            "routing.batch" => {
                if p.revision.is_none() || self.capture_busy() || self.performance_busy() {
                    return Err("Routage indisponible pendant une prise ou sans révision".into());
                }
                let replace_inputs = p.replace_inputs.unwrap_or(false);
                EditCommand::RouteTrackMains {
                    replace_inputs,
                    members: if replace_inputs && p.members.as_ref().is_some_and(Vec::is_empty) {
                        Vec::new()
                    } else {
                        p.members()?
                    },
                    destination: batch_bus,
                    new_bus: p.name,
                }
            }
            "routing.output" => EditCommand::SetTrackOutput {
                track: p.track()?,
                bus: p.destination()?,
            },
            "routing.add_send" => EditCommand::AddSend {
                track: p.track()?,
                bus: p.destination()?.ok_or("Un send exige un bus")?,
                gain: p.gain.ok_or("Niveau send requis")?,
                tap: p.tap.ok_or("Tap requis")?,
            },
            "routing.set_send" => EditCommand::SetSend {
                id: p.send(&self.controller.snapshot().document)?,
                gain: p.gain.ok_or("Niveau send requis")?,
                tap: p.tap.ok_or("Tap requis")?,
            },
            "routing.remove_send" => EditCommand::RemoveSend {
                id: p.send(&self.controller.snapshot().document)?,
            },
            "instrument.addClip" => EditCommand::CreateNoteClip {
                track: p.track()?,
                start: beat(p.start.unwrap_or(self.position))?,
                length: BeatTime::from_ticks(8 * TICKS_PER_BEAT),
            },
            "track.create_audio" => EditCommand::CreateAudioTrack {
                name: p.name.ok_or("Nom requis")?,
            },
            "track.create_instrument" => EditCommand::CreateInstrumentTrack {
                name: p.name.ok_or("Nom requis")?,
                params: studio_domain::SynthParameters::default(),
            },
            "track.rename" => EditCommand::SetTrackIdentity {
                track: p.track()?,
                name: p.name.clone().ok_or("Nom requis")?,
                color: p.color.clone().ok_or("Couleur requise")?,
            },
            "track.solo" => {
                let track = p.track()?;
                let solo = !self
                    .controller
                    .snapshot()
                    .document
                    .track(track)
                    .ok_or("Piste absente")?
                    .solo();
                EditCommand::SetTrackSolo { track, solo }
            }
            "track.move" => EditCommand::MoveTrack {
                track: p.track()?,
                before: p
                    .before
                    .as_ref()
                    .map(|s| s.parse().map(TrackId::new))
                    .transpose()
                    .map_err(|_| "Piste de destination invalide")?,
            },
            "track.duplicate" => EditCommand::DuplicateTrack { track: p.track()? },
            "track.remove" => EditCommand::RemoveTrack { track: p.track()? },
            "clip.copyTo" => EditCommand::CopyClipToTrack {
                clip: p.clip()?,
                track: p.track()?,
                start: beat(p.start.ok_or("Position requise")?)?,
            },
            "clip.moveTrack" => EditCommand::MoveClipToTrack {
                clip: p.clip()?,
                track: p.track()?,
                start: beat(p.start.ok_or("Position requise")?)?,
            },
            "clip.isolate" => EditCommand::IsolateAudioClip { clip: p.clip()? },
            "effect.add" => EditCommand::AddEffect {
                track: p.track()?,
                program: p.program.ok_or("Programme effet requis")?,
            },
            "effect.appendChain" => {
                if p.bypassed.is_some() {
                    return Err("Indiquez le bypass de chaque insert dans la chaîne".into());
                }
                EditCommand::AppendEffectChain {
                    track: p.track()?,
                    effects: p
                        .effects
                        .ok_or("Chaîne d’effets requise")?
                        .into_iter()
                        .map(|effect| (effect.program, effect.bypassed))
                        .collect(),
                }
            }
            "effect.bypassAll" => EditCommand::SetEffectChainBypass {
                track: p.track()?,
                bypassed: p.bypassed.ok_or("État des effets requis")?,
            },
            "effect.set" | "effect.bypass" => {
                let device = p.device()?;
                let track = p.track()?;
                if !self
                    .controller
                    .snapshot()
                    .document
                    .track(track)
                    .ok_or("Piste absente")?
                    .effects()
                    .contains(&device)
                {
                    return Err("Cet effet appartient à une autre piste".into());
                }
                let DeviceKind::Effect { program, bypassed } = self
                    .controller
                    .snapshot()
                    .document
                    .device(device)
                    .ok_or("Effet absent")?
                    .kind()
                else {
                    return Err("Device non effet".into());
                };
                EditCommand::SetEffect {
                    device,
                    program: if command == "effect.set" {
                        p.program.ok_or("Programme effet requis")?
                    } else {
                        *program
                    },
                    bypassed: p.bypassed.unwrap_or(if command == "effect.set" {
                        *bypassed
                    } else {
                        !*bypassed
                    }),
                }
            }
            "effect.move" => EditCommand::MoveEffect {
                track: p.track()?,
                device: p.device()?,
                before: p
                    .before
                    .as_ref()
                    .map(|s| s.parse().map(DeviceId::new))
                    .transpose()
                    .map_err(|_| "Effet de destination invalide")?,
            },
            "effect.remove" => EditCommand::RemoveEffect {
                track: p.track()?,
                device: p.device()?,
            },
            _ => unreachable!(),
        };
        let a = self.reserve()?;
        let committing = match &edit {
            EditCommand::SetEffect {
                device,
                program,
                bypassed: false,
            } if command == "effect.set" => Some((self.tag(), *device, *program)),
            _ => None,
        };
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        if let Some((old, device, program)) = committing {
            self.gestures
                .commit_preview(old, self.tag(), device, program);
        }
        if let Some(bus) = batch_bus {
            self.select_track(bus)?;
        }
        if create_bus
            || matches!(
                command,
                "track.create_audio"
                    | "track.create_instrument"
                    | "track.create_bus"
                    | "track.duplicate"
            )
        {
            let id = self
                .controller
                .snapshot()
                .document
                .tracks()
                .iter()
                .find(|t| !old_ids.contains(&t.id()))
                .ok_or("Piste créée absente")?
                .id();
            self.selected.clear();
            self.select_track(id)?;
        }
        if matches!(command, "instrument.addClip" | "clip.copyTo") {
            self.selected = self
                .controller
                .snapshot()
                .document
                .clips()
                .last()
                .map(|c| c.id().get().to_string())
                .unwrap_or_default();
        }
        self.queue_update(a)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
