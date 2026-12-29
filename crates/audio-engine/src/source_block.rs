//! Preflight a whole physical block before DSP. Each instrument receives one
//! event slice and one run window; loop/source boundaries are sample offsets.
use crate::instruments::InstrumentUnit;
use crate::launcher_sources::{LauncherContent, LauncherUnit};
use crate::playback::{CAPACITY, SourceHandle, TrackRuntime};
use crate::{AudioEngine, ProcessContext, ProcessStatus};
use studio_realtime_contracts::{
    BlockClock, MAX_INSTRUMENT_VOICES, MAX_TRACKS, PlaybackAction, SequenceRunWindow,
    TrackPlaybackAuthority, TransportCursor,
};

#[derive(Clone, Copy)]
struct SourceBlock {
    clock: BlockClock,
    frames: usize,
    tempo: u32,
    generation: u64,
}
#[derive(Clone, Copy)]
struct Transition {
    offset: u32,
    action: PlaybackAction,
    source: Option<SourceHandle>,
}
#[derive(Clone, Copy)]
struct Checkpoint {
    active: [Option<crate::PreparedNote>; MAX_INSTRUMENT_VOICES],
    reconcile: bool,
}
/// Control-prepared scratch, retained across blocks/publications. Events remain
/// in each instrument; rollback restores only scheduler state, never DSP state.
pub(crate) struct SourceWork {
    after: [TrackRuntime; MAX_TRACKS],
    transitions: [Option<Transition>; MAX_TRACKS],
    checkpoints: [Option<Checkpoint>; MAX_TRACKS],
    instruments: [Option<usize>; MAX_TRACKS],
    members: [Option<usize>; MAX_TRACKS],
    schedule_failed: [bool; MAX_TRACKS],
    rejected: [bool; MAX_TRACKS],
    failed: [bool; CAPACITY],
}
impl SourceWork {
    pub(crate) fn new() -> Self {
        Self {
            after: [TrackRuntime::EMPTY; MAX_TRACKS],
            transitions: [None; MAX_TRACKS],
            checkpoints: [None; MAX_TRACKS],
            instruments: [None; MAX_TRACKS],
            members: [None; MAX_TRACKS],
            schedule_failed: [false; MAX_TRACKS],
            rejected: [false; MAX_TRACKS],
            failed: [false; CAPACITY],
        }
    }
    fn begin(&mut self, before: [TrackRuntime; MAX_TRACKS]) {
        self.after = before;
        self.transitions.fill(None);
        self.checkpoints.fill(None);
        self.instruments.fill(None);
        self.members.fill(None);
        self.schedule_failed.fill(false);
        self.rejected.fill(false);
        self.failed.fill(false);
    }
}
impl AudioEngine {
    pub(crate) fn render_source_block(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        clock: BlockClock,
    ) -> bool {
        let block = SourceBlock {
            clock,
            frames: left.len(),
            tempo: self.plan.metronome_program().tempo_milli_bpm(),
            generation: self.playback_scope().generation,
        };
        let held = if self.playing {
            clock.held_frames() as usize
        } else {
            left.len()
        };
        let before = self.playback.tracks;
        if self.plan.playback.pages.is_some() {
            if !self.pages_requested {
                self.plan.request_media(
                    clock.transport_start().0,
                    left.len(),
                    self.loop_range,
                    true,
                );
            }
            if let Some(bank) = &mut self.plan.playback.pages {
                for index in self.playback.queued_sources() {
                    if let Some(src) = self.plan.playback.launcher.get(index)
                        && let LauncherContent::Audio(u) = &src.content
                    {
                        bank.looping(&u.clip, 0, crate::PAGE_FRAMES as u64);
                    }
                }
                for rt in before.iter().filter(|v| v.source.is_some()) {
                    if let Some(src) = rt
                        .source
                        .and_then(|s| self.plan.playback.launcher.get(s.index as usize))
                        && let LauncherContent::Audio(u) = &src.content
                    {
                        bank.looping(&u.clip, rt.phase, 2 * u64::from(self.plan.sample_rate));
                    }
                }
            }
        }
        let due = if self.playing {
            self.playback.due_for_block(
                clock.transport_start(),
                held,
                left.len(),
                clock.loop_range(),
            )
        } else {
            [None; CAPACITY]
        };
        self.playback.block.begin(before);
        // Phase 1: stage every affected authority and the entire physical-block
        // calendar. Nothing calls DSP or commits a receipt in this phase.
        for (runtime_index, initial) in before.iter().copied().enumerate() {
            if initial.track == 0 {
                continue;
            }
            let pending = self.playback.action_for_track(initial.track, &due);
            if let Some((due, _, Some(handle))) = pending
                && let Some(bank) = &mut self.plan.playback.pages
                && let Some(src) = self.plan.playback.launcher.get(handle.index as usize)
                && let LauncherContent::Audio(u) = &src.content
                && !bank.looping(&u.clip, 0, (left.len() - due.offset as usize) as u64)
            {
                self.playback.block.failed[due.index] = true;
            }
            let transition = pending.map(|(due, action, source)| Transition {
                offset: due.offset,
                action,
                source,
            });
            self.playback.block.members[runtime_index] = pending.map(|(due, ..)| due.index);
            self.playback.block.transitions[runtime_index] = transition;
            let instrument_index = self
                .plan
                .instruments
                .binary_search_by_key(&initial.track, |unit| unit.prepared.track_id)
                .ok();
            self.playback.block.instruments[runtime_index] = instrument_index;
            if let Some(index) = instrument_index {
                let instrument = &mut self.plan.instruments[index];
                self.playback.block.checkpoints[runtime_index] = Some(Checkpoint {
                    active: instrument.active,
                    reconcile: instrument.reconcile,
                });
                if let Some(runtime) = schedule_instrument(
                    instrument,
                    &self.plan.playback.launcher,
                    &self.plan.playback.performance,
                    initial,
                    transition,
                    block,
                ) {
                    self.playback.block.after[runtime_index] = runtime;
                } else {
                    self.playback.block.schedule_failed[runtime_index] = true;
                    if let Some((due, ..)) = pending {
                        self.playback.block.failed[due.index] = true;
                    }
                }
            } else {
                self.playback.block.after[runtime_index] =
                    advance_runtime(initial, transition, held, left.len());
            }
        }
        // Phase 2: discard all staged members of rejected transactions and
        // rebuild their old calendars from checkpoints. Disjoint transactions
        // cannot influence each other's calendars: admission reserves tracks.
        for (runtime_index, initial) in before.iter().copied().enumerate() {
            if initial.track == 0 {
                continue;
            }
            let transaction_failed = self.playback.block.members[runtime_index]
                .is_some_and(|index| self.playback.block.failed[index]);
            if !transaction_failed && !self.playback.block.schedule_failed[runtime_index] {
                continue;
            }
            self.playback.block.transitions[runtime_index] = None;
            if let Some(index) = self.playback.block.instruments[runtime_index] {
                let instrument = &mut self.plan.instruments[index];
                if let Some(saved) = self.playback.block.checkpoints[runtime_index] {
                    instrument.active = saved.active;
                    instrument.reconcile = saved.reconcile;
                }
                if let Some(runtime) = schedule_instrument(
                    instrument,
                    &self.plan.playback.launcher,
                    &self.plan.playback.performance,
                    initial,
                    None,
                    block,
                ) {
                    self.playback.block.after[runtime_index] = runtime;
                } else {
                    // Existing dense-source fallback. Defer processor reset to
                    // the execution phase, so preflight never mutates DSP.
                    instrument.active.fill(None);
                    instrument.reconcile = true;
                    instrument.begin_block();
                    self.metrics.sequence_overflows =
                        self.metrics.sequence_overflows.saturating_add(1);
                    self.playback.block.rejected[runtime_index] = true;
                    let mut runtime = advance_runtime(initial, None, held, left.len());
                    runtime.cut = true;
                    self.playback.block.after[runtime_index] = runtime;
                }
            } else {
                self.playback.block.after[runtime_index] =
                    advance_runtime(initial, None, held, left.len());
            }
        }
        // All decisions are final before the first authority or ACK commit.
        self.playback.tracks = self.playback.block.after;
        for due in due.into_iter().flatten() {
            let failed = self.playback.block.failed[due.index];
            self.playback
                .complete_due(due, clock.engine_start(), &before, failed);
        }
        let transitions = self.playback.block.transitions;
        if let Some(capture) = &mut self.plan.playback.performance_capture {
            capture.observe(clock, &before, |i| {
                transitions[i].map(|t| (t.offset, t.action))
            });
        }
        if self.playing && held < left.len() {
            self.mix_arrangement_block(left, right, block, before, transitions);
            // Audio launcher reads its local sample phase once per played frame.
            for index in 0..MAX_TRACKS {
                let mut runtime = before[index];
                if runtime.track == 0 {
                    break;
                }
                // Arrangement-only tracks need no per-sample launcher work.
                if transitions[index].is_none()
                    && !matches!(runtime.authority, TrackPlaybackAuthority::Launcher { .. })
                {
                    continue;
                }
                for offset in held..left.len() {
                    if let Some(transition) = transitions[index]
                        && transition.offset as usize == offset
                    {
                        runtime.apply(transition.action, transition.source);
                    }
                    if let TrackPlaybackAuthority::Launcher { slot, clip } = runtime.authority {
                        if let Some(handle) = runtime.source
                            && handle.generation == block.generation
                            && let Some(source) =
                                self.plan.playback.launcher.get(usize::from(handle.index))
                            && source.slot == slot
                            && source.clip == clip
                            && source.track == runtime.track
                            && let LauncherContent::Audio(unit) = &source.content
                        {
                            let local = runtime.phase % unit.clip.length_frames;
                            let source = unit.clip.source_offset
                                + if unit.clip.reverse {
                                    unit.clip.length_frames - 1 - local
                                } else {
                                    local
                                };
                            let sample = unit.clip.samples.sample(
                                self.plan.playback.pages.as_deref(),
                                source as usize,
                                &mut self.metrics,
                            );
                            let fade = unit.clip.fade_at(local);
                            let level = unit.level(local, self.plan.manual());
                            if !unit.clip.muted {
                                if let (Some(tracks), Some(track_index)) =
                                    (&mut self.plan.tracks, unit.track_index)
                                {
                                    tracks.tracks[track_index].left[offset] +=
                                        sample[0] * level[0] * fade;
                                    tracks.tracks[track_index].right[offset] +=
                                        sample[1] * level[1] * fade;
                                } else {
                                    left[offset] += sample[0] * level[0] * fade;
                                    right[offset] += sample[1] * level[1] * fade;
                                }
                            }
                        }
                        runtime.phase = runtime.phase.saturating_add(1);
                    }
                }
            }
        }
        let mut failed = false;
        let context = ProcessContext {
            engine_frame: clock.engine_start(),
            transport: clock.transport_start(),
            sample_rate: clock.sample_rate(),
        };
        for instrument in &mut self.plan.instruments {
            let runtime_index = self.playback.index(instrument.prepared.track_id);
            let stopped = runtime_index.is_some_and(|index| self.playback.block.rejected[index]);
            if stopped {
                if let Some(port) = &mut self.plan.playback.external {
                    port.reset_if(instrument.prepared.track_id);
                }
                instrument.reset_at(clock.transport_start().0);
            }
            let start = if stopped { left.len() } else { held };
            let Ok(window) = SequenceRunWindow::new(left.len() as u32, start as u32) else {
                continue;
            };
            let live = self.live.events_for(crate::live::target(instrument));
            // Legacy unsupported processors are not called paused without live;
            // internal instruments support a held suffix explicitly.
            if start == left.len()
                && live.is_empty()
                && !self.live.has_target(crate::live::target(instrument))
            {
                continue;
            }
            let status = if let (Some(tracks), Some(index)) =
                (&mut self.plan.tracks, instrument.track_index)
            {
                let track = &mut tracks.tracks[index];
                instrument.process_block(
                    context,
                    &mut track.left[..left.len()],
                    &mut track.right[..right.len()],
                    live,
                    window,
                )
            } else {
                instrument.process_block(context, left, right, live, window)
            };
            if let Some(port) = self.plan.playback.external.as_mut() {
                let muted = instrument
                    .track_index
                    .and_then(|i| self.plan.tracks.as_ref().map(|t| t.tracks[i].muted))
                    .unwrap_or(false);
                let before = runtime_index
                    .and_then(|i| self.playback.block.checkpoints[i].as_ref())
                    .map(|saved| &saved.active);
                port.flush(
                    instrument,
                    before,
                    clock,
                    muted || status != ProcessStatus::Ok || stopped,
                );
            }
            if status != ProcessStatus::Ok {
                self.metrics.invalid_blocks = self.metrics.invalid_blocks.saturating_add(1);
                failed = true;
            }
        }
        if self.playing
            && let Ok(mut cursor) =
                TransportCursor::new(clock.transport_start(), clock.loop_range())
        {
            let mut remaining = left.len() - held;
            while remaining > 0 {
                let Some(segment) = cursor.next_segment(remaining as u32) else {
                    break;
                };
                remaining -= segment.frames() as usize;
            }
            cursor.normalize_exact_end();
            self.transport = cursor.position();
        }
        failed
    }
    fn mix_arrangement_block(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        block: SourceBlock,
        before: [TrackRuntime; MAX_TRACKS],
        transitions: [Option<Transition>; MAX_TRACKS],
    ) {
        let Ok(mut cursor) =
            TransportCursor::new(block.clock.transport_start(), block.clock.loop_range())
        else {
            return;
        };
        let mut authorities = before;
        let mut offset = block.clock.held_frames() as usize;
        while offset < block.frames {
            let Some(segment) = cursor.next_segment((block.frames - offset) as u32) else {
                break;
            };
            let mut consumed = 0;
            while consumed < segment.frames() as usize {
                let physical = offset + consumed;
                for index in 0..MAX_TRACKS {
                    if let Some(transition) = transitions[index]
                        && transition.offset as usize == physical
                    {
                        authorities[index].apply(transition.action, transition.source);
                    }
                }
                let mut count = segment.frames() as usize - consumed;
                for transition in transitions.iter().flatten() {
                    if transition.offset as usize > physical {
                        count = count.min(transition.offset as usize - physical);
                    }
                }
                let start = segment.start().0 + consumed as i64;
                let mut masked;
                let effective = if self.plan.playback.performance.empty() {
                    &authorities
                } else {
                    masked = authorities;
                    count = self.mix_take(&mut masked, start, physical, count, left, right);
                    &masked
                };
                if let Some(root) = self.plan.root {
                    crate::mix_node(
                        self.plan.manual(),
                        self.plan.playback.pages.as_deref(),
                        &self.plan.clips,
                        &self.plan.nodes,
                        &mut self.plan.tracks,
                        (root.get() - 1) as usize,
                        start,
                        start + count as i64,
                        &mut left[physical..physical + count],
                        &mut right[physical..physical + count],
                        physical,
                        &mut self.metrics,
                        effective,
                    );
                }
                consumed += count;
            }
            offset += segment.frames() as usize;
        }
    }
}
fn advance_runtime(
    mut runtime: TrackRuntime,
    transition: Option<Transition>,
    held: usize,
    frames: usize,
) -> TrackRuntime {
    if let Some(transition) = transition {
        if matches!(runtime.authority, TrackPlaybackAuthority::Launcher { .. }) {
            runtime.phase = runtime
                .phase
                .saturating_add(transition.offset as u64 - held as u64);
        }
        runtime.apply(transition.action, transition.source);
        if matches!(runtime.authority, TrackPlaybackAuthority::Launcher { .. }) {
            runtime.phase = (frames - transition.offset as usize) as u64;
        }
    } else if matches!(runtime.authority, TrackPlaybackAuthority::Launcher { .. }) {
        runtime.phase = runtime.phase.saturating_add((frames - held) as u64);
    }
    runtime
}
fn schedule_instrument(
    instrument: &mut InstrumentUnit,
    sources: &[LauncherUnit],
    performance: &crate::performance::Performance,
    mut runtime: TrackRuntime,
    transition: Option<Transition>,
    block: SourceBlock,
) -> Option<TrackRuntime> {
    instrument.begin_block();
    let held = if block.clock.playing() {
        block.clock.held_frames() as usize
    } else {
        block.frames
    };
    let mut cursor =
        TransportCursor::new(block.clock.transport_start(), block.clock.loop_range()).ok()?;
    let mut offset = held;
    while offset < block.frames {
        let segment = cursor.next_segment((block.frames - offset) as u32)?;
        if segment.wrapped_before() && runtime.authority == TrackPlaybackAuthority::Arrangement {
            runtime.cut = true;
        }
        let mut consumed = 0;
        while consumed < segment.frames() as usize {
            let physical = offset + consumed;
            if transition.is_some_and(|transition| transition.offset as usize == physical) {
                runtime.apply(transition?.action, transition?.source);
            }
            let mut count = segment.frames() as usize - consumed;
            if let Some(transition) = transition
                && transition.offset as usize > physical
            {
                count = count.min(transition.offset as usize - physical);
            }
            let source = runtime.source.filter(|handle| handle.generation == block.generation)
                .map(|handle| usize::from(handle.index)).filter(|index| sources.get(*index).is_some_and(|source| {
                    matches!(runtime.authority, TrackPlaybackAuthority::Launcher { slot, clip } if slot == source.slot && clip == source.clip && source.track == runtime.track)
                }));
            let at = segment.start().0 + consumed as i64;
            let mut authority = runtime.authority;
            let mut phase = runtime.phase;
            let mut source = source;
            if authority == TrackPlaybackAuthority::Arrangement && !performance.empty() {
                let (region, len, boundary) = performance.at(runtime.track, at, count);
                count = len;
                runtime.cut |= boundary;
                if let Some(span) = region {
                    source = span.source;
                    phase = span.phase(at);
                    authority = match source {
                        Some(i) => TrackPlaybackAuthority::Launcher {
                            slot: sources[i].slot,
                            clip: sources[i].clip,
                        },
                        None => TrackPlaybackAuthority::LauncherSilent,
                    };
                }
            }
            if let Some(index) = source
                && let LauncherContent::Notes(notes) = &sources[index].content
            {
                let end = notes.cycle_end(phase, block.clock.sample_rate(), block.tempo);
                if phase != 0
                    && notes.cycle_start(phase, block.clock.sample_rate(), block.tempo) == phase
                {
                    runtime.cut = true;
                }
                count = count.min(end.saturating_sub(phase) as usize);
            }
            if count == 0 {
                return None;
            }
            if runtime.cut {
                if !instrument.cut_at_offset(physical as u32) {
                    return None;
                }
                runtime.cut = false;
            }
            match authority {
                TrackPlaybackAuthority::Arrangement => {
                    instrument
                        .controllers
                        .segment(0, at, count, physical as u32, |time| time);
                    if !instrument.append_arrangement(
                        segment.start().0 + consumed as i64,
                        count,
                        physical as u32,
                    ) {
                        return None;
                    }
                }
                TrackPlaybackAuthority::Launcher { .. } => {
                    if let Some(index) = source
                        && let LauncherContent::Notes(notes) = &sources[index].content
                    {
                        if !instrument.controllers.empty() {
                            let rate = block.clock.sample_rate();
                            let cycle = notes.cycle_at(phase, rate, block.tempo);
                            instrument.controllers.segment(
                                sources[index].clip,
                                phase as i64,
                                count,
                                physical as u32,
                                |tick| notes.frame(cycle, tick, rate, block.tempo) as i64,
                            );
                        }
                        if !notes.append(
                            instrument,
                            phase,
                            count,
                            physical as u32,
                            block.clock.sample_rate(),
                            block.tempo,
                        ) {
                            return None;
                        }
                    } else {
                        return None;
                    }
                    if runtime.authority != TrackPlaybackAuthority::Arrangement {
                        runtime.phase = runtime.phase.saturating_add(count as u64);
                    }
                }
                TrackPlaybackAuthority::LauncherSilent => {}
            }
            consumed += count;
        }
        offset += segment.frames() as usize;
    }
    if cursor.normalize_exact_end() && runtime.authority == TrackPlaybackAuthority::Arrangement {
        runtime.cut = true;
    }
    Some(runtime)
}
