//! Stereo echoes and filtered room returns. The wet path keeps running even
//! under a dry automation segment, so opening the mix reveals the existing tail.
use super::{PreparedEffectProcessor, controls, normal, reverb, valid_audio};
use crate::silence_bounded;
use studio_realtime_contracts::{
    AudioBlock, EffectControlParameter, EventSlice, ProcessContext, ProcessStatus, RtProcessor,
    SidechainBlock,
};

type Frame = [f64; 2];

const MAX_TAIL_SECONDS: u32 = 8;

struct Delay {
    samples: Box<[Frame]>,
    cursor: usize,
    primed: bool,
}

impl Delay {
    fn new(rate: u32, ms: f32) -> Self {
        let frames = (f64::from(rate) * f64::from(ms) / 1_000.0).round() as usize;
        Self {
            samples: vec![[0.0; 2]; frames].into_boxed_slice(),
            cursor: 0,
            primed: false,
        }
    }

    fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.samples)
    }

    fn read(&self) -> Frame {
        if self.primed {
            self.samples[self.cursor]
        } else {
            [0.0; 2]
        }
    }

    fn write(&mut self, frame: Frame) {
        self.samples[self.cursor] = frame.map(normal);
        self.cursor += 1;
        if self.cursor == self.samples.len() {
            self.cursor = 0;
            self.primed = true;
        }
    }

    fn reset(&mut self) {
        self.cursor = 0;
        self.primed = false;
    }
}

pub(super) trait WetPath: Send {
    const EXTENDED_RELEASE: bool = false;
    fn take_tail(&mut self, _previous: &mut Self) -> bool {
        false
    }
    fn sample(&mut self, dry: Frame) -> Frame;
    fn reset(&mut self);
}

struct Spatial<T> {
    rate: u32,
    mix: f64,
    wet: T,
}

pub(super) fn prepare<T: WetPath + 'static>(
    rate: u32,
    mix: f32,
    wet: T,
    buffers: usize,
    decay: u64,
) -> PreparedEffectProcessor {
    let limit = if T::EXTENDED_RELEASE {
        studio_realtime_contracts::MAX_RELEASE_SECONDS
    } else {
        MAX_TAIL_SECONDS
    };
    let tail_frames = decay.min(u64::from(rate * limit));
    PreparedEffectProcessor {
        processor: Box::new(Spatial {
            rate,
            mix: f64::from(mix),
            wet,
        }),
        memory_bytes: std::mem::size_of::<Spatial<T>>() + buffers,
        tail_frames: if mix == 0.0 { 0 } else { tail_frames },
        automated_tail_frames: tail_frames,
        // Both delays affect the wet path only, leaving the dry tap aligned.
        latency_frames: 0,
    }
}

impl<T: WetPath + 'static> RtProcessor for Spatial<T> {
    fn take_tail(&mut self, previous: &mut dyn RtProcessor) -> bool {
        (previous as &mut dyn std::any::Any)
            .downcast_mut::<Self>()
            .is_some_and(|old| old.rate == self.rate && self.wet.take_tail(&mut old.wet))
    }

    fn extended_release(&self) -> bool {
        T::EXTENDED_RELEASE
    }
    fn reset(&mut self) {
        self.wet.reset();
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
            || !controls::valid(EffectControlParameter::Mix, audio.left.len(), values)
        {
            self.reset();
            silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        }
        for (i, (left, right)) in audio
            .left
            .iter_mut()
            .zip(audio.right.iter_mut())
            .enumerate()
        {
            let dry = [f64::from(*left), f64::from(*right)];
            let wet = self.wet.sample(dry);
            let mix = values.get(i).map_or(self.mix, |&v| f64::from(v));
            *left = ((1.0 - mix) * dry[0] + mix * wet[0]) as f32;
            *right = ((1.0 - mix) * dry[1] + mix * wet[1]) as f32;
            if !left.is_finite() || !right.is_finite() {
                self.reset();
                silence_bounded(audio);
                return ProcessStatus::InvalidBlock;
            }
        }
        ProcessStatus::Ok
    }
}

// Samples (or repeats) before a pole drops by 80 dB. Control thread only.
fn decay_steps(pole: f64) -> u64 {
    if pole == 0.0 {
        0
    } else {
        (0.0001_f64.ln() / pole.ln()).ceil() as u64
    }
}

pub(super) fn ping_pong(
    rate: u32,
    time_ms: f32,
    feedback: f32,
    damping: f32,
    spread: f32,
    mix: f32,
) -> PreparedEffectProcessor {
    let delay = Delay::new(rate, time_ms);
    let buffers = delay.bytes();
    let frames = delay.samples.len() as u64;
    let feedback = f64::from(feedback);
    // Exact bypass at zero damping. A quarter turn targets ~6.4 kHz and
    // maximum damping targets 700 Hz, independently of the project rate.
    let pole = if damping == 0.0 {
        0.0
    } else {
        let cutoff = 700.0 / f64::from(damping).powf(1.6);
        (-std::f64::consts::TAU * cutoff / f64::from(rate)).exp()
    };
    let tail = frames + decay_steps(feedback) * (frames + decay_steps(pole));
    let wet = PingPong {
        delay,
        feedback,
        fade: (tail > u64::from(rate * MAX_TAIL_SECONDS))
            .then(|| FeedbackFade::new(rate, frames as u32)),
        pole,
        spread: f64::from(spread),
        filtered: [0.0; 2],
    };
    prepare(rate, mix, wet, buffers, tail)
}

