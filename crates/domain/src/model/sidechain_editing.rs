//! Explicit compressor detector ownership and lifecycle, control thread only.
use super::*;
use crate::{PortId, SendTap, SidechainConnection};
use studio_realtime_contracts::EffectProgram;

impl ProjectDocument {
    /// Select an external stereo detector, or None to restore internal detection.
    /// Updating gain/tap/source preserves the connection identity. Creating and
    /// removing connections are atomic with the project's identifier allocation.
    pub fn set_sidechain(
        &mut self,
        device: DeviceId,
        source: Option<TrackId>,
        gain: f32,
        tap: SendTap,
    ) -> Result<(), DomainError> {
        routing_editing::validate_connection_gain(gain)?;
        self.edit_tracks(|next| {
            let owner = next.compressor_owner(device)?;
            let destination = PortId::SidechainInput(device);
            let Some(source) = source else {
                next.routing
                    .sidechains
                    .retain(|connection| connection.destination != destination);
                return Ok(());
            };
            if next.track(source).is_none() {
                return Err(DomainError("Piste source du sidechain absente".into()));
            }
            if source == owner {
                return Err(DomainError(
                    "Utiliser le détecteur interne plutôt qu'un sidechain vers sa propre piste"
                        .into(),
                ));
            }
            if let Some(connection) = next
                .routing
                .sidechains
                .iter_mut()
                .find(|connection| connection.destination == destination)
            {
                connection.source = PortId::TrackOutput(source);
                connection.gain = gain;
                connection.tap = tap;
            } else {
                if next.routing.connections.len() + next.routing.sidechains.len()
                    >= routing_editing::MAX_CONNECTIONS
                {
                    return Err(DomainError("Limite de 256 connexions atteinte".into()));
                }
                next.reserve_ids(1)?;
                let id = SidechainId::new(next.next());
                next.routing.sidechains.push(SidechainConnection {
                    id,
                    source: PortId::TrackOutput(source),
                    destination,
                    gain,
                    tap,
                });
            }
            Ok(())
        })
    }

    pub(super) fn compressor_owner(&self, device: DeviceId) -> Result<TrackId, DomainError> {
        if !matches!(
            self.device(device).map(DeviceInstance::kind),
            Some(DeviceKind::Effect {
                program: EffectProgram::Compressor { .. },
                ..
            })
        ) {
            return Err(DomainError(
                "Le sidechain exige un compresseur existant".into(),
            ));
        }
        self.tracks
            .iter()
            .find(|track| track.effects.contains(&device))
            .map(Track::id)
            .ok_or_else(|| DomainError("Compresseur absent des inserts de piste".into()))
    }

    /// Copy only detectors whose devices were copied, preserving external source
    /// tracks. A source's feeds to other devices remain owned by those devices.
    pub(super) fn copy_device_sidechain(
        &mut self,
        original: DeviceId,
        copy: DeviceId,
    ) -> Result<(), DomainError> {
        let Some(mut connection) = self
            .routing
            .sidechains
            .iter()
            .find(|connection| connection.destination == PortId::SidechainInput(original))
            .cloned()
        else {
            return Ok(());
        };
        if self.routing.connections.len() + self.routing.sidechains.len()
            >= routing_editing::MAX_CONNECTIONS
        {
            return Err(DomainError("Copie dépassant 256 connexions".into()));
        }
        self.reserve_ids(1)?;
        connection.id = SidechainId::new(self.next());
        connection.destination = PortId::SidechainInput(copy);
        self.routing.sidechains.push(connection);
        Ok(())
    }
}
