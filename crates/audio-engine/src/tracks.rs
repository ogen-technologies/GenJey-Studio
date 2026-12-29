//! Prepared track scratch, inserts and routing. All DSP ownership is exclusive.
use crate::automation::PreviewRamp;
use crate::model::{
    PreparedConnection, PreparedEffect, PreparedRouting, PreparedTrack, RoutingConnectionId,
    RoutingTap,
};
use crate::routing::{MAX_PATH_LATENCY, RoutingProgram, StereoDelay};
use studio_dsp::pan_coefficients;
use studio_realtime_contracts::{
    AudioBlock, CompressorMeter, EffectControlParameter, MAX_BLOCK_FRAMES, MAX_EFFECT_MEMORY_BYTES,
    MeterSnapshot, ProcessContext, ProcessStatus,
};

/// One control-allocated owner keeps the public RenderPlan transfer small.
#[derive(Debug)]
pub(crate) struct TrackPipeline {
    pub tracks: Vec<TrackUnit>,
    pub eq_scope: Option<crate::eq_scope::Sender>,
    dry_left: Vec<f32>,
    dry_right: Vec<f32>,
    pub routing: RoutingProgram,
    pub stem_frames: Option<usize>,
    pub base_end: i64,
    musical_end: i64,
    sample_rate: u32,
}
impl TrackPipeline {
    pub fn prepare(
        tracks: Vec<PreparedTrack>,
        base_end: i64,
        musical_end: i64,
        sample_rate: u32,
    ) -> Result<Self, String> {
        let tracks: Vec<_> = tracks
            .into_iter()
            .map(TrackUnit::prepare)
            .collect::<Result<_, _>>()?;
        let routing = RoutingProgram::prepare(
            &tracks,
            PreparedRouting {
                sidechains: vec![],
                bus_tracks: vec![],
                connections: tracks
                    .iter()
                    .map(|track| PreparedConnection {
                        id: RoutingConnectionId::Main(track.id),
                        source: track.id,
                        destination: None,
                        gain: 1.0,
                        tap: RoutingTap::PostFader,
                        enabled: true,
                    })
                    .collect(),
            },
            false,
        )?;
        let pipeline = Self {
            eq_scope: None,
            tracks,
            routing,
            stem_frames: None,
            dry_left: vec![0.0; MAX_BLOCK_FRAMES],
            dry_right: vec![0.0; MAX_BLOCK_FRAMES],
            base_end,
            musical_end,
            sample_rate,
        };
        pipeline.validate_memory()?;
        Ok(pipeline)
    }
    pub fn configure_automation(
        &mut self,
        lanes: Vec<crate::PreparedAutomationLane>,
    ) -> Result<(), String> {
        if lanes.len() > 128
            || lanes.iter().map(|l| l.points.len()).sum::<usize>() > 100_000
            || lanes
                .iter()
                .any(|l| !self.tracks.iter().any(|t| t.id == l.track))
            || self.tracks.iter().any(|t| t.automation.is_some())
        {
            return Err("Invalid automation dimensions, target or repeated configuration".into());
        }
        let mut grouped =
            std::collections::BTreeMap::<u64, Vec<crate::PreparedAutomationLane>>::new();
        for lane in lanes {
            grouped.entry(lane.track).or_default().push(lane);
        }
        for (index, track) in self.tracks.iter_mut().enumerate() {
            {
                let lanes = grouped.remove(&track.id).unwrap_or_default();
                track.automation = Some(crate::automation::TrackAutomation::prepare(
                    track.base_gain,
                    track.base_pan,
                    self.routing.outputs[index],
                    lanes,
                    self.sample_rate,
                )?);
            }
        }
        self.routing.configure_automation(&self.tracks);
        self.validate_memory()
    }
    pub fn configure_routing(&mut self, routing: PreparedRouting) -> Result<(), String> {
        if self.routing.custom {
            return Err("Routing was already explicitly prepared".into());
        }
        let buses = routing.bus_tracks.clone();
        let next = RoutingProgram::prepare(&self.tracks, routing, true)?;
        let source_delays: Vec<_> = self
            .tracks
            .iter()
            .zip(&next.arrivals)
            .map(|(track, n)| StereoDelay::new(if buses.contains(&track.id) { 0 } else { *n }))
            .collect();
        let source_bytes: usize = source_delays.iter().map(StereoDelay::bytes).sum();
        let total = self
            .effect_memory_bytes()
            .checked_add(self.dry_memory_bytes())
            .and_then(|n| n.checked_add(next.memory_bytes()))
            .and_then(|n| n.checked_add(source_bytes))
            .ok_or("Routing memory overflows")?;
        if total > MAX_EFFECT_MEMORY_BYTES {
            return Err("Effects and alignment rings exceed 64 MiB".into());
        }
        self.routing = next;
        for (track, delay) in self.tracks.iter_mut().zip(source_delays) {
            track.source_delay = delay;
        }
        Ok(())
    }
    fn effect_memory_bytes(&self) -> usize {
        self.tracks
            .iter()
            .flat_map(|track| &track.effects)
            .map(|effect| effect.prepared.memory_bytes)
            .sum()
    }
    fn dry_memory_bytes(&self) -> usize {
        self.tracks
            .iter()
            .flat_map(|track| &track.effects)
            .map(|effect| effect.dry_delay.bytes())
            .sum()
    }
    pub fn routing_memory_bytes(&self) -> usize {
        self.tracks
            .iter()
            .flat_map(|t| &t.effects)
            .filter_map(|e| e.control.as_ref())
            .map(|c| c.bytes())
            .sum::<usize>()
            + self.dry_memory_bytes()
            + self
                .tracks
                .iter()
                .filter_map(|t| t.automation.as_ref())
                .map(|a| a.bytes())
                .sum::<usize>()
            + self.routing.memory_bytes()
            + self
                .tracks
                .iter()
                .map(|t| t.source_delay.bytes())
                .sum::<usize>()
    }
    pub(crate) fn memory_bytes(&self) -> usize {
        self.effect_memory_bytes()
            + self.routing_memory_bytes()
            + (self.dry_left.capacity() + self.dry_right.capacity()) * std::mem::size_of::<f32>()
            + self
                .tracks
                .iter()
                .map(|track| {
                    (track.left.capacity() + track.right.capacity()) * std::mem::size_of::<f32>()
                })
                .sum::<usize>()
    }
    fn validate_memory(&self) -> Result<(), String> {
        let total = self
            .effect_memory_bytes()
            .checked_add(self.routing_memory_bytes())
            .ok_or("Routing memory overflows")?;
        if total > MAX_EFFECT_MEMORY_BYTES {
            return Err("Effects and alignment rings exceed 64 MiB".into());
        }
        Ok(())
    }
    pub fn end_frame(&self) -> i64 {
        let seconds = self
            .tracks
            .iter()
            .map(TrackUnit::release_limit_seconds)
            .max()
            .unwrap_or(10);
        let limit = i64::from(self.sample_rate) * i64::from(seconds);
        self.base_end
            .saturating_add(self.routing.tail_frames.min(limit as u64) as i64)
            .min(self.musical_end.saturating_add(limit))
    }
    pub fn reset(&mut self) {
        for track in &mut self.tracks {
            track.reset();
        }
        self.routing.reset();
    }
    pub fn take_compatible_state(&mut self, previous: &mut Self) {
        for track in &mut self.tracks {
            if let Ok(index) = previous
                .tracks
                .binary_search_by_key(&track.id, |old| old.id)
            {
                track.take_compatible_state(
                    &mut previous.tracks[index],
                    &self.routing,
                    &previous.routing,
                );
            }
        }
        self.routing
            .take_compatible_state(&mut previous.routing, &self.tracks, &previous.tracks);
    }
    /// Every track processor runs once per hardware block in stable DAG order.
    pub fn finish(
        &mut self,
        context: &ProcessContext,
        left: &mut [f32],
        right: &mut [f32],
        clock: studio_realtime_contracts::BlockClock,
        mut meters: Option<&mut MeterSnapshot>,
        manual: Option<crate::Gesture>,
    ) -> u64 {
        for track in &mut self.tracks {
            if let Some(automation) = &mut track.automation {
                let live = manual.and_then(|m| match m.target {
                    crate::ControlTarget::Track(id, p) if id == track.id => m.value.map(|v| (p, v)),
                    _ => None,
                });
                automation.evaluate(clock, live);
            }
        }
        let mut tap = self
            .eq_scope
            .as_mut()
            .and_then(|scope| scope.begin(clock.playing()).then_some(scope));
        let mut failures = 0;
        for position in 0..self.routing.order.len() {
            let index = self.routing.order[position];
            self.tracks[index].align_source(left.len());
            self.routing
                .mix_bus(index, &mut self.tracks, left.len(), meters.as_deref_mut());
            self.routing
                .prepare_detectors(index, &self.tracks, left.len());
            for fx in &mut self.tracks[index].effects {
                if let Some(control) = &mut fx.control {
                    let live = manual
                        .filter(|v| v.target == crate::ControlTarget::Insert(fx.prepared.device_id))
                        .and_then(|v| v.value);
                    control.evaluate(clock, live);
                }
            }
            if self.tracks[index].finish(
                context,
                left.len(),
                &mut self.dry_left,
                &mut self.dry_right,
                &self.routing,
                tap.as_deref_mut(),
            ) == ProcessStatus::InvalidBlock
            {
                failures += 1;
            } else if let Some(snapshot) = meters.as_deref_mut() {
                for (slot, reading) in self.tracks[index].compressor_peaks() {
                    if let Some(dest) = snapshot.compressors[index].get_mut(slot) {
                        dest.merge(reading);
                    }
                }
            }
        }
        if let Some(frames) = &mut self.stem_frames {
            self.routing
                .mix_master::<true>(&mut self.tracks, left, right, meters);
            *frames = left.len();
        } else {
            self.routing
                .mix_master::<false>(&mut self.tracks, left, right, meters);
        }
        if left
            .iter()
            .chain(right.iter())
            .any(|sample| !sample.is_finite())
        {
            left.fill(0.0);
            right.fill(0.0);
            self.reset();
            failures += 1;
        }
        failures
    }
}

