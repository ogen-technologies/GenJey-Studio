//! Sample-precise live/offline engine. No domain, Qt or I/O dependencies.
//!
//! Prepare and destroy plans on a control thread. An audio callback owns one
//! engine exclusively and supplies at most MAX_BLOCK_FRAMES stereo frames.
//! Every publication reserves one retirement credit, including stale plans.
//! Stop the backend before dropping either endpoint (their queues own heap).

pub mod capture;
pub use capture::{CaptureBlock, CaptureControl, CaptureReader, CaptureRt, capture_pair};
mod midi_capture;
pub use midi_capture::{MidiCaptureControl, MidiCaptureReader, MidiCaptureRt, midi_capture_pair};
mod launcher_sources;
pub use launcher_sources::{PreparedBeatNote, PreparedLauncherContent, PreparedLauncherSource};
mod eq_scope;
mod external;
mod instruments;
pub use external::{MidiSequencePort, PreparedController, SequenceMessage, SequencePacket};
mod live;
mod live_input;
mod midi_recording;
mod model;
mod pages;
mod performance;
mod performance_capture;
pub use pages::{MAX_PAGES, PAGE_FRAMES, PAGE_POOL_BYTES, PageReader, PreparedSource};
pub use performance::PreparedRegion;
pub use performance_capture::{CapturedRegion, PerformancePort};
mod playback;
mod recording_program;
mod routing;
mod source_block;
use recording_program::RecordingProgramState;
mod automation;
mod gestures;
pub use gestures::{AppliedGesture, ControlTarget, Gesture, GesturePort, PreparedInsertControl};
mod meters;
pub use meters::METER_CAPACITY;
mod tracks;
pub use automation::{PreparedAutomationLane, PreparedAutomationPoint};
pub use live_input::{LiveInputReceiver, LiveInputSender, LiveSafety, live_input_pair};
pub use model::{
    PreparedClip, PreparedConnection, PreparedEffect, PreparedInstrument, PreparedNote,
    PreparedRouting, PreparedSidechain, PreparedTrack, ProgramKey, RenderPlan, RoutingConnectionId,
    RoutingTap,
};

use rtrb::{Consumer, Producer, PushError, RingBuffer};
use studio_realtime_contracts::{
    AudioInput, BlockClock, CaptureChannels, EngineEpoch, EngineFrame, InputMonitorRoute,
    LiveFault, MAX_BLOCK_FRAMES, MAX_TRACKS, ProcessContext, ProcessStatus, ProjectRevision,
    TransportPosition,
};

/// The queues and callback iteration budget are fixed at construction.
pub const PUBLICATION_CAPACITY: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EngineMetrics {
    pub adopted_plans: u64,
    pub rejected_plans: u64,
    pub deferred_adoptions: u64,
    pub invalid_blocks: u64,
    /// Insert faults silence their own track and fail offline rendering.
    pub effect_failures: u64,
    pub rendered_clips: u64,
    pub missing_frames: u64,
    pub interval_nodes_visited: u64,
    pub live_packets: u64,
    pub live_rejected_packets: u64,
    pub live_cuts: u64,
    /// Number of instrument-blocks rejected before any sequenced event renders.
    pub sequence_overflows: u64,
}

/// Non-RT single producer. `publish` returns the entire prepared plan unchanged
/// on backpressure; the caller keeps the edit and can retry explicitly.
pub struct EngineController {
    incoming: Producer<RenderPlan>,
    retired: Consumer<RenderPlan>,
    meters: Consumer<studio_realtime_contracts::MeterSnapshot>,
    outstanding: usize,
}

impl EngineController {
    /// Nonblocking single consumer. Each window is delivered at most once.
    pub fn try_meters(&mut self) -> Option<studio_realtime_contracts::MeterSnapshot> {
        self.meters.pop().ok()
    }

    pub fn publish(&mut self, plan: RenderPlan) -> Result<(), RenderPlan> {
        if self.outstanding == PUBLICATION_CAPACITY || self.incoming.is_abandoned() {
            return Err(plan);
        }
        match self.incoming.push(plan) {
            Ok(()) => {
                self.outstanding += 1;
                Ok(())
            }
            Err(PushError::Full(plan)) => Err(plan),
        }
    }

