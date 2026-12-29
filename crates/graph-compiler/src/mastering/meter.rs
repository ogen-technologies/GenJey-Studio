//! Stereo programme measurements. No full-song buffers.
pub mod live;
use super::filter::{Biquad, Filter};
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::sync::{Arc, LazyLock};

pub(super) fn db(amplitude: f64) -> f64 {
    20.0 * amplitude.max(1e-8).log10()
}
pub(super) fn gain(db: f64) -> f64 {
    10.0_f64.powf(db / 20.)
}

fn twiddles(n: usize) -> Vec<[f64; 2]> {
    let omega = 2. * PI / n as f64;
    (0..n / 2)
        .map(|k| {
            let (s, c) = (omega * k as f64).sin_cos();
            [c, -s]
        })
        .collect()
}

// Both analyzers pack left and right as real and imaginary samples.
fn fft(x: &mut [[f64; 2]], twiddle: &[[f64; 2]]) {
    let n = x.len();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - n.trailing_zeros());
        if i < j {
            x.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        for group in x.chunks_exact_mut(size) {
            let (a, b) = group.split_at_mut(size / 2);
            for (i, (v, w)) in a.iter_mut().zip(b).enumerate() {
                let [c, s] = twiddle[i * (n / size)];
                let re = c * w[0] - s * w[1];
                let im = s * w[0] + c * w[1];
                *w = [v[0] - re, v[1] - im];
                *v = [v[0] + re, v[1] + im];
            }
        }
        size *= 2;
    }
}

/// EQ input display, called off the audio thread with 4096 stereo frames.
/// Band i is centered on 20 × 1000^((i + 0.5) / 100) Hz. The scale is peak
/// dBFS, averaged in power across channels. A full-scale tone on both channels
/// reads near 0 dBFS even if one has reversed polarity.
pub fn input_spectrum(rate: u32, input: &[[f32; 2]]) -> [f32; 100] {
    const FRAMES: usize = 4096;
    const SIZE: usize = FRAMES * 2;
    const FLOOR: f32 = -90.;
    static WINDOW: LazyLock<Vec<f64>> = LazyLock::new(|| {
        (0..FRAMES)
            .map(|i| 0.5 - 0.5 * (2. * PI * i as f64 / FRAMES as f64).cos())
            .collect()
    });
    static TWIDDLE: LazyLock<Vec<[f64; 2]>> = LazyLock::new(|| twiddles(SIZE));
    if input.len() != FRAMES || !(8000..=192000).contains(&rate) {
        return [FLOOR; 100];
    }
    let mut dc = [0.; 2];
    for &[l, r] in input {
        if !l.is_finite() || !r.is_finite() {
            return [FLOOR; 100];
        }
        dc[0] += f64::from(l);
        dc[1] += f64::from(r);
    }
    let dc = dc.map(|sum| sum / FRAMES as f64);
    // Zero-pad the periodic Hann window to halve the spacing of the FFT
    // samples and keep even a tone halfway between them within 0.36 dB.
    let mut x = vec![[0.; 2]; SIZE];
    for ((frame, &[l, r]), w) in x.iter_mut().zip(input).zip(WINDOW.iter()) {
        *frame = [(f64::from(l) - dc[0]) * w, (f64::from(r) - dc[1]) * w];
    }
    fft(&mut x, &TWIDDLE);

    // Fold mirrored powers before converting to dB. The coherent window
    // sum is FRAMES / 2. DC and Nyquist have no separate mirror bin.
    let energy = |[l, r]: [f64; 2]| l * l + r * r;
    let scale = (2. / FRAMES as f64).powi(2);
    for k in 0..=SIZE / 2 {
        let power = if k == 0 || k == SIZE / 2 {
            0.5 * energy(x[k])
        } else {
            energy(x[k]) + energy(x[SIZE - k])
        };
        x[k][0] = power * scale;
    }
    let step = 1000_f64.powf(0.5 / 100.);
    std::array::from_fn(|i| {
        let hz = 20. * 1000_f64.powf((i as f64 + 0.5) / 100.);
        if hz >= f64::from(rate) * 0.5 {
            return FLOOR;
        }
        // Interpolate at the center for sub-bin bass bands. In wide bands
        // retain the strongest bin so a narrow treble peak cannot disappear.
        let center = hz * SIZE as f64 / f64::from(rate);
        let k = center.floor() as usize;
        let mid = x[k][0] + center.fract() * (x[k + 1][0] - x[k][0]);
        let start = (center / step).ceil() as usize;
        let end = ((center * step).ceil() as usize).min(SIZE / 2 + 1);
        let peak = x[start..end].iter().fold(mid, |p, bin| p.max(bin[0]));
        db(peak.sqrt()).clamp(f64::from(FLOOR), 0.) as f32
    })
}

