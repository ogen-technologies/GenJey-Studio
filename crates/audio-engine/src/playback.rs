//! Audio-owned bounded playback controls and source phases. Payloads and runtime
//! are Copy; immutable sources retire with their exclusively owned render plan.
use crate::launcher_sources::LauncherContent;
use crate::{AudioEngine, RenderPlan};
use studio_realtime_contracts::{
    EngineFrame, MAX_TRACKS, PlaybackAck, PlaybackAction, PlaybackApplied, PlaybackBatchAck,
    PlaybackBatchApplied, PlaybackBatchRequest, PlaybackReceipt, PlaybackRejection,
    PlaybackRequest, PlaybackScope, PlaybackTransition, TrackPlaybackAuthority, TransportCursor,
    TransportPosition, launch_boundary_in_loop,
};
pub(crate) const CAPACITY: usize = 8;
#[derive(Clone, Copy)]
pub(crate) struct SourceHandle {
    pub generation: u64,
    pub index: u16,
}
impl SourceHandle {
    fn new(plan: &RenderPlan, index: usize) -> Self {
        Self {
            generation: plan.playback_scope().generation,
            index: index as u16,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct TrackRuntime {
    pub track: u64,
    pub authority: TrackPlaybackAuthority,
    pub phase: u64,
    pub reason: Option<PlaybackRejection>,
    pub cut: bool,
    pub source: Option<SourceHandle>,
}
impl TrackRuntime {
    pub(crate) const EMPTY: Self = Self {
        track: 0,
        authority: TrackPlaybackAuthority::Arrangement,
        phase: 0,
        reason: None,
        cut: false,
        source: None,
    };
    pub(crate) fn apply(&mut self, action: PlaybackAction, source: Option<SourceHandle>) {
        self.authority = match action {
            PlaybackAction::Launch { slot, clip, .. } => {
                TrackPlaybackAuthority::Launcher { slot, clip }
            }
            PlaybackAction::StopClip { .. } => TrackPlaybackAuthority::LauncherSilent,
            PlaybackAction::ResumeArrangement { .. } => TrackPlaybackAuthority::Arrangement,
        };
        self.source = if matches!(action, PlaybackAction::Launch { .. }) {
            source
        } else {
            None
        };
        self.phase = 0;
        self.reason = None;
        self.cut = true;
    }
}
#[derive(Clone, Copy)]
struct Pending {
    request: PlaybackBatchRequest,
    single: bool,
    boundary: TransportPosition,
    sources: [Option<SourceHandle>; MAX_TRACKS],
}
/// All fixed transaction payloads are allocated by the control-side constructor.
struct PendingWork {
    pending: [Option<Pending>; CAPACITY],
    acks: [Option<PlaybackReceipt>; CAPACITY],
    ack_count: usize,
}
const WORK_BYTES: usize =
    std::mem::size_of::<PendingWork>() + std::mem::size_of::<crate::source_block::SourceWork>();
// Fail at compile time if a future layout outgrows the compiler's NRT reserve.
const _: () = assert!(WORK_BYTES <= studio_realtime_contracts::MAX_PLAYBACK_WORK_BYTES);
#[derive(Clone, Copy)]
pub(crate) struct Due {
    pub index: usize,
    pub serial: u64,
    pub offset: u32,
    pub position: TransportPosition,
}
pub(crate) struct PlaybackRuntime {
    pub tracks: [TrackRuntime; MAX_TRACKS],
    work: Box<PendingWork>,
    pub block: Box<crate::source_block::SourceWork>,
}
impl PlaybackRuntime {
    pub(crate) fn new(plan: &RenderPlan) -> Self {
        let mut value = Self {
            tracks: [TrackRuntime::EMPTY; MAX_TRACKS],
            work: Box::new(PendingWork {
                pending: [None; CAPACITY],
                acks: [None; CAPACITY],
                ack_count: 0,
            }),
            block: Box::new(crate::source_block::SourceWork::new()),
        };
        value.remap(plan, false);
        value
    }
    pub(crate) fn remap(&mut self, plan: &RenderPlan, tempo_changed: bool) {
        let old = self.tracks;
        self.tracks.fill(TrackRuntime::EMPTY);
        let mut next = 0;
        // The control-prepared source-track index contains at most MAX_TRACKS IDs.
        // No scan of project clips, calendars or decoded buffers occurs on RT.
        for track in plan
            .playback
            .source_tracks
            .iter()
            .copied()
            .filter(|track| *track != 0)
        {
            let mut runtime = Self::track_index(&old, track)
                .map(|index| old[index])
                .unwrap_or(TrackRuntime {
                    track,
                    ..TrackRuntime::EMPTY
                });
            if let TrackPlaybackAuthority::Launcher { slot, clip } = runtime.authority {
                let source = source_index(plan, track, slot, clip);
                let reason = if source.is_none() {
                    Some(PlaybackRejection::MissingSource)
                } else if tempo_changed
                    && matches!(
                        plan.playback.launcher[source.unwrap_or(0)].content,
                        LauncherContent::Notes(_)
                    )
                {
                    Some(PlaybackRejection::ClockChanged)
                } else {
                    None
                };
                runtime.source = source.map(|index| SourceHandle::new(plan, index));
                if reason.is_some() {
                    runtime.source = None;
                    runtime.authority = TrackPlaybackAuthority::LauncherSilent;
                    runtime.reason = reason;
                    runtime.cut = true;
                }
            }
            self.tracks[next] = runtime;
            next += 1;
        }
        self.tracks[..next].sort_unstable_by_key(|unit| unit.track);
    }
    pub(crate) fn index(&self, track: u64) -> Option<usize> {
        Self::track_index(&self.tracks, track)
    }
    pub(crate) fn track_index(tracks: &[TrackRuntime], track: u64) -> Option<usize> {
        // remap keeps a sorted active prefix followed by unused zero IDs.
        let index = tracks.partition_point(|unit| unit.track != 0 && unit.track < track);
        (track != 0 && tracks.get(index)?.track == track).then_some(index)
    }
    fn ack(&mut self, pending: Pending, result: Result<PlaybackBatchApplied, PlaybackRejection>) {
        let request = pending.request;
        let receipt = if pending.single {
            let result = result.and_then(|value| {
                let transition = value.transitions[0].ok_or(PlaybackRejection::InvalidRequest)?;
                Ok(PlaybackApplied {
                    before: transition.before,
                    after: transition.after,
                    engine_frame: value.engine_frame,
                    transport: value.transport,
                    offset: value.offset,
                })
            });
            PlaybackReceipt::from_single(PlaybackAck {
                serial: request.serial(),
                revision: request.revision(),
                epoch: request.epoch(),
                generation: request.generation(),
                track: request.actions()[0].track(),
                result,
            })
        } else {
            PlaybackReceipt::from_batch(PlaybackBatchAck {
                serial: request.serial(),
                revision: request.revision(),
                epoch: request.epoch(),
                generation: request.generation(),
                result,
            })
        };
        // One slot is reserved at admission for each transaction, not each track.
        self.work.acks[self.work.ack_count] = Some(receipt);
        self.work.ack_count += 1;
    }
    pub(crate) fn cancel(&mut self, reason: PlaybackRejection) -> usize {
        let mut count = 0;
        // Stable serial order for cancellations without a physical-block offset.
        while let Some(index) = self
            .work
            .pending
            .iter()
            .enumerate()
            .filter_map(|(index, pending)| pending.map(|p| (index, p.request.serial())))
            .min_by_key(|(_, serial)| *serial)
            .map(|(index, _)| index)
        {
            if let Some(pending) = self.work.pending[index].take() {
                self.ack(pending, Err(reason));
                count += 1;
            }
        }
        count
    }
    /// Resolve each common musical boundary once, then order actual receipts by
    /// physical offset and serial. The loop is bounded by 8 x MAX_BLOCK_FRAMES.
    pub(crate) fn due_for_block(
        &self,
        start: TransportPosition,
        held: usize,
        frames: usize,
        range: Option<studio_realtime_contracts::CaptureLoop>,
    ) -> [Option<Due>; CAPACITY] {
        let mut due = [None; CAPACITY];
        let mut count = 0;
        for (index, pending) in self.work.pending.iter().enumerate() {
            let Some(pending) = pending else {
                continue;
            };
            let Ok(mut cursor) = TransportCursor::new(start, range) else {
                continue;
            };
            let mut offset = held;
            while offset < frames {
                let Some(segment) = cursor.next_segment((frames - offset) as u32) else {
                    break;
                };
                if pending.boundary >= segment.start() && pending.boundary < segment.end() {
                    due[count] = Some(Due {
                        index,
                        serial: pending.request.serial(),
                        offset: offset as u32 + (pending.boundary.0 - segment.start().0) as u32,
                        position: pending.boundary,
                    });
                    count += 1;
                    break;
                }
                offset += segment.frames() as usize;
            }
        }
        due[..count].sort_unstable_by_key(|entry| entry.map(|due| (due.offset, due.serial)));
        due
    }
    pub(crate) fn launcher_active(&self) -> bool {
        self.work.pending.iter().any(Option::is_some)
            || self
                .tracks
                .iter()
                .any(|track| track.authority != TrackPlaybackAuthority::Arrangement)
    }
    pub(crate) fn queued_sources(&self) -> impl Iterator<Item = usize> + '_ {
        self.work.pending.iter().flatten().flat_map(|p| {
            p.sources[..p.request.actions().len()]
                .iter()
                .flatten()
                .map(|h| usize::from(h.index))
        })
    }
    pub(crate) fn action_for_track(
        &self,
        track: u64,
        due: &[Option<Due>; CAPACITY],
    ) -> Option<(Due, PlaybackAction, Option<SourceHandle>)> {
        for due in due.iter().flatten().copied() {
            let Some(pending) = &self.work.pending[due.index] else {
                continue;
            };
            if let Some(index) = pending
                .request
                .actions()
                .iter()
                .position(|a| a.track() == track)
            {
                return Some((
                    due,
                    pending.request.actions()[index],
                    pending.sources[index],
                ));
            }
        }
        None
    }
    pub(crate) fn complete_due(
        &mut self,
        due: Due,
        frame: EngineFrame,
        before: &[TrackRuntime; MAX_TRACKS],
        rejected: bool,
    ) {
        let Some(pending) = self.work.pending[due.index].take() else {
            return;
        };
        if rejected {
            self.ack(pending, Err(PlaybackRejection::EventDensity));
            return;
        }
        let mut transitions = [None; MAX_TRACKS];
        for (index, action) in pending.request.actions().iter().copied().enumerate() {
            let Some(runtime_index) = self.index(action.track()) else {
                // Publication cancels pending first, so this cannot occur for an
                // admitted transaction; still do not fabricate an Applied result.
                self.ack(pending, Err(PlaybackRejection::MissingTrack));
                return;
            };
            transitions[index] = Some(PlaybackTransition {
                track: action.track(),
                before: before[runtime_index].authority,
                after: self.tracks[runtime_index].authority,
            });
        }
        self.ack(
            pending,
            Ok(PlaybackBatchApplied {
                engine_frame: EngineFrame(frame.0.saturating_add(u64::from(due.offset))),
                transport: due.position,
                offset: due.offset,
                transitions,
            }),
        );
    }
    fn remove_ack(&mut self, index: usize) -> Option<PlaybackReceipt> {
        if index >= self.work.ack_count {
            return None;
        }
        let ack = self.work.acks[index].take();
        for next in index + 1..self.work.ack_count {
            self.work.acks[next - 1] = self.work.acks[next];
        }
        self.work.ack_count -= 1;
        self.work.acks[self.work.ack_count] = None;
        ack
    }
}

pub(crate) fn source_index(plan: &RenderPlan, track: u64, slot: u64, clip: u64) -> Option<usize> {
    plan.playback
        .launcher
        .binary_search_by_key(&(track, slot, clip), |unit| {
            (unit.track, unit.slot, unit.clip)
        })
        .ok()
}
impl AudioEngine {
    pub fn playback_scope(&self) -> PlaybackScope {
        self.plan.playback_scope()
    }
    /// Called by the exclusive audio owner. No allocation, shared DSP or GUI
    /// access. At most MAX_TRACKS Copy states, independent of command ACKs.
    pub fn playback_snapshot(&self) -> studio_realtime_contracts::PlaybackSnapshot {
        studio_realtime_contracts::PlaybackSnapshot {
            scope: self.playback_scope(),
            engine_frame: self.frame,
            transport: self.transport,
            tracks: std::array::from_fn(|index| {
                let state = self.playback.tracks[index];
                (state.track != 0).then_some(studio_realtime_contracts::TrackPlaybackState {
                    track: state.track,
                    authority: state.authority,
                    local_phase_frames: state.phase,
                    reason: state.reason,
                })
            }),
        }
    }
    pub fn playback_state(
        &self,
        track: u64,
    ) -> Option<(TrackPlaybackAuthority, Option<PlaybackRejection>)> {
        let index = self.playback.index(track)?;
        let state = self.playback.tracks[index];
        Some((state.authority, state.reason))
    }
    pub fn request_playback(&mut self, request: PlaybackRequest) -> Result<(), PlaybackRejection> {
        let batch = PlaybackBatchRequest::new(
            request.serial(),
            request.scope(),
            &[request.action()],
            request.quantization(),
        )?;
        self.admit_playback(batch, true)
    }
    /// Atomically reserve all targets and a single receipt credit. Admission is
    /// not application; only the audio-owned preflight produces Applied.
    pub fn request_playback_batch(
        &mut self,
        request: PlaybackBatchRequest,
    ) -> Result<(), PlaybackRejection> {
        self.admit_playback(request, false)
    }
    fn admit_playback(
        &mut self,
        request: PlaybackBatchRequest,
        single: bool,
    ) -> Result<(), PlaybackRejection> {
        let scope = self.playback_scope();
        if request.epoch() != scope.epoch {
            return Err(PlaybackRejection::StaleEpoch);
        }
        if request.revision() != scope.revision {
            return Err(PlaybackRejection::StaleRevision);
        }
        if request.generation() != scope.generation {
            return Err(PlaybackRejection::StaleGeneration);
        }
        if request.rate() != scope.rate || request.clock() != scope.clock {
            return Err(PlaybackRejection::ClockChanged);
        }
        let mut sources = [None; MAX_TRACKS];
        for (index, action) in request.actions().iter().copied().enumerate() {
            let track = action.track();
            if self.playback.index(track).is_none() {
                return Err(PlaybackRejection::MissingTrack);
            }
            if let PlaybackAction::Launch { slot, clip, .. } = action {
                let source = source_index(&self.plan, track, slot, clip)
                    .ok_or(PlaybackRejection::MissingSource)?;
                sources[index] = Some(SourceHandle::new(&self.plan, source));
            }
        }
        if self
            .playback
            .work
            .pending
            .iter()
            .flatten()
            .any(|p| p.request.serial() == request.serial())
            || self
                .playback
                .work
                .acks
                .iter()
                .flatten()
                .any(|a| a.serial() == request.serial())
        {
            return Err(PlaybackRejection::InvalidRequest);
        }
        if self.playback.work.ack_count + self.playback.work.pending.iter().flatten().count()
            >= CAPACITY
            || self.playback.work.pending.iter().flatten().any(|p| {
                p.request.actions().iter().any(|old| {
                    request
                        .actions()
                        .iter()
                        .any(|new| old.track() == new.track())
                })
            })
        {
            return Err(PlaybackRejection::Busy);
        }
        let boundary = launch_boundary_in_loop(
            self.transport,
            scope.rate,
            scope.clock,
            request.quantization(),
            self.loop_range
                .map(|(start, end)| (TransportPosition(start), TransportPosition(end))),
        )?;
        let index = self
            .playback
            .work
            .pending
            .iter()
            .position(Option::is_none)
            .ok_or(PlaybackRejection::Busy)?;
        if let Some(bank) = &mut self.plan.playback.pages {
            for handle in sources.iter().flatten() {
                if let LauncherContent::Audio(u) =
                    &self.plan.playback.launcher[handle.index as usize].content
                {
                    bank.looping(&u.clip, 0, crate::PAGE_FRAMES as u64);
                }
            }
        }
        self.playback.work.pending[index] = Some(Pending {
            request,
            single,
            boundary,
            sources,
        });
        Ok(())
    }
    /// Unified ordered drainer used by native drivers. Copy-only, bounded.
    pub fn try_playback_receipt(&mut self) -> Option<PlaybackReceipt> {
        self.playback.remove_ack(0)
    }
    /// Preserve the single API without consuming a Batch or blocking behind it.
    pub fn try_playback_ack(&mut self) -> Option<PlaybackAck> {
        let index = self.playback.work.acks[..self.playback.work.ack_count]
            .iter()
            .position(|receipt| receipt.is_some_and(|r| r.as_single().is_some()))?;
        self.playback.remove_ack(index)?.as_single()
    }
    /// Cancel one pending Single or Batch, preserving actual historical receipts
    /// and all disjoint transactions. No transport/DSP/phase reset is involved.
    pub fn cancel_playback_request(&mut self, serial: u64, reason: PlaybackRejection) -> bool {
        let Some(index) = self
            .playback
            .work
            .pending
            .iter()
            .position(|pending| pending.is_some_and(|p| p.request.serial() == serial))
        else {
            return false;
        };
        let Some(pending) = self.playback.work.pending[index].take() else {
            return false;
        };
        self.playback.ack(pending, Err(reason));
        true
    }
    pub fn cancel_playback_requests(&mut self, reason: PlaybackRejection) -> usize {
        self.playback.cancel(reason)
    }
    /// Owned fixed staging/checkpoint and queue storage, allocated only by new.
    pub fn playback_work_bytes(&self) -> usize {
        WORK_BYTES
    }
}