    /// Drops all returned old/rejected plans on this control thread and releases
    /// their credits. This method must never be called from an audio callback.
    pub fn collect_retired(&mut self) -> usize {
        let mut count = 0;
        while let Ok(plan) = self.retired.pop() {
            drop(plan);
            count += 1;
        }
        self.outstanding = self.outstanding.saturating_sub(count);
        count
    }

    pub fn pending_publications(&self) -> usize {
        self.outstanding
    }
}

struct PublicationReceiver {
    incoming: Consumer<RenderPlan>,
    retired: Producer<RenderPlan>,
    meters: Box<meters::MeterPublisher>,
    // Defense against an unexpected queue error: retain ownership until a later
    // callback, never drop a returned payload in the error branch.
    pending_retirement: Option<RenderPlan>,
}

/// Construct both SPSC endpoints on the control thread; the engine may then be
/// moved to the callback owner. No `Arc<RenderPlan>` is shared between threads.
pub fn engine_pair(plan: RenderPlan) -> (EngineController, AudioEngine) {
    let (incoming_producer, incoming_consumer) = RingBuffer::new(PUBLICATION_CAPACITY);
    let (retired_producer, retired_consumer) = RingBuffer::new(PUBLICATION_CAPACITY);
    let (publisher, meters) = meters::MeterPublisher::pair(plan.playback_scope());
    let controller = EngineController {
        incoming: incoming_producer,
        retired: retired_consumer,
        meters,
        outstanding: 0,
    };
    let mut engine = AudioEngine::new(plan);
    engine.publications = Some(PublicationReceiver {
        incoming: incoming_consumer,
        retired: retired_producer,
        meters: publisher,
        pending_retirement: None,
    });
    (controller, engine)
}

pub struct AudioEngine {
    recording: Option<RecordingProgramState>,
    midi_countin: u64,
    metronome: Option<studio_dsp::metronome::Metronome>,
    metronome_control: studio_realtime_contracts::MetronomeControl,
    click_left: Box<[f32]>,
    click_right: Box<[f32]>,
    plan: RenderPlan,
    playback: playback::PlaybackRuntime,
    transport: TransportPosition,
    frame: EngineFrame,
    playing: bool,
    seek_buffer_left: u32,
    pages_requested: bool,
    loop_range: Option<(i64, i64)>,
    publications: Option<PublicationReceiver>,
    metrics: EngineMetrics,
    live_input: Option<LiveInputReceiver>,
    live: live::LiveState,
    input_monitor: Option<InputMonitorRoute>,
}

impl AudioEngine {
    pub fn new(plan: RenderPlan) -> Self {
        // Control thread only. All click tables and buffers precede activation.
        let metronome = studio_dsp::metronome::Metronome::prepare(
            &studio_realtime_contracts::ProcessSpec {
                sample_rate: plan.sample_rate(),
                max_block_frames: MAX_BLOCK_FRAMES,
                epoch: plan.epoch(),
            },
            plan.metronome_program(),
        )
        .ok();
        let playback = playback::PlaybackRuntime::new(&plan);
        Self {
            playback,
            recording: None,
            midi_countin: 0,
            metronome,
            metronome_control: studio_realtime_contracts::MetronomeControl::default(),
            click_left: vec![0.0; MAX_BLOCK_FRAMES].into_boxed_slice(),
            click_right: vec![0.0; MAX_BLOCK_FRAMES].into_boxed_slice(),
            plan,
            transport: TransportPosition(0),
            frame: EngineFrame(0),
            playing: false,
            seek_buffer_left: 0,
            pages_requested: false,
            loop_range: None,
            publications: None,
            metrics: EngineMetrics::default(),
            live_input: None,
            live: live::LiveState::default(),
            input_monitor: None,
        }
    }

    /// Dedicated offline engine. Retain the exact master addends in the
    /// existing track scratch after all processors, buses and detectors run.
    pub fn for_stem_render(plan: RenderPlan) -> Self {
        let mut engine = Self::new(plan);
        if let Some(pipeline) = &mut engine.plan.tracks {
            pipeline.stem_frames = Some(0);
        }
        engine
    }

