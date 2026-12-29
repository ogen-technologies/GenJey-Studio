//! Control-thread hierarchy, separate from the audio routing DAG.
use super::*;

pub const MAX_GROUP_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackGroupLink {
    track: TrackId,
    parent: TrackId,
}
impl TrackGroupLink {
    pub fn track(&self) -> TrackId {
        self.track
    }
    pub fn parent(&self) -> TrackId {
        self.parent
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum GroupRouting {
    Preserve,
    RouteMemberMains { group_output: Option<TrackId> },
}

impl ProjectDocument {
    pub fn track_groups(&self) -> &[TrackGroupLink] {
        &self.track_groups
    }
    pub fn track_group_parent(&self, track: TrackId) -> Option<TrackId> {
        self.track_groups
            .iter()
            .find(|l| l.track == track)
            .map(|l| l.parent)
    }
    /// Ordered ancestry from nearest group outwards, bounded even on unvalidated input.
    pub fn track_group_ancestors(&self, track: TrackId) -> Vec<TrackId> {
        let mut result = Vec::new();
        let mut cursor = track;
        for _ in 0..MAX_GROUP_DEPTH {
            let Some(parent) = self.track_group_parent(cursor) else {
                break;
            };
            if result.contains(&parent) {
                break;
            }
            result.push(parent);
            cursor = parent;
        }
        result
    }
    pub fn track_group_depth(&self, track: TrackId) -> usize {
        self.track_group_ancestors(track).len()
    }
    pub fn track_group_descendants(&self, group: TrackId) -> Vec<TrackId> {
        self.tracks
            .iter()
            .filter(|t| self.track_group_ancestors(t.id).contains(&group))
            .map(Track::id)
            .collect()
    }
    /// Own mute or any ancestor's mute. Does not modify persisted child controls.
    pub fn effective_track_mute(&self, track: TrackId) -> bool {
        self.track(track).is_some_and(Track::muted)
            || self
                .track_group_ancestors(track)
                .iter()
                .any(|id| self.track(*id).is_some_and(Track::muted))
    }
    pub(super) fn validate_track_groups(&self) -> Result<(), DomainError> {
        let mut children = std::collections::HashSet::new();
        for link in &self.track_groups {
            if link.track == link.parent
                || !children.insert(link.track)
                || self.track(link.track).is_none()
                || !self
                    .track(link.parent)
                    .is_some_and(|t| t.kind == TrackKind::Group)
            {
                return Err(DomainError(
                    "Lien de groupe absent, dupliqué ou incompatible".into(),
                ));
            }
            let mut cursor = link.track;
            let mut visited = std::collections::HashSet::new();
            let mut depth = 0;
            while let Some(parent) = self.track_group_parent(cursor) {
                if !visited.insert(cursor) {
                    return Err(DomainError("Cycle dans la hiérarchie des pistes".into()));
                }
                depth += 1;
                if depth > MAX_GROUP_DEPTH {
                    return Err(DomainError(
                        "Hiérarchie limitée à huit groupes imbriqués".into(),
                    ));
                }
                cursor = parent;
            }
        }
        // Preorder is canonical; each descendant must immediately follow its group.
        for (index, group) in self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == TrackKind::Group)
        {
            let descendants = self.track_group_descendants(group.id);
            if self.tracks[index + 1..]
                .iter()
                .take(descendants.len())
                .map(Track::id)
                .collect::<Vec<_>>()
                != descendants
            {
                return Err(DomainError(
                    "Les membres d’un groupe doivent suivre leur groupe dans l’ordre canonique"
                        .into(),
                ));
            }
        }
        Ok(())
    }
    /// The document is validated before any edit calls this control-thread helper.
    pub(super) fn track_subtree_range(
        &self,
        track: TrackId,
    ) -> Result<std::ops::Range<usize>, DomainError> {
        let start = self
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or_else(|| DomainError("Piste absente".into()))?;
        Ok(start..start + 1 + self.track_group_descendants(track).len())
    }

    pub(super) fn replace_track_parent(&mut self, track: TrackId, parent: Option<TrackId>) {
        self.track_groups.retain(|link| link.track != track);
        if let Some(parent) = parent {
            self.track_groups.push(TrackGroupLink { track, parent });
        }
    }

    /// Group sibling subtrees without changing their identities or sources.
    /// Routing, identifier allocation and hierarchy are validated together.
    pub fn create_track_group(
        &mut self,
        name: String,
        members: Vec<TrackId>,
        routing: GroupRouting,
    ) -> Result<TrackId, DomainError> {
        self.edit_tracks(|next| {
            if members.is_empty() {
                return Err(DomainError(
                    "Sélectionner au moins une piste pour le groupe".into(),
                ));
            }
            let mut selected = std::collections::HashSet::new();
            for member in &members {
                if next.track(*member).is_none() || !selected.insert(*member) {
                    return Err(DomainError(
                        "Membres absents ou dupliqués dans la sélection".into(),
                    ));
                }
            }
            let parent = next.track_group_parent(members[0]);
            if members
                .iter()
                .any(|id| next.track_group_parent(*id) != parent)
            {
                return Err(DomainError(
                    "Regrouper exige des pistes sœurs du même parent".into(),
                ));
            }
            let ordered: Vec<_> = next
                .tracks
                .iter()
                .filter(|t| selected.contains(&t.id))
                .map(Track::id)
                .collect();
            let first = next.track_subtree_range(ordered[0])?.start;
            let mut subtree_ids = std::collections::HashSet::new();
            for member in &ordered {
                subtree_ids.insert(*member);
                subtree_ids.extend(next.track_group_descendants(*member));
            }
            let destination = match routing {
                GroupRouting::Preserve => crate::PortId::MasterInput,
                GroupRouting::RouteMemberMains { group_output } => {
                    next.routing_destination(group_output)?
                }
            };
            let group = next.append_empty_track(name, TrackKind::Group, None)?;
            // The freshly appended Group has no descendants yet. Consolidate the
            // selected, possibly non-adjacent sibling subtrees in original order.
            let group_track = next
                .tracks
                .pop()
                .ok_or_else(|| DomainError("Groupe absent".into()))?;
            let members: Vec<_> = next
                .tracks
                .iter()
                .filter(|t| subtree_ids.contains(&t.id))
                .cloned()
                .collect();
            let mut tracks = Vec::with_capacity(next.tracks.len() + 1);
            for (index, track) in next.tracks.drain(..).enumerate() {
                if index == first {
                    tracks.push(group_track.clone());
                    tracks.extend(members.iter().cloned());
                }
                if !subtree_ids.contains(&track.id) {
                    tracks.push(track);
                }
            }
            next.tracks = tracks;
            next.replace_track_parent(group, parent);
            for member in &ordered {
                next.replace_track_parent(*member, Some(group));
            }
            if matches!(routing, GroupRouting::RouteMemberMains { .. }) {
                for connection in &mut next.routing.connections {
                    match connection.id {
                        crate::ConnectionId::Main(id) if selected.contains(&id) => {
                            connection.destination = crate::PortId::BusInput(group);
                        }
                        crate::ConnectionId::Main(id) if id == group => {
                            connection.destination = destination;
                        }
                        _ => {}
                    }
                }
            }
            Ok(group)
        })
    }

    /// Move an intact subtree; hierarchy never implicitly changes its output.
    pub fn set_track_group_parent(
        &mut self,
        track: TrackId,
        parent: Option<TrackId>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let range = next.track_subtree_range(track)?;
            if let Some(parent) = parent {
                if !next
                    .track(parent)
                    .is_some_and(|t| t.kind == TrackKind::Group)
                {
                    return Err(DomainError("Le parent doit être un groupe existant".into()));
                }
                if parent == track || next.track_group_ancestors(parent).contains(&track) {
                    return Err(DomainError(
                        "Un groupe ne peut appartenir à lui-même ni à son descendant".into(),
                    ));
                }
            }
            if next.track_group_parent(track) == parent {
                return Ok(());
            }
            let moved: Vec<_> = next.tracks.drain(range).collect();
            next.replace_track_parent(track, parent);
            let destination = match parent {
                Some(parent) => next.track_subtree_range(parent)?.end,
                None => next.tracks.len(),
            };
            next.tracks.splice(destination..destination, moved);
            Ok(())
        })
    }

    /// Keep the same audible bus and promote its direct children. Refuse active
    /// family controls because promoting them would otherwise change their sound.
    pub fn dissolve_track_group(&mut self, group: TrackId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let parent = next.track_group_parent(group);
            let track = next
                .tracks
                .iter_mut()
                .find(|t| t.id == group)
                .ok_or_else(|| DomainError("Groupe absent".into()))?;
            if track.kind != TrackKind::Group {
                return Err(DomainError("Dissoudre exige un groupe".into()));
            }
            if track.muted || track.solo {
                return Err(DomainError(
                    "Désactiver le mute et le solo propres du groupe avant dissolution".into(),
                ));
            }
            track.kind = TrackKind::Bus;
            next.track_groups.retain_mut(|link| {
                if link.parent == group {
                    if let Some(parent) = parent {
                        link.parent = parent;
                    } else {
                        return false;
                    }
                }
                true
            });
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
