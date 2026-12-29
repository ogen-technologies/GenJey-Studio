//! Physical control values are validated before any audio state changes.
//! Coefficients using exp, pow or trigonometry are prepared off the audio thread.
use studio_realtime_contracts::{EffectControlParameter, MAX_BLOCK_FRAMES};

pub(super) fn valid(param: EffectControlParameter, frames: usize, values: &[f32]) -> bool {
    values.is_empty()
        || (values.len() == frames
            && frames <= MAX_BLOCK_FRAMES
            && values.iter().all(|&value| param.valid_value(value)))
}

/// 2,048 equal intervals, interpolated in coefficient space. The base path
/// bypasses interpolation so installing a constant lane cannot change its PCM.
pub(super) struct Table<const N: usize> {
    base: f32,
    exact: [f64; N],
    low: f64,
    scale: f64,
    rows: Box<[[f64; N]]>,
}
impl<const N: usize> Table<N> {
    const STEPS: usize = 2048;

    pub fn new(base: f32, low: f32, high: f32, coefficients: impl Fn(f64) -> [f64; N]) -> Self {
        let low = f64::from(low);
        let step = (f64::from(high) - low) / Self::STEPS as f64;
        let rows = (0..=Self::STEPS)
            .map(|i| coefficients(low + step * i as f64))
            .collect();
        Self {
            base,
            exact: coefficients(f64::from(base)),
            low,
            scale: 1.0 / step,
            rows,
        }
    }

    pub fn at(&self, value: Option<&f32>) -> [f64; N] {
        let Some(&v) = value else { return self.exact };
        if v == self.base {
            return self.exact;
        }
        let position = (f64::from(v) - self.low) * self.scale;
        if position >= Self::STEPS as f64 {
            return self.rows[Self::STEPS];
        }
        let i = position as usize;
        let t = position - i as f64;
        let (a, b) = (&self.rows[i], &self.rows[i + 1]);
        std::array::from_fn(|k| a[k] + t * (b[k] - a[k]))
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.rows)
    }
}
