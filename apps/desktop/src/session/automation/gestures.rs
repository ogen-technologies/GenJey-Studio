//! Revision-local ownership of one automation pass or transient mix preview. The only
//! times used here are the actual block boundaries returned by GesturePort.
use super::*;
use serde::Serialize;
use serde_json::json;
use std::time::{Duration, Instant};
use studio_audio_engine::{AppliedGesture, ControlTarget, Gesture, GesturePort, RenderPlan};
use studio_domain::MAX_AUTOMATION_POINTS_PER_LANE;
use studio_realtime_contracts::EffectProgram;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Touch,
    Latch,
    Write,
}

#[derive(Serialize, Debug, Clone, Copy)]
struct Sample {
    tick: i64,
    value: f32,
    start: bool,
}
struct Clock {
    rate: u32,
    tempo: u32,
    origin: i64,
    last: i64,
    // Source anchors or transport frames must not collapse to the same sample.
    spacing: i64,
}
impl Clock {
    fn new(
        document: &ProjectDocument,
        address: ParameterAddress,
        rate: u32,
    ) -> Result<Self, String> {
        let tempo = document.tempo_milli_bpm();
        let mut clock = Self {
            rate,
            tempo,
            origin: 0,
            last: BeatTime::from_frames(3600 * i64::from(rate), rate, tempo).ticks(),
            spacing: BeatTime::from_frames(1, rate, tempo).ticks().max(1),
        };
        if let Some(id) = address.clip() {
            let placement = document
                .placement(id)
                .ok_or("Pour une passe en direct, placez le clip dans l’arrangement")?;
            let clip = document.clip(id).ok_or("Clip absent")?;
            let (source_rate, frames) =
                if let Some(source) = clip.asset().and_then(|a| document.asset(a)) {
                    (source.sample_rate(), source.frames())
                } else if let Some(takes) = clip.take_set().and_then(|a| document.take_set(a)) {
                    (takes.sample_rate(), takes.length())
                } else {
                    return Err("Horloge du clip absente".into());
                };
            clock.origin = studio_graph_compiler::audio_clip_placement_frame(
                placement.start(),
                clip,
                source_rate,
                frames,
                rate,
                tempo,
            )?;
            clock.last = clip.length().ticks();
            clock.spacing = clock.spacing.max(
                studio_domain::audio_source_time(1, source_rate, tempo, clip.stretch_ppm()).ticks()
                    + 1,
            );
        }
        Ok(clock)
    }
    fn tick(&self, frame: i64) -> i64 {
        BeatTime::from_frames(frame.saturating_sub(self.origin), self.rate, self.tempo).ticks()
    }
}
struct Pass {
    id: u64,
    serial: u64,
    mode: Mode,
    address: ParameterAddress,
    target: ControlTarget,
    clock: Clock,
    pending: usize,
    progress: Instant,
    last: Option<(u64, i64, Option<f32>)>,
    current: Option<f32>,
    samples: Vec<Sample>,
    finishing: bool,
    learning: bool,
    cc_release: Option<Instant>,
}

fn control_target(address: ParameterAddress) -> ControlTarget {
    match address {
        ParameterAddress::TrackControl { track, parameter } => {
            ControlTarget::Track(track.get(), parameter)
        }
        ParameterAddress::ClipControl {
            clip, parameter, ..
        } => ControlTarget::Clip(clip.get(), parameter),
        ParameterAddress::EffectControl { device, .. } => ControlTarget::Insert(device.get()),
    }
}

impl Pass {
    fn new(id: u64, serial: u64, mode: Mode, address: ParameterAddress, clock: Clock) -> Self {
        Self {
            id,
            serial,
            mode,
            address,
            target: control_target(address),
            clock,
            pending: 0,
            progress: Instant::now(),
            last: None,
            current: None,
            samples: Vec::new(),
            finishing: false,
            learning: false,
            cc_release: None,
        }
    }

