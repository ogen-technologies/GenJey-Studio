//! Bidirectional, revision-local controls. A UI gesture has no document effect
//! until separately committed. Replies carry the consumed audio time, not UI time.
use crate::{PreparedAutomationLane, RenderPlan};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use studio_realtime_contracts::{BlockClock, TrackControlParameter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlTarget {
    Track(u64, TrackControlParameter),
    Clip(u64, TrackControlParameter),
    Insert(u64),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gesture {
    pub target: ControlTarget,
    /// None releases the gesture back to Read.
    pub value: Option<f32>,
    pub token: u64,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppliedGesture {
    pub gesture: Gesture,
    pub engine_frame: u64,
    pub position: i64,
    pub playing: bool,
    pub accepted: bool,
}
struct Request {
    generation: u64,
    gesture: Gesture,
    preview: bool,
    eq: Option<studio_dsp::EqPreview>,
}
pub struct GesturePort {
    tx: Producer<Request>,
    rx: Consumer<AppliedGesture>,
    pending: usize,
    rate: u32,
    spectrum: Option<crate::eq_scope::Reader>,
    master: crate::eq_scope::Reader,
    mono: Arc<AtomicBool>,
    misses: Arc<AtomicU64>,
    reset: Arc<AtomicU64>,
}
const LIMIT: usize = 256;
impl GesturePort {
    pub fn connected(&self) -> bool {
        !self.tx.is_abandoned()
    }

    pub fn send(&mut self, gesture: Gesture) -> Result<(), &'static str> {
        self.enqueue(gesture, false, None)
    }
    /// Transient playback only. Unlike a write pass this can never override
    /// Read and both directions are smoothed before latency compensation.
    pub fn send_preview(&mut self, gesture: Gesture) -> Result<(), &'static str> {
        self.enqueue(gesture, true, None)
    }
    /// Compute the filter away from the render thread. Only the prepared
    /// coefficients cross the callback boundary.
    pub fn send_eq_preview(
        &mut self,
        gesture: Gesture,
        slot: usize,
        band: studio_realtime_contracts::EqBand,
    ) -> Result<(), &'static str> {
        if !matches!(gesture.target, ControlTarget::Insert(_))
            || gesture.value != Some(band.gain_db)
        {
            return Err("Cible d’écoute EQ invalide");
        }
        let change = studio_dsp::EqPreview::new(self.rate, slot, band)?;
        self.enqueue(gesture, true, Some(change))
    }
    /// Return a complete recent window of the selected insert's stereo input.
    /// Zero disables the tap. Only live plans have a gesture port.
    pub fn spectrum_input(&mut self, device: u64) -> Option<&[[f32; 2]]> {
        self.spectrum.as_mut()?.read(device)
    }
    /// Control-side only. Each new nonzero request starts fresh, without
    /// consuming the EQ tap. Zero always restores stereo listening.
    pub fn monitor_master(
        &mut self,
        request: u64,
        mono: bool,
        feed: impl FnMut(bool, &[[f32; 2]]),
    ) {
        self.mono.store(request != 0 && mono, Ordering::Relaxed);
        self.master.drain(request, feed);
    }
    fn enqueue(
        &mut self,
        gesture: Gesture,
        preview: bool,
        eq: Option<studio_dsp::EqPreview>,
    ) -> Result<(), &'static str> {
        if !self.connected() {
            return Err("Le moteur a changé de révision");
        }
        // Reserve a final release even during heavy pointer motion.
        if self.pending >= LIMIT - usize::from(gesture.value.is_some()) {
            return Err("File de gestes pleine");
        }
        self.tx
            .push(Request {
                generation: self.reset.load(Ordering::Acquire),
                gesture,
                preview,
                eq,
            })
            .map_err(|_| "File de gestes pleine")?;
        self.pending += 1;
        Ok(())
    }
    pub fn take(&mut self) -> Option<AppliedGesture> {
        let ack = self.rx.pop().ok()?;
        self.pending -= 1;
        Some(ack)
    }
    pub fn cancel(&self) {
        self.reset.fetch_add(1, Ordering::Release);
    }
    pub fn missing_frames(&self) -> u64 {
        self.misses.load(Ordering::Relaxed)
    }
}
pub(crate) struct Gestures {
    master: crate::eq_scope::Sender,
    mono: Arc<AtomicBool>,
    fold: f32,
    step: f32,
    tx: Producer<AppliedGesture>,
    rx: Consumer<Request>,
    misses: Arc<AtomicU64>,
    reset: Arc<AtomicU64>,
    generation: u64,
    last_position: Option<i64>,
    preview: Option<Gesture>,
    eq_active: bool,
    pub active: Option<Gesture>,
}
impl Gestures {
    pub fn stop_monitor(&mut self) {
        self.master.stop_master();
        self.fold = 0.;
    }