const BYPASS_FRAMES: f32 = 64.0;
#[derive(Debug)]
struct EffectUnit {
    prepared: PreparedEffect,
    wet: f32,
    control: Option<Box<InsertControl>>,
    dry_delay: StereoDelay,
}
#[derive(Debug)]
pub(crate) struct TrackUnit {
    pub id: u64,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub channel_gain: [f32; 2],
    pub automation: Option<crate::automation::TrackAutomation>,
    base_gain: f32,
    base_pan: f32,
    pub muted: bool,
    pub accepts_audio_input: bool,
    pub valid_output: bool,
    pub latency_frames: u32,
    pub tail_frames: u64,
    pub extended_release: bool,
    effects: Vec<EffectUnit>,
    source_delay: StereoDelay,
}
impl TrackUnit {
    pub fn compressor_peaks(&self) -> impl Iterator<Item = (usize, CompressorMeter)> {
        self.effects
            .iter()
            .enumerate()
            .filter_map(|(slot, effect)| {
                let fx = &effect.prepared;
                if fx.bypassed || !fx.accepts_sidechain {
                    return None;
                }
                let [detector, gain] = fx.processor.compressor_levels()?;
                Some((
                    slot,
                    CompressorMeter {
                        device: fx.device_id,
                        detector,
                        gain,
                    },
                ))
            })
    }