    fn append(&mut self, mut point: Sample) -> Result<(), String> {
        let n = self.samples.len();
        if let Some(prev) = self.samples.last().copied() {
            if point.tick - prev.tick < self.clock.spacing {
                point.start |= prev.start;
                self.samples.pop();
            } else if !point.start
                && !prev.start
                && n > 1
                && self.samples[n - 2].value == prev.value
                && prev.value == point.value
            {
                // Compression is lossless for constant holds only.
                self.samples.pop();
            }
        }
        if self.samples.len() >= MAX_AUTOMATION_POINTS_PER_LANE {
            return Err(
                "Limite de 4 096 points atteinte. Le brouillon précédent reste intact.".into(),
            );
        }
        self.samples.push(point);
        Ok(())
    }

    fn observe(&mut self, receipt: AppliedGesture) -> Result<(), String> {
        if !receipt.accepted || receipt.gesture.target != self.target {
            return Err("Le moteur a refusé la cible d’automation".into());
        }
        let tick = self.clock.tick(receipt.position);
        let value = receipt.gesture.value;
        if !receipt.playing && value.is_some() {
            // A queued motion can miss the final playing block. The release
            // still carries the position of the final audible boundary.
            return Ok(());
        }
        let mut start = true;
        if let Some((frame, previous, held)) = self.last {
            if receipt.engine_frame < frame || tick < previous {
                return Err(
                    "Retour de lecture pendant la passe. Le brouillon précédent reste intact."
                        .into(),
                );
            }
            if let Some(level) = held {
                start = false;
                // Keep the hold up to the sample immediately before the
                // new value. The next knot is the actual ACK boundary.
                let lo = previous.max(0);
                let hi = tick.min(self.clock.last);
                if hi > lo {
                    if previous < 0 {
                        self.append(Sample {
                            tick: lo,
                            value: level,
                            start: true,
                        })?;
                    }
                    if hi - lo > self.clock.spacing {
                        self.append(Sample {
                            tick: hi - self.clock.spacing,
                            value: level,
                            start: false,
                        })?;
                    }
                }
            }
        }
        if let Some(level) = value
            && (0..self.clock.last).contains(&tick)
        {
            self.append(Sample {
                tick,
                value: level,
                start,
            })?;
        }
        self.last = Some((receipt.engine_frame, tick, value));
        Ok(())
    }
}

// Keep a single unconfirmed motion in the audio queue. While the pointer moves
// faster than audio blocks, only its latest position needs to follow that motion.
struct Preview {
    address: ParameterAddress,
    // None is the original, unsmoothed effect.preview API.
    token: Option<String>,
    confirmed: bool,
    value: f32,
    pending: Option<Instant>,
    latest: Option<f32>,
    eq: Option<super::mix::EqPoint>,
}

impl Preview {
    fn send_latest(&mut self, port: &mut GesturePort, serial: u64) -> Result<(), &'static str> {
        if let Some(value) = self.latest.take() {
            let gesture = Gesture {
                target: control_target(self.address),
                token: serial,
                value: Some(value),
            };
            if let Some(point) = self.eq {
                port.send_eq_preview(gesture, point.slot, point.band)?;
            } else if self.token.is_some() {
                port.send_preview(gesture)?;
            } else {
                port.send(gesture)?;
            }
            self.pending = Some(Instant::now());
        }
        Ok(())
    }

    fn flush(&mut self, port: &mut GesturePort, serial: u64) -> Result<(), &'static str> {
        while let Some(receipt) = port.take() {
            if receipt.gesture.token != serial {
                continue;
            }
            if !receipt.accepted
                || !receipt.playing
                || receipt.gesture.target != control_target(self.address)
            {
                return Err("Écoute du réglage interrompue par le moteur");
            }
            self.pending = None;
            self.confirmed = true;
        }
        if let Some(sent) = self.pending {
            if sent.elapsed() > Duration::from_secs(2) {
                return Err("Le moteur ne confirme plus l’écoute du réglage");
            }
        } else {
            self.send_latest(port, serial)?;
        }
        Ok(())
    }
}

struct CommittedPreview {
    tag: JobTag,
    transition: Option<(ControlTarget, f32)>,
    address: ParameterAddress,
    value: f32,
    eq: Option<super::mix::EqPoint>,
    started: Instant,
    port: GesturePort,
}

