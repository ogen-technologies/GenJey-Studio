//! Control-thread track and insert edits. No storage or playback state lives here.
use super::*;
use studio_realtime_contracts::{EffectProgram, MAX_TRACK_EFFECTS};

fn validate_name(name: &str) -> Result<(), DomainError> {
    if name.trim().is_empty() || name.len() > 512 {
        return Err(DomainError("Nom de piste attendu : 1 à 512 octets".into()));
    }
    Ok(())
}
fn derived_name(name: &str, suffix: &str) -> String {
    let mut end = name.len().min(512 - suffix.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &name[..end])
}
pub(super) fn validate_position(start: BeatTime) -> Result<(), DomainError> {
    if !(0..=TICKS_PER_BEAT * 32_000).contains(&start.ticks()) {
        return Err(DomainError("Position hors limites".into()));
    }
    Ok(())
}

impl ProjectDocument {
    // Candidates include identifier allocation. Even a failure at final project
    // validation leaves both musical state and the allocation high-water intact.
    pub(super) fn edit_tracks<T>(
        &mut self,
        edit: impl FnOnce(&mut Self) -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        self.validate()?;
        let mut candidate = self.clone();
        let result = edit(&mut candidate)?;
        candidate.version = candidate.schema_for_effects();
        candidate.reconcile_clip_automation()?;
        candidate.validate()?;
        candidate.validate_frozen_edits(self)?;
        *self = candidate;
        Ok(result)
    }

    pub(super) fn append_empty_track(
        &mut self,
        name: String,
        kind: TrackKind,
        device: Option<DeviceId>,
    ) -> Result<TrackId, DomainError> {
        validate_name(&name)?;
        if self.tracks.len() >= MAX_TRACKS {
            return Err(DomainError(format!(
                "Limite de {MAX_TRACKS} pistes atteinte"
            )));
        }
        if self.routing.connections.len() + self.routing.sidechains.len()
            >= routing_editing::MAX_CONNECTIONS
        {
            return Err(DomainError("Limite de 256 connexions atteinte".into()));
        }
        self.reserve_ids(1)?;
        let id = TrackId::new(self.next());
        let colors = ["#68b9d9", "#d5a768", "#98bc7a", "#b69dd9"];
        self.tracks.push(Track {
            id,
            name,
            kind,
            gain: 1.0,
            pan: 0.0,
            muted: false,
            color: colors[self.tracks.len() % colors.len()].into(),
            device,
            solo: false,
            effects: Vec::new(),
        });
        self.routing.main(id);
        Ok(id)
    }

    /// Create a manageable empty audio track; does not enable capture or monitoring.
    pub fn create_audio_track(&mut self, name: String) -> Result<TrackId, DomainError> {
        self.edit_tracks(|next| next.append_empty_track(name, TrackKind::Audio, None))
    }

    /// Create an empty instrument track with a fresh, independently owned synth.
    pub fn create_instrument_track(
        &mut self,
        name: String,
        params: SynthParameters,
    ) -> Result<TrackId, DomainError> {
        params.validate()?;
        self.edit_tracks(|next| {
            next.reserve_ids(2)?;
            let device = DeviceId::new(next.next());
            let track = next.append_empty_track(name, TrackKind::Instrument, Some(device))?;
            next.devices.push(DeviceInstance {
                id: device,
                kind: DeviceKind::SubtractiveSynth(params),
            });
            Ok(track)
        })
    }

