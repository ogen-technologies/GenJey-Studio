//! Fixed-size atomic source transactions; no owned heap payload reaches RT.
use crate::{
    EngineEpoch, EngineFrame, LaunchQuantization, MAX_TRACKS, PlaybackAck, PlaybackAction,
    PlaybackRejection, PlaybackRequest, PlaybackScope, ProjectRevision, TrackPlaybackAuthority,
    TransportPosition,
};

/// Conservative control-side reserve for engine transaction staging/checkpoints.
pub const MAX_PLAYBACK_WORK_BYTES: usize = 4 * 1024 * 1024;
// PlaybackBatchRequest stores its validated number of actions in a byte.
const _: () = assert!(MAX_TRACKS <= u8::MAX as usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackBatchRequest {
    serial: u64,
    scope: PlaybackScope,
    quantization: LaunchQuantization,
    count: u8,
    actions: [PlaybackAction; MAX_TRACKS],
}
impl PlaybackBatchRequest {
    /// Control or exclusive audio owner. Bounded validation, no allocation.
    /// Empty scene cells must be omitted; an entirely empty scene is a caller no-op.
    pub fn new(
        serial: u64,
        scope: PlaybackScope,
        actions: &[PlaybackAction],
        quantization: LaunchQuantization,
    ) -> Result<Self, PlaybackRejection> {
        if actions.is_empty() || actions.len() > MAX_TRACKS {
            return Err(PlaybackRejection::InvalidRequest);
        }
        let mut value = Self {
            serial,
            scope,
            quantization,
            count: actions.len() as u8,
            actions: [PlaybackAction::StopClip { track: 0 }; MAX_TRACKS],
        };
        for (index, action) in actions.iter().copied().enumerate() {
            PlaybackRequest::new(serial, scope, action, quantization)?;
            if actions[..index].iter().any(|a| a.track() == action.track()) {
                return Err(PlaybackRejection::InvalidRequest);
            }
            value.actions[index] = action;
        }
        Ok(value)
    }
    pub fn serial(self) -> u64 {
        self.serial
    }
    pub fn scope(self) -> PlaybackScope {
        self.scope
    }
    pub fn revision(self) -> ProjectRevision {
        self.scope.revision
    }
    pub fn epoch(self) -> EngineEpoch {
        self.scope.epoch
    }
    pub fn generation(self) -> u64 {
        self.scope.generation
    }
    pub fn rate(self) -> u32 {
        self.scope.rate
    }
    pub fn clock(self) -> crate::MetronomeProgram {
        self.scope.clock
    }
    pub fn quantization(self) -> LaunchQuantization {
        self.quantization
    }
    pub fn actions(&self) -> &[PlaybackAction] {
        &self.actions[..usize::from(self.count)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackTransition {
    pub track: u64,
    pub before: TrackPlaybackAuthority,
    pub after: TrackPlaybackAuthority,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackBatchApplied {
    pub engine_frame: EngineFrame,
    pub transport: TransportPosition,
    /// Offset in the physical callback block, common to every transition.
    pub offset: u32,
    /// Dense prefix in request order, remainder None. Validated by the control owner.
    pub transitions: [Option<PlaybackTransition>; MAX_TRACKS],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackBatchAck {
    pub serial: u64,
    pub revision: ProjectRevision,
    pub epoch: EngineEpoch,
    pub generation: u64,
    pub result: Result<PlaybackBatchApplied, PlaybackRejection>,
}

/// Uniform Copy storage avoids boxing a large enum on the callback. Private
/// fields and constructors guarantee exactly one populated receipt variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackReceipt {
    single: Option<PlaybackAck>,
    batch: Option<PlaybackBatchAck>,
}
impl PlaybackReceipt {
    pub const fn from_single(single: PlaybackAck) -> Self {
        Self {
            single: Some(single),
            batch: None,
        }
    }
    pub const fn from_batch(batch: PlaybackBatchAck) -> Self {
        Self {
            single: None,
            batch: Some(batch),
        }
    }
    pub fn as_single(self) -> Option<PlaybackAck> {
        self.single
    }
    pub fn as_batch(self) -> Option<PlaybackBatchAck> {
        self.batch
    }
    pub fn serial(self) -> u64 {
        self.single
            .map_or_else(|| self.batch.map_or(0, |a| a.serial), |a| a.serial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope() -> PlaybackScope {
        PlaybackScope {
            revision: ProjectRevision(1),
            epoch: EngineEpoch(1),
            generation: 1,
            rate: 48000,
            clock: crate::MetronomeProgram::default(),
        }
    }
    #[test]
    fn batch_validates_every_identity_and_unique_track_before_construction() {
        let q = LaunchQuantization::Bar;
        for actions in [
            vec![],
            vec![PlaybackAction::StopClip { track: 0 }],
            vec![
                PlaybackAction::StopClip { track: 1 },
                PlaybackAction::ResumeArrangement { track: 1 },
            ],
            vec![PlaybackAction::Launch {
                track: 1,
                slot: 0,
                clip: 2,
            }],
        ] {
            assert_eq!(
                PlaybackBatchRequest::new(1, scope(), &actions, q),
                Err(PlaybackRejection::InvalidRequest)
            );
        }
        let actions: Vec<_> = (1..=MAX_TRACKS as u64)
            .rev()
            .map(|track| PlaybackAction::StopClip { track })
            .collect();
        let batch = PlaybackBatchRequest::new(1, scope(), &actions, q).unwrap();
        assert_eq!(batch.actions(), actions);
        assert_eq!(batch.scope(), scope());
        assert_eq!(batch.quantization(), q);
        let mut overflow = actions;
        overflow.push(PlaybackAction::StopClip {
            track: MAX_TRACKS as u64 + 1,
        });
        assert_eq!(
            PlaybackBatchRequest::new(1, scope(), &overflow, q),
            Err(PlaybackRejection::InvalidRequest)
        );
        assert_eq!(
            PlaybackBatchRequest::new(0, scope(), &overflow[..1], q),
            Err(PlaybackRejection::InvalidRequest)
        );
    }
    #[test]
    fn receipts_are_copy_bounded_and_keep_rejected_batches_distinct() {
        fn copy<T: Copy>() {}
        copy::<PlaybackBatchRequest>();
        copy::<PlaybackReceipt>();
        assert!(std::mem::size_of::<PlaybackReceipt>() < 16 * 1024);
        let ack = PlaybackBatchAck {
            serial: 91,
            revision: ProjectRevision(8),
            epoch: EngineEpoch(2),
            generation: 5,
            result: Err(PlaybackRejection::EventDensity),
        };
        let receipt = PlaybackReceipt::from_batch(ack);
        assert_eq!(receipt.as_single(), None);
        assert_eq!(receipt.as_batch(), Some(ack));
        assert_eq!(receipt.serial(), 91);
    }
}