#[derive(Default)]
pub(in crate::session) struct Gestures {
    link: Option<(JobTag, GesturePort)>,
    monitor: Option<studio_graph_compiler::mastering::LiveMonitor>,
    monitor_id: u64,
    serial: u64,
    pass: Option<Pass>,
    preview: Option<Preview>,
    // A committed value may outlive its editor gesture while the worker
    // prepares the new plan. This port belongs only to the outgoing plan.
    committed: Option<CommittedPreview>,
    rejected_token: Option<String>,
    // Mapping is scoped to this project, target and explicit input channel.
    mapping: Option<(u64, ParameterAddress, u8, u8)>,
    finished: Option<serde_json::Value>,
}
impl Gestures {
    pub(in crate::session) fn active(&self) -> bool {
        self.pass.is_some()
    }

    pub(super) fn preview_matches(&self, address: ParameterAddress, token: Option<&str>) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|p| p.address == address && p.token.as_deref() == token)
    }

    pub(super) fn preview_token(&self) -> Option<&str> {
        self.preview.as_ref()?.token.as_deref()
    }

    pub(in crate::session) fn cancel_preview(&mut self) {
        // Invalidate queued motions as well as the active override at the next
        // block. Never cancel a pass or discard a completed automation draft.
        if self.preview.take().is_some()
            && let Some((_, port)) = &self.link
        {
            port.cancel();
        }
    }
    pub(in crate::session) fn commit_preview(
        &mut self,
        old: JobTag,
        new: JobTag,
        device: DeviceId,
        program: EffectProgram,
    ) {
        // Keep the final point audible until the replacement graph is ready.
        // Equal gain alone cannot identify a frequency, Q or slot change.
        if !self.preview.as_ref().is_some_and(|p| {
            control_target(p.address) == ControlTarget::Insert(device.get())
                && match p.eq {
                    Some(point) => point.matches(program),
                    None => {
                        (p.token.is_none() || matches!(program, EffectProgram::Compressor { .. }))
                            && p.value == program.automation_value()
                    }
                }
        }) || !self.link.as_ref().is_some_and(|(tag, _)| tag.matches(old))
        {
            return;
        }
        if self.send_final_motion().is_err() {
            self.cancel_preview();
            return;
        }
        self.hold_preview(new, None);
    }

    // Queue the final coalesced value before any edit. A full queue must
    // reject a mix commit without creating a revision or a pending override.
    pub(super) fn send_final_motion(&mut self) -> Result<(), String> {
        let (_, port) = self.link.as_mut().ok_or("Audio déconnecté")?;
        let preview = self.preview.as_mut().ok_or("Écoute terminée")?;
        preview
            .send_latest(port, self.serial)
            .map_err(str::to_string)
    }
    pub(super) fn hold_preview(&mut self, tag: JobTag, base: Option<f32>) {
        if let (Some((_, port)), Some(preview)) = (self.link.take(), self.preview.take()) {
            self.committed = Some(CommittedPreview {
                tag,
                transition: base.map(|v| (control_target(preview.address), v)),
                address: preview.address,
                value: preview.value,
                eq: preview.eq,
                started: Instant::now(),
                port,
            });
        }
    }
    pub(super) fn release_commit(&mut self) {
        self.committed = None;
    }
    fn flush_preview(&mut self) -> Result<(), String> {
        let Some(preview) = &mut self.preview else {
            return Ok(());
        };
        let result = match &mut self.link {
            Some((_, port)) => preview.flush(port, self.serial),
            None => Err("Audio déconnecté"),
        };
        if let Err(message) = result {
            self.rejected_token = preview.token.take();
            self.cancel_preview();
            return Err(message.into());
        }
        Ok(())
    }
    fn reset(&mut self, reason: Option<&str>) {
        self.preview = None;
        if let Some((_, port)) = &self.link {
            port.cancel();
        }
        self.finished = match (self.pass.take(), reason) {
            (Some(p), Some(message)) => {
                Some(json!({"pass":p.id.to_string(),"phase":"error","message":message}))
            }
            _ => None,
        };
    }
    fn send(&mut self, value: Option<f32>) -> Result<(), String> {
        let pass = self.pass.as_mut().ok_or("Aucune passe armée")?;
        if pass.finishing || value.is_some_and(|v| !pass.address.valid_value(v)) {
            return Err("Geste hors plage ou passe terminée".into());
        }
        let (_, port) = self.link.as_mut().ok_or("Audio déconnecté")?;
        if let Err(e) = port.send(Gesture {
            target: pass.target,
            token: pass.serial,
            value,
        }) {
            self.reset(Some(e));
            return Err(e.into());
        }
        if pass.pending == 0 {
            pass.progress = Instant::now();
        }
        pass.pending += 1;
        pass.current = value;
        Ok(())
    }
    fn poll(&mut self) -> Result<(), String> {
        let Some((_, port)) = &mut self.link else {
            return Ok(());
        };
        while let Some(receipt) = port.take() {
            let Some(pass) = &mut self.pass else { continue };
            if receipt.gesture.token != pass.serial {
                continue;
            }
            pass.pending = pass
                .pending
                .checked_sub(1)
                .ok_or("Accusé de geste inattendu")?;
            pass.progress = Instant::now();
            pass.observe(receipt)?;
        }
        let Some(pass) = &mut self.pass else {
            return Ok(());
        };
        if pass.pending != 0 && pass.progress.elapsed() > Duration::from_secs(2) {
            return Err("Le moteur ne confirme plus les gestes".into());
        }
        if pass.finishing && pass.pending == 0 {
            self.finished = Some(json!({
                "pass": pass.id.to_string(), "phase": "done",
                "samples": pass.samples, "spacing": pass.clock.spacing
            }));
            self.pass = None;
        } else if !pass.finishing && pass.cc_release.is_some_and(|at| Instant::now() >= at) {
            pass.cc_release = None;
            self.send(None)?;
        }
        Ok(())
    }
}

