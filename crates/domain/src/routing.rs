//! Durable stereo routing identities; never buffer indices or native handles.
use crate::{DeviceId, SidechainId, TrackId};
use serde::{Deserialize, Serialize};

/// A port identity is stable with its owner. Audio ports carry stereo signal;
/// a SidechainInput consumes a stereo detector signal without an audio sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PortId {
    TrackOutput(TrackId),
    BusInput(TrackId),
    MasterInput,
    /// Stereo detector input of an existing compressor insert, never an audio sum.
    SidechainInput(DeviceId),
}
/// Main identity belongs to the track; sends reserve an independent project ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectionId {
    Main(TrackId),
    Send(u64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SendTap {
    PreFader,
    PostFader,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingConnection {
    pub(crate) id: ConnectionId,
    pub(crate) source: PortId,
    pub(crate) destination: PortId,
    pub(crate) gain: f32,
    pub(crate) tap: SendTap,
}
impl RoutingConnection {
    pub fn id(&self) -> ConnectionId {
        self.id
    }
    pub fn source(&self) -> PortId {
        self.source
    }
    pub fn destination(&self) -> PortId {
        self.destination
    }
    pub fn gain(&self) -> f32 {
        self.gain
    }
    pub fn tap(&self) -> SendTap {
        self.tap
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingGraph {
    pub(crate) connections: Vec<RoutingConnection>,
    pub(crate) sidechains: Vec<SidechainConnection>,
}
impl RoutingGraph {
    pub fn connections(&self) -> &[RoutingConnection] {
        &self.connections
    }
    pub fn sidechains(&self) -> &[SidechainConnection] {
        &self.sidechains
    }
    pub(crate) fn main(&mut self, track: TrackId) {
        self.connections.push(RoutingConnection {
            id: ConnectionId::Main(track),
            source: PortId::TrackOutput(track),
            destination: PortId::MasterInput,
            gain: 1.0,
            tap: SendTap::PostFader,
        });
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SidechainConnection {
    pub(crate) id: SidechainId,
    pub(crate) source: PortId,
    pub(crate) destination: PortId,
    pub(crate) gain: f32,
    pub(crate) tap: SendTap,
}
impl SidechainConnection {
    pub fn id(&self) -> SidechainId {
        self.id
    }
    pub fn source(&self) -> PortId {
        self.source
    }
    pub fn destination(&self) -> PortId {
        self.destination
    }
    pub fn gain(&self) -> f32 {
        self.gain
    }
    pub fn tap(&self) -> SendTap {
        self.tap
    }
}
