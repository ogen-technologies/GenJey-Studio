//! Seven fixed identities per insert. Bell sections keep the original PCM and
//! state convention. The other shapes implement the same W3C Audio EQ Cookbook
//! transfer functions using two trapezoidal integrators. A shelf gain edit
//! moves its poles, so its state lives in the integrators, not in coefficients.
use super::preview::Preview;
use super::{
    AudioBlock, EffectControlParameter, EventSlice, PeakingEq, PreparedEffectProcessor,
    ProcessContext, ProcessStatus, RtProcessor, SidechainBlock, bell, controls, normal, pole_tail,
    silence_bounded, tick_bell, valid_audio,
};
use studio_realtime_contracts::{EQ_BANDS, EqBand, EqShape};

pub(super) type Coefficients = [f64; 6];
pub(super) type State = [[f64; 2]; 2];

pub(super) struct Section {
    pub(super) band: EqBand,
    pub(super) base: Coefficients,
    pub(super) state: State,
}

pub(super) fn tick(
    shape: EqShape,
    states: &mut State,
    frame: &mut [f64; 2],
    coefficients: Coefficients,
) {
    if shape == EqShape::Bell {
        let [b0, b1, b2, a1, a2, _] = coefficients;
        for (sample, state) in frame.iter_mut().zip(states) {
            *sample = tick_bell(state, *sample, [b0, b1, b2, a1, a2]);
        }
    } else {
        let [a, b, c, dry, band, low] = coefficients;
        for (sample, state) in frame.iter_mut().zip(states) {
            let input = *sample - state[1];
            let bp = a * state[0] + b * input;
            let lp = state[1] + b * state[0] + c * input;
            state[0] = normal(2.0 * bp - state[0]);
            state[1] = normal(2.0 * lp - state[1]);
            *sample = dry * *sample + band * bp + low * lp;
        }
    }
}

pub(super) struct MultiEq {
    pub(super) rate: u32,
    pub(super) preview: Preview,
    sections: [Option<Section>; EQ_BANDS],
    // Only the first slot owns an automation lane. A missing or bypassed
    // slot must never redirect controls to the next active point.
    first: Option<controls::Table<6>>,
}

pub(super) fn design(rate: u32, band: EqBand) -> impl Fn(f64) -> (Coefficients, u64) + Copy {
    let clamped = f64::from(band.frequency_hz).min(f64::from(rate) * 0.45);
    let tangent = (std::f64::consts::PI * clamped / f64::from(rate)).tan();
    let k = 1.0 / f64::from(band.q);
    let peaking = bell(rate, band.frequency_hz, band.q);
    move |db| {
        let amplitude = 10.0_f64.powf(db / 40.0);
        // Prewarp the analog prototype, then mix input, bandpass and
        // lowpass outputs. Both shelves use Q directly, like the bell.
        let (g, dry, bp, lp) = match band.shape {
            EqShape::Bell => {
                let [b0, b1, b2, a1, a2] = peaking(db);
                let tail = if db == 0.0 {
                    0
                } else {
                    pole_tail(rate, a1, a2)
                };
                return ([b0, b1, b2, a1, a2, 0.0], tail);
            }
            EqShape::LowShelf => (
                tangent / amplitude.sqrt(),
                1.0,
                k * (amplitude - 1.0),
                amplitude * amplitude - 1.0,
            ),
            EqShape::HighShelf => (
                tangent * amplitude.sqrt(),
                amplitude * amplitude,
                k * amplitude * (1.0 - amplitude),
                1.0 - amplitude * amplitude,
            ),
            EqShape::HighPass => (tangent, 1.0, -k, -1.0),
            EqShape::LowPass => (tangent, 0.0, 0.0, 1.0),
            EqShape::Notch => (tangent, 1.0, -k, 0.0),
        };
        let a = 1.0 / (1.0 + g * (g + k));
        let b = g * a;
        let c = g * b;
        let tail = if bp == 0.0 && lp == 0.0 && dry == 1.0 {
            0
        } else {
            pole_tail(rate, 2.0 * (g * g - 1.0) * a, (1.0 + g * (g - k)) * a)
        };
        ([a, b, c, dry, bp, lp], tail)
    }
}