    pub fn release_limit_seconds(&self) -> u32 {
        if self.extended_release {
            studio_realtime_contracts::MAX_RELEASE_SECONDS
        } else {
            10
        }
    }

    pub fn prepare(track: PreparedTrack) -> Result<Self, String> {
        let latency_frames = track
            .effects
            .iter()
            .try_fold(0u32, |latency, effect| {
                latency
                    .checked_add(effect.latency_frames)
                    .filter(|n| *n <= MAX_PATH_LATENCY)
            })
            .ok_or("Track latency exceeds 8192 frames")?;
        let extended_release = track
            .effects
            .iter()
            .any(|e| !e.bypassed && e.tail_frames > 0 && e.processor.extended_release());
        let tail_frames = track
            .effects
            .iter()
            .filter(|effect| !effect.bypassed)
            .map(|effect| effect.tail_frames)
            .sum();
        Ok(Self {
            id: track.track_id,
            left: vec![0.0; MAX_BLOCK_FRAMES],
            right: vec![0.0; MAX_BLOCK_FRAMES],
            channel_gain: pan_coefficients(track.pan).map(|gain| gain * track.gain),
            base_gain: track.gain,
            base_pan: track.pan,
            automation: None,
            muted: track.muted,
            accepts_audio_input: track.accepts_audio_input,
            valid_output: true,
            source_delay: StereoDelay::new(0),
            latency_frames,
            tail_frames,
            extended_release,
            effects: track
                .effects
                .into_iter()
                .map(|prepared| EffectUnit {
                    control: None,
                    wet: if prepared.bypassed { 0.0 } else { 1.0 },
                    dry_delay: StereoDelay::new(prepared.latency_frames),
                    prepared,
                })
                .collect(),
        })
    }
    pub fn clear(&mut self, frames: usize) {
        self.left[..frames].fill(0.0);
        self.right[..frames].fill(0.0);
        self.valid_output = true;
    }
    pub fn reset(&mut self) {
        self.source_delay.reset();
        if let Some(automation) = &mut self.automation {
            automation.reset();
        }
        for effect in &mut self.effects {
            if let Some(c) = &mut effect.control {
                c.delay.reset();
                c.initial = c.preview.base;
                c.remaining = 0;
            }
            effect.prepared.processor.reset();
            effect.dry_delay.reset();
        }
    }
    pub fn take_compatible_state(
        &mut self,
        previous: &mut Self,
        routing: &RoutingProgram,
        old_routing: &RoutingProgram,
    ) {
        if self.source_delay.frames() == previous.source_delay.frames() {
            std::mem::swap(&mut self.source_delay, &mut previous.source_delay);
        }
        if let Some(current) = &mut self.automation {
            if let Some(old) = &mut previous.automation {
                current.take_history(old);
            } else {
                current.initial = previous.channel_gain;
            }
        }
        for effect in &mut self.effects {
            if let Some(old) = previous.effects.iter_mut().find(|old| {
                old.prepared.device_id == effect.prepared.device_id
                    && old.prepared.latency_frames == effect.prepared.latency_frames
                    && routing.detector_key(effect.prepared.device_id)
                        == old_routing.detector_key(old.prepared.device_id)
            }) {
                let retained = old.prepared.program_key == effect.prepared.program_key;
                if retained {
                    studio_dsp::clear_eq_preview(&mut *old.prepared.processor);
                    std::mem::swap(&mut effect.prepared.processor, &mut old.prepared.processor);
                } else if !effect
                    .prepared
                    .processor
                    .take_tail(&mut *old.prepared.processor)
                {
                    continue;
                }
                std::mem::swap(&mut effect.dry_delay, &mut old.dry_delay);
                if let (Some(a), Some(b)) = (&mut effect.control, &mut old.control) {
                    a.take_history(b, retained);
                }
                effect.wet = old.wet;
            }
        }
    }
    pub fn align_source(&mut self, frames: usize) {
        if self.left[..frames]
            .iter()
            .chain(&self.right[..frames])
            .any(|n| !n.is_finite())
        {
            self.clear(frames);
            self.reset();
            self.valid_output = false;
            return;
        }
        for sample in 0..frames {
            let output = self
                .source_delay
                .sample([self.left[sample], self.right[sample]]);
            self.left[sample] = output[0];
            self.right[sample] = output[1];
        }
    }
    /// Control-only device admission; prefix delay locates its detector input.
    pub fn sidechain_input(&self, device: u64) -> Option<(u32, bool)> {
        let mut prefix = 0;
        for effect in &self.effects {
            if effect.prepared.device_id == device {
                return Some((prefix, effect.prepared.accepts_sidechain));
            }
            prefix += effect.prepared.latency_frames;
        }
        None
    }
    /// Bypass remains fed and blends against a dry input aligned to DSP latency.
    pub fn finish(
        &mut self,
        context: &ProcessContext,
        frames: usize,
        dry_left: &mut [f32],
        dry_right: &mut [f32],
        routing: &RoutingProgram,
        mut tap: Option<&mut crate::eq_scope::Sender>,
    ) -> ProcessStatus {
        if !self.valid_output
            || self.left[..frames]
                .iter()
                .chain(&self.right[..frames])
                .any(|sample| !sample.is_finite())
        {
            self.clear(frames);
            self.reset();
            self.valid_output = false;
            return ProcessStatus::InvalidBlock;
        }
        for effect in &mut self.effects {
            if let Some(scope) = &mut tap {
                scope.capture(
                    effect.prepared.device_id,
                    &self.left[..frames],
                    &self.right[..frames],
                );
            }
            for sample in 0..frames {
                let dry = effect
                    .dry_delay
                    .sample([self.left[sample], self.right[sample]]);
                dry_left[sample] = dry[0];
                dry_right[sample] = dry[1];
            }
            let values = effect
                .control
                .as_deref()
                .map_or(&[][..], |c| c.block(frames));
            let status = effect.prepared.processor.process_automated(
                context,
                &mut AudioBlock {
                    left: &mut self.left[..frames],
                    right: &mut self.right[..frames],
                },
                routing.detector(effect.prepared.device_id, frames),
                values,
            );
            if status != ProcessStatus::Ok
                || self.left[..frames]
                    .iter()
                    .chain(&self.right[..frames])
                    .any(|s| !s.is_finite())
            {
                self.clear(frames);
                self.reset();
                self.valid_output = false;
                return ProcessStatus::InvalidBlock;
            }
            let target = if effect.prepared.bypassed { 0.0 } else { 1.0 };
            for sample in 0..frames {
                effect.wet = if effect.wet < target {
                    (effect.wet + 1.0 / BYPASS_FRAMES).min(target)
                } else {
                    (effect.wet - 1.0 / BYPASS_FRAMES).max(target)
                };
                self.left[sample] =
                    dry_left[sample] * (1.0 - effect.wet) + self.left[sample] * effect.wet;
                self.right[sample] =
                    dry_right[sample] * (1.0 - effect.wet) + self.right[sample] * effect.wet;
            }
        }
        ProcessStatus::Ok
    }
}