// Half-overlapped square-root Hann windows sum to constant energy. A
// transient on a block boundary must not disappear from the spectrum. Pack the two channels as real and imaginary parts.
// Adding energies of mirrored bins cancels cross terms, including anti-phase.
pub(super) const EDGES: [u32; 8] = [60, 120, 250, 500, 1000, 2500, 6000, 12000];
pub(super) struct Spectrum {
    window: Vec<f64>,
    twiddle: Vec<[f64; 2]>,
    band: Vec<usize>,
}
impl Spectrum {
    pub fn new(rate: u32) -> Arc<Self> {
        let n = (rate / 24).next_power_of_two().clamp(512, 8192) as usize;
        let omega = 2. * PI / n as f64;
        Arc::new(Self {
            window: (0..n)
                .map(|k| (0.5 - 0.5 * (omega * k as f64).cos()).sqrt())
                .collect(),
            twiddle: twiddles(n),
            band: (0..n)
                .map(|k| {
                    let f = k.min(n - k) as f64 * f64::from(rate) / n as f64;
                    EDGES.partition_point(|&edge| f >= f64::from(edge))
                })
                .collect(),
        })
    }
    fn accumulate(&self, x: &mut [[f64; 2]], bins: &mut [f64; 9]) {
        for (frame, w) in x.iter_mut().zip(&self.window) {
            frame[0] *= w;
            frame[1] *= w;
        }
        fft(x, &self.twiddle);
        for (frame, &band) in x.iter().zip(&self.band) {
            bins[band] += frame[0] * frame[0] + frame[1] * frame[1];
        }
    }
}

pub(super) struct Signal {
    spectrum: Arc<Spectrum>,
    data: Vec<[f64; 2]>,
    overlap: Vec<[f64; 2]>,
    bins: [f64; 9],
    power: [f64; 2],
    cross: f64,
    pub peak: f64,
    pub frames: u64,
    pub overs: u64,
}
impl Signal {
    pub fn new(spectrum: Arc<Spectrum>) -> Self {
        Self {
            data: Vec::with_capacity(spectrum.window.len()),
            overlap: vec![[0.; 2]; spectrum.window.len() / 2],
            spectrum,
            bins: [0.; 9],
            power: [0.; 2],
            cross: 0.,
            peak: 0.,
            frames: 0,
            overs: 0,
        }
    }
    pub fn push(&mut self, [l, r]: [f64; 2]) {
        self.power[0] += l * l;
        self.power[1] += r * r;
        self.cross += l * r;
        let peak = l.abs().max(r.abs());
        self.peak = self.peak.max(peak);
        self.overs += u64::from(peak >= 0.999);
        self.frames += 1;
        self.data.push([l, r]);
        if self.data.len() == self.overlap.len() {
            self.analyze_hop();
        }
    }
    fn analyze_hop(&mut self) {
        let half = self.overlap.len();
        self.data.resize(half * 2, [0.; 2]);
        self.data.copy_within(..half, half);
        self.data[..half].copy_from_slice(&self.overlap);
        self.overlap.copy_from_slice(&self.data[half..]);
        if self.data.iter().any(|v| *v != [0., 0.]) {
            self.spectrum.accumulate(&mut self.data, &mut self.bins);
        }
        self.data.clear();
    }
    pub fn boundary(&mut self) {
        if !self.data.is_empty() {
            self.analyze_hop();
        }
        self.analyze_hop();
    }
    pub fn bands(&self) -> [f64; 9] {
        let sum = self.bins.iter().sum::<f64>().max(1e-24);
        self.bins.map(|x| x / sum)
    }
    pub fn rms(&self) -> f64 {
        ((self.power[0] + self.power[1]) / (2. * self.frames.max(1) as f64)).sqrt()
    }
    pub fn correlation(&self) -> f64 {
        (self.cross / (self.power[0] * self.power[1]).sqrt().max(1e-20)).clamp(-1., 1.)
    }
    pub fn json(&self, trim: f64) -> Value {
        json!({"bands":self.bands(), "peak":db(self.peak)+trim,"rms":db(self.rms())+trim,
            "crest":db(self.peak)-db(self.rms()),"correlation":self.correlation(),
            "silent":self.peak < 1e-8,"overs":self.overs,"frames":self.frames})
    }
}