    /// Add a new independent pattern to an existing instrument track. Piano roll,
    /// steps and the event list all edit this same canonical content.
    pub fn add_note_clip(
        &mut self,
        track: TrackId,
        start: BeatTime,
        length: BeatTime,
    ) -> Result<ClipId, DomainError> {
        validate_position(start)?;
        self.edit_tracks(|next| {
            let target = next
                .track(track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            if target.kind != TrackKind::Instrument {
                return Err(DomainError(
                    "Un pattern de notes exige une piste instrument".into(),
                ));
            }
            if next.clips.len() >= MAX_CLIPS || next.patterns.len() >= MAX_CLIPS {
                return Err(DomainError("Limite de clips/patterns atteinte".into()));
            }
            let name = target.name.clone();
            if length.ticks() <= 0
                || start
                    .ticks()
                    .checked_add(length.ticks())
                    .is_none_or(|end| end > i64::from(next.tempo_milli_bpm) * 57_600)
            {
                return Err(DomainError("Durée du pattern hors limites".into()));
            }
            next.reserve_ids(2)?;
            let pattern = PatternId::new(next.next());
            let clip = ClipId::new(next.next());
            next.patterns.push(NotePattern {
                channel: 0,
                controllers: vec![],
                id: pattern,
                name,
                length,
                notes: Vec::new(),
            });
            next.clips.push(ClipInstance::new(
                clip,
                None,
                ClipContent::Notes {
                    pattern,
                    offset: BeatTime::ZERO,
                },
                length,
            ));
            next.placements
                .push(ArrangementPlacement { clip, track, start });
            Ok(clip)
        })
    }

    pub fn set_track_identity(
        &mut self,
        track: TrackId,
        name: String,
        color: String,
    ) -> Result<(), DomainError> {
        validate_name(&name)?;
        if color.len() != 7
            || !color.starts_with('#')
            || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err(DomainError("Couleur de piste attendue : #RRGGBB".into()));
        }
        self.edit_tracks(|next| {
            let target = next
                .tracks
                .iter_mut()
                .find(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            target.name = name;
            target.color = color;
            Ok(())
        })
    }

    /// Solo is independent of mute. Compilation derives audibility without
    /// rewriting another track's persisted controls.
    pub fn set_track_solo(&mut self, track: TrackId, solo: bool) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            next.tracks
                .iter_mut()
                .find(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?
                .solo = solo;
            Ok(())
        })
    }

    /// Move an intact subtree among its siblings. None appends to those siblings.
    pub fn move_track(
        &mut self,
        track: TrackId,
        before: Option<TrackId>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let source = next.track_subtree_range(track)?;
            let parent = next.track_group_parent(track);
            if let Some(before) = before {
                if next.track(before).is_none() {
                    return Err(DomainError("Piste de destination absente".into()));
                }
                if before == track {
                    return Ok(());
                }
                if next.track_group_ancestors(before).contains(&track) {
                    return Err(DomainError(
                        "Déplacer avant un descendant de la piste est impossible".into(),
                    ));
                }
                if next.track_group_parent(before) != parent {
                    return Err(DomainError(
                        "Déplacer exige une destination parmi les pistes sœurs".into(),
                    ));
                }
            }
            let moved: Vec<_> = next.tracks.drain(source).collect();
            let destination = match before {
                Some(id) => next.track_subtree_range(id)?.start,
                None => match parent {
                    Some(id) => next.track_subtree_range(id)?.end,
                    None => next.tracks.len(),
                },
            };
            next.tracks.splice(destination..destination, moved);
            Ok(())
        })
    }

    fn copy_device(&mut self, device: DeviceId) -> Result<DeviceId, DomainError> {
        let mut copied = self
            .device(device)
            .cloned()
            .ok_or_else(|| DomainError("Device à dupliquer absent".into()))?;
        let pads = match &copied.kind {
            DeviceKind::DrumRack(pads) => pads.len(),
            _ => 0,
        };
        self.reserve_ids(1 + pads)?;
        copied.id = DeviceId::new(self.next());
        if let DeviceKind::DrumRack(pads) = &mut copied.kind {
            for pad in pads {
                pad.id = PadId::new(self.next());
            }
        }
        let id = copied.id;
        self.devices.push(copied);
        self.copy_device_sidechain(device, id)?;
        Ok(id)
    }

    fn copy_track_without_clips(
        &mut self,
        track: TrackId,
        suffix: &str,
    ) -> Result<TrackId, DomainError> {
        if self.tracks.len() >= MAX_TRACKS {
            return Err(DomainError(format!(
                "Limite de {MAX_TRACKS} pistes atteinte"
            )));
        }
        let source_index = self
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or_else(|| DomainError("Piste absente".into()))?;
        let mut copied = self.tracks[source_index].clone();
        if copied.kind == TrackKind::Group {
            return Err(DomainError(
                "Dupliquer un groupe entier exige une politique de copie dédiée".into(),
            ));
        }
        self.reserve_ids(1)?;
        copied.id = TrackId::new(self.next());
        copied.name = derived_name(&copied.name, suffix);
        if let Some(device) = copied.device {
            copied.device = Some(self.copy_device(device)?);
        }
        copied.effects = copied
            .effects
            .iter()
            .map(|id| self.copy_device(*id))
            .collect::<Result<_, _>>()?;
        let id = copied.id;
        self.tracks.insert(source_index + 1, copied);
        self.replace_track_parent(id, self.track_group_parent(track));
        self.copy_track_routing(track, id)?;
        self.copy_track_automation(track, id)?;
        Ok(id)
    }

    /// Copy all editable identities, while retaining immutable MediaAsset references.
    pub fn duplicate_track(&mut self, track: TrackId) -> Result<TrackId, DomainError> {
        self.edit_tracks(|next| {
            let placements: Vec<_> = next
                .placements
                .iter()
                .filter(|p| p.track == track)
                .cloned()
                .collect();
            let slots: Vec<_> = next
                .launcher_slots
                .iter()
                .filter(|s| s.track() == track)
                .cloned()
                .collect();
            if next.clips.len()
                + placements.len()
                + slots.iter().filter(|s| s.clip().is_some()).count()
                > MAX_CLIPS
            {
                return Err(DomainError("Limite de clips dépassée par la copie".into()));
            }
            let copied = next.copy_track_without_clips(track, " copie")?;
            for placement in placements {
                let clip = next
                    .clip(placement.clip)
                    .cloned()
                    .ok_or_else(|| DomainError("Clip à copier absent".into()))?;
                next.place_copy(clip, copied, placement.start, None)?;
            }
            for slot in slots {
                match slot.content() {
                    LauncherSlotContent::Clip { clip } => {
                        next.duplicate_clip_to_launcher(clip, copied, slot.scene())?;
                    }
                    LauncherSlotContent::Stop => {
                        next.set_stop_slot(copied, slot.scene())?;
                    }
                }
            }
            next.copy_performance(track, copied)?;
            Ok(copied)
        })
    }

    /// Remove editable objects owned by this track. Media records and files are
    /// retained even when no current clip uses them, so undo/recovery stays possible.
    pub fn remove_track(&mut self, track: TrackId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next
                .tracks
                .iter()
                .position(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            if next.tracks[index].kind == TrackKind::Group {
                return Err(DomainError("Dissoudre le groupe avant de supprimer son bus".into()));
            }
            let removed = next.tracks.remove(index);
            next.automation.retain(|lane| lane.address().track() != track);
            next.track_groups.retain(|link| link.track() != track);
            next.routing.connections.retain_mut(|connection| {
                if connection.source == crate::PortId::TrackOutput(track) {
                    return false;
                }
                if connection.destination == crate::PortId::BusInput(track) {
                    match connection.id {
                        crate::ConnectionId::Main(_) => {
                            connection.destination = crate::PortId::MasterInput;
                        }
                        crate::ConnectionId::Send(_) => return false,
                    }
                }
                true
            });
            let clips: std::collections::HashSet<_> = next
                .placements
                .iter()
                .filter(|p| p.track == track)
                .map(|p| p.clip)
                .chain(next.launcher_slots.iter().filter(|s| s.track() == track).filter_map(LauncherSlot::clip))
                .collect();
            let patterns: std::collections::HashSet<_> = next
                .clips
                .iter()
                .filter(|c| clips.contains(&c.id))
                .filter_map(|c| match c.content {
                    ClipContent::Notes { pattern, .. } => Some(pattern),
                    _ => None,
                })
                .collect();
            next.placements.retain(|p| p.track != track);
            next.launcher_slots.retain(|s| s.track() != track);
            next.clips.retain(|c| !clips.contains(&c.id));
            next.keep_referenced_take_sets();
            next.patterns.retain(|pattern| {
                !patterns.contains(&pattern.id)
                    || next.clips.iter().any(|c| {
                        matches!(c.content, ClipContent::Notes { pattern: id, .. } if id == pattern.id)
                    })
            });
            let devices: std::collections::HashSet<_> = removed
                .device
                .into_iter()
                .chain(removed.effects)
                .collect();
            next.routing.sidechains.retain(|connection| {
                connection.source != crate::PortId::TrackOutput(track)
                    && !matches!(connection.destination, crate::PortId::SidechainInput(device)
                        if devices.contains(&device))
            });
            next.devices.retain(|device| {
                !devices.contains(&device.id)
                    || next.tracks.iter().any(|t| {
                        t.device == Some(device.id) || t.effects.contains(&device.id)
                    })
            });
            Ok(())
        })
    }

    pub fn move_clip_to_track(
        &mut self,
        clip: ClipId,
        track: TrackId,
        start: BeatTime,
    ) -> Result<(), DomainError> {
        validate_position(start)?;
        self.edit_tracks(|next| {
            let destination = next
                .track(track)
                .ok_or_else(|| DomainError("Piste de destination absente".into()))?;
            let content = next
                .clip(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            if !matches!(
                (content.content, destination.kind),
                (
                    ClipContent::Audio { .. } | ClipContent::CompAudio { .. },
                    TrackKind::Audio
                ) | (ClipContent::Notes { .. }, TrackKind::Instrument)
            ) {
                return Err(DomainError(
                    "Contenu incompatible avec la piste cible".into(),
                ));
            }
            match next.clip_context(clip).ok_or_else(|| DomainError("Contexte du clip absent".into()))? {
                ClipContext::Arrangement { .. } => {
                    let placement = next.placements.iter_mut().find(|p| p.clip == clip).unwrap();
                    placement.track = track;
                    placement.start = start;
                }
                ClipContext::Launcher { scene, slot, .. } => {
                    if start != BeatTime::ZERO {
                        return Err(DomainError("Le slot n'a pas de position arrangement ; start doit être zéro, ou déplacer d'abord vers l'arrangement".into()));
                    }
                    if next.slot_at(track, scene).is_some_and(|s| s.id() != slot) {
                        return Err(DomainError("Cellule de destination occupée".into()));
                    }
                    next.transfer_launcher_slot(slot, track)?;
                }
            }
            Ok(())
        })
    }

    /// Give this audio instance a dedicated track with independent inserts and
    /// the same initial mix. Instance transforms, position and media stay exact.
    pub fn isolate_audio_clip(&mut self, clip: ClipId) -> Result<TrackId, DomainError> {
        self.edit_tracks(|next| {
            if !matches!(next.clip(clip).map(|c| c.content), Some(ClipContent::Audio { .. } | ClipContent::CompAudio { .. })) {
                return Err(DomainError("Isoler exige un clip audio".into()));
            }
            let context = next.clip_context(clip).ok_or_else(|| DomainError("Contexte du clip absent".into()))?;
            let source = context.track();
            let start = match context { ClipContext::Arrangement { start, .. } => start.ticks(), ClipContext::Launcher { .. } => 0 };
            let end = start + next.clip(clip).unwrap().length.ticks();
            if next.routing.sidechains.iter().any(|connection| {
                connection.source == crate::PortId::TrackOutput(source)
            }) {
                return Err(DomainError(
                    "Isoler changerait le signal envoyé comme détecteur à un autre compresseur ; réassocier explicitement ce sidechain avant isolation".into(),
                ));
            }
            let has_other_clips = next.clips.iter().any(|c| c.id != clip && next.clip_context(c.id).is_some_and(|ctx| ctx.track() == source));
            if has_other_clips && next.track(source).unwrap().effects.iter().any(|id| {
                matches!(next.device(*id).map(|d| &d.kind),
                    Some(DeviceKind::Effect {
                        program: EffectProgram::Compressor { ratio, mix, .. }, bypassed: false,
                    }) if *ratio > 1.0 && *mix > 0.0)
                    && !next.routing.sidechains.iter().any(|connection| {
                        connection.destination == crate::PortId::SidechainInput(*id)
                    })
            }) {
                return Err(DomainError(
                    "Isoler changerait le détecteur interne et l'enveloppe du compresseur de plusieurs clips ; choisir un détecteur externe ou contourner le compresseur".into(),
                ));
            }
            let non_linear = next.track(source).unwrap().effects.iter().any(|id| {
                matches!(next.device(*id).map(|d| &d.kind),
                    Some(DeviceKind::Effect {
                        program: EffectProgram::Drive { mix, .. }, bypassed: false
                    }) if *mix > 0.0)
            });
            let mut preceding_stateful = false;
            let nonlinear_tails = next.track(source).unwrap().effects.iter().any(|id| {
                match next.device(*id).map(|d| &d.kind) {
                    Some(DeviceKind::Effect {
                        program: EffectProgram::LowPass { .. } | EffectProgram::Delay { .. }
                            | EffectProgram::ParametricEq { .. } | EffectProgram::MultiEq { .. } | EffectProgram::Reverb { .. }
                            | EffectProgram::Chorus { .. } | EffectProgram::Phaser { .. }
                            | EffectProgram::Reverb2(_) | EffectProgram::Space { .. } | EffectProgram::PingPong { .. },
                        bypassed: false,
                    }) => {
                        preceding_stateful = true;
                        false
                    }
                    Some(DeviceKind::Effect {
                        program: EffectProgram::Drive { mix, .. }, bypassed: false,
                    }) => preceding_stateful && *mix > 0.0,
                    _ => false,
                }
            });
            if nonlinear_tails && has_other_clips {
                return Err(DomainError(
                    "Isoler avant la saturation ou contourner le Drive : un filtre/EQ/delay/réverbération avant Drive peut superposer les queues des autres clips".into(),
                ));
            }
            if non_linear && next.placements.iter().any(|p| {
                p.track == source && p.clip != clip && p.start.ticks() < end
                    && p.start.ticks() + next.clip(p.clip).unwrap().length.ticks() > start
            }) {
                return Err(DomainError(
                    "Isoler avant la saturation ou contourner le Drive : des clips se chevauchent et leur somme saturée changerait".into(),
                ));
            }
            if non_linear && has_other_clips && (matches!(context, ClipContext::Launcher { .. })
                || next.launcher_slots.iter().any(|s| s.track() == source && s.clip().is_some())) {
                return Err(DomainError("Isoler avant la saturation ou contourner le Drive : le changement d'autorité entre slots et arrangement pourrait modifier leur somme".into()));
            }
            let destination = next.copy_track_without_clips(source, " sample")?;
            match context {
                ClipContext::Arrangement { .. } => next.placements.iter_mut().find(|p| p.clip == clip).unwrap().track = destination,
                ClipContext::Launcher { slot, .. } => next.transfer_launcher_slot(slot, destination)?,
            }
            Ok(destination)
        })
    }

    /// Import an immutable source into an existing audio track. A matching hash
    /// reuses media only when all canonical metadata agree.
    pub fn import_audio_to_track(
        &mut self,
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
    ) -> Result<ClipId, DomainError> {
        validate_position(start)?;
        asset.validate()?;
        self.edit_tracks(|next| {
            if next.track(track).map(|t| t.kind) != Some(TrackKind::Audio) {
                return Err(DomainError(
                    "Import audio : piste Audio existante requise".into(),
                ));
            }
            if next.clips.len() >= MAX_CLIPS {
                return Err(DomainError("Limite de clips atteinte".into()));
            }
            let duration = BeatTime::from_frames(
                asset.frames.0 as i64,
                asset.sample_rate,
                next.tempo_milli_bpm,
            );
            if duration.ticks() <= 0 {
                return Err(DomainError("Média trop court".into()));
            }
            if next
                .assets
                .iter()
                .any(|a| a.hash == asset.hash && !Self::same_media_metadata(a, &asset))
            {
                return Err(DomainError(
                    "Même empreinte média, métadonnées contradictoires".into(),
                ));
            }
            let known = next.assets.iter().find(|a| a.hash == asset.hash);
            let asset_id = if let Some(known) = known {
                known.id
            } else {
                if next.assets.len() >= MAX_CLIPS {
                    return Err(DomainError("Limite de médias atteinte".into()));
                }
                next.reserve_ids(2)?;
                let id = AssetId::new(next.next());
                next.assets.push(asset.with_id(id));
                id
            };
            next.reserve_ids(1)?;
            let id = ClipId::new(next.next());
            let source_length = next.asset(asset_id).unwrap().frames;
            next.clips.push(ClipInstance::new(
                id,
                None,
                ClipContent::Audio {
                    asset: asset_id,
                    source_offset: SourceFrame(0),
                    source_length,
                },
                duration,
            ));
            next.placements.push(ArrangementPlacement {
                clip: id,
                track,
                start,
            });
            Ok(id)
        })
    }

    pub fn add_effect(
        &mut self,
        track: TrackId,
        program: EffectProgram,
    ) -> Result<DeviceId, DomainError> {
        self.append_effect_chain(track, &[(program, false)])
    }

    /// Append independent inserts in playback order, returning the first new ID.
    /// One candidate covers every program and bypass flag, even in a dense project.
    pub fn append_effect_chain(
        &mut self,
        track: TrackId,
        effects: &[(EffectProgram, bool)],
    ) -> Result<DeviceId, DomainError> {
        if effects.is_empty() {
            return Err(DomainError("Choisissez au moins un effet".into()));
        }
        let index = self
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or_else(|| DomainError("Piste absente".into()))?;
        let start = self.tracks[index].effects.len();
        if effects.len() > MAX_TRACK_EFFECTS.saturating_sub(start) {
            return Err(DomainError(
                "Chaîne limitée à quatre effets par piste".into(),
            ));
        }
        for &(program, _) in effects {
            program.validate().map_err(|e| DomainError(e.into()))?;
        }
        self.edit_tracks(|next| {
            next.reserve_ids(effects.len())?;
            for &(program, bypassed) in effects {
                let id = DeviceId::new(next.next());
                next.devices.push(DeviceInstance {
                    id,
                    kind: DeviceKind::Effect { program, bypassed },
                });
                next.tracks[index].effects.push(id);
            }
            Ok(next.tracks[index].effects[start])
        })
    }

    /// Only the bypass flags change. Device IDs, automation and external
    /// detectors remain attached to their current insert.
    pub fn set_effect_chain_bypass(
        &mut self,
        track: TrackId,
        bypassed: bool,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let target = next
                .tracks
                .iter()
                .find(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            if target.effects.is_empty() {
                return Err(DomainError("Aucun effet sur cette piste".into()));
            }
            let mut changed = false;
            for device in &mut next.devices {
                if target.effects.contains(&device.id)
                    && let DeviceKind::Effect {
                        bypassed: state, ..
                    } = &mut device.kind
                    && *state != bypassed
                {
                    *state = bypassed;
                    changed = true;
                }
            }
            if !changed {
                return Err(DomainError("Les effets sont déjà dans cet état".into()));
            }
            Ok(())
        })
    }

    /// Move the last insert to a wet-only return, retaining its device ID.
    /// The post-fader return follows the source output and group hierarchy.
    pub fn move_reverb_to_return(
        &mut self,
        track: TrackId,
        device: DeviceId,
    ) -> Result<TrackId, DomainError> {
        use crate::{ConnectionId, PortId, RoutingConnection, SendTap};

        self.edit_tracks(|next| {
            let source = next
                .tracks
                .iter()
                .position(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            if !matches!(
                next.tracks[source].kind,
                TrackKind::Audio | TrackKind::Instrument
            ) {
                return Err(DomainError(
                    "Sélectionnez une piste audio ou instrument.".into(),
                ));
            }
            if next.frozen_track(track).is_some() {
                return Err(DomainError(
                    "Dégelez la piste avant de créer le retour.".into(),
                ));
            }
            if !next.tracks[source].effects.contains(&device) {
                return Err(DomainError(
                    "Cet effet n’appartient pas à cette piste.".into(),
                ));
            }
            if next.tracks[source].effects.last() != Some(&device) {
                return Err(DomainError(
                    "Placez la réverbération en dernier sur cette piste.".into(),
                ));
            }
            if next.automation.iter().any(|lane| {
                matches!(
                    lane.address(),
                    ParameterAddress::EffectControl { device: id, .. } if id == device
                )
            }) {
                return Err(DomainError(
                    "Le mix de cette réverbération est automatisé.".into(),
                ));
            }
            // Both taps follow all inserts. Moving the reverb would change what
            // any other send or external compressor receives from this track.
            let output = PortId::TrackOutput(track);
            if next.routing.sidechains.iter().any(|c| c.source == output) {
                return Err(DomainError(
                    "Cette piste alimente le sidechain d’un compresseur.".into(),
                ));
            }
            if next
                .routing
                .connections
                .iter()
                .any(|c| c.source == output && matches!(c.id, ConnectionId::Send(_)))
            {
                return Err(DomainError(
                    "Un autre départ de cette piste recevrait un son différent.".into(),
                ));
            }
            let destination = next
                .routing
                .connections
                .iter()
                .find(|c| c.id == ConnectionId::Main(track))
                .ok_or_else(|| DomainError("Sortie principale absente".into()))?
                .destination;
            if next.routing.connections.len() + next.routing.sidechains.len() + 2
                > routing_editing::MAX_CONNECTIONS
            {
                return Err(DomainError(
                    "Deux connexions libres sont nécessaires pour ce retour.".into(),
                ));
            }
            next.reserve_ids(2)?;
            let Some(DeviceKind::Effect {
                program:
                    EffectProgram::Reverb { mix, .. }
                    | EffectProgram::Space { mix, .. }
                    | EffectProgram::Reverb2(studio_realtime_contracts::ReverbSettings { mix, .. }),
                bypassed: false,
            }) = next
                .devices
                .iter_mut()
                .find(|d| d.id == device)
                .map(|d| &mut d.kind)
            else {
                return Err(DomainError("Sélectionnez une réverbération active.".into()));
            };
            *mix = 1.0;
            next.tracks[source].effects.pop();
            let bus =
                next.append_empty_track("Retour réverbération".into(), TrackKind::Bus, None)?;
            // Audio and instrument tracks are always leaves in the group tree.
            next.tracks[source + 1..].rotate_right(1);
            next.tracks[source + 1].effects.push(device);
            next.replace_track_parent(bus, next.track_group_parent(track));
            next.routing
                .connections
                .iter_mut()
                .find(|c| c.id == ConnectionId::Main(bus))
                .ok_or_else(|| DomainError("Sortie du retour absente".into()))?
                .destination = destination;
            let send = ConnectionId::Send(next.next());
            next.routing.connections.push(RoutingConnection {
                id: send,
                source: output,
                destination: PortId::BusInput(bus),
                gain: 1.0,
                tap: SendTap::PostFader,
            });
            Ok(bus)
        })
    }

    pub fn set_effect(
        &mut self,
        device: DeviceId,
        program: EffectProgram,
        bypassed: bool,
    ) -> Result<(), DomainError> {
        program.validate().map_err(|e| DomainError(e.into()))?;
        self.edit_tracks(|next| {
            if !next.tracks.iter().any(|t| t.effects.contains(&device)) {
                return Err(DomainError("Effet absent des chaînes de piste".into()));
            }
            let target = next
                .devices
                .iter_mut()
                .find(|d| d.id == device)
                .ok_or_else(|| DomainError("Effet absent".into()))?;
            if !matches!(target.kind, DeviceKind::Effect { .. }) {
                return Err(DomainError("Cette commande exige un effet".into()));
            }
            target.kind = DeviceKind::Effect { program, bypassed };
            if !matches!(program, EffectProgram::Compressor { .. }) {
                next.routing.sidechains.retain(|connection| {
                    connection.destination != crate::PortId::SidechainInput(device)
                });
            }
            Ok(())
        })
    }

    pub fn move_effect(
        &mut self,
        track: TrackId,
        device: DeviceId,
        before: Option<DeviceId>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let target = next
                .tracks
                .iter_mut()
                .find(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            let source = target
                .effects
                .iter()
                .position(|id| *id == device)
                .ok_or_else(|| DomainError("Effet absent de cette piste".into()))?;
            if let Some(before) = before {
                if !target.effects.contains(&before) {
                    return Err(DomainError(
                        "Effet de destination absent de cette piste".into(),
                    ));
                }
                if before == device {
                    return Ok(());
                }
            }
            target.effects.remove(source);
            let destination = before
                .and_then(|id| target.effects.iter().position(|effect| *effect == id))
                .unwrap_or(target.effects.len());
            target.effects.insert(destination, device);
            Ok(())
        })
    }

    pub fn remove_effect(&mut self, track: TrackId, device: DeviceId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let target = next
                .tracks
                .iter_mut()
                .find(|t| t.id == track)
                .ok_or_else(|| DomainError("Piste absente".into()))?;
            let index = target
                .effects
                .iter()
                .position(|id| *id == device)
                .ok_or_else(|| DomainError("Effet absent de cette piste".into()))?;
            target.effects.remove(index);
            next.automation.retain(|lane| !matches!(lane.address(), ParameterAddress::EffectControl{device:id,..} if id==device));
            next.devices.retain(|d| d.id != device);
            next.routing.sidechains.retain(|connection| {
                connection.destination != crate::PortId::SidechainInput(device)
            });
            Ok(())
        })
    }
}