    /// Borrow the last valid nonempty block in summation order. Solo and
    /// effective mute gates are applied. Ordinary engines retain no stems.
    pub fn master_contributions(&self) -> impl Iterator<Item = (u64, &[f32], &[f32])> {
        self.plan.tracks.iter().flat_map(|pipeline| {
            pipeline
                .routing
                .master_contributions(&pipeline.tracks, pipeline.stem_frames.unwrap_or(0))
        })
    }

    /// Control-side analysis of an ordinary offline engine's last block.
    /// These are insert outputs before faders, routing gates and master PDC.
    /// A stem engine reuses the same scratch, so cannot expose this tap.
    pub fn post_insert_block(&self, frames: usize) -> impl Iterator<Item = (u64, &[f32], &[f32])> {
        self.plan
            .tracks
            .iter()
            .filter(|p| p.stem_frames.is_none())
            .flat_map(move |p| {
                p.tracks.iter().filter_map(move |track| {
                    Some((
                        track.id,
                        track.left.get(..frames)?,
                        track.right.get(..frames)?,
                    ))
                })
            })
    }

    /// Same measurements as the realtime meter, for each offline block.
    pub fn compressor_peaks(
        &self,
    ) -> impl Iterator<Item = studio_realtime_contracts::CompressorMeter> {
        self.plan.tracks.iter().flat_map(|p| {
            p.tracks
                .iter()
                .flat_map(|t| t.compressor_peaks().map(|(_, reading)| reading))
        })
    }

    /// Offline block inspection. Each external detector has its own tap,
    /// gain, mute, PDC and automation. Reuse its actual stereo input.
    /// Yields the device, source track and peak for the last block.
    pub fn sidechain_peaks(&self, frames: usize) -> impl Iterator<Item = (u64, u64, f32)> {
        self.plan
            .tracks
            .iter()
            .flat_map(move |p| p.routing.detector_peaks(frames))
    }

    pub fn metronome_available(&self) -> bool {
        self.metronome.is_some()
    }
    pub fn metronome_control(&self) -> studio_realtime_contracts::MetronomeControl {
        self.metronome_control
    }
    /// Audio-owned Copy update. Enabling fails explicitly if preparation failed.
    pub fn set_metronome(&mut self, control: studio_realtime_contracts::MetronomeControl) -> bool {
        if control.enabled() && self.metronome.is_none() {
            return false;
        }
        self.metronome_control = control;
        true
    }

    /// Control-thread only, before moving the engine into a callback. Offline
    /// engines never attach this ingress. A second endpoint is returned intact.
    pub fn attach_live_input(&mut self, input: LiveInputReceiver) -> Result<(), LiveInputReceiver> {
        if self.live_input.is_some()
            || self.frame.0 != 0
            || self.playing
            || input.session == 0
            || input.epoch != self.epoch()
            || input.sample_rate != self.sample_rate()
        {
            return Err(input);
        }
        self.live_input = Some(input);
        Ok(())
    }

    pub fn play(&mut self, playing: bool) {
        if !playing {
            if let Some(port) = &mut self.plan.playback.gestures {
                port.stop_monitor();
            }
            self.plan.stop_output();
            self.cancel_recording_program();
        }
        if playing && !self.playing && self.plan.playback.pages.is_some() {
            self.seek_buffer_left = self.sample_rate() / 10;
        }
        self.playing = playing;
    }

    /// Seeking preserves play/pause state, resets sequenced voices/tails and
    /// chases notes crossing the destination at the next rendered sample.
    /// Negative pre-roll remains silent before frame zero.
    pub fn seek(&mut self, position: TransportPosition) {
        self.cancel_recording_program();
        self.cancel_playback_requests(studio_realtime_contracts::PlaybackRejection::Seek);
        self.plan.stop_output();
        self.transport = position;
        if let Some(bank) = &mut self.plan.playback.pages {
            bank.seek();
            self.seek_buffer_left = self.sample_rate() / 10;
        }
        self.reset_instruments();
        self.reset_effects();
    }

