//! Control-thread, instance-local metadata and non-destructive removal.
use super::*;

pub(super) fn validate_clip_name(name: &str) -> Result<(), DomainError> {
    if name.trim().is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
        return Err(DomainError(
            "Nom de clip attendu : 1 à 512 octets, sans caractère de contrôle".into(),
        ));
    }
    Ok(())
}
impl ProjectDocument {
    pub fn set_clip_name(&mut self, clip: ClipId, name: Option<String>) -> Result<(), DomainError> {
        if let Some(name) = &name {
            validate_clip_name(name)?;
        }
        self.clips
            .iter_mut()
            .find(|c| c.id == clip)
            .ok_or_else(|| DomainError("Clip absent".into()))?
            .name = name;
        Ok(())
    }
    /// Removes one context and its instance; assets, track, devices and routing survive.
    /// Undo restores the original identities. No media is ever deleted here.
    pub fn remove_clip(&mut self, clip: ClipId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let context = next
                .clip_context(clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            if let ClipContext::Launcher { slot, .. } = context {
                next.clear_launcher_slot(slot)?;
            } else {
                next.remove_arrangement_clips(&std::collections::HashSet::from([clip]));
            }
            Ok(())
        })
    }

    pub(super) fn remove_arrangement_clips(&mut self, ids: &std::collections::HashSet<ClipId>) {
        self.placements.retain(|p| !ids.contains(&p.clip));
        self.clips.retain(|c| !ids.contains(&c.id));
        self.keep_referenced_take_sets();
        let used: std::collections::HashSet<_> = self
            .clips
            .iter()
            .filter_map(|c| match c.content {
                ClipContent::Notes { pattern, .. } => Some(pattern),
                _ => None,
            })
            .collect();
        self.patterns.retain(|p| used.contains(&p.id));
    }
}