// Band-limited 4x reconstruction with a 24-tap Blackman-windowed sinc.
// This is an intersample estimate, not a certified hardware true-peak meter.
const N: usize = 24;
struct Peak {
    history: [[f64; 2]; N * 2],
    kernel: [[f64; N]; 3],
    pos: usize,
    peak: f64,
}
impl Peak {
    fn new() -> Self {
        let mut kernel = [[0.; N]; 3];
        for (phase, row) in kernel.iter_mut().enumerate() {
            let mut sum = 0.;
            for (i, w) in row.iter_mut().enumerate() {
                let t = PI * (i as f64 + 1. - (N / 2) as f64 - (phase + 1) as f64 / 4.);
                let angle = t / (N / 2) as f64;
                *w = t.sin() / t * (0.42 + 0.5 * angle.cos() + 0.08 * (2. * angle).cos());
                sum += *w;
            }
            for w in row {
                *w /= sum;
            }
        }
        Self {
            history: [[0.; 2]; N * 2],
            kernel,
            pos: 0,
            peak: 0.,
        }
    }
    fn push(&mut self, frame: [f64; 2]) {
        self.history[self.pos] = frame;
        self.history[self.pos + N] = frame;
        self.pos = (self.pos + 1) % N;
        self.peak = self.peak.max(frame[0].abs()).max(frame[1].abs());
        for row in &self.kernel {
            let mut sum = [0.; 2];
            for (f, w) in self.history[self.pos..self.pos + N].iter().zip(row) {
                sum[0] += f[0] * w;
                sum[1] += f[1] * w;
            }
            self.peak = self.peak.max(sum[0].abs()).max(sum[1].abs());
        }
    }
}

fn weighting(rate: u32) -> (Filter, Filter) {
    let rate = f64::from(rate);
    let k = (PI * 1681.974450955533 / rate).tan();
    let v = gain(3.999843853973347);
    let a = k / 0.7071752369554196;
    let shelf = Biquad::normalize(
        [
            v + v.powf(0.4996667741545416) * a + k * k,
            2. * (k * k - v),
            v - v.powf(0.4996667741545416) * a + k * k,
        ],
        [1. + a + k * k, 2. * (k * k - 1.), 1. - a + k * k],
    );
    let k = (PI * 38.13547087602444 / rate).tan();
    let a = k / 0.5003270373238773;
    let d = 1. + a + k * k;
    let hp = Biquad::normalize(
        [1., -2., 1.],
        [1., 2. * (k * k - 1.) / d, (1. - a + k * k) / d],
    );
    (Filter::new(shelf), Filter::new(hp))
}