    /// Non-positive/overflowing loop ranges disable looping. A loop may be one
    /// frame long; callback segmentation remains bounded by the block size.
    pub fn set_loop(&mut self, range: Option<(i64, i64)>) {
        let next = range
            .filter(|&(start, end)| start >= 0 && end > start && end.checked_sub(start).is_some());
        if next != self.loop_range {
            self.cancel_recording_program();
            self.cancel_playback_requests(
                studio_realtime_contracts::PlaybackRejection::LoopChanged,
            );
        }
        self.loop_range = next;
    }

    pub fn position(&self) -> TransportPosition {
        self.transport
    }
    pub fn revision(&self) -> ProjectRevision {
        self.plan.revision
    }
    pub fn sample_rate(&self) -> u32 {
        self.plan.sample_rate
    }
    pub fn epoch(&self) -> EngineEpoch {
        self.plan.epoch
    }
    pub fn engine_frame(&self) -> EngineFrame {
        self.frame
    }
    pub fn has_loop(&self) -> bool {
        self.loop_range.is_some()
    }
    pub fn loop_range(&self) -> Option<studio_realtime_contracts::CaptureLoop> {
        self.loop_range
            .map(|(start, end)| studio_realtime_contracts::CaptureLoop {
                start: TransportPosition(start),
                end: TransportPosition(end),
            })
    }
    /// Pure preview. No voices, input events, transport or processors are changed.
    pub fn capture_timeline(
        &self,
        frames: u32,
        pass_start: u8,
    ) -> Result<
        studio_realtime_contracts::CaptureTimeline,
        studio_realtime_contracts::CaptureTimelineError,
    > {
        if frames != 0
            && (!self.playing
                || self
                    .recording
                    .is_some_and(|state| state.remaining_countin != 0))
        {
            // Legacy maps cannot represent a held prefix. Planned capture uses
            // preview_block and builds only its actual raw window.
            return Err(studio_realtime_contracts::CaptureTimelineError::NotPlaying);
        }
        studio_realtime_contracts::CaptureTimeline::for_block(
            self.position(),
            self.loop_range(),
            frames,
            pass_start,
        )
    }
    pub fn accepts_audio_input(&self, id: u64) -> bool {
        self.plan.tracks.as_ref().is_some_and(|tracks| {
            tracks
                .tracks
                .iter()
                .any(|track| track.id == id && track.accepts_audio_input)
        })
    }
    /// Callback/control owner only. Selection never changes this route.
    pub fn set_input_monitor(
        &mut self,
        route: Option<InputMonitorRoute>,
    ) -> Result<(), &'static str> {
        if route.is_some_and(|route| !self.accepts_audio_input(route.track)) {
            return Err("Monitoring target is not an audio track");
        }
        self.input_monitor = route;
        Ok(())
    }
    pub fn input_monitor(&self) -> Option<InputMonitorRoute> {
        self.input_monitor
    }
    pub fn is_playing(&self) -> bool {
        self.playing
    }
    pub fn metrics(&self) -> EngineMetrics {
        EngineMetrics {
            live_packets: self.live.consumed,
            live_rejected_packets: self.live.rejected,
            live_cuts: self.live.cuts,
            ..self.metrics
        }
    }

    /// RT-only after initialization. Adopt plans at the block boundary even
    /// when paused. Outputs are additive stereo mix, without a master limiter.
    /// Invalid dimensions silence at most MAX_BLOCK_FRAMES samples per channel,
    /// reset instruments and leave transport/frame unchanged. An oversized
    /// suffix is outside the host contract and remains untouched.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.adopt_publications();
        self.process_current(left, right);
    }
    /// Render only the already adopted plan, with the same bounded block/error
    /// contract as `process`. JACK first calls `process([],[])` at the boundary,
    /// applies tagged transport against that revision, then renders this method.
    /// Publications arriving between those calls wait for the next boundary.
    pub fn process_current(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.process_input_current(left, right, None);
    }
    /// Input is copied into the selected audio track before inserts, even paused.
    pub fn process_input_current(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        input: Option<AudioInput<'_>>,
    ) {
        // Empty process is also the native plan-adoption seam. It must not
        // cancel/reset an active recording before the backend sees its clock.
        if left.is_empty() && right.is_empty() {
            return;
        }
        let Ok(frames) = u32::try_from(left.len()) else {
            self.invalid_block(left, right);
            return;
        };
        // Unclocked listening only. Native recording always supplies an
        // explicit block clock and bypasses this short start-up buffer.
        let hold = left.len() == right.len() && self.buffer_seek(frames);
        if hold {
            self.playing = false;
        }
        match self.preview_block(frames) {
            Ok(clock) => {
                self.process_clocked_input_current(left, right, input, clock);
            }
            Err(_) => self.invalid_block(left, right),
        }
        self.pages_requested = false;
        if hold {
            self.playing = true;
        }
    }
    fn invalid_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let invalidated_serial = self.live_input.as_ref().map(|input| input.safety.serial());
        let left_end = left.len().min(MAX_BLOCK_FRAMES);
        let right_end = right.len().min(MAX_BLOCK_FRAMES);
        left[..left_end].fill(0.0);
        right[..right_end].fill(0.0);
        self.cancel_recording_program();
        self.reset_instruments();
        self.reset_effects();
        if let Some(input) = &self.live_input {
            self.live.cut_at(
                input,
                &mut self.plan,
                LiveFault::InvalidEvent,
                invalidated_serial.unwrap_or(0),
            );
        }
        self.metrics.invalid_blocks = self.metrics.invalid_blocks.saturating_add(1);
    }
    fn render_clocked_block(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        input: Option<AudioInput<'_>>,
        clock: BlockClock,
        capture: Option<&mut MidiCaptureRt>,
    ) {
        left.fill(0.0);
        right.fill(0.0);
        let mut live_failed = false;
        let block_frame = self.frame;
        self.frame.0 = self.frame.0.saturating_add(left.len() as u64);
        if left.is_empty() {
            return;
        }
        if let Some(input) = &mut self.live_input {
            self.live.begin_block(input, &mut self.plan);
        }
        if let Some(capture) = capture {
            self.observe_midi_capture(clock, capture);
        }
        let fx_context = ProcessContext {
            engine_frame: block_frame,
            transport: self.transport,
            sample_rate: self.plan.sample_rate,
        };
        if let Some(tracks) = &mut self.plan.tracks {
            for track in &mut tracks.tracks {
                track.clear(left.len());
            }
        }
        if let (Some(route), Some(input), Some(tracks)) =
            (self.input_monitor, input, &mut self.plan.tracks)
        {
            if input.left.len() == left.len()
                && input.right.len() == left.len()
                && input
                    .left
                    .iter()
                    .chain(input.right)
                    .all(|sample| sample.is_finite())
            {
                if let Some(track) = tracks
                    .tracks
                    .iter_mut()
                    .find(|track| track.id == route.track && track.accepts_audio_input)
                {
                    for n in 0..left.len() {
                        let sample = match route.channels {
                            CaptureChannels::MonoLeft => [input.left[n]; 2],
                            CaptureChannels::MonoRight => [input.right[n]; 2],
                            CaptureChannels::Stereo => [input.left[n], input.right[n]],
                        };
                        track.left[n] += sample[0];
                        track.right[n] += sample[1];
                    }
                }
            } else {
                self.metrics.invalid_blocks = self.metrics.invalid_blocks.saturating_add(1);
            }
        }
        self.plan.apply_gestures(clock, self.metrics.missing_frames);
        live_failed |= self.render_source_block(left, right, clock);
        if live_failed && let Some(input) = &self.live_input {
            self.live
                .cut(input, &mut self.plan, LiveFault::InvalidEvent);
        }
        self.finish_tracks(&fx_context, left, right, clock);
    }

    fn reset_instruments(&mut self) {
        for instrument in &mut self.plan.instruments {
            instrument.reset_at(self.transport.0);
        }
    }

    fn reset_effects(&mut self) {
        if let Some(tracks) = &mut self.plan.tracks {
            tracks.reset();
        }
    }
    fn finish_tracks(
        &mut self,
        context: &ProcessContext,
        left: &mut [f32],
        right: &mut [f32],
        clock: BlockClock,
    ) {
        let meters = self
            .publications
            .as_mut()
            .map(|receiver| receiver.meters.begin(self.plan.playback_scope()));
        if let Some(tracks) = &mut self.plan.tracks {
            let failures = tracks.finish(
                context,
                left,
                right,
                clock,
                meters,
                self.plan.playback.gestures.as_ref().and_then(|p| p.active),
            );
            self.metrics.invalid_blocks = self.metrics.invalid_blocks.saturating_add(failures);
            self.metrics.effect_failures = self.metrics.effect_failures.saturating_add(failures);
        }
        if let Some(receiver) = &mut self.publications {
            receiver.meters.finish(self.frame, left, right);
        }
        let held = clock.held_frames() as usize;
        if let Some(port) = &mut self.plan.playback.gestures {
            port.listen(
                clock.playing() && held < left.len(),
                &mut left[held..],
                &mut right[held..],
            );
        }
        // Listening only, after the one full-block musical graph. Count-in is
        // forced at the confirmed runtime level; normal listening follows it.
        if !clock.playing() {
            return;
        }
        if held != 0 {
            self.add_click(
                left,
                right,
                0,
                held,
                ProcessContext {
                    engine_frame: clock.engine_start(),
                    transport: clock.virtual_start(),
                    sample_rate: clock.sample_rate(),
                },
                None,
            );
        }
        if self.metronome_control.enabled() && held < left.len() {
            self.add_click(
                left,
                right,
                held,
                left.len(),
                ProcessContext {
                    engine_frame: EngineFrame(clock.engine_start().0 + held as u64),
                    transport: clock.transport_start(),
                    sample_rate: clock.sample_rate(),
                },
                clock.loop_range(),
            );
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn add_click(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        start: usize,
        end: usize,
        context: ProcessContext,
        range: Option<studio_realtime_contracts::CaptureLoop>,
    ) {
        let Some(metronome) = &mut self.metronome else {
            return;
        };
        metronome.set_program(self.plan.metronome_program());
        let status = metronome.render(
            &context,
            &mut studio_realtime_contracts::AudioBlock {
                left: &mut self.click_left[start..end],
                right: &mut self.click_right[start..end],
            },
            range,
        );
        if status == ProcessStatus::Ok {
            let gain = self.metronome_control.gain();
            for n in start..end {
                left[n] += self.click_left[n] * gain;
                right[n] += self.click_right[n] * gain;
            }
        } else {
            self.metrics.invalid_blocks = self.metrics.invalid_blocks.saturating_add(1);
        }
    }

    fn adopt_publications(&mut self) {
        let Some(receiver) = &mut self.publications else {
            return;
        };
        if let Some(pending) = receiver.pending_retirement.take()
            && let Err(PushError::Full(pending)) = receiver.retired.push(pending)
        {
            receiver.pending_retirement = Some(pending);
            self.metrics.deferred_adoptions = self.metrics.deferred_adoptions.saturating_add(1);
            return;
        }
        for _ in 0..PUBLICATION_CAPACITY {
            if receiver.retired.is_full() {
                if !receiver.incoming.is_empty() {
                    self.metrics.deferred_adoptions =
                        self.metrics.deferred_adoptions.saturating_add(1);
                }
                break;
            }
            let Ok(mut next) = receiver.incoming.pop() else {
                break;
            };
            let returned = if next.epoch == self.plan.epoch
                && next.sample_rate == self.plan.sample_rate
                && next.revision > self.plan.revision
            {
                if let Some(input) = &self.live_input {
                    self.live.plan_change(input, &mut self.plan, &next);
                }
                let clock_changed = self.plan.metronome_program() != next.metronome_program();
                let tempo_changed = self.plan.metronome_program().tempo_milli_bpm()
                    != next.metronome_program().tempo_milli_bpm();
                self.playback.cancel(if clock_changed {
                    studio_realtime_contracts::PlaybackRejection::ClockChanged
                } else {
                    studio_realtime_contracts::PlaybackRejection::StaleRevision
                });
                self.playback.remap(&next, tempo_changed);
                self.metrics.adopted_plans = self.metrics.adopted_plans.saturating_add(1);
                // Prepared instruments are sorted by track. Compatible DSP
                // state is swapped into the new plan without shared ownership.
                for instrument in &mut next.instruments {
                    let previous = self
                        .plan
                        .instruments
                        .binary_search_by_key(&instrument.prepared.track_id, |old| {
                            old.prepared.track_id
                        })
                        .ok()
                        .map(|index| &mut self.plan.instruments[index]);
                    if let Some(previous) = previous
                        && previous.prepared.device_id == instrument.prepared.device_id
                        && previous.prepared.program_key == instrument.prepared.program_key
                    {
                        instrument.take_compatible_state(previous, self.transport.0);
                    } else {
                        instrument.reset_at(self.transport.0);
                    }
                }
                if let (Some(next_tracks), Some(previous_tracks)) =
                    (&mut next.tracks, &mut self.plan.tracks)
                {
                    next_tracks.take_compatible_state(previous_tracks);
                }
                if self.input_monitor.is_some_and(|route| {
                    !next.tracks.as_ref().is_some_and(|tracks| {
                        tracks
                            .tracks
                            .iter()
                            .any(|track| track.id == route.track && track.accepts_audio_input)
                    })
                }) {
                    self.input_monitor = None;
                }
                std::mem::replace(&mut self.plan, next)
            } else {
                self.metrics.rejected_plans = self.metrics.rejected_plans.saturating_add(1);
                next
            };
            if let Err(PushError::Full(returned)) = receiver.retired.push(returned) {
                receiver.pending_retirement = Some(returned);
                self.metrics.deferred_adoptions = self.metrics.deferred_adoptions.saturating_add(1);
                break;
            }
        }
    }
}

/// In-order traversal gives identical summation order for every sample,
/// independent of callback size. Recursive depth is bounded by MAX_CLIPS.
#[allow(clippy::too_many_arguments)]
fn mix_node(
    manual: Option<Gesture>,
    bank: Option<&pages::PageBank>,
    clips: &[model::ClipUnit],
    nodes: &[model::IntervalNode],
    tracks: &mut Option<Box<tracks::TrackPipeline>>,
    index: usize,
    start: i64,
    end: i64,
    left: &mut [f32],
    right: &mut [f32],
    output_offset: usize,
    metrics: &mut EngineMetrics,
    authorities: &[playback::TrackRuntime; MAX_TRACKS],
) {
    let node = &nodes[index];
    metrics.interval_nodes_visited = metrics.interval_nodes_visited.saturating_add(1);
    if node.max_end <= start {
        return;
    }
    if let Some(child) = node.left {
        mix_node(
            manual,
            bank,
            clips,
            nodes,
            tracks,
            child,
            start,
            end,
            left,
            right,
            output_offset,
            metrics,
            authorities,
        );
    }
    let unit = &clips[node.clip];
    if unit.clip.start_frame >= end {
        return;
    }
    if !unit.clip.muted
        && unit.end > start
        && playback::PlaybackRuntime::track_index(authorities, unit.clip.track_id).is_none_or(
            |index| {
                authorities[index].authority
                    == studio_realtime_contracts::TrackPlaybackAuthority::Arrangement
            },
        )
    {
        let intersection_start = start.max(unit.clip.start_frame);
        let intersection_end = end.min(unit.end);
        let output_start = (intersection_start - start) as usize;
        let count = (intersection_end - intersection_start) as usize;
        let local_start = (intersection_start - unit.clip.start_frame) as u64;
        metrics.rendered_clips = metrics.rendered_clips.saturating_add(1);
        for offset in 0..count {
            let local = local_start + offset as u64;
            let source = unit.clip.source_offset
                + if unit.clip.reverse {
                    unit.clip.length_frames - 1 - local
                } else {
                    local
                };
            let sample = unit.clip.samples.sample(bank, source as usize, metrics);
            let fade = unit.clip.fade_at(local);
            let level = unit.level(local, manual);
            if let (Some(tracks), Some(track)) = (tracks.as_mut(), unit.track_index) {
                tracks.tracks[track].left[output_offset + output_start + offset] +=
                    sample[0] * level[0] * fade;
                tracks.tracks[track].right[output_offset + output_start + offset] +=
                    sample[1] * level[1] * fade;
            } else {
                left[output_start + offset] += sample[0] * level[0] * fade;
                right[output_start + offset] += sample[1] * level[1] * fade;
            }
        }
    }
    if let Some(child) = node.right {
        mix_node(
            manual,
            bank,
            clips,
            nodes,
            tracks,
            child,
            start,
            end,
            left,
            right,
            output_offset,
            metrics,
            authorities,
        );
    }
}
