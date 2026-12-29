//! Control-validated stereo DAG and bounded delay state, owned by one callback.
use crate::model::{
    PreparedConnection, PreparedRouting, PreparedSidechain, RoutingConnectionId, RoutingTap,
};
use crate::tracks::TrackUnit;
use std::collections::BTreeSet;
use studio_realtime_contracts::{MAX_BLOCK_FRAMES, MeterSnapshot, SidechainBlock, TrackMeter};

pub(crate) const MAX_PATH_LATENCY: u32 = 8192;
const MAX_CONNECTIONS: usize = 256;

/// A validity counter makes reset constant time without clearing stored audio.
#[derive(Debug)]
pub(crate) struct StereoDelay {
    samples: Vec<[f32; 2]>,
    position: usize,
    valid: usize,
}
impl StereoDelay {
    pub fn new(frames: u32) -> Self {
        Self {
            samples: vec![[0.0; 2]; frames as usize],
            position: 0,
            valid: 0,
        }
    }
    pub fn bytes(&self) -> usize {
        self.samples.len() * std::mem::size_of::<[f32; 2]>()
    }
    pub fn frames(&self) -> usize {
        self.samples.len()
    }
    pub fn reset(&mut self) {
        self.position = 0;
        self.valid = 0;
    }
    pub fn sample(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.sample_with_initial(input, [0.0; 2])
    }
    pub fn sample_with_initial(&mut self, input: [f32; 2], initial: [f32; 2]) -> [f32; 2] {
        if self.samples.is_empty() {
            return input;
        }
        let output = if self.valid == self.samples.len() {
            self.samples[self.position]
        } else {
            initial
        };
        self.samples[self.position] = input;
        self.position += 1;
        if self.position == self.samples.len() {
            self.position = 0;
        }
        self.valid = (self.valid + 1).min(self.samples.len());
        output
    }
}

#[derive(Debug)]
pub(crate) struct RouteUnit {
    connection: PreparedConnection,
    source: usize,
    destination: Option<usize>,
    delay: StereoDelay,
    coefficient_delay: Option<StereoDelay>,
    coefficient_initial: [f32; 2],
}
impl RouteUnit {
    pub fn reset(&mut self) {
        self.delay.reset();
        if let Some(delay) = &mut self.coefficient_delay {
            delay.reset();
        }
    }
    fn compatible(&self, other: &Self) -> bool {
        self.connection.id == other.connection.id
            && self.connection.source == other.connection.source
            && self.connection.destination == other.connection.destination
            && self.connection.tap == other.connection.tap
            && self.delay.frames() == other.delay.frames()
    }
    fn mix<const KEEP_STEM: bool>(
        &mut self,
        source: &mut TrackUnit,
        left: &mut [f32],
        right: &mut [f32],
        meters: Option<&mut MeterSnapshot>,
    ) {
        if !source.valid_output {
            self.reset();
        }
        let gate = if self.connection.enabled && !source.muted {
            self.connection.gain
        } else {
            0.0
        };
        // Exactly one main per track. Tapping the actual addend here includes
        // PDC, delayed automation and per-connection solo gates. Sends and
        // detector feeds never replace or inflate this reading.
        let meter = meters
            .filter(|_| matches!(self.connection.id, RoutingConnectionId::Main(_)))
            .map(|snapshot| {
                snapshot.tracks[self.source].get_or_insert(TrackMeter {
                    track: source.id,
                    peak: [0.0; 2],
                })
            });
        let mut peak = [0.0_f32; 2];
        for sample in 0..left.len() {
            // Raw audio and fader coefficients travel in parallel so previews
            // and envelopes affect the same sample on every post-fader tap.
            let delayed = self
                .delay
                .sample([source.left[sample], source.right[sample]]);
            let gain = if self.connection.tap == RoutingTap::PreFader {
                [gate; 2]
            } else if let (Some(automation), Some(delay)) =
                (&source.automation, &mut self.coefficient_delay)
            {
                delay
                    .sample_with_initial(automation.coefficients[sample], self.coefficient_initial)
                    .map(|g| g * gate)
            } else {
                source.channel_gain.map(|g| g * gate)
            };
            let l = delayed[0] * gain[0];
            let r = delayed[1] * gain[1];
            left[sample] += l;
            right[sample] += r;
            if KEEP_STEM {
                // Offline only. Every bus and detector has already consumed
                // this block, and only one main per track can reach master.
                source.left[sample] = l;
                source.right[sample] = r;
            }
            if meter.is_some() {
                peak[0] = peak[0].max(l.abs());
                peak[1] = peak[1].max(r.abs());
            }
        }
        if let Some(meter) = meter
            && peak[0].is_finite()
            && peak[1].is_finite()
        {
            meter.peak[0] = meter.peak[0].max(peak[0]);
            meter.peak[1] = meter.peak[1].max(peak[1]);
        }
    }
}