#[derive(Debug)]
struct InsertControl {
    preview: PreviewRamp,
    /// Value used by the retained processor when its control slice is empty.
    processor_base: f32,
    /// Value for audio already in transit before the first coefficient write.
    initial: f32,
    range: (f32, f32),
    delay: StereoDelay,
    remaining: usize,
    active: bool,
    curve: Option<crate::automation::Curve>,
    values: Vec<f32>,
}
impl InsertControl {
    fn take_history(&mut self, old: &mut Self, retained: bool) {
        // The compiler excludes only the controlled mix from the state key.
        // Its original fallback follows the DSP across *every* adoption, even
        // when a changed upstream latency invalidates the coefficient history.
        let mix = self.range == EffectControlParameter::Mix.range() && old.range == self.range;
        if mix && retained {
            self.processor_base = old.processor_base;
        }
        if self.range != old.range {
            return;
        }
        if self.curve.is_none() {
            self.preview.take_history(&old.preview);
        }
        if self.delay.frames() == old.delay.frames() {
            std::mem::swap(&mut self.delay, &mut old.delay);
            self.remaining = old.remaining;
            self.initial = old.initial;
            if old.curve.is_some() || self.preview.base != old.preview.base {
                // Samples in flight still need the old cutoff, gain, threshold
                // or mix, even if the new DSP has a different default.
                self.remaining = self.delay.frames();
            }
        }
    }