impl Session {
    // Keep an already committed override on the outgoing plan through
    // unrelated edits. Never carry it to another engine or over an undo.
    pub(in crate::session) fn reconcile_mix_commit(&mut self) {
        let tag = self.tag();
        let Some(commit) = self.gestures.committed.as_mut() else {
            return;
        };
        if commit.tag.matches(tag) {
            return;
        }
        let doc = &self.controller.snapshot().document;
        let address = commit.address;
        let unchanged = JobTag {
            revision: tag.revision,
            ..commit.tag
        } == tag
            && !doc
                .automation()
                .iter()
                .any(|lane| lane.enabled() && lane.address() == address)
            && doc
                .track(address.track())
                .is_some_and(|owner| match address {
                    ParameterAddress::TrackControl { parameter, .. } => match parameter {
                        TrackControlParameter::Gain => owner.gain() == commit.value,
                        TrackControlParameter::Pan => owner.pan() == commit.value,
                    },
                    ParameterAddress::EffectControl {
                        device,
                        parameter,
                        track,
                    } => {
                        owner.effects().contains(&device)
                            && doc.frozen_track(track).is_none()
                            && matches!(doc.device(device).map(|d| d.kind()),
                            Some(DeviceKind::Effect { program, bypassed: false })
                            if program.automation_parameter() == parameter && match commit.eq {
                                Some(point) => point.matches(*program),
                                None => program.automation_value() == commit.value,
                            })
                    }
                    ParameterAddress::ClipControl { .. } => false,
                });
        if unchanged {
            commit.tag = tag;
        } else {
            self.gestures.release_commit();
        }
    }

