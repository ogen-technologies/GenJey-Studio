//! Durable clip contexts. Playback authority lives in the engine, never here.
#[cfg(test)]
mod tests;
use super::*;
use studio_realtime_contracts::LaunchQuantization;

pub const MAX_SCENES: usize = 64;
pub const MAX_LAUNCHER_SLOTS: usize = MAX_SCENES * MAX_TRACKS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    id: SceneId,
    name: String,
    quantization: LaunchQuantization,
}
impl Scene {
    pub fn id(&self) -> SceneId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn quantization(&self) -> LaunchQuantization {
        self.quantization
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum LauncherSlotContent {
    Clip { clip: ClipId },
    Stop,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LauncherSlot {
    id: SlotId,
    track: TrackId,
    scene: SceneId,
    content: LauncherSlotContent,
}
impl LauncherSlot {
    pub fn id(&self) -> SlotId {
        self.id
    }
    pub fn track(&self) -> TrackId {
        self.track
    }
    pub fn scene(&self) -> SceneId {
        self.scene
    }
    pub fn content(&self) -> LauncherSlotContent {
        self.content
    }
    pub fn clip(&self) -> Option<ClipId> {
        match self.content {
            LauncherSlotContent::Clip { clip } => Some(clip),
            LauncherSlotContent::Stop => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipContext {
    Arrangement {
        track: TrackId,
        start: BeatTime,
    },
    Launcher {
        track: TrackId,
        scene: SceneId,
        slot: SlotId,
    },
}
impl ClipContext {
    pub fn track(self) -> TrackId {
        match self {
            Self::Arrangement { track, .. } | Self::Launcher { track, .. } => track,
        }
    }
}

impl ProjectDocument {
    pub fn scenes(&self) -> &[Scene] {
        &self.scenes
    }
    pub fn launcher_slots(&self) -> &[LauncherSlot] {
        &self.launcher_slots
    }
    pub fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }
    pub fn launcher_slot(&self, id: SlotId) -> Option<&LauncherSlot> {
        self.launcher_slots.iter().find(|s| s.id == id)
    }
    /// None is an empty slot and means no change, independently of a Stop slot.
    pub fn slot_at(&self, track: TrackId, scene: SceneId) -> Option<&LauncherSlot> {
        self.launcher_slots
            .iter()
            .find(|s| s.track == track && s.scene == scene)
    }
    pub fn clip_context(&self, clip: ClipId) -> Option<ClipContext> {
        if let Some(p) = self.placements.iter().find(|p| p.clip == clip) {
            return Some(ClipContext::Arrangement {
                track: p.track,
                start: p.start,
            });
        }
        self.launcher_slots
            .iter()
            .find(|s| s.clip() == Some(clip))
            .map(|s| ClipContext::Launcher {
                track: s.track,
                scene: s.scene,
                slot: s.id,
            })
    }

    /// Append a durable scene. Playback requests remain independent of edits.
    pub fn create_scene(
        &mut self,
        name: String,
        quantization: LaunchQuantization,
    ) -> Result<SceneId, DomainError> {
        self.edit_tracks(|next| {
            if next.scenes.len() >= MAX_SCENES {
                return Err(DomainError("Limite de 64 scènes atteinte".into()));
            }
            next.reserve_ids(1)?;
            let id = SceneId::new(next.next());
            next.scenes.push(Scene {
                id,
                name,
                quantization,
            });
            Ok(id)
        })
    }

    pub fn set_scene_identity(
        &mut self,
        scene: SceneId,
        name: String,
        quantization: LaunchQuantization,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let target = next
                .scenes
                .iter_mut()
                .find(|s| s.id == scene)
                .ok_or_else(|| DomainError("Scène absente".into()))?;
            target.name = name;
            target.quantization = quantization;
            Ok(())
        })
    }

    /// Remove only owned editable instances; immutable media are retained.
    pub fn remove_scene(&mut self, scene: SceneId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next
                .scenes
                .iter()
                .position(|s| s.id == scene)
                .ok_or_else(|| DomainError("Scène absente".into()))?;
            let slots: Vec<_> = next
                .launcher_slots
                .iter()
                .filter(|s| s.scene == scene)
                .map(|s| s.id)
                .collect();
            for slot in slots {
                next.clear_launcher_slot_inner(slot)?;
            }
            next.scenes.remove(index);
            Ok(())
        })
    }

    fn admit_launcher_cell(&self, track: TrackId, scene: SceneId) -> Result<(), DomainError> {
        if !matches!(
            self.track(track).map(Track::kind),
            Some(TrackKind::Audio | TrackKind::Instrument)
        ) {
            return Err(DomainError(
                "Le lanceur exige une piste Audio ou Instrument".into(),
            ));
        }
        if self.scene(scene).is_none() {
            return Err(DomainError("Scène absente".into()));
        }
        if self.slot_at(track, scene).is_some() {
            return Err(DomainError(
                "Cellule occupée ; effacer son slot avant de le remplacer".into(),
            ));
        }
        if self.launcher_slots.len() >= MAX_LAUNCHER_SLOTS {
            return Err(DomainError("Limite de slots atteinte".into()));
        }
        Ok(())
    }

    pub fn move_clip_to_launcher(
        &mut self,
        clip: ClipId,
        scene: SceneId,
    ) -> Result<SlotId, DomainError> {
        self.edit_tracks(|next| {
            let context = next
                .clip_context(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            let ClipContext::Arrangement { track, .. } = context else {
                return Err(DomainError(
                    "Clip déjà dans le lanceur ; choisir une commande de slot".into(),
                ));
            };
            next.admit_launcher_cell(track, scene)?;
            next.reserve_ids(1)?;
            let id = SlotId::new(next.next());
            next.placements.retain(|p| p.clip != clip);
            next.launcher_slots.push(LauncherSlot {
                id,
                track,
                scene,
                content: LauncherSlotContent::Clip { clip },
            });
            Ok(id)
        })
    }

    pub fn move_launcher_clip_to_arrangement(
        &mut self,
        slot: SlotId,
        start: BeatTime,
    ) -> Result<(), DomainError> {
        track_editing::validate_position(start)?;
        self.edit_tracks(|next| {
            let source = next
                .launcher_slot(slot)
                .cloned()
                .ok_or_else(|| DomainError("Slot absent".into()))?;
            let clip = source.clip().ok_or_else(|| {
                DomainError("Un slot Stop ne contient aucun clip à arranger".into())
            })?;
            if start
                .ticks()
                .checked_add(next.clip(clip).unwrap().length.ticks())
                .is_none_or(|end| end > i64::from(next.tempo_milli_bpm) * 57_600)
            {
                return Err(DomainError("Placement dépassant une heure".into()));
            }
            next.launcher_slots.retain(|s| s.id != slot);
            next.placements.push(ArrangementPlacement {
                clip,
                track: source.track,
                start,
            });
            Ok(())
        })
    }

    /// Ordinary copies allocate independent NotePattern/TakeSet identities.
    pub fn duplicate_clip_to_launcher(
        &mut self,
        clip: ClipId,
        track: TrackId,
        scene: SceneId,
    ) -> Result<SlotId, DomainError> {
        self.edit_tracks(|next| {
            next.admit_launcher_cell(track, scene)?;
            let copied = next.duplicate_clip_inner(clip, BeatTime::ZERO)?;
            next.reserve_ids(1)?;
            let id = SlotId::new(next.next());
            next.placements.retain(|p| p.clip != copied);
            next.launcher_slots.push(LauncherSlot {
                id,
                track,
                scene,
                content: LauncherSlotContent::Clip { clip: copied },
            });
            Ok(id)
        })
    }

    /// An explicit Stop is distinct from an absent slot (no change).
    pub fn set_stop_slot(&mut self, track: TrackId, scene: SceneId) -> Result<SlotId, DomainError> {
        self.edit_tracks(|next| {
            next.admit_launcher_cell(track, scene)?;
            next.reserve_ids(1)?;
            let id = SlotId::new(next.next());
            next.launcher_slots.push(LauncherSlot {
                id,
                track,
                scene,
                content: LauncherSlotContent::Stop,
            });
            Ok(id)
        })
    }

    pub fn clear_launcher_slot(&mut self, slot: SlotId) -> Result<(), DomainError> {
        self.edit_tracks(|next| next.clear_launcher_slot_inner(slot))
    }

    pub(super) fn transfer_launcher_slot(
        &mut self,
        slot: SlotId,
        track: TrackId,
    ) -> Result<(), DomainError> {
        let target = self
            .launcher_slots
            .iter_mut()
            .find(|s| s.id == slot)
            .ok_or_else(|| DomainError("Slot absent".into()))?;
        target.track = track;
        Ok(())
    }

    fn clear_launcher_slot_inner(&mut self, slot: SlotId) -> Result<(), DomainError> {
        let index = self
            .launcher_slots
            .iter()
            .position(|s| s.id == slot)
            .ok_or_else(|| DomainError("Slot absent".into()))?;
        if let Some(clip) = self.launcher_slots.remove(index).clip() {
            self.clips.retain(|c| c.id != clip);
            self.keep_referenced_take_sets();
            self.patterns.retain(|p| {
                self.clips.iter().any(
                    |c| matches!(c.content, ClipContent::Notes { pattern, .. } if pattern == p.id),
                )
            });
        }
        Ok(())
    }
    pub(super) fn validate_launcher(
        &self,
        owned: &mut std::collections::HashSet<ClipId>,
    ) -> Result<(), DomainError> {
        for scene in &self.scenes {
            if scene.name.trim().is_empty() || scene.name.len() > 512 {
                return Err(DomainError("Nom de scène attendu : 1 à 512 octets".into()));
            }
        }
        let mut cells = std::collections::HashSet::new();
        for slot in &self.launcher_slots {
            let track = self
                .track(slot.track)
                .ok_or_else(|| DomainError("Piste du slot absente".into()))?;
            if self.scene(slot.scene).is_none()
                || !cells.insert((slot.track, slot.scene))
                || !matches!(track.kind, TrackKind::Audio | TrackKind::Instrument)
            {
                return Err(DomainError(
                    "Slot/scène/piste incompatibles ou cellule dupliquée".into(),
                ));
            }
            if let Some(id) = slot.clip() {
                let clip = self
                    .clip(id)
                    .ok_or_else(|| DomainError("Instance du slot absente".into()))?;
                if !owned.insert(id)
                    || !matches!(
                        (&clip.content, track.kind),
                        (
                            ClipContent::Audio { .. } | ClipContent::CompAudio { .. },
                            TrackKind::Audio
                        ) | (ClipContent::Notes { .. }, TrackKind::Instrument)
                    )
                {
                    return Err(DomainError(
                        "Instance partagée entre contextes ou type de clip incompatible".into(),
                    ));
                }
            }
        }
        Ok(())
    }
}