    fn bytes(&self) -> usize {
        self.delay.bytes()
            + self.values.capacity() * 4
            + self.curve.as_ref().map_or(0, |c| c.bytes())
    }
    fn evaluate(&mut self, clock: studio_realtime_contracts::BlockClock, manual: Option<f32>) {
        let n = clock.frames() as usize;
        if manual.is_some() && self.preview.active() {
            self.preview.start_from(self.preview.base);
        }
        let running = manual.is_some() || self.curve.is_some() || self.preview.active();
        if !running && self.remaining == 0 {
            // An empty slice would select the retained processor's original
            // mix. Keep the empty fast path whenever that is still correct.
            self.active = self.preview.base != self.processor_base;
            if self.active {
                self.values[..n].fill(self.preview.base);
            }
            return;
        }
        self.active = true;
        self.remaining = if running {
            self.delay.frames()
        } else {
            self.remaining.saturating_sub(n)
        };
        for (i, dst) in self.values[..n].iter_mut().enumerate() {
            let base = self.preview.sample();
            let v = manual.unwrap_or_else(|| {
                self.curve
                    .as_ref()
                    .map_or(base, |c| c.value(crate::automation::transport(clock, i)))
            });
            *dst = self.delay.sample_with_initial([v; 2], [self.initial; 2])[0];
        }
    }
    fn block(&self, frames: usize) -> &[f32] {
        if self.active {
            &self.values[..frames]
        } else {
            &[]
        }
    }
}
impl TrackPipeline {
    /// The controller checks the document. Recheck the actual prepared graph
    /// here, including Read ownership of just the requested address.
    pub fn preview_control(
        &mut self,
        target: crate::ControlTarget,
        value: Option<f32>,
    ) -> Option<&mut PreviewRamp> {
        match target {
            crate::ControlTarget::Track(id, p) if crate::gestures::valid_gesture(p, value) => self
                .tracks
                .iter_mut()
                .find(|t| t.id == id)?
                .automation
                .as_mut()?
                .preview(p),
            crate::ControlTarget::Insert(id) => {
                let fx = self
                    .tracks
                    .iter_mut()
                    .flat_map(|t| &mut t.effects)
                    .find(|fx| fx.prepared.device_id == id && !fx.prepared.bypassed)?;
                let control = fx.control.as_mut()?;
                (control.curve.is_none()
                    && value.is_none_or(|v| (control.range.0..=control.range.1).contains(&v)))
                .then_some(&mut control.preview)
            }
            _ => None,
        }
    }