#[derive(Debug)]
pub(crate) struct RoutingProgram {
    pub order: Vec<usize>,
    routes: Vec<RouteUnit>,
    detectors: Vec<DetectorUnit>,
    pub arrivals: Vec<u32>,
    pub outputs: Vec<u32>,
    pub master_latency: u32,
    pub tail_frames: u64,
    pub custom: bool,
}
#[derive(Debug)]
struct DetectorUnit {
    connection: PreparedSidechain,
    source: usize,
    target: usize,
    delay: StereoDelay,
    left: Vec<f32>,
    right: Vec<f32>,
    coefficient_delay: Option<StereoDelay>,
    coefficient_initial: [f32; 2],
}
type DetectorKey = (u64, u64, u64, RoutingTap, usize);
impl DetectorUnit {
    fn key(&self) -> DetectorKey {
        (
            self.connection.id,
            self.connection.source,
            self.connection.device_id,
            self.connection.tap,
            self.delay.frames(),
        )
    }
    fn prepare(&mut self, source: &TrackUnit, frames: usize) {
        if !source.valid_output {
            self.delay.reset();
            if let Some(delay) = &mut self.coefficient_delay {
                delay.reset();
            }
        }
        let gate = if source.muted {
            0.0
        } else {
            self.connection.gain
        };
        for sample in 0..frames {
            let value = self
                .delay
                .sample([source.left[sample], source.right[sample]]);
            let gain = if self.connection.tap == RoutingTap::PreFader {
                [gate; 2]
            } else if let (Some(automation), Some(delay)) =
                (&source.automation, &mut self.coefficient_delay)
            {
                delay
                    .sample_with_initial(automation.coefficients[sample], self.coefficient_initial)
                    .map(|g| g * gate)
            } else {
                source.channel_gain.map(|g| g * gate)
            };
            self.left[sample] = value[0] * gain[0];
            self.right[sample] = value[1] * gain[1];
        }
    }
}
fn connection_key(id: RoutingConnectionId) -> (u8, u64) {
    match id {
        RoutingConnectionId::Main(id) => (0, id),
        RoutingConnectionId::Send(id) => (1, id),
    }
}
impl RoutingProgram {
    /// Control thread only. In arrangement time every source reaches master
    /// with the same PDC latency. Propagate actual source ends through the DAG
    /// before adding that latency once, including parallel sends and bus tails.
    pub fn last_release(
        &self,
        tracks: &[TrackUnit],
        source_end: impl Fn(u64) -> Option<i64>,
    ) -> i64 {
        let mut ends = [0i64; studio_realtime_contracts::MAX_TRACKS];
        let mut latest = 0;
        for &node in &self.order {
            let input = ends[node].max(source_end(tracks[node].id).unwrap_or(0));
            if input == 0 {
                continue;
            }
            let end = input.saturating_add(tracks[node].tail_frames as i64);
            for route in self
                .routes
                .iter()
                .filter(|r| r.source == node && r.connection.enabled)
            {
                if let Some(target) = route.destination {
                    ends[target] = ends[target].max(end);
                } else {
                    latest = latest.max(end);
                }
            }
        }
        latest.saturating_add(i64::from(self.master_latency))
    }