    pub(crate) fn attach_gestures(&mut self, plan: &mut RenderPlan) {
        self.gestures
            .reset(Some("Le plan audio a changé. La passe a été annulée."));
        let tag = JobTag {
            session: self.generation,
            revision: plan.revision(),
            epoch: plan.epoch(),
            sample_rate: plan.sample_rate(),
        };
        if let Some(commit) = &self.gestures.committed
            && commit.tag.matches(tag)
            && let Some((target, base)) = commit.transition
        {
            plan.continue_preview(target, base);
        }
        self.gestures.monitor = None;
        self.gestures.link = Some((tag, plan.gesture_port()));
    }
    /// Called only by the active graph timer. FFT, conversion and JSON stay
    /// on the control side, independent of the real-time mix and export.
    pub(crate) fn eq_spectrum(&mut self, device: u64) -> Option<String> {
        let current = self.playing && self.gesture_ready();
        let (tag, port) = self.gestures.link.as_mut()?;
        let input = port.spectrum_input(if current { device } else { 0 })?;
        let levels = studio_graph_compiler::mastering::input_spectrum(tag.sample_rate, input);
        serde_json::to_string(&levels.as_slice()).ok()
    }
    /// Only the visible listening panel polls this tap. A stale plan never
    /// contributes samples to the next reading. Empty means no new packets.
    pub(crate) fn monitor_master(&mut self, enabled: bool, reset: bool, mono: bool) -> String {
        use studio_graph_compiler::mastering::LiveMonitor;
        let current = enabled && self.gesture_ready();
        let g = &mut self.gestures;
        if let Some(commit) = &mut g.committed
            && (!current || !self.playing || !mono)
        {
            commit.port.monitor_master(0, false, |_, _| {});
        }
        let Some((tag, port)) = &mut g.link else {
            g.monitor = None;
            return "idle".into();
        };
        let ending = !self.playing && !reset && g.monitor.is_some();
        if !current || !port.connected() || (!self.playing && !ending) {
            g.monitor = None;
            port.monitor_master(0, false, |_, _| {});
            return "idle".into();
        }
        if reset || g.monitor.is_none() {
            g.monitor_id = g.monitor_id.wrapping_add(1).max(1);
            g.monitor = Some(LiveMonitor::new(tag.sample_rate));
            port.monitor_master(g.monitor_id, mono, |_, _| {});
            return "start".into();
        }
        let mut data = false;
        let mut restarted = false;
        port.monitor_master(g.monitor_id, mono && !ending, |restart, samples| {
            if restart {
                restarted = true;
                g.monitor = None;
            }
            g.monitor
                .get_or_insert_with(|| LiveMonitor::new(tag.sample_rate))
                .push(samples);
            data = true;
        });
        let mut reading = if ending {
            port.monitor_master(0, false, |_, _| {});
            g.monitor.take().map(LiveMonitor::finish)
        } else if data {
            g.monitor.as_mut().map(LiveMonitor::reading)
        } else {
            None
        };
        if let Some(ref mut value) = reading {
            value["restart"] = json!(restarted);
            value.to_string()
        } else {
            String::new()
        }
    }

    fn gesture_ready(&self) -> bool {
        self.audio_ready
            && !self.closing
            && !self.opening
            && self
                .gestures
                .link
                .as_ref()
                .is_some_and(|(tag, _)| tag.matches(self.tag()))
    }
    fn preview_ready(&self) -> bool {
        self.playing
            && self.gesture_ready()
            && !self.gestures.active()
            && self
                .gestures
                .link
                .as_ref()
                .is_some_and(|(_, port)| port.connected())
            && !self.midi_recording_busy()
            && !self.audio_transport_pending()
    }
    fn preview_effect(
        &mut self,
        address: ParameterAddress,
        value: Option<f32>,
    ) -> Result<(), String> {
        let ParameterAddress::EffectControl { .. } = address else {
            return Err("Choisissez un paramètre d’insert".into());
        };
        let Some(value) = value else {
            if self.gestures.preview_matches(address, None) {
                self.gestures.cancel_preview();
            }
            return Ok(());
        };
        self.preview_motion(address, None, value, None)
    }