    pub fn preview_eq(&mut self, device: u64, change: Option<studio_dsp::EqPreview>) -> bool {
        self.tracks
            .iter_mut()
            .flat_map(|t| &mut t.effects)
            .find(|fx| fx.prepared.device_id == device && !fx.prepared.bypassed)
            .is_some_and(|fx| {
                fx.control.as_ref().is_some_and(|c| c.curve.is_none())
                    && studio_dsp::set_eq_preview(&mut *fx.prepared.processor, change)
            })
    }

    pub fn accepts_gesture(&self, device: u64, value: Option<f32>) -> bool {
        self.tracks
            .iter()
            .flat_map(|t| &t.effects)
            .find(|fx| fx.prepared.device_id == device)
            .and_then(|fx| fx.control.as_ref())
            .is_some_and(|c| value.is_none_or(|v| (c.range.0..=c.range.1).contains(&v)))
    }
    pub fn configure_inserts(
        &mut self,
        controls: Vec<crate::PreparedInsertControl>,
    ) -> Result<(), String> {
        for cfg in controls {
            let i = self
                .tracks
                .iter()
                .position(|u| u.id == cfg.track)
                .ok_or("Piste d’insert manquante")?;
            let track = &mut self.tracks[i];
            let delay = self.routing.arrivals[i]
                + track.sidechain_input(cfg.device).ok_or("Effet absent")?.0;
            let unit = track
                .effects
                .iter_mut()
                .find(|f| f.prepared.device_id == cfg.device)
                .ok_or("Effet inconnu")?;
            let valid = |v: f32| v.is_finite() && (cfg.range.0..=cfg.range.1).contains(&v);
            if unit.control.is_some() || !valid(cfg.base) {
                return Err("Paramètre d’insert invalide".into());
            }
            let curve = cfg
                .curve
                .map(|(kind, points)| crate::automation::Curve::checked(kind, points, valid))
                .transpose()?;
            unit.control = Some(Box::new(InsertControl {
                preview: PreviewRamp::new(cfg.base, self.sample_rate),
                processor_base: cfg.base,
                initial: cfg.base,
                range: cfg.range,
                delay: StereoDelay::new(delay),
                remaining: 0,
                active: false,
                curve,
                values: vec![0.; MAX_BLOCK_FRAMES],
            }));
        }
        self.validate_memory()
    }
}
impl crate::AudioEngine {
    /// Borrow the last processed pre-fader block for an offline track freeze.
    /// Stem mode reuses this memory for its own master contributions.
    pub fn track_before_fader(&self, id: u64, frames: usize) -> Option<(&[f32], &[f32])> {
        let tracks = self.plan.tracks.as_ref()?;
        if tracks.stem_frames.is_some() {
            return None;
        }
        let track = tracks.tracks.iter().find(|t| t.id == id)?;
        Some((track.left.get(..frames)?, track.right.get(..frames)?))
    }
}