// Only delays whose natural decay exceeds the render limit need this.
// Fade the feedback write one delay early so the last *read* reaches zero
// at the limit. The dry injection and the first echo always retain full gain.
struct FeedbackFade {
    hold: u32,
    duration: u32,
    step: f64,
    silence: u32,
    position: u32,
}

impl FeedbackFade {
    const SECONDS: u32 = 3;

    fn new(rate: u32, delay: u32) -> Self {
        let duration = rate * Self::SECONDS;
        Self {
            hold: rate * (MAX_TAIL_SECONDS - Self::SECONDS) - delay,
            duration,
            step: f64::from(duration).recip(),
            silence: 0,
            position: 0,
        }
    }

    fn gain(&mut self, silent: bool) -> f64 {
        // Count only exact stereo silence, regardless of automation or transport.
        self.silence = if silent {
            self.silence.saturating_add(1)
        } else {
            0
        };
        if self.silence > self.hold {
            self.position = (self.position + 1).min(self.duration);
        } else {
            // Restore over at most 10 ms, even for a single new impulse.
            // Every delay requiring the fade is longer than this ramp.
            self.position = self.position.saturating_sub(Self::SECONDS * 100);
        }
        if self.position == 0 {
            return 1.0;
        }
        let x = f64::from(self.duration - self.position) * self.step;
        x * x * (3.0 - 2.0 * x)
    }

    fn reset(&mut self) {
        self.silence = 0;
        self.position = 0;
    }
}

struct PingPong {
    delay: Delay,
    feedback: f64,
    fade: Option<FeedbackFade>,
    pole: f64,
    spread: f64,
    filtered: Frame,
}

impl WetPath for PingPong {
    fn sample(&mut self, [l, r]: Frame) -> Frame {
        let echo = self.delay.read();
        for (filtered, sample) in self.filtered.iter_mut().zip(echo) {
            *filtered = normal((1.0 - self.pole) * sample + self.pole * *filtered);
        }
        let [a, b] = self.filtered;
        let feedback = self.feedback
            * self
                .fade
                .as_mut()
                .map_or(1.0, |fade| fade.gain(l == 0.0 && r == 0.0));
        let s = self.spread;
        // Full spread injects mid on the left and a quieter, inverted side
        // on the right. This starts mono hard left, preserves out-of-phase
        // content, and keeps a hard-panned source audible on mono fold-down.
        // The feedback matrix has unit row sums, even at full crossfeed.
        self.delay.write([
            l + 0.5 * s * (r - l) + feedback * ((1.0 - s) * a + s * b),
            (1.0 - s) * r + 0.25 * s * (r - l) + feedback * ((1.0 - s) * b + s * a),
        ]);
        echo
    }

    fn reset(&mut self) {
        self.delay.reset();
        self.filtered = [0.0; 2];
        if let Some(fade) = &mut self.fade {
            fade.reset();
        }
    }
}

pub(super) fn space(
    rate: u32,
    room_size: f32,
    damping: f32,
    predelay_ms: f32,
    width: f32,
    low_cut_hz: f32,
    mix: f32,
) -> PreparedEffectProcessor {
    let delay = Delay::new(rate, predelay_ms);
    let network = reverb::Network::new(rate, room_size, damping);
    // Bilinear first-order high pass with prewarped cutoff. Its state pole
    // is (1 - g) / (1 + g), strictly inside the unit circle at every rate.
    let g = (std::f64::consts::PI * f64::from(low_cut_hz) / f64::from(rate)).tan();
    let hp_gain = 1.0 / (1.0 + g);
    let buffers = delay.bytes() + network.ring_bytes();
    let tail = network.tail_frames(rate)
        + delay.samples.len() as u64
        + decay_steps((2.0 * hp_gain - 1.0).abs());
    let wet = Space {
        delay,
        network,
        width: f64::from(width),
        hp_gain,
        integrator: [0.0; 2],
    };
    prepare(rate, mix, wet, buffers, tail)
}

struct Space {
    delay: Delay,
    network: reverb::Network,
    width: f64,
    hp_gain: f64,
    integrator: Frame,
}

impl WetPath for Space {
    fn sample(&mut self, dry: Frame) -> Frame {
        let mut signal = if self.delay.samples.is_empty() {
            dry
        } else {
            let delayed = self.delay.read();
            self.delay.write(dry);
            delayed
        };
        for (value, state) in signal.iter_mut().zip(&mut self.integrator) {
            let diff = *value - *state;
            *value = self.hp_gain * diff;
            *state = normal(*state + 2.0 * (1.0 - self.hp_gain) * diff);
        }
        // Feed both sides of the room even for a hard-panned source.
        let [l, r] = signal;
        let [a, b] = self.network.sample([0.8 * l + 0.2 * r, 0.8 * r + 0.2 * l]);
        let mid = 0.5 * (a + b);
        let side = 0.5 * (a - b) * self.width;
        [mid + side, mid - side]
    }

    fn reset(&mut self) {
        self.delay.reset();
        self.integrator = [0.0; 2];
        self.network.reset();
    }
}
