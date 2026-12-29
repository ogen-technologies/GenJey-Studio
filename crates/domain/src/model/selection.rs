//! An arrangement edit changes all placements or none. One domain candidate
//! and one validation for the entire selection, including destructive edits.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum SelectionEdit {
    MoveBy(BeatTime),
    CopyBy(BeatTime),
    DuplicateAfter,
    SplitAt(BeatTime),
    Remove,
}

impl ProjectDocument {
    /// Frozen metadata only. Media bytes stay in the current project. Allocate all
    /// new identities from the receiving document, including nested notes and takes.
    pub fn paste_selection(
        &mut self,
        frozen: &Self,
        ids: &[ClipId],
        at: BeatTime,
    ) -> Result<(), DomainError> {
        if self.id != frozen.id || self.tempo_milli_bpm != frozen.tempo_milli_bpm {
            return Err(DomainError(
                "Projet ou tempo différent, copiez à nouveau les clips".into(),
            ));
        }
        let unique: HashSet<_> = ids.iter().copied().collect();
        if ids.is_empty() || ids.len() > MAX_CLIPS || unique.len() != ids.len() || at.ticks() < 0 {
            return Err(DomainError("Sélection à coller invalide".into()));
        }
        frozen.validate()?;
        let source = ids
            .iter()
            .map(|&id| {
                frozen
                    .placement(id)
                    .ok_or_else(|| DomainError("Clip absent de l’arrangement copié".into()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let first = source.iter().map(|p| p.start.ticks()).min().unwrap();
        self.edit_tracks(|next| {
            for placement in source {
                let copy = frozen
                    .clip(placement.clip)
                    .ok_or_else(|| DomainError("Clip copié absent".into()))?;
                if next.track(placement.track).is_none() {
                    return Err(DomainError("La piste d’origine a été supprimée".into()));
                }
                let start = at
                    .ticks()
                    .checked_add(placement.start.ticks() - first)
                    .ok_or_else(|| DomainError("Position de collage hors limites".into()))?;
                next.place_copy(
                    copy.clone(),
                    placement.track,
                    BeatTime::from_ticks(start),
                    Some(frozen),
                )?;
            }
            Ok(())
        })
    }

    pub fn edit_selection(
        &mut self,
        ids: &[ClipId],
        edit: SelectionEdit,
    ) -> Result<(), DomainError> {
        if ids.is_empty() || ids.len() > MAX_CLIPS {
            return Err(DomainError("Sélection vide ou trop grande".into()));
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        if selected.len() != ids.len() {
            return Err(DomainError("Clip en double dans la sélection".into()));
        }
        let mut starts = Vec::with_capacity(ids.len());
        let mut first = i64::MAX;
        let mut end = 0;
        for &id in ids {
            let start = self
                .placement(id)
                .ok_or_else(|| DomainError("Clip absent de l’arrangement".into()))?
                .start
                .ticks();
            let clip = self
                .clip(id)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            starts.push(start);
            first = first.min(start);
            let finish = start
                .checked_add(clip.length.ticks())
                .ok_or_else(|| DomainError("Durée hors limites".into()))?;
            end = end.max(finish);
        }
        self.edit_tracks(|next| {
            match edit {
                SelectionEdit::Remove => next.remove_arrangement_clips(&selected),
                SelectionEdit::SplitAt(beat) => {
                    let mut cuts = 0;
                    for (&id, start) in ids.iter().zip(starts) {
                        let clip = next.clip(id).unwrap();
                        if clip.source_length().is_some()
                            && start < beat.ticks()
                            && beat.ticks() < start + clip.length.ticks()
                        {
                            next.split_clip_inner(id, BeatTime::from_ticks(beat.ticks() - start))?;
                            cuts += 1;
                        }
                    }
                    if cuts == 0 {
                        return Err(DomainError(
                            "Placez la tête de lecture dans un clip audio sélectionné".into(),
                        ));
                    }
                }
                _ => {
                    let delta = match edit {
                        SelectionEdit::DuplicateAfter => end - first,
                        SelectionEdit::MoveBy(by) | SelectionEdit::CopyBy(by) => by.ticks(),
                        _ => unreachable!(),
                    };
                    if delta == 0 {
                        return Err(DomainError("Déplacement nul".into()));
                    }
                    for (&id, start) in ids.iter().zip(starts) {
                        let at = BeatTime::from_ticks(
                            start
                                .checked_add(delta)
                                .ok_or_else(|| DomainError("Position hors limites".into()))?,
                        );
                        if matches!(edit, SelectionEdit::MoveBy(_)) {
                            next.move_clip(id, at)?;
                        } else {
                            next.duplicate_clip_inner(id, at)?;
                        }
                    }
                }
            }
            Ok(())
        })
    }
}