    pub(super) fn preview_motion(
        &mut self,
        address: ParameterAddress,
        token: Option<String>,
        value: f32,
        eq: Option<super::mix::EqPoint>,
    ) -> Result<(), String> {
        if self.gestures.active() {
            return Err("Terminez d’abord la passe d’automation".into());
        }
        if !self.preview_ready() {
            self.gestures.cancel_preview();
            return Err("Lancez la lecture pour écouter le réglage".into());
        }
        if !address.valid_value(value) {
            return Err("Réglage hors plage".into());
        }
        let document = &self.controller.snapshot().document;
        if let ParameterAddress::EffectControl { track, device, .. } = address {
            if document.frozen_track(track).is_some() {
                return Err("Réactivez la piste gelée pour écouter ses effets".into());
            }
            if !matches!(
                document.device(device).map(|d| d.kind()),
                Some(DeviceKind::Effect {
                    bypassed: false,
                    ..
                })
            ) {
                return Err("Activez l’effet pour écouter son réglage".into());
            }
        }
        if document
            .automation()
            .iter()
            .any(|lane| lane.enabled() && lane.address() == address)
        {
            return Err("Désactivez Read sur ce paramètre pour écouter son réglage".into());
        }
        if !self.gestures.preview_matches(address, token.as_deref()) {
            self.gestures.cancel_preview();
            self.gestures.serial = self.gestures.serial.wrapping_add(1);
            self.gestures.rejected_token = None;
            self.gestures.preview = Some(Preview {
                address,
                token,
                confirmed: false,
                value,
                pending: None,
                latest: Some(value),
                eq,
            });
        } else if let Some(preview) = &mut self.gestures.preview
            && (preview.value != value || preview.eq != eq)
        {
            if preview.eq.is_some() != eq.is_some() {
                return Err("Type de geste modifié".into());
            }
            preview.eq = eq;
            preview.value = value;
            preview.latest = Some(value);
        }
        self.gestures.flush_preview()
    }
    pub(crate) fn poll_gestures(&mut self) {
        if self.gestures.committed.as_ref().is_some_and(|commit| {
            self.audio_ready
                || !self.playing
                || self.closing
                || self.opening
                || !commit.tag.matches(self.tag())
                || (commit.transition.is_none()
                    && commit.started.elapsed() > Duration::from_secs(2))
        }) {
            self.gestures.release_commit();
        } else if let Some(commit) = &mut self.gestures.committed {
            // Until the audio owner confirms adoption even a slow preparation
            // must keep the outgoing plan at the value just committed.
            while let Some(receipt) = commit.port.take() {
                if receipt.gesture.token == self.gestures.serial
                    && (!receipt.accepted || !receipt.playing)
                {
                    self.status = "Édition conservée, écoute du réglage interrompue".into();
                    self.gestures.release_commit();
                    break;
                }
            }
        }
        if self.gestures.preview.is_some() {
            if !self.preview_ready() {
                self.gestures.cancel_preview();
            } else if let Err(error) = self.gestures.flush_preview() {
                self.status = error;
            }
            return;
        }
        if self.gestures.active() && (!self.gesture_ready() || self.midi_recording_busy()) {
            self.gestures.reset(Some(
                "Audio indisponible ou révision périmée. Passe annulée.",
            ));
        }
        if let Err(error) = self.gestures.poll() {
            self.gestures.reset(Some(&error));
        }
    }
    pub(crate) fn gesture_projection(&self) -> String {
        let ready = self.gesture_ready();
        let missing = self
            .gestures
            .link
            .as_ref()
            .map_or(0, |(_, port)| port.missing_frames());
        let mut projection = if let Some(pass) = &self.gestures.pass {
            let cc = self
                .gestures
                .mapping
                .and_then(|(session, address, channel, controller)| {
                    (self.generation == session && address == pass.address)
                        .then(|| format!("CC {controller} · ch. {}", channel + 1))
                });
            json!({"pass":pass.id.to_string(),"phase":if pass.finishing{"ending"}else{"active"},
                "learning":pass.learning,"cc":cc,"value":pass.current})
        } else {
            self.gestures
                .finished
                .clone()
                .unwrap_or_else(|| json!({"phase":"idle"}))
        };
        let preview_ready = self.preview_ready();
        let token = self
            .gestures
            .preview
            .as_ref()
            .filter(|p| preview_ready && p.confirmed)
            .and_then(|p| p.token.as_deref())
            .unwrap_or_default();
        projection["ready"] = json!(ready);
        projection["missingFrames"] = json!(missing);
        projection["previewReady"] = json!(preview_ready);
        projection["previewToken"] = json!(token);
        projection["previewRejected"] =
            json!(self.gestures.rejected_token.as_deref().unwrap_or_default());
        projection.to_string()
    }
    pub(super) fn gesture_command(
        &mut self,
        command: &str,
        address: ParameterAddress,
        request: &Request,
    ) -> Result<(), String> {
        if request.enabled.is_some()
            || request.interpolation.is_some()
            || request.points.is_some()
            || command != "automation.arm" && request.mode.is_some()
            || !matches!(command, "automation.gesture" | "effect.preview")
                && request.value.is_some()
            || command == "effect.preview" && request.pass.is_some()
        {
            return Err("Champs de geste invalides".into());
        }
        if command == "effect.preview" {
            return self.preview_effect(address, request.value);
        }
        let id = request
            .pass
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|i| *i != 0)
            .ok_or("Identifiant de passe invalide")?;
        if command == "automation.arm" {
            if !self.gesture_ready() || self.gestures.active() {
                return Err("Le moteur n’est pas prêt pour cette passe".into());
            }
            let doc = &self.controller.snapshot().document;
            let mode = request.mode.ok_or("Mode de saisie absent")?;
            let clock = Clock::new(doc, address, self.tag().sample_rate)?;
            self.gestures.cancel_preview();
            self.gestures.serial = self.gestures.serial.wrapping_add(1);
            self.gestures.finished = None;
            self.gestures.pass = Some(Pass::new(id, self.gestures.serial, mode, address, clock));
            return Ok(());
        }
        let Some(pass) = self.gestures.pass.as_mut() else {
            // The UI copied the result into its editable draft.
            if command == "automation.cancel" {
                self.gestures.finished = None;
                return Ok(());
            }
            return Err("Passe terminée".into());
        };
        if id != pass.id || address != pass.address {
            return Err("Passe ou cible modifiée".into());
        }
        if pass.finishing && command != "automation.cancel" {
            return Err("Dernier geste en attente".into());
        }
        match command {
            "automation.cancel" => self.gestures.reset(None),
            "automation.learn" => pass.learning = true,
            "automation.unlearn" => {
                pass.learning = false;
                self.gestures.mapping = None;
            }
            "automation.gesture" => {
                pass.cc_release = None;
                if request.value.is_some() && !self.playing {
                    return Err("Lancez la lecture pour écrire la passe".into());
                }
                if request.value.is_some() || pass.mode == Mode::Touch {
                    self.gestures.send(request.value)?;
                }
            }
            "automation.end" => {
                self.gestures.send(None)?;
                if let Some(pass) = self.gestures.pass.as_mut() {
                    pass.finishing = true;
                }
            }
            _ => return Err("Geste inconnu".into()),
        }
        Ok(())
    }
    pub(crate) fn gesture_cc(&mut self, channel: u8, controller: u8, value: u8) {
        if channel > 15 || controller > 127 || value > 127 || !self.gesture_ready() {
            return;
        }
        let Some(pass) = self.gestures.pass.as_mut() else {
            return;
        };
        if pass.finishing {
            return;
        }
        let key = (self.generation, pass.address, channel, controller);
        if pass.learning {
            self.gestures.mapping = Some(key);
            pass.learning = false;
            return;
        }
        if self.gestures.mapping != Some(key) || !self.playing {
            return;
        }
        if pass.mode == Mode::Touch {
            // A continuous controller has no finger-up event.
            pass.cc_release = Some(Instant::now() + Duration::from_millis(250));
        }
        let (lo, hi) = pass.address.range();
        let value = (lo + (hi - lo) * (f32::from(value) / 127.0)).clamp(lo, hi);
        if let Err(error) = self.gestures.send(Some(value)) {
            self.status = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{EffectProgram, SourceFrame};

    fn sample_pass() -> Pass {
        let address = ParameterAddress::TrackControl {
            track: TrackId::new(1),
            parameter: TrackControlParameter::Gain,
        };
        Pass::new(
            4,
            3,
            Mode::Touch,
            address,
            Clock {
                rate: 48000,
                tempo: 120000,
                origin: 0,
                last: 960000,
                spacing: 40,
            },
        )
    }
    fn observe(
        pass: &mut Pass,
        frame: u64,
        position: i64,
        value: Option<f32>,
        playing: bool,
    ) -> Result<(), String> {
        pass.observe(AppliedGesture {
            gesture: Gesture {
                target: pass.target,
                token: pass.serial,
                value,
            },
            engine_frame: frame,
            position,
            playing,
            accepted: true,
        })
    }

    #[test]
    fn actual_blocks_preserve_holds_and_release_to_read_even_after_pause() {
        let mut pass = sample_pass();
        observe(&mut pass, 8000, 100, Some(0.5), true).unwrap();
        observe(&mut pass, 8256, 356, Some(1.0), true).unwrap();
        observe(&mut pass, 8512, 612, None, true).unwrap();
        observe(&mut pass, 8768, 868, Some(0.5), true).unwrap();
        observe(&mut pass, 9072, 1124, None, false).unwrap();
        assert_eq!(
            pass.samples
                .iter()
                .map(|s| (s.tick / 40, s.value, s.start))
                .collect::<Vec<_>>(),
            [
                (100, 0.5, true),
                (355, 0.5, false),
                (356, 1., false),
                (611, 1., false),
                (868, 0.5, true),
                (1123, 0.5, false)
            ]
        );
    }

    #[test]
    fn pre_roll_is_not_written_and_a_reverse_seek_invalidates_the_pass() {
        let mut pass = sample_pass();
        pass.clock.origin = 512;
        observe(&mut pass, 0, 0, Some(0.25), true).unwrap();
        observe(&mut pass, 256, 256, None, true).unwrap();
        assert!(pass.samples.is_empty());
        observe(&mut pass, 384, 384, Some(0.5), true).unwrap();
        observe(&mut pass, 640, 640, None, true).unwrap();
        assert_eq!(pass.samples[0].tick, 0);
        assert!(pass.samples[0].start);
        assert_eq!(pass.samples[1].tick, 127 * 40);
        assert!(observe(&mut pass, 768, 0, Some(1.), true).is_err());
    }

    #[test]
    fn stable_clip_and_insert_address_reject_cross_track_and_mixed_scopes() {
        let mut doc = ProjectDocument::new("Autres cibles");
        let hash = "b".repeat(64);
        let source = studio_domain::MediaAsset::new(
            studio_domain::AssetId::new(24),
            hash.clone(),
            format!("media/{hash}.wav"),
            44100,
            2,
            SourceFrame(44100),
        )
        .unwrap();
        let clip = doc
            .import_audio(source, "B".into(), BeatTime::from_ticks(TICKS_PER_BEAT))
            .unwrap();
        let track = doc.placement(clip).unwrap().track();
        let other = doc.create_audio_track("C".into()).unwrap();
        let device = doc
            .add_effect(track, EffectProgram::LowPass { cutoff_hz: 400. })
            .unwrap();
        let mut payload = json!({"session":"1","revision":"2","track":track.get().to_string(),"clip":clip.get().to_string(),"parameter":"Gain"});
        let resolve = |data: &serde_json::Value| {
            serde_json::from_value::<Request>(data.clone())
                .unwrap()
                .address(&doc)
        };
        let clock = Clock::new(&doc, resolve(&payload).unwrap(), 48000).unwrap();
        assert_eq!(clock.tick(clock.origin), 0);
        assert!(clock.spacing > BeatTime::from_frames(1, 48000, doc.tempo_milli_bpm()).ticks());
        payload["device"] = json!(device.get().to_string());
        assert!(resolve(&payload).is_err());
        payload.as_object_mut().unwrap().remove("clip");
        assert!(resolve(&payload).is_err());
        payload["parameter"] = json!("CutoffHz");
        assert!(matches!(
            resolve(&payload),
            Ok(ParameterAddress::EffectControl { .. })
        ));
        payload["track"] = json!(other.get().to_string());
        assert!(resolve(&payload).is_err());
    }

    #[test]
    fn delayed_reply_from_an_abandoned_pass_never_appears_in_a_new_draft() {
        let mut plan = studio_audio_engine::RenderPlan::new(
            ProjectRevision(1),
            EngineEpoch(1),
            48000,
            Vec::new(),
        )
        .unwrap();
        let tag = JobTag {
            session: 1,
            revision: ProjectRevision(1),
            epoch: EngineEpoch(1),
            sample_rate: 48000,
        };
        let mut port = Gestures {
            link: Some((tag, plan.gesture_port())),
            pass: Some(sample_pass()),
            ..Default::default()
        };
        port.send(Some(1.)).unwrap();
        port.reset(None);
        assert!(!port.active());
        assert!(port.finished.is_none());
        let mut pass = sample_pass();
        pass.serial += 1;
        port.pass = Some(pass);
        let mut engine = studio_audio_engine::AudioEngine::new(plan);
        engine.process(&mut [0.; 64], &mut [0.; 64]);
        port.poll().unwrap();
        assert!(port.active());
        assert!(port.pass.unwrap().samples.is_empty());
    }
}
