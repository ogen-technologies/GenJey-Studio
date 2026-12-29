//! Timeline annotations belong to the project, independent of clip lifetimes.
use super::*;

pub const MAX_MARKERS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    id: MarkerId,
    name: String,
    pub(super) position: BeatTime,
}

impl Marker {
    pub fn id(&self) -> MarkerId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn position(&self) -> BeatTime {
        self.position
    }
}

impl ProjectDocument {
    pub fn markers(&self) -> &[Marker] {
        &self.markers
    }

    pub fn marker(&self, id: MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    fn marker_index(&self, id: MarkerId) -> Result<usize, DomainError> {
        self.markers
            .iter()
            .position(|m| m.id == id)
            .ok_or_else(|| DomainError("Repère absent".into()))
    }

    pub(super) fn sort_markers(&mut self) {
        self.markers
            .sort_unstable_by_key(|m| (m.position, m.id.get()));
    }

    pub fn add_marker(
        &mut self,
        name: String,
        position: BeatTime,
    ) -> Result<MarkerId, DomainError> {
        self.edit_tracks(|next| {
            next.reserve_ids(1)?;
            let id = MarkerId::new(next.next());
            next.markers.push(Marker { id, name, position });
            next.sort_markers();
            Ok(id)
        })
    }

    pub fn rename_marker(&mut self, id: MarkerId, name: String) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next.marker_index(id)?;
            next.markers[index].name = name;
            Ok(())
        })
    }

    pub fn move_marker(&mut self, id: MarkerId, position: BeatTime) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next.marker_index(id)?;
            next.markers[index].position = position;
            next.sort_markers();
            Ok(())
        })
    }

    pub fn remove_marker(&mut self, id: MarkerId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let index = next.marker_index(id)?;
            next.markers.remove(index);
            Ok(())
        })
    }

    pub(super) fn validate_markers(&self) -> Result<(), DomainError> {
        if self.markers.len() > MAX_MARKERS {
            return Err(DomainError("Limite de 256 repères atteinte".into()));
        }
        for marker in &self.markers {
            if marker.name.trim().is_empty()
                || marker.name.len() > 512
                || marker.name.chars().any(char::is_control)
            {
                return Err(DomainError(
                    "Nom de repère attendu entre 1 et 512 octets sans caractère de contrôle".into(),
                ));
            }
            if !(0..=i64::from(self.tempo_milli_bpm) * 57_600).contains(&marker.position.ticks()) {
                return Err(DomainError(
                    "Repère hors de la première heure du projet".into(),
                ));
            }
        }
        Ok(())
    }
}
