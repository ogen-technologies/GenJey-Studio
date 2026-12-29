//! A live drag replaces one slot in a parallel signal path. The permanent
//! chain continues processing its own input, including any gain automation.
//! Only the edited point and the sections downstream need private histories.
use super::{
    PeakingEq,
    multi::{Coefficients, MultiEq, Section, State, design, tick},
};
use studio_realtime_contracts::{EQ_BANDS, EffectProgram, EqBand, EqShape, RtProcessor};

/// One validated, control-thread-designed point. No table or heap ownership
/// crosses the realtime boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqPreview {
    rate: u32,
    slot: usize,
    shape: EqShape,
    coefficients: Coefficients,
}

impl EqPreview {
    /// Control thread only. Slots are zero based, including newly added points.
    pub fn new(rate: u32, slot: usize, band: EqBand) -> Result<Self, &'static str> {
        if !(8_000..=384_000).contains(&rate) {
            return Err("Effect sample rate must be between 8000 and 384000 Hz");
        }
        if slot >= EQ_BANDS || !band.enabled {
            return Err("EQ preview requires a valid slot and an enabled band");
        }
        let mut bands = [None; EQ_BANDS];
        bands[slot] = Some(band);
        EffectProgram::MultiEq { bands }.validate()?;
        let (coefficients, _) = design(rate, band)(f64::from(band.gain_db));
        Ok(Self {
            rate,
            slot,
            shape: band.shape,
            coefficients,
        })
    }
}

fn target(processor: &mut dyn RtProcessor) -> Option<(u32, &mut Preview)> {
    let any = processor as &mut dyn std::any::Any;
    if any.is::<PeakingEq>() {
        let eq = any.downcast_mut::<PeakingEq>()?;
        return Some((eq.rate, &mut eq.preview));
    }
    let eq = any.downcast_mut::<MultiEq>()?;
    Some((eq.rate, &mut eq.preview))
}

/// Realtime-safe. A newer request supersedes any queued drag position.
/// None fades back to the untouched signal path. Rejection changes nothing.
pub fn set_eq_preview(processor: &mut dyn RtProcessor, change: Option<EqPreview>) -> bool {
    let Some((rate, preview)) = target(processor) else {
        return false;
    };
    if change.is_some_and(|point| point.rate != rate) {
        return false;
    }
    if preview.request != change {
        preview.request = change;
        preview.pending = true;
    }
    true
}

/// Realtime-safe immediate cancellation when reusing an existing processor
/// in a newly published plan. Leaves the permanent filter histories intact.
pub fn clear_eq_preview(processor: &mut dyn RtProcessor) {
    if let Some((_, preview)) = target(processor) {
        *preview = Preview::default();
    }
}

struct Path {
    point: EqPreview,
    states: [State; EQ_BANDS],
}

impl Path {
    fn new(point: EqPreview, sections: &[Option<Section>]) -> Self {
        let mut states = [State::default(); EQ_BANDS];
        for (i, section) in sections.iter().enumerate().skip(point.slot) {
            if let Some(section) = section
                && (i > point.slot
                    || (point.shape == section.band.shape && point.coefficients == section.base))
            {
                states[i] = section.state;
            }
        }
        Self { point, states }
    }

    fn sample(&mut self, inputs: &[[f64; 2]; EQ_BANDS], sections: &[Option<Section>]) -> [f64; 2] {
        let slot = self.point.slot;
        let mut frame = inputs[slot];
        tick(
            self.point.shape,
            &mut self.states[slot],
            &mut frame,
            self.point.coefficients,
        );
        // All slots after the first have fixed coefficients. The prefix is
        // shared with the permanent path, so its automation runs exactly once.
        for (i, section) in sections.iter().enumerate().skip(slot + 1) {
            if let Some(section) = section {
                tick(
                    section.band.shape,
                    &mut self.states[i],
                    &mut frame,
                    section.base,
                );
            }
        }
        frame
    }
}

#[derive(Default)]
pub(super) struct Preview {
    current: Option<Path>,
    next: Option<Path>,
    request: Option<EqPreview>,
    pending: bool,
    remaining: u32,
}

impl Preview {
    pub(super) fn active(&self) -> bool {
        self.pending || self.remaining != 0 || self.current.is_some()
    }

    // At most two temporary paths, even for one change every sample. Finish
    // the four-millisecond fade before admitting the most recent request.
    pub(super) fn begin(&mut self, rate: u32, sections: &[Option<Section>]) {
        if self.pending && self.remaining == 0 {
            self.pending = false;
            if self.current.as_ref().map(|path| path.point) != self.request {
                self.next = self.request.map(|point| Path::new(point, sections));
                self.remaining = rate / 250;
            }
        }
    }

    pub(super) fn begin_legacy(&mut self, rate: u32, coefficients: &[f64; 5], state: &State) {
        if self.pending && self.remaining == 0 {
            self.begin(rate, &[]);
            // Pressing a handle without moving it must not restart a ringing bell.
            if let Some(next) = &mut self.next
                && next.point.slot == 0
                && next.point.shape == EqShape::Bell
                && next.point.coefficients[..5] == coefficients[..]
            {
                next.states[0] = *state;
            }
        }
    }

    pub(super) fn mix(
        &mut self,
        rate: u32,
        original: [f64; 2],
        inputs: &[[f64; 2]; EQ_BANDS],
        sections: &[Option<Section>],
    ) -> [f64; 2] {
        let render = |path: &mut Path| path.sample(inputs, sections);
        let from = self.current.as_mut().map_or(original, render);
        if self.remaining == 0 {
            return from;
        }
        let to = self.next.as_mut().map_or(original, render);
        self.remaining -= 1;
        if self.remaining == 0 {
            self.current = self.next.take();
            return to;
        }
        let t = 1.0 - f64::from(self.remaining) / f64::from(rate / 250 - 1);
        let weight = t * t * (3.0 - 2.0 * t);
        std::array::from_fn(|ch| from[ch] + weight * (to[ch] - from[ch]))
    }
}