    // Listen after measurement and before the click. No gesture port exists
    // on an offline plan. Closing or abandoning the reader restores stereo.
    pub fn listen(&mut self, playing: bool, left: &mut [f32], right: &mut [f32]) {
        let active = self.master.capture_master(playing, left, right);
        if !playing {
            self.fold = 0.;
            return;
        }
        let mono = active && self.mono.load(Ordering::Relaxed);
        if !mono && self.fold == 0. {
            return;
        }
        for (l, r) in left.iter_mut().zip(right) {
            if mono {
                self.fold = (self.fold + self.step).min(1.);
            } else {
                self.fold = (self.fold - self.step).max(0.);
                if self.fold == 0. {
                    break;
                }
            }
            let mid = 0.5 * *l + 0.5 * *r;
            let stereo = 1. - self.fold;
            *l = *l * stereo + mid * self.fold;
            *r = *r * stereo + mid * self.fold;
        }
    }
}
impl std::fmt::Debug for Gestures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gestures")
            .field("active", &self.active)
            .finish()
    }
}
impl RenderPlan {
    pub fn gesture_port(&mut self) -> GesturePort {
        let (tx, requests) = RingBuffer::new(LIMIT);
        let (replies, rx) = RingBuffer::new(LIMIT);
        let misses = Arc::new(AtomicU64::new(0));
        let reset = Arc::new(AtomicU64::new(0));
        let (output, master) = crate::eq_scope::pair();
        let mono = Arc::new(AtomicBool::new(false));
        self.playback.gestures = Some(Box::new(Gestures {
            master: output,
            mono: mono.clone(),
            fold: 0.,
            step: 200. / self.sample_rate() as f32,
            tx: replies,
            rx: requests,
            misses: misses.clone(),
            reset: reset.clone(),
            generation: 0,
            last_position: None,
            preview: None,
            eq_active: false,
            active: None,
        }));
        let spectrum = self.tracks.as_mut().map(|tracks| {
            let (sender, reader) = crate::eq_scope::pair();
            tracks.eq_scope = Some(sender);
            reader
        });
        GesturePort {
            rate: self.sample_rate(),
            spectrum,
            master,
            mono,
            tx,
            rx,
            pending: 0,
            misses,
            reset,
        }
    }

    /// Control thread, on the replacement live plan only. If the callback
    /// already rendered part of this gesture its history takes precedence.
    pub fn continue_preview(&mut self, target: ControlTarget, from: f32) {
        if let Some(control) = self
            .tracks
            .as_mut()
            .and_then(|t| t.preview_control(target, Some(from)))
        {
            control.start_from(from);
        }
    }

    fn release_preview(&mut self, port: &mut Gestures) {
        let Some(previous) = port.preview.take() else {
            return;
        };
        let Some(tracks) = &mut self.tracks else {
            return;
        };
        if port.eq_active {
            port.eq_active = false;
            if let ControlTarget::Insert(id) = previous.target {
                tracks.preview_eq(id, None);
            }
        } else if let Some(control) = tracks.preview_control(previous.target, None) {
            control.set(None);
        }
    }

    fn apply_preview(
        &mut self,
        port: &mut Gestures,
        gesture: Gesture,
        eq: Option<studio_dsp::EqPreview>,
    ) -> bool {
        if gesture.value.is_none() {
            if !port
                .preview
                .is_some_and(|old| old.target == gesture.target && old.token == gesture.token)
            {
                return false;
            }
            self.release_preview(port);
            return true;
        }
        if port
            .preview
            .is_some_and(|old| old.target != gesture.target || port.eq_active != eq.is_some())
        {
            self.release_preview(port);
        }
        let Some(tracks) = &mut self.tracks else {
            return false;
        };
        if let Some(change) = eq {
            let ControlTarget::Insert(id) = gesture.target else {
                return false;
            };
            if !tracks.preview_eq(id, Some(change)) {
                return false;
            }
        } else if let Some(control) = tracks.preview_control(gesture.target, gesture.value) {
            control.set(gesture.value);
        } else {
            return false;
        }
        port.eq_active = eq.is_some();
        port.preview = Some(gesture);
        true
    }

    pub(crate) fn apply_gestures(&mut self, clock: BlockClock, missing: u64) {
        let Some(mut port) = self.playback.gestures.take() else {
            return;
        };
        port.misses.store(missing, Ordering::Relaxed);
        // Acquire the request before reading the generation. A fresh press
        // published concurrently with a cancellation must see its own reset.
        let next = port.rx.pop();
        let generation = port.reset.load(Ordering::Acquire);
        let discard = generation != port.generation || port.rx.is_abandoned();
        if discard {
            port.active = None;
            port.generation = generation;
        }
        if discard || !clock.playing() {
            self.release_preview(&mut port);
        }
        if clock.playing() {
            port.last_position = Some(crate::automation::transport(clock, clock.frames() as usize));
        }
        // At most one value per block, so quick press/release always has a
        // real audible interval and two distinct sample boundaries.
        if let Ok(request) = next {
            let gesture = request.gesture;
            let current = request.generation == generation && !port.rx.is_abandoned();
            let accepted = if request.preview {
                current
                    && clock.playing()
                    && port.active.is_none()
                    && self.apply_preview(&mut port, gesture, request.eq)
            } else {
                current && self.valid_manual(gesture)
            };
            if accepted && !request.preview {
                if gesture.value.is_some() {
                    self.release_preview(&mut port);
                    port.active = Some(gesture);
                } else if port.active.is_some_and(|g| g.target == gesture.target) {
                    port.active = None;
                }
            }
            if port
                .tx
                .push(AppliedGesture {
                    gesture,
                    position: if !clock.playing() && gesture.value.is_none() {
                        port.last_position.unwrap_or(clock.transport_start().0)
                    } else {
                        clock.transport_start().0
                    },
                    engine_frame: clock.engine_start().0,
                    playing: clock.playing(),
                    accepted,
                })
                .is_err()
            {
                self.release_preview(&mut port);
                port.active = None;
            }
        }
        self.playback.gestures = Some(port);
    }

