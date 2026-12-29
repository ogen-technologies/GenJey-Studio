//! Canonical stereo DAG edits and solo gates. Control-thread work only.
use super::*;
use crate::{ConnectionId, PortId, RoutingConnection, SendTap};
use std::collections::HashSet;

pub(super) const MAX_CONNECTIONS: usize = 256;

fn connection_order(id: ConnectionId) -> (u8, u64) {
    match id {
        ConnectionId::Main(track) => (0, track.get()),
        ConnectionId::Send(id) => (1, id),
    }
}

pub(super) fn validate_connection_gain(gain: f32) -> Result<(), DomainError> {
    if gain.is_finite() && (0.0..=2.0).contains(&gain) {
        Ok(())
    } else {
        Err(DomainError("Gain de connexion attendu entre 0 et 2".into()))
    }
}

/// Diagnostic identities of the single dependency DAG. Solo gates operate only
/// on the Audio variant, while both variants constrain preparation order.
#[derive(Clone, Copy)]
enum DependencyId {
    Audio(ConnectionId),
    Sidechain(SidechainId),
}

/// Depth is at most MAX_TRACKS. Edges remain in identity order so the cycle
/// explanation is deterministic and names only the actual closed path.
fn visit(
    node: usize,
    graph: &[Vec<(usize, DependencyId)>],
    states: &mut [u8],
    nodes: &mut Vec<usize>,
    edges: &mut Vec<DependencyId>,
) -> Result<(), DomainError> {
    states[node] = 1;
    nodes.push(node);
    for &(next, edge) in &graph[node] {
        if states[next] == 1 {
            let first = nodes.iter().position(|id| *id == next).unwrap();
            let labels: Vec<_> = edges[first..]
                .iter()
                .copied()
                .chain(std::iter::once(edge))
                .map(|id| match id {
                    DependencyId::Audio(ConnectionId::Main(track)) => {
                        format!("main:{}", track.get())
                    }
                    DependencyId::Audio(ConnectionId::Send(send)) => format!("send:{send}"),
                    DependencyId::Sidechain(id) => format!("sidechain:{}", id.get()),
                })
                .collect();
            return Err(DomainError(format!(
                "Cycle audio/sidechain refusé : {}",
                labels.join(" -> ")
            )));
        }
        if states[next] == 0 {
            edges.push(edge);
            visit(next, graph, states, nodes, edges)?;
            edges.pop();
        }
    }
    nodes.pop();
    states[node] = 2;
    Ok(())
}

impl ProjectDocument {
    /// A bus accepts stereo audio and inserts, never clips or an instrument.
    pub fn create_bus_track(&mut self, name: String) -> Result<TrackId, DomainError> {
        self.edit_tracks(|next| next.append_empty_track(name, TrackKind::Bus, None))
    }

    /// Connect a selection to one insert bus (optionally created in the same edit).
    /// Only replace main destinations. Sends, sidechains, ordering and group
    /// membership are independent and the final DAG is validated as a whole.
    pub fn route_track_mains(
        &mut self,
        members: Vec<TrackId>,
        destination: Option<TrackId>,
        new_bus: Option<String>,
        replace_inputs: bool,
    ) -> Result<Option<TrackId>, DomainError> {
        self.edit_tracks(|next| {
            let mut ids = HashSet::new();
            if replace_inputs && (destination.is_none() || new_bus.is_some()) {
                return Err(DomainError(
                    "Bus existant requis pour modifier ses entrées".into(),
                ));
            }
            if (members.is_empty() && !replace_inputs)
                || members.len() > next.tracks.len()
                || members
                    .iter()
                    .any(|&id| next.track(id).is_none() || !ids.insert(id))
            {
                return Err(DomainError("Sélection vide, dupliquée ou périmée".into()));
            }
            let bus = match (destination, new_bus) {
                (Some(_), Some(_)) => {
                    return Err(DomainError("Choisir une seule destination".into()));
                }
                (None, Some(name)) => Some(next.append_empty_track(name, TrackKind::Bus, None)?),
                (existing, None) => existing,
            };
            let port = next.routing_destination(bus)?;
            for connection in &mut next.routing.connections {
                if let ConnectionId::Main(track) = connection.id {
                    if ids.remove(&track) {
                        connection.destination = port;
                    } else if replace_inputs && connection.destination == port {
                        connection.destination = PortId::MasterInput;
                    }
                }
            }
            if !ids.is_empty() {
                return Err(DomainError("Sortie principale absente".into()));
            }
            Ok(bus)
        })
    }

