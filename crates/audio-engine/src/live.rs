//! One bounded ingress pass per real block, independent of musical transport.
//! Fixed numeric state only; the endpoint/Arc remains owned by AudioEngine.
use crate::{LiveInputReceiver, RenderPlan};
use studio_realtime_contracts::{
    LiveEvent, LiveFault, LiveMessage, LiveNoteHandle, LiveRoute, LiveTarget,
    MAX_LIVE_EVENTS_PER_BLOCK, MAX_LIVE_HELD_NOTES,
};

pub(crate) struct LiveState {
    route: Option<LiveRoute>,
    serial: u64,
    last_stream: u64,
    held: [Option<LiveNoteHandle>; MAX_LIVE_HELD_NOTES],
    events: [LiveEvent; MAX_LIVE_EVENTS_PER_BLOCK],
    count: usize,
    pub consumed: u64,
    pub rejected: u64,
    pub cuts: u64,
}
impl Default for LiveState {
    fn default() -> Self {
        Self {
            route: None,
            serial: 0,
            last_stream: 0,
            held: [None; MAX_LIVE_HELD_NOTES],
            events: [LiveEvent::NoteOff {
                offset: 0,
                id: LiveNoteHandle {
                    stream: 0,
                    occurrence: 0,
                },
            }; MAX_LIVE_EVENTS_PER_BLOCK],
            count: 0,
            consumed: 0,
            rejected: 0,
            cuts: 0,
        }
    }
}
impl LiveState {
    fn clear(&mut self, plan: &mut RenderPlan, serial: u64) {
        for unit in &mut plan.instruments {
            unit.prepared.processor.reset_live();
        }
        self.route = None;
        self.held.fill(None);
        self.count = 0;
        self.serial = serial;
    }
    pub fn cut(&mut self, input: &LiveInputReceiver, plan: &mut RenderPlan, fault: LiveFault) {
        self.cut_at(input, plan, fault, self.serial);
    }
    pub(crate) fn cut_at(
        &mut self,
        input: &LiveInputReceiver,
        plan: &mut RenderPlan,
        fault: LiveFault,
        expected: u64,
    ) {
        self.cuts = self.cuts.saturating_add(1);
        let serial = input
            .safety
            .cut_if_serial(expected, fault)
            .unwrap_or_else(|| input.safety.serial());
        self.clear(plan, serial);
    }
    pub fn plan_change(
        &mut self,
        input: &LiveInputReceiver,
        current: &mut RenderPlan,
        next: &RenderPlan,
    ) {
        // A pending activation requested for the old program must be inhibited.
        // A later explicit Panic/Disable wins over this structural invalidation.
        let structural_serial = input.safety.serial();
        let Some(route) = self.route else {
            return;
        };
        let before = current
            .instruments
            .iter()
            .find(|unit| target(unit) == route.target);
        let after = next
            .instruments
            .iter()
            .find(|unit| target(unit) == route.target);
        let compatible = before
            .zip(after)
            .is_some_and(|(a, b)| a.prepared.program_key == b.prepared.program_key)
            && current.epoch == next.epoch
            && current.sample_rate == next.sample_rate;
        if !compatible {
            self.cut_at(input, current, LiveFault::ProgramChanged, structural_serial);
        }
    }
    pub fn begin_block(&mut self, input: &mut LiveInputReceiver, plan: &mut RenderPlan) {
        self.count = 0;
        if self.serial != input.safety.serial() {
            self.clear(plan, input.safety.serial());
        }
        if input.is_abandoned() {
            if self.route.is_some() {
                self.cut(input, plan, LiveFault::InputLost);
            }
            return;
        }
        let mut activation = false;
        for _ in 0..MAX_LIVE_EVENTS_PER_BLOCK {
            if self.serial != input.safety.serial() {
                self.clear(plan, input.safety.serial());
            }
            let Some(packet) = input.try_pop() else {
                break;
            };
            self.consumed = self.consumed.saturating_add(1);
            let route = packet.route;
            // Expired lifecycle packets cannot cut or reactivate a newer stream.
            if packet.cut_serial != self.serial
                || route.session != input.session
                || route.epoch != input.epoch
                || route.epoch != plan.epoch
                || route.sample_rate != input.sample_rate
                || route.sample_rate != plan.sample_rate
            {
                self.rejected = self.rejected.saturating_add(1);
                continue;
            }
            match packet.message {
                LiveMessage::Activate => {
                    if activation
                        || route.session == 0
                        || route.stream == 0
                        || route.stream <= self.last_stream
                        || route.target.track == 0
                        || route.target.device == 0
                        || !plan
                            .instruments
                            .iter()
                            .any(|unit| target(unit) == route.target)
                    {
                        self.rejected = self.rejected.saturating_add(1);
                        self.cut(input, plan, LiveFault::InvalidRoute);
                        continue;
                    }
                    self.clear(plan, self.serial);
                    self.route = Some(route);
                    self.last_stream = route.stream;
                    activation = true;
                }
                LiveMessage::NoteOn { id, key, velocity } => {
                    if self.route != Some(route) {
                        self.rejected = self.rejected.saturating_add(1);
                        continue;
                    }
                    if id.stream != route.stream
                        || id.occurrence == 0
                        || key > 127
                        || !(1..=127).contains(&velocity)
                        || self.held.contains(&Some(id))
                    {
                        self.rejected = self.rejected.saturating_add(1);
                        self.cut(input, plan, LiveFault::InvalidEvent);
                        continue;
                    }
                    let Some(slot) = self.held.iter_mut().find(|slot| slot.is_none()) else {
                        self.rejected = self.rejected.saturating_add(1);
                        self.cut(input, plan, LiveFault::Saturated);
                        continue;
                    };
                    *slot = Some(id);
                    self.events[self.count] = LiveEvent::NoteOn {
                        offset: 0,
                        id,
                        key,
                        velocity,
                    };
                    self.count += 1;
                }
                LiveMessage::NoteOff { id } => {
                    if self.route != Some(route) {
                        self.rejected = self.rejected.saturating_add(1);
                        continue;
                    }
                    if id.stream != route.stream || id.occurrence == 0 {
                        self.rejected = self.rejected.saturating_add(1);
                        self.cut(input, plan, LiveFault::InvalidEvent);
                        continue;
                    }
                    // A stolen/already ended voice has no DSP state to release.
                    if let Some(slot) = self.held.iter_mut().find(|slot| **slot == Some(id)) {
                        *slot = None;
                        self.events[self.count] = LiveEvent::NoteOff { offset: 0, id };
                        self.count += 1;
                    }
                }
            }
        }
        // ACK only after the whole admission pass: a second Activate in the same
        // batch violates the one-in-flight protocol and cannot overwrite an ACK.
        if self.serial != input.safety.serial() {
            self.clear(plan, input.safety.serial());
        }
        if activation
            && let Some(route) = self.route
            && !input.safety.acknowledge(route.stream, self.serial)
        {
            self.clear(plan, input.safety.serial());
        }
    }
    pub(crate) fn capture_route(&self) -> Option<LiveRoute> {
        self.route
    }
    pub(crate) fn capture_serial(&self) -> u64 {
        self.serial
    }
    pub(crate) fn held_count(&self) -> usize {
        self.held.iter().filter(|note| note.is_some()).count()
    }
    pub fn has_target(&self, wanted: LiveTarget) -> bool {
        self.route.is_some_and(|route| route.target == wanted)
    }
    pub fn events_for(&self, wanted: LiveTarget) -> &[LiveEvent] {
        if self.route.is_some_and(|route| route.target == wanted) {
            &self.events[..self.count]
        } else {
            &[]
        }
    }
}
pub(crate) fn target(unit: &crate::instruments::InstrumentUnit) -> LiveTarget {
    LiveTarget {
        track: unit.prepared.track_id,
        device: unit.prepared.device_id,
    }
}