    /// Every edge participates in validation and PDC, including silent sends.
    pub fn prepare(
        tracks: &[TrackUnit],
        mut routing: PreparedRouting,
        custom: bool,
    ) -> Result<Self, String> {
        if routing
            .connections
            .len()
            .saturating_add(routing.sidechains.len())
            > MAX_CONNECTIONS
            || routing.bus_tracks.len() > tracks.len()
        {
            return Err("Routing exceeds 256 connections or bus capacity".into());
        }
        let index = |id| {
            tracks
                .binary_search_by_key(&id, |track| track.id)
                .map_err(|_| format!("Routing references missing track {id}"))
        };
        let mut buses = BTreeSet::new();
        for bus in routing.bus_tracks {
            index(bus)?;
            if !buses.insert(bus) {
                return Err("Routing repeats a bus identity".into());
            }
        }
        routing.connections.sort_by_key(|c| connection_key(c.id));
        let mut ids = BTreeSet::new();
        let mut mains = BTreeSet::new();
        let mut edges = Vec::with_capacity(routing.connections.len());
        let mut indegree = vec![0usize; tracks.len()];
        for connection in routing.connections {
            let source = index(connection.source)?;
            if !connection.gain.is_finite() || !ids.insert(connection_key(connection.id)) {
                return Err("Routing has duplicate identities or nonfinite gain".into());
            }
            let destination = match connection.destination {
                Some(id) => {
                    if !buses.contains(&id) {
                        return Err(format!("Routing destination {id} is not a bus"));
                    }
                    let destination = index(id)?;
                    indegree[destination] += 1;
                    Some(destination)
                }
                None => None,
            };
            match connection.id {
                RoutingConnectionId::Main(id) => {
                    if id != connection.source
                        || !mains.insert(id)
                        || connection.gain != 1.0
                        || connection.tap != RoutingTap::PostFader
                    {
                        return Err("Each track main requires its own identity, unity gain and post-fader tap".into());
                    }
                }
                RoutingConnectionId::Send(id) => {
                    if id == 0 || destination.is_none() || !(0.0..=2.0).contains(&connection.gain) {
                        return Err("Send requires a nonzero identity, a bus and gain 0..2".into());
                    }
                }
            }
            edges.push((connection, source, destination));
        }
        if mains.len() != tracks.len() {
            return Err("Routing requires one main connection per track".into());
        }
        routing.sidechains.sort_by_key(|c| c.id);
        let mut detector_ids = BTreeSet::new();
        let mut targets = BTreeSet::new();
        let mut sidechains = Vec::with_capacity(routing.sidechains.len());
        for connection in routing.sidechains {
            if connection.id == 0
                || !detector_ids.insert(connection.id)
                || ids.contains(&(1, connection.id))
                || !targets.insert(connection.device_id)
                || !connection.gain.is_finite()
                || !(0.0..=2.0).contains(&connection.gain)
            {
                return Err("Sidechain requires unique nonzero IDs/target and gain 0..2".into());
            }
            let source = index(connection.source)?;
            let mut target_input = None;
            for (target, track) in tracks.iter().enumerate() {
                if let Some((prefix, accepts)) = track.sidechain_input(connection.device_id) {
                    if !accepts || target_input.is_some() {
                        return Err("Sidechain target requires one capable insert".into());
                    }
                    target_input = Some((target, prefix));
                }
            }
            let (target, prefix) = target_input.ok_or("Sidechain insert absent")?;
            if target == source {
                return Err("External sidechain source must differ from target track".into());
            }
            indegree[target] += 1;
            sidechains.push((connection, source, target, prefix));
        }
        let mut ready: BTreeSet<_> = indegree
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (*n == 0).then_some(i))
            .collect();
        let mut order = Vec::with_capacity(tracks.len());
        while let Some(next) = ready.pop_first() {
            order.push(next);
            for (_, source, destination) in &edges {
                if *source == next
                    && let Some(destination) = destination
                {
                    indegree[*destination] -= 1;
                    if indegree[*destination] == 0 {
                        ready.insert(*destination);
                    }
                }
            }
            for (_, source, target, _) in &sidechains {
                if *source == next {
                    indegree[*target] -= 1;
                    if indegree[*target] == 0 {
                        ready.insert(*target);
                    }
                }
            }
        }
        if order.len() != tracks.len() {
            let connections: Vec<_> = edges
                .iter()
                .filter(|(_, source, destination)| {
                    indegree[*source] != 0
                        && destination.is_some_and(|target| indegree[target] != 0)
                })
                .map(|(c, _, _)| c.id)
                .collect();
            let detector_ids: Vec<_> = sidechains
                .iter()
                .filter(|(_, source, target, _)| indegree[*source] != 0 && indegree[*target] != 0)
                .map(|(c, _, _, _)| c.id)
                .collect();
            return Err(format!(
                "Routing cycle involves connections {connections:?} and sidechains {detector_ids:?}"
            ));
        }
        let mut arrivals = vec![0u32; tracks.len()];
        let mut outputs = vec![0u32; tracks.len()];
        let mut tails = vec![0u64; tracks.len()];
        for &node in &order {
            arrivals[node] = edges
                .iter()
                .filter(|(_, _, destination)| *destination == Some(node))
                .map(|(_, source, _)| outputs[*source])
                .chain(
                    sidechains
                        .iter()
                        .filter(|(_, _, target, _)| *target == node)
                        .map(|(_, source, _, _)| outputs[*source]),
                )
                .max()
                .unwrap_or(0);
            outputs[node] = arrivals[node]
                .checked_add(tracks[node].latency_frames)
                .filter(|latency| *latency <= MAX_PATH_LATENCY)
                .ok_or("Routing path latency exceeds 8192 frames")?;
            let incoming_tail = edges
                .iter()
                .filter(|(_, _, destination)| *destination == Some(node))
                .map(|(_, source, _)| tails[*source] + u64::from(arrivals[node] - outputs[*source]))
                .max()
                .unwrap_or(0);
            tails[node] = incoming_tail.max(u64::from(arrivals[node]))
                + u64::from(tracks[node].latency_frames)
                + tracks[node].tail_frames;
        }
        let master_latency = edges
            .iter()
            .filter(|(_, _, destination)| destination.is_none())
            .map(|(_, source, _)| outputs[*source])
            .max()
            .unwrap_or(0);
        let tail_frames = edges
            .iter()
            .filter(|(_, _, destination)| destination.is_none())
            .map(|(_, source, _)| tails[*source] + u64::from(master_latency - outputs[*source]))
            .max()
            .unwrap_or(0);
        let routes = edges
            .into_iter()
            .map(|(connection, source, destination)| {
                let arrival = destination
                    .map(|target| arrivals[target])
                    .unwrap_or(master_latency);
                RouteUnit {
                    connection,
                    source,
                    destination,
                    delay: StereoDelay::new(arrival - outputs[source]),
                    coefficient_delay: None,
                    coefficient_initial: tracks[source].channel_gain,
                }
            })
            .collect();
        let detectors = sidechains
            .into_iter()
            .map(|(connection, source, target, prefix)| {
                let frames = arrivals[target]
                    .checked_add(prefix)
                    .and_then(|n| n.checked_sub(outputs[source]))
                    .filter(|n| *n <= MAX_PATH_LATENCY)
                    .ok_or("Detector alignment exceeds 8192 frames")?;
                Ok(DetectorUnit {
                    connection,
                    source,
                    target,
                    delay: StereoDelay::new(frames),
                    coefficient_delay: None,
                    coefficient_initial: tracks[source].channel_gain,
                    left: vec![0.0; MAX_BLOCK_FRAMES],
                    right: vec![0.0; MAX_BLOCK_FRAMES],
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            order,
            routes,
            detectors,
            arrivals,
            outputs,
            master_latency,
            tail_frames,
            custom,
        })
    }
    pub fn configure_automation(&mut self, tracks: &[TrackUnit]) {
        for route in &mut self.routes {
            if route.connection.tap == RoutingTap::PostFader
                && tracks[route.source].automation.is_some()
            {
                route.coefficient_delay = Some(StereoDelay::new(route.delay.frames() as u32));
            }
        }
        for detector in &mut self.detectors {
            if detector.connection.tap == RoutingTap::PostFader
                && tracks[detector.source].automation.is_some()
            {
                detector.coefficient_delay = Some(StereoDelay::new(detector.delay.frames() as u32));
            }
        }
    }
    pub fn memory_bytes(&self) -> usize {
        self.routes
            .iter()
            .map(|route| {
                route.delay.bytes()
                    + route
                        .coefficient_delay
                        .as_ref()
                        .map_or(0, StereoDelay::bytes)
            })
            .sum::<usize>()
            + self
                .detectors
                .iter()
                .map(|d| {
                    d.delay.bytes()
                        + d.coefficient_delay.as_ref().map_or(0, StereoDelay::bytes)
                        + (d.left.len() + d.right.len()) * std::mem::size_of::<f32>()
                })
                .sum::<usize>()
    }
    pub fn reset(&mut self) {
        for route in &mut self.routes {
            route.reset();
        }
        for detector in &mut self.detectors {
            detector.delay.reset();
            if let Some(delay) = &mut detector.coefficient_delay {
                delay.reset();
            }
        }
    }
    pub fn take_compatible_state(
        &mut self,
        previous: &mut Self,
        tracks: &[TrackUnit],
        old_tracks: &[TrackUnit],
    ) {
        let keep = |source: usize, old_source: usize| {
            tracks[source]
                .automation
                .as_ref()
                .zip(old_tracks[old_source].automation.as_ref())
                .is_some_and(|(current, old)| current.keep_coefficients(old))
        };
        for route in &mut self.routes {
            if let Some(old) = previous.routes.iter_mut().find(|old| route.compatible(old)) {
                std::mem::swap(&mut route.delay, &mut old.delay);
                if !keep(route.source, old.source) {
                    continue;
                }
                route.coefficient_initial = old.coefficient_initial;
                if let (Some(current), Some(previous)) =
                    (&mut route.coefficient_delay, &mut old.coefficient_delay)
                {
                    std::mem::swap(current, previous);
                }
            }
        }
        for detector in &mut self.detectors {
            if let Some(old) = previous
                .detectors
                .iter_mut()
                .find(|old| old.key() == detector.key())
            {
                std::mem::swap(&mut detector.delay, &mut old.delay);
                if !keep(detector.source, old.source) {
                    continue;
                }
                detector.coefficient_initial = old.coefficient_initial;
                if let (Some(current), Some(previous)) =
                    (&mut detector.coefficient_delay, &mut old.coefficient_delay)
                {
                    std::mem::swap(current, previous);
                }
            }
        }
    }
    pub fn detector_peaks(&self, frames: usize) -> impl Iterator<Item = (u64, u64, f32)> {
        self.detectors.iter().filter_map(move |d| {
            let peaks = d.left.get(..frames)?.iter().chain(d.right.get(..frames)?);
            let peak = peaks.fold(0_f32, |p, v| p.max(v.abs()));
            Some((d.connection.device_id, d.connection.source, peak))
        })
    }

    pub fn detector_key(&self, device: u64) -> Option<DetectorKey> {
        self.detectors
            .iter()
            .find(|d| d.connection.device_id == device)
            .map(DetectorUnit::key)
    }
    pub fn detector(&self, device: u64, frames: usize) -> Option<SidechainBlock<'_>> {
        self.detectors
            .iter()
            .find(|d| d.connection.device_id == device)
            .map(|d| SidechainBlock {
                left: &d.left[..frames],
                right: &d.right[..frames],
            })
    }
    pub fn prepare_detectors(&mut self, target: usize, tracks: &[TrackUnit], frames: usize) {
        for detector in &mut self.detectors {
            if detector.target == target {
                detector.prepare(&tracks[detector.source], frames);
            }
        }
    }
    /// Connection order determines each convergence's additions, independent of
    /// source topological order, visual track order or hardware block size.
    pub fn mix_bus(
        &mut self,
        destination: usize,
        tracks: &mut [TrackUnit],
        frames: usize,
        mut meters: Option<&mut MeterSnapshot>,
    ) {
        for route in &mut self.routes {
            if route.destination != Some(destination) {
                continue;
            }
            let (source, target) = if route.source < destination {
                let (before, after) = tracks.split_at_mut(destination);
                (&mut before[route.source], &mut after[0])
            } else {
                let (before, after) = tracks.split_at_mut(route.source);
                (&mut after[0], &mut before[destination])
            };
            route.mix::<false>(
                source,
                &mut target.left[..frames],
                &mut target.right[..frames],
                meters.as_deref_mut(),
            );
        }
    }
    pub fn mix_master<const KEEP_STEM: bool>(
        &mut self,
        tracks: &mut [TrackUnit],
        left: &mut [f32],
        right: &mut [f32],
        mut meters: Option<&mut MeterSnapshot>,
    ) {
        for route in &mut self.routes {
            if route.destination.is_none() {
                route.mix::<KEEP_STEM>(
                    &mut tracks[route.source],
                    left,
                    right,
                    meters.as_deref_mut(),
                );
            }
        }
    }

    pub fn master_contributions<'a>(
        &'a self,
        tracks: &'a [TrackUnit],
        frames: usize,
    ) -> impl Iterator<Item = (u64, &'a [f32], &'a [f32])> {
        self.routes.iter().filter_map(move |route| {
            let track = &tracks[route.source];
            if frames == 0
                || route.destination.is_some()
                || !route.connection.enabled
                || track.muted
            {
                return None;
            }
            Some((track.id, &track.left[..frames], &track.right[..frames]))
        })
    }
}