    /// None is Master. A main has fixed unity gain and post-fader tap.
    pub fn set_track_output(
        &mut self,
        track: TrackId,
        bus: Option<TrackId>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            if next.track(track).is_none() {
                return Err(DomainError("Piste source absente".into()));
            }
            let destination = next.routing_destination(bus)?;
            next.routing
                .connections
                .iter_mut()
                .find(|connection| connection.id == ConnectionId::Main(track))
                .ok_or_else(|| DomainError("Sortie principale absente".into()))?
                .destination = destination;
            Ok(())
        })
    }

    /// Inserts feed both taps. PreFader bypasses the track gain/pan, not mute.
    pub fn add_send(
        &mut self,
        track: TrackId,
        bus: TrackId,
        gain: f32,
        tap: SendTap,
    ) -> Result<ConnectionId, DomainError> {
        validate_connection_gain(gain)?;
        self.edit_tracks(|next| {
            if next.track(track).is_none() {
                return Err(DomainError("Piste source absente".into()));
            }
            if next.routing.connections.len() + next.routing.sidechains.len() >= MAX_CONNECTIONS {
                return Err(DomainError("Limite de 256 connexions atteinte".into()));
            }
            let destination = next.routing_destination(Some(bus))?;
            next.reserve_ids(1)?;
            let id = ConnectionId::Send(next.next());
            next.routing.connections.push(RoutingConnection {
                id,
                source: PortId::TrackOutput(track),
                destination,
                gain,
                tap,
            });
            Ok(id)
        })
    }

    pub fn set_send(
        &mut self,
        id: ConnectionId,
        gain: f32,
        tap: SendTap,
    ) -> Result<(), DomainError> {
        validate_connection_gain(gain)?;
        self.edit_tracks(|next| {
            if !matches!(id, ConnectionId::Send(_)) {
                return Err(DomainError("Cette commande exige un send".into()));
            }
            let send = next
                .routing
                .connections
                .iter_mut()
                .find(|connection| connection.id == id)
                .ok_or_else(|| DomainError("Send absent".into()))?;
            send.gain = gain;
            send.tap = tap;
            Ok(())
        })
    }

    pub fn remove_send(&mut self, id: ConnectionId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            if !matches!(id, ConnectionId::Send(_)) {
                return Err(DomainError("Cette commande exige un send".into()));
            }
            let index = next
                .routing
                .connections
                .iter()
                .position(|connection| connection.id == id)
                .ok_or_else(|| DomainError("Send absent".into()))?;
            next.routing.connections.remove(index);
            Ok(())
        })
    }

    pub(super) fn routing_destination(&self, bus: Option<TrackId>) -> Result<PortId, DomainError> {
        match bus {
            None => Ok(PortId::MasterInput),
            Some(bus)
                if self.track(bus).is_some_and(|track| {
                    matches!(track.kind, TrackKind::Bus | TrackKind::Group)
                }) =>
            {
                Ok(PortId::BusInput(bus))
            }
            Some(_) => Err(DomainError(
                "Destination : bus ou groupe existant requis".into(),
            )),
        }
    }

    pub(super) fn copy_track_routing(
        &mut self,
        source: TrackId,
        copy: TrackId,
    ) -> Result<(), DomainError> {
        let connections: Vec<_> = self
            .routing
            .connections
            .iter()
            .filter(|connection| connection.source == PortId::TrackOutput(source))
            .cloned()
            .collect();
        if self.routing.connections.len() + self.routing.sidechains.len() + connections.len()
            > MAX_CONNECTIONS
        {
            return Err(DomainError("Copie dépassant 256 connexions".into()));
        }
        let send_count = connections
            .iter()
            .filter(|connection| matches!(connection.id, ConnectionId::Send(_)))
            .count();
        self.reserve_ids(send_count)?;
        for mut connection in connections {
            connection.source = PortId::TrackOutput(copy);
            connection.id = match connection.id {
                ConnectionId::Main(_) => ConnectionId::Main(copy),
                ConnectionId::Send(_) => ConnectionId::Send(self.next()),
            };
            self.routing.connections.push(connection);
        }
        Ok(())
    }

    pub(super) fn validate_routing(&self) -> Result<(), DomainError> {
        let mut connections = HashSet::new();
        let mut mains = HashSet::new();
        let mut tracks: Vec<_> = self.tracks.iter().map(Track::id).collect();
        tracks.sort_unstable_by_key(|id| id.get());
        let mut graph = vec![Vec::new(); tracks.len()];
        let mut ordered: Vec<_> = self.routing.connections.iter().collect();
        ordered.sort_unstable_by_key(|connection| connection_order(connection.id));
        for connection in ordered {
            if !connections.insert(connection.id) {
                return Err(DomainError("Identité de connexion dupliquée".into()));
            }
            let PortId::TrackOutput(source) = connection.source else {
                return Err(DomainError(
                    "Port source : sortie Audio de piste requise".into(),
                ));
            };
            let source_index = tracks
                .binary_search_by_key(&source.get(), |id| id.get())
                .map_err(|_| DomainError("Piste source de connexion absente".into()))?;
            match connection.id {
                ConnectionId::Main(owner)
                    if owner == source
                        && connection.gain == 1.0
                        && connection.tap == SendTap::PostFader =>
                {
                    mains.insert(owner);
                }
                ConnectionId::Send(_) if matches!(connection.destination, PortId::BusInput(_)) => {
                    validate_connection_gain(connection.gain)?;
                }
                _ => return Err(DomainError("Propriété/type de connexion invalide".into())),
            }
            match connection.destination {
                PortId::MasterInput => {}
                PortId::BusInput(bus)
                    if self.track(bus).is_some_and(|track| {
                        matches!(track.kind, TrackKind::Bus | TrackKind::Group)
                    }) =>
                {
                    let bus_index = tracks
                        .binary_search_by_key(&bus.get(), |id| id.get())
                        .map_err(|_| DomainError("Bus destinataire absent".into()))?;
                    graph[source_index].push((bus_index, DependencyId::Audio(connection.id)));
                }
                _ => {
                    return Err(DomainError(
                        "Port destinataire : Bus, Group ou Master requis".into(),
                    ));
                }
            }
        }
        if mains.len() != self.tracks.len() {
            return Err(DomainError(
                "Une sortie principale est requise par piste".into(),
            ));
        }
        // Sidechain validation derives ownership from the insert chains. It does
        // not inspect visual grouping, mute, solo, gain or bypass state.
        let mut devices = HashSet::new();
        let mut ordered: Vec<_> = self.routing.sidechains.iter().collect();
        ordered.sort_unstable_by_key(|connection| connection.id.get());
        for connection in ordered {
            validate_connection_gain(connection.gain)?;
            let PortId::TrackOutput(source) = connection.source else {
                return Err(DomainError(
                    "Source du sidechain : sortie de piste requise".into(),
                ));
            };
            let source_index = tracks
                .binary_search_by_key(&source.get(), |id| id.get())
                .map_err(|_| DomainError("Piste source du sidechain absente".into()))?;
            let PortId::SidechainInput(device) = connection.destination else {
                return Err(DomainError(
                    "Destination du sidechain : détecteur de compresseur requis".into(),
                ));
            };
            let owner = self.compressor_owner(device)?;
            if source == owner {
                return Err(DomainError(
                    "Utiliser le détecteur interne plutôt qu'un sidechain vers sa propre piste"
                        .into(),
                ));
            }
            if !devices.insert(device) {
                return Err(DomainError(
                    "Un seul sidechain externe est permis par compresseur".into(),
                ));
            }
            let target_index = tracks
                .binary_search_by_key(&owner.get(), |id| id.get())
                .map_err(|_| DomainError("Piste propriétaire du compresseur absente".into()))?;
            graph[source_index].push((target_index, DependencyId::Sidechain(connection.id)));
        }
        let mut states = vec![0; tracks.len()];
        for node in 0..tracks.len() {
            if states[node] == 0 {
                visit(node, &graph, &mut states, &mut Vec::new(), &mut Vec::new())?;
            }
        }
        Ok(())
    }

    /// Stable connection identities enabled by solo. Mute remains a separate,
    /// higher-priority track control; source DSP is never disabled by solo.
    pub fn audible_connections(&self) -> Vec<ConnectionId> {
        let mut solos: Vec<_> = self
            .tracks
            .iter()
            .filter(|track| track.solo)
            .map(Track::id)
            .collect();
        for group in self
            .tracks
            .iter()
            .filter(|track| track.solo && track.kind == TrackKind::Group)
        {
            solos.extend(self.track_group_descendants(group.id));
        }
        let mut permitted = HashSet::new();
        if solos.is_empty() {
            permitted.extend(self.routing.connections.iter().map(RoutingConnection::id));
        } else {
            for upstream in [false, true] {
                let mut pending = solos.clone();
                let mut visited = HashSet::new();
                while let Some(track) = pending.pop() {
                    if !visited.insert(track) {
                        continue;
                    }
                    for connection in &self.routing.connections {
                        if upstream {
                            if connection.destination == PortId::BusInput(track) {
                                permitted.insert(connection.id);
                                if let PortId::TrackOutput(source) = connection.source {
                                    pending.push(source);
                                }
                            }
                        } else if connection.source == PortId::TrackOutput(track) {
                            permitted.insert(connection.id);
                            if let PortId::BusInput(bus) = connection.destination {
                                pending.push(bus);
                            }
                        }
                    }
                }
            }
        }
        let mut result: Vec<_> = permitted.into_iter().collect();
        result.sort_unstable_by_key(|id| connection_order(*id));
        result
    }
}
