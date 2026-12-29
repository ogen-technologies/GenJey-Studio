//! Shared musical contents remain explicit through their canonical PatternId.
use super::*;

impl ProjectDocument {
    pub(super) fn pattern_instances(&self, pattern: PatternId) -> usize {
        self.clips
            .iter()
            .filter(|clip| matches!(clip.content, ClipContent::Notes { pattern: id, .. } if id == pattern))
            .count()
    }

    /// Include launcher instances: they also require prepared musical calendars.
    /// Unique pattern notes have a separate existing storage/identity budget.
    pub(super) fn scheduled_note_count(&self) -> usize {
        let sizes: std::collections::HashMap<_, _> = self
            .patterns
            .iter()
            .map(|pattern| (pattern.id, pattern.notes.len()))
            .collect();
        self.clips.iter().fold(0_usize, |total, clip| {
            let count = match clip.content {
                ClipContent::Notes { pattern, .. } => sizes.get(&pattern).copied().unwrap_or(0),
                _ => 0,
            };
            total.saturating_add(count)
        })
    }

    pub(super) fn admit_scheduled_notes(&self, extra: usize) -> Result<(), DomainError> {
        if self.scheduled_note_count().saturating_add(extra) > MAX_PROJECT_NOTES {
            return Err(DomainError(
                "Projet limité à 100000 notes calendrées, toutes instances arrangement/lanceur comprises"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Detach editable content only. Instance metadata, position and target
    /// device remain unchanged, including every off-grid/traversing note.
    pub(super) fn copy_note_content(&mut self, clip: &mut ClipInstance) -> Result<(), DomainError> {
        let ClipContent::Notes { pattern, offset } = clip.content else {
            return Err(DomainError(
                "Le détachement musical exige un pattern".into(),
            ));
        };
        let source = self
            .pattern(pattern)
            .ok_or_else(|| DomainError("Pattern absent".into()))?;
        if self.patterns.len() >= MAX_CLIPS
            || self.note_count().saturating_add(source.notes.len()) > MAX_PROJECT_NOTES
        {
            return Err(DomainError(
                "Limite de notes/patterns dépassée au détachement".into(),
            ));
        }
        self.reserve_ids(source.notes.len() + source.controllers.len() + 1)?;
        let mut copy = source.clone();
        copy.id = PatternId::new(self.next());
        for note in &mut copy.notes {
            note.id = NoteId::new(self.next());
        }
        for event in &mut copy.controllers {
            event.id = ControllerId::new(self.next());
        }
        clip.content = ClipContent::Notes {
            pattern: copy.id,
            offset,
        };
        self.patterns.push(copy);
        Ok(())
    }
}