pub(super) struct Meter {
    pub signal: Signal,
    shelf: Filter,
    highpass: Filter,
    peak: Peak,
    hop: usize,
    step: usize,
    energy: f64,
    last: [f64; 4],
    hops: usize,
    blocks: Vec<f64>,
}
impl Meter {
    pub fn new(rate: u32) -> Self {
        let (shelf, highpass) = weighting(rate);
        Self {
            signal: Signal::new(Spectrum::new(rate)),
            shelf,
            highpass,
            peak: Peak::new(),
            hop: (f64::from(rate) / 10.).round() as usize,
            step: 0,
            energy: 0.,
            last: [0.; 4],
            hops: 0,
            blocks: vec![],
        }
    }
    pub fn push(&mut self, x: [f64; 2]) {
        self.signal.push(x);
        self.peak.push(x);
        let y = self.highpass.process(self.shelf.process(x));
        self.energy += y[0] * y[0] + y[1] * y[1];
        self.step += 1;
        if self.step == self.hop {
            self.last[self.hops % 4] = self.energy / self.hop as f64;
            self.hops += 1;
            if self.hops >= 4 {
                self.blocks.push(self.last.iter().sum::<f64>() * 0.25);
            }
            self.step = 0;
            self.energy = 0.;
        }
    }
    pub fn finish(&mut self) {
        for _ in 0..N {
            self.peak.push([0., 0.]);
        }
        self.signal.boundary();
    }
    pub fn tp(&self) -> f64 {
        db(self.peak.peak)
    }
    pub fn loudness(&self, trim: f64) -> Option<f64> {
        // BS.1770 stereo K weighting, overlapping 400 ms windows, absolute
        // and relative gates. Re-evaluate the absolute gate after final trim.
        let floor = gain(-70. + 0.691 - trim).powi(2);
        let mean = |gate: f64| {
            let mut count = 0;
            let mut sum = 0.;
            for &p in &self.blocks {
                if p > gate {
                    sum += p;
                    count += 1;
                }
            }
            (count > 0).then(|| sum / f64::from(count))
        };
        let power = mean(floor.max(mean(floor)? * 0.1))?;
        Some(-0.691 + 10. * power.log10() + trim)
    }
    pub fn json(&self, trim: f64) -> Value {
        let mut v = self.signal.json(trim);
        v["lufs"] = json!(self.loudness(trim));
        v["tp"] = json!(self.tp() + trim);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eq_tone(rate: u32, hz: f64, channels: [f32; 2]) -> Vec<[f32; 2]> {
        (0..4096)
            .map(|i| {
                let sample = (2. * PI * hz * f64::from(i) / f64::from(rate)).sin() as f32;
                channels.map(|gain| sample * gain)
            })
            .collect()
    }

    #[test]
    fn eq_input_uses_log_bands_and_peak_dbfs_across_engine_rates() {
        for (rate, hz, band) in [
            (8000, 1000., 56),
            (44100, 1000., 56),
            (48000, 100., 23),
            (48000, 1000., 56),
            (96000, 9800., 89),
            (192000, 1000., 56),
        ] {
            let levels = input_spectrum(rate, &eq_tone(rate, hz, [1.; 2]));
            let (index, &peak) = levels
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            assert_eq!(index, band, "{rate} Hz clock, {hz} Hz tone");
            assert!((-0.36..=0.).contains(&peak), "{rate}: {peak}");
            assert!(levels.iter().all(|v| (-90.0..=0.0).contains(v)));
        }
    }

    #[test]
    fn eq_input_preserves_opposite_polarity_and_channel_power() {
        // 1500 Hz falls exactly on a bin at 48 kHz, in band 62.
        for (channels, expected) in [
            ([0.5, 0.5], -6.0206),
            ([0.5, -0.5], -6.0206),
            ([1., 0.], -3.0103),
            ([0., 1.], -3.0103),
            ([2., 2.], 0.),
        ] {
            let levels = input_spectrum(48000, &eq_tone(48000, 1500., channels));
            assert!((levels[62] - expected).abs() < 0.01, "{channels:?}");
        }
    }

    #[test]
    fn eq_input_rejects_bad_frames_and_suppresses_unavailable_frequencies() {
        let floor = [-90.; 100];
        let mut frames = eq_tone(8000, 1000., [1.; 2]);
        let levels = input_spectrum(8000, &frames);
        assert!(levels[77..].iter().all(|&v| v == -90.));
        assert_eq!(input_spectrum(7999, &frames), floor);
        assert_eq!(input_spectrum(192001, &frames), floor);
        assert_eq!(input_spectrum(8000, &frames[..4095]), floor);
        frames[4095][0] = f32::NAN;
        assert_eq!(input_spectrum(8000, &frames), floor);
        frames.fill([0.; 2]);
        assert_eq!(input_spectrum(8000, &frames), floor);
        frames[0][1] = f32::INFINITY;
        assert_eq!(input_spectrum(8000, &frames), floor);
    }

    #[test]
    fn stereo_reference_tone_across_delivery_rates() {
        for rate in [44100, 48000, 88200, 96000, 176400, 192000] {
            let mut m = Meter::new(rate);
            for i in 0..rate * 6 / 10 {
                let v = 0.1 * (2. * PI * 1000. * f64::from(i) / f64::from(rate)).sin();
                m.push([v, v]);
            }
            m.finish();
            let level = m.loudness(0.).unwrap();
            assert!((level + 20.).abs() < 0.13, "{rate}: {level}");
            let bands = m.signal.bands();
            assert!(bands[4] + bands[5] > 0.97);
            assert!((m.signal.correlation() - 1.).abs() < 1e-8);
        }
    }

    #[test]
    fn anti_phase_and_inter_sample_peaks_survive_stereo_analysis() {
        let mut m = Meter::new(48000);
        for i in 0..48000 {
            let v = 0.8 * (PI * 0.5 * f64::from(i) + PI * 0.25).sin();
            m.push([v, -v]);
        }
        m.finish();
        let bands = m.signal.bands();
        assert!(bands[7] + bands[8] > 0.98);
        assert!(m.tp() > db(m.signal.peak) + 2.8);
        assert!((m.signal.correlation() + 1.).abs() < 1e-8);
    }

    #[test]
    fn transient_on_a_window_boundary_is_measured() {
        let mut signal = Signal::new(Spectrum::new(48000));
        signal.push([1., 0.]);
        signal.boundary();
        assert!(signal.bands().iter().all(|v| *v > 0.));
    }
}