pub(in super::super) fn prepare(
    rate: u32,
    bands: [Option<EqBand>; EQ_BANDS],
) -> PreparedEffectProcessor {
    let mut first = None;
    let mut tail_frames = 0;
    let mut automated_tail_frames = 0;
    let sections = std::array::from_fn(|i| {
        let band = bands[i].filter(|b| b.enabled)?;
        let at = design(rate, band);
        let (base, tail) = at(f64::from(band.gain_db));
        tail_frames += tail;
        if i == 0
            && matches!(
                band.shape,
                EqShape::Bell | EqShape::LowShelf | EqShape::HighShelf
            )
        {
            let (lo, hi) = EffectControlParameter::EqGainDb.range();
            // The slowest pole is at an endpoint as damping (bell) or
            // prewarped frequency (shelf) changes. Include flat base bands.
            automated_tail_frames += tail.max(at(f64::from(lo)).1).max(at(f64::from(hi)).1);
            first = Some(controls::Table::new(band.gain_db, lo, hi, |db| at(db).0));
        } else {
            automated_tail_frames += tail;
        }
        Some(Section {
            band,
            base,
            state: [[0.0; 2]; 2],
        })
    });
    let memory_bytes =
        std::mem::size_of::<MultiEq>() + first.as_ref().map_or(0, controls::Table::bytes);
    let limit = u64::from(rate) * 8;
    PreparedEffectProcessor {
        processor: Box::new(MultiEq {
            rate,
            preview: Preview::default(),
            sections,
            first,
        }),
        memory_bytes,
        tail_frames: tail_frames.min(limit),
        automated_tail_frames: automated_tail_frames.min(limit),
        latency_frames: 0,
    }
}

impl MultiEq {
    // Converting an existing insert or undoing the conversion can preserve
    // the first bell without swapping the new program's table.
    pub(super) fn swap_legacy(&mut self, legacy: &mut PeakingEq) -> bool {
        let Some(section) = &mut self.sections[0] else {
            return false;
        };
        if self.rate != legacy.rate
            || section.band.shape != EqShape::Bell
            || section.band.frequency_hz != legacy.frequency
            || section.band.q != legacy.q
        {
            return false;
        }
        std::mem::swap(&mut section.state, &mut legacy.state);
        true
    }
}

impl RtProcessor for MultiEq {
    fn take_tail(&mut self, previous: &mut dyn RtProcessor) -> bool {
        let previous = previous as &mut dyn std::any::Any;
        if let Some(legacy) = previous.downcast_mut::<PeakingEq>() {
            return self.swap_legacy(legacy);
        }
        let Some(old) = previous.downcast_mut::<Self>() else {
            return false;
        };
        if self.rate != old.rate {
            return false;
        }
        let mut retained = false;
        for (now, before) in self.sections.iter_mut().zip(&mut old.sections) {
            let (Some(a), Some(b)) = (now, before) else {
                continue;
            };
            if a.band.shape == b.band.shape
                && a.band.frequency_hz == b.band.frequency_hz
                && a.band.q == b.band.q
            {
                std::mem::swap(&mut a.state, &mut b.state);
                retained = true;
            }
        }
        retained
    }

    fn reset(&mut self) {
        self.preview = Preview::default();
        for section in self.sections.iter_mut().flatten() {
            section.state = [[0.0; 2]; 2];
        }
    }

    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus {
        if !events.is_empty() {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        self.process_automated(ctx, audio, None, &[])
    }

    fn process_automated(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _sidechain: Option<SidechainBlock<'_>>,
        values: &[f32],
    ) -> ProcessStatus {
        if !valid_audio(self.rate, ctx, audio)
            || !controls::valid(EffectControlParameter::EqGainDb, audio.left.len(), values)
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        let audition = self.preview.active();
        let mut inputs = [[0.0; 2]; EQ_BANDS];
        for (index, (left, right)) in audio
            .left
            .iter_mut()
            .zip(audio.right.iter_mut())
            .enumerate()
        {
            let mut frame = [f64::from(*left), f64::from(*right)];
            if audition {
                self.preview.begin(self.rate, &self.sections);
            }
            for (slot, section) in self.sections.iter_mut().enumerate() {
                if audition {
                    inputs[slot] = frame;
                }
                let Some(section) = section else { continue };
                let coefficients = match (slot, &self.first) {
                    (0, Some(table)) => table.at(values.get(index)),
                    _ => section.base,
                };
                tick(
                    section.band.shape,
                    &mut section.state,
                    &mut frame,
                    coefficients,
                );
            }
            if audition {
                frame = self.preview.mix(self.rate, frame, &inputs, &self.sections);
            }
            *left = frame[0] as f32;
            *right = frame[1] as f32;
        }
        if !audio
            .left
            .iter()
            .chain(audio.right.iter())
            .all(|sample| sample.is_finite())
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        ProcessStatus::Ok
    }
}
