//! Compound edits operate only on the controller's candidate snapshot. A
//! failure at the second boundary never publishes the first cut.
use super::*;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RangeEdit {
    Keep,
    Remove,
    Split,
}

/// Sequence two existing placements on their respective tracks. Only the
/// controller's candidate moves, so an invalid fade cannot leave a partial edit.
pub(super) fn sequence(
    next: &mut ProjectDocument,
    first: ClipId,
    second: ClipId,
    overlap: BeatTime,
) -> Result<(), DomainError> {
    if first == second || overlap < BeatTime::ZERO {
        return Err(DomainError(
            "Choisissez deux clips distincts et une durée positive ou nulle".into(),
        ));
    }
    let bounds = |id| {
        let clip = next
            .clip(id)
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        let placement = next
            .placement(id)
            .ok_or_else(|| DomainError("Choisissez deux clips de l’arrangement".into()))?;
        if clip.source_length().is_none() || overlap >= clip.length() {
            return Err(DomainError(
                "La transition doit être plus courte que chacun des deux clips audio".into(),
            ));
        }
        Ok(placement.start().ticks() + clip.length().ticks())
    };
    let end = bounds(first)?;
    bounds(second)?;
    next.move_clip(second, BeatTime::from_ticks(end - overlap.ticks()))?;
    if overlap > BeatTime::ZERO {
        next.crossfade_clips(first, second)?;
    }
    Ok(())
}

pub(super) fn edit_range(
    next: &mut ProjectDocument,
    clip: ClipId,
    from: BeatTime,
    to: BeatTime,
    edit: RangeEdit,
) -> Result<(), DomainError> {
    let source = next
        .clip(clip)
        .ok_or_else(|| DomainError("Clip absent".into()))?;
    if next.placement(clip).is_none() || source.source_length().is_none() {
        return Err(DomainError(
            "Sélectionnez un clip audio de l’arrangement".into(),
        ));
    }
    if source.reverse() && source.take_set().is_some() {
        return Err(DomainError(
            "Découpe indisponible sur une prise composite inversée".into(),
        ));
    }
    let duration = source.length();
    if from < BeatTime::ZERO || to > duration || from >= to {
        return Err(DomainError(
            "Sélectionnez une plage à l’intérieur du clip".into(),
        ));
    }
    let at_start = from == BeatTime::ZERO;
    let at_end = to == duration;
    if at_start && at_end {
        return if edit == RangeEdit::Remove {
            next.remove_clip(clip)
        } else {
            Err(DomainError("La sélection couvre déjà tout le clip".into()))
        };
    }
    let fade_end = duration.ticks() - source.fade_out().ticks();
    for at in [from, to] {
        if at != BeatTime::ZERO
            && at != duration
            && (at < source.fade_in() || at.ticks() > fade_end)
        {
            return Err(DomainError(
                "Déplacez la coupe hors du fondu ou réduisez ce fondu".into(),
            ));
        }
    }
    match edit {
        RangeEdit::Keep => next.trim_clip(
            clip,
            from,
            BeatTime::from_ticks(duration.ticks() - to.ticks()),
        )?,
        RangeEdit::Remove if at_start => next.trim_clip(clip, to, BeatTime::ZERO)?,
        RangeEdit::Remove if at_end => next.trim_clip(
            clip,
            BeatTime::ZERO,
            BeatTime::from_ticks(duration.ticks() - from.ticks()),
        )?,
        _ => {
            // Cut right first. Both user coordinates stay relative to the
            // original start, with no accumulation of sample rounding errors.
            if !at_end {
                next.split_clip(clip, to)?;
            }
            if !at_start {
                let middle = next.split_clip(clip, from)?;
                if edit == RangeEdit::Remove {
                    next.remove_clip(middle)?;
                }
            }
        }
    }
    Ok(())
}