    fn valid_manual(&self, gesture: Gesture) -> bool {
        match gesture.target {
            ControlTarget::Track(id, p) => {
                self.tracks.as_ref().is_some_and(|t| {
                    t.tracks
                        .iter()
                        .any(|u| u.id == id && u.automation.is_some())
                }) && valid_gesture(p, gesture.value)
            }
            ControlTarget::Clip(id, p) => {
                valid_gesture(p, gesture.value)
                    && (self.clips.iter().any(|c| c.clip.id == id)
                        || self.playback.launcher.iter().any(|c| {
                            c.clip == id
                                && matches!(
                                    c.content,
                                    crate::launcher_sources::LauncherContent::Audio(_)
                                )
                        }))
            }
            ControlTarget::Insert(id) => self
                .tracks
                .as_ref()
                .is_some_and(|t| t.accepts_gesture(id, gesture.value)),
        }
    }
    pub(crate) fn manual(&self) -> Option<Gesture> {
        self.playback.gestures.as_ref().and_then(|p| p.active)
    }
}
pub(crate) fn valid_gesture(p: TrackControlParameter, value: Option<f32>) -> bool {
    value.is_none_or(|v| match p {
        TrackControlParameter::Gain => (0.0..=4.0).contains(&v),
        TrackControlParameter::Pan => (-1.0..=1.0).contains(&v),
    })
}

#[derive(Debug, Default)]
pub(crate) struct ClipCurves {
    pub gain: Option<crate::automation::Curve>,
    pub pan: Option<crate::automation::Curve>,
}
impl crate::model::ClipUnit {
    #[inline]
    pub(crate) fn level(&self, local: u64, manual: Option<Gesture>) -> [f32; 2] {
        let live =
            manual.filter(|v| matches!(v.target,ControlTarget::Clip(id,_) if id==self.clip.id));
        if live.is_none() && self.curves.is_none() {
            return self.channel_gain;
        }
        let mut gain = self
            .curves
            .as_ref()
            .and_then(|c| c.gain.as_ref())
            .map_or(self.clip.gain, |v| v.value(local as i64));
        let mut pan = self
            .curves
            .as_ref()
            .and_then(|c| c.pan.as_ref())
            .map_or(self.clip.pan, |v| v.value(local as i64));
        if let Some(Gesture {
            target: ControlTarget::Clip(_, p),
            value: Some(v),
            ..
        }) = live
        {
            match p {
                TrackControlParameter::Gain => gain = v,
                TrackControlParameter::Pan => pan = v,
            }
        }
        studio_dsp::pan_coefficients(pan).map(|p| p * gain)
    }
}
pub struct PreparedInsertControl {
    pub track: u64,
    pub device: u64,
    pub base: f32,
    pub range: (f32, f32),
    pub curve: Option<(
        studio_realtime_contracts::AutomationInterpolation,
        Vec<crate::PreparedAutomationPoint>,
    )>,
}
impl RenderPlan {
    pub fn with_local_controls(
        mut self,
        clips: Vec<(u64, PreparedAutomationLane)>,
        effects: Vec<PreparedInsertControl>,
    ) -> Result<Self, String> {
        for (id, lane) in clips {
            let unit = self
                .clips
                .iter_mut()
                .chain(
                    self.playback
                        .launcher
                        .iter_mut()
                        .filter_map(|s| match &mut s.content {
                            crate::launcher_sources::LauncherContent::Audio(u) => Some(u),
                            _ => None,
                        }),
                )
                .find(|u| u.clip.id == id && u.clip.track_id == lane.track)
                .ok_or("Clip d’automation introuvable")?;
            let curves = unit.curves.get_or_insert_with(Default::default);
            let dst = match lane.parameter {
                TrackControlParameter::Gain => &mut curves.gain,
                TrackControlParameter::Pan => &mut curves.pan,
            };
            if dst.is_some() {
                return Err("Courbe de clip en double".into());
            }
            *dst = Some(crate::automation::Curve::checked(
                lane.interpolation,
                lane.points,
                |v| valid_gesture(lane.parameter, Some(v)),
            )?);
        }
        if let Some(pipeline) = &mut self.tracks {
            pipeline.configure_inserts(effects)?;
        }
        Ok(self)
    }
}
