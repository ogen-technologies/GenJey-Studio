//! Translate validated durable ports into the engine's control-prepared graph.
use studio_audio_engine::{
    PreparedConnection, PreparedRouting, PreparedSidechain, RoutingConnectionId, RoutingTap,
};
use studio_domain::{ConnectionId, PortId, ProjectDocument, SendTap, TrackKind};
pub(super) fn prepare(d: &ProjectDocument) -> Result<PreparedRouting, String> {
    let gates = d.audible_connections();
    let connections = d
        .routing()
        .connections()
        .iter()
        .map(|c| {
            let PortId::TrackOutput(source) = c.source() else {
                return Err("Port source audio invalide".into());
            };
            let destination = match c.destination() {
                PortId::MasterInput => None,
                PortId::BusInput(track) => Some(track.get()),
                _ => return Err("Port destination audio invalide".into()),
            };
            Ok(PreparedConnection {
                id: match c.id() {
                    ConnectionId::Main(track) => RoutingConnectionId::Main(track.get()),
                    ConnectionId::Send(id) => RoutingConnectionId::Send(id),
                },
                source: source.get(),
                destination,
                gain: c.gain(),
                tap: match c.tap() {
                    SendTap::PreFader => RoutingTap::PreFader,
                    SendTap::PostFader => RoutingTap::PostFader,
                },
                enabled: gates.contains(&c.id()),
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(PreparedRouting {
        sidechains: d
            .routing()
            .sidechains()
            .iter()
            .map(|c| {
                let (PortId::TrackOutput(source), PortId::SidechainInput(device)) =
                    (c.source(), c.destination())
                else {
                    return Err("Ports de sidechain invalides".to_owned());
                };
                Ok(PreparedSidechain {
                    id: c.id().get(),
                    source: source.get(),
                    device_id: device.get(),
                    gain: c.gain(),
                    tap: match c.tap() {
                        SendTap::PreFader => RoutingTap::PreFader,
                        SendTap::PostFader => RoutingTap::PostFader,
                    },
                })
            })
            .collect::<Result<_, String>>()?,
        bus_tracks: d
            .tracks()
            .iter()
            .filter(|t| matches!(t.kind(), TrackKind::Bus | TrackKind::Group))
            .map(|t| t.id().get())
            .collect(),
        connections,
    })
}
