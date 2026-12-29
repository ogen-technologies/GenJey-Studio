//! Fixed-voice subtractive DSP; preparation is control-thread work, processing
//! and immediate reset use exclusively owned state without heap operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SynthWaveform {
    Sine,
    Saw,
    Square,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SynthConfig {
    pub waveform: SynthWaveform,
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    pub release_ms: f32,
    pub cutoff_hz: f32,
    pub gain: f32,
}
impl Default for SynthConfig {
    fn default() -> Self {
        Self {
            waveform: SynthWaveform::Saw,
            attack_ms: 5.0,
            decay_ms: 150.0,
            sustain: 0.65,
            release_ms: 120.0,
            cutoff_hz: 1800.0,
            gain: 0.2,
        }
    }
}

use crate::sources::{VoiceIdentity, remap_voice_index, valid_live};
use studio_realtime_contracts::{
    AudioBlock, Event, EventSlice, LiveEvent, MAX_BLOCK_FRAMES, MAX_INSTRUMENT_EVENTS_PER_BLOCK,
    MAX_INSTRUMENT_VOICES, ProcessContext, ProcessStatus, RtNoteHandle, RtProcessor,
    SequenceRunWindow,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}
#[derive(Clone, Copy)]
struct Voice {
    id: VoiceIdentity,
    stage: Stage,
    phase: f64,
    step: f64,
    level: f32,
    velocity: f32,
    filter: f32,
    remaining: u32,
    release_step: f32,
    age: u64,
    release_age: u64,
}
impl Voice {
    const EMPTY: Self = Self {
        id: VoiceIdentity::EMPTY,
        stage: Stage::Idle,
        phase: 0.0,
        step: 0.0,
        level: 0.0,
        velocity: 0.0,
        filter: 0.0,
        remaining: 0,
        release_step: 0.0,
        age: 0,
        release_age: 0,
    };
}
/// Fixed 16-voice subtractive synthesizer. Coefficients/table are prepared off RT;
/// process/reset have exclusive ownership and never allocate or release heap.
/// Saw/square use PolyBLEP where the fundamental is below Nyquist. Frequencies
/// above Nyquist at low sample rates alias; no silent pitch substitution is made.
pub struct SubtractiveSynth {
    sample_rate: u32,
    config: SynthConfig,
    voices: [Voice; MAX_INSTRUMENT_VOICES],
    steps: [f64; 128],
    attack: u32,
    decay: u32,
    release: u32,
    filter_coefficient: f32,
    sequence: u64,
    stolen: u64,
}
impl SubtractiveSynth {
    pub fn prepare(sample_rate: u32, config: SynthConfig) -> Result<Self, String> {
        if !(8000..=192000).contains(&sample_rate) {
            return Err("Synth frequency must be 8–192 kHz".into());
        }
        for (name, value, min, max) in [
            ("attack", config.attack_ms, 0.5, 5000.0),
            ("decay", config.decay_ms, 0.5, 5000.0),
            ("sustain", config.sustain, 0.0, 1.0),
            ("release", config.release_ms, 0.5, 10000.0),
            ("cutoff", config.cutoff_hz, 20.0, 20000.0),
            ("gain", config.gain, 0.0, 1.0),
        ] {
            if !value.is_finite() || !(min..=max).contains(&value) {
                return Err(format!("Invalid synth {name}"));
            }
        }
        let frames =
            |ms: f32| ((f64::from(ms) * f64::from(sample_rate) / 1000.0).round() as u32).max(1);
        let cutoff = f64::from(config.cutoff_hz).min(f64::from(sample_rate) * 0.45);
        Ok(Self {
            sample_rate,
            config,
            voices: [Voice::EMPTY; MAX_INSTRUMENT_VOICES],
            steps: std::array::from_fn(|key| {
                440.0 * 2.0_f64.powf((key as f64 - 69.0) / 12.0) / f64::from(sample_rate)
            }),
            attack: frames(config.attack_ms),
            decay: frames(config.decay_ms),
            release: frames(config.release_ms),
            filter_coefficient: (1.0
                - (-std::f64::consts::TAU * cutoff / f64::from(sample_rate)).exp())
                as f32,
            sequence: 0,
            stolen: 0,
        })
    }
    pub fn stolen_voices(&self) -> u64 {
        self.stolen
    }
    fn next_sequence(&mut self) -> u64 {
        self.sequence = self.sequence.saturating_add(1);
        self.sequence
    }
    fn note_on(&mut self, id: VoiceIdentity, key: u8, velocity: u8, gain: f32) {
        let existing = self
            .voices
            .iter()
            .position(|v| v.stage != Stage::Idle && v.id == id);
        let free = self.voices.iter().position(|v| v.stage == Stage::Idle);
        let index = if let Some(index) = existing.or(free) {
            index
        } else {
            self.stolen = self.stolen.saturating_add(1);
            self.voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.stage == Stage::Release)
                .min_by_key(|(i, v)| (v.release_age, *i))
                .or_else(|| {
                    self.voices
                        .iter()
                        .enumerate()
                        .min_by_key(|(i, v)| (v.age, *i))
                })
                .map(|(i, _)| i)
                .unwrap_or(0)
        };
        let age = self.next_sequence();
        self.voices[index] = Voice {
            id,
            stage: Stage::Attack,
            phase: 0.0,
            step: self.steps[key as usize],
            level: 0.0,
            velocity: f32::from(velocity) / 127.0 * gain,
            filter: 0.0,
            remaining: self.attack,
            release_step: 0.0,
            age,
            release_age: 0,
        };
    }
    fn note_off(&mut self, id: VoiceIdentity) {
        let age = self.next_sequence();
        for v in &mut self.voices {
            if v.id == id && !matches!(v.stage, Stage::Idle | Stage::Release) {
                v.stage = Stage::Release;
                v.remaining = self.release;
                v.release_step = v.level / self.release as f32;
                v.release_age = age;
            }
        }
    }
    fn apply(&mut self, event: Event) {
        match event {
            Event::NoteOn {
                id,
                key,
                velocity,
                gain,
                ..
            } => self.note_on(VoiceIdentity::Sequenced(id), key, velocity, gain),
            Event::NoteOff { id, .. } => self.note_off(VoiceIdentity::Sequenced(id)),
            Event::AllNotesOff { .. } => self.reset_sequence(),
        }
    }
    fn sample(&mut self, sequencer_running: bool) -> f32 {
        let mut sum = 0.0;
        for v in &mut self.voices {
            if !sequencer_running && v.id.is_sequenced() {
                continue;
            }
            match v.stage {
                Stage::Idle => continue,
                Stage::Attack => {
                    v.level = (v.level + 1.0 / self.attack as f32).min(1.0);
                    v.remaining -= 1;
                    if v.remaining == 0 {
                        v.level = 1.0;
                        v.stage = Stage::Decay;
                        v.remaining = self.decay;
                    }
                }
                Stage::Decay => {
                    v.level = (v.level - (1.0 - self.config.sustain) / self.decay as f32)
                        .max(self.config.sustain);
                    v.remaining -= 1;
                    if v.remaining == 0 {
                        v.level = self.config.sustain;
                        v.stage = Stage::Sustain;
                    }
                }
                Stage::Sustain => v.level = self.config.sustain,
                Stage::Release => {
                    v.level = (v.level - v.release_step).max(0.0);
                    v.remaining -= 1;
                    if v.remaining == 0 {
                        *v = Voice::EMPTY;
                        continue;
                    }
                }
            }
            let raw = match self.config.waveform {
                SynthWaveform::Sine => (std::f64::consts::TAU * v.phase).sin(),
                SynthWaveform::Saw => 2.0 * v.phase - 1.0 - blep(v.phase, v.step),
                SynthWaveform::Square => {
                    let raw = if v.phase < 0.5 { 1.0 } else { -1.0 };
                    raw + blep(v.phase, v.step) - blep((v.phase + 0.5) % 1.0, v.step)
                }
            } as f32;
            v.filter += self.filter_coefficient * (raw - v.filter);
            if v.filter.abs() < 1.0e-20 {
                v.filter = 0.0;
            }
            sum += v.filter * v.level * v.velocity * self.config.gain;
            v.phase = (v.phase + v.step) % 1.0;
        }
        sum
    }
}
fn blep(phase: f64, step: f64) -> f64 {
    if step >= 0.5 {
        return 0.0;
    }
    if phase < step {
        let t = phase / step;
        2.0 * t - t * t - 1.0
    } else if phase > 1.0 - step {
        let t = (phase - 1.0) / step;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}
fn event_key(event: &Event) -> (u32, u8) {
    match event {
        Event::AllNotesOff { offset } => (*offset, 0),
        Event::NoteOff { offset, .. } => (*offset, 1),
        Event::NoteOn { offset, .. } => (*offset, 2),
    }
}
impl RtProcessor for SubtractiveSynth {
    fn remap_sequence_note(&mut self, old: RtNoteHandle, new: RtNoteHandle) -> bool {
        let Some(index) = remap_voice_index(
            self.voices.iter().map(|v| (v.id, v.stage != Stage::Idle)),
            old,
            new,
        ) else {
            return false;
        };
        self.voices[index].id = VoiceIdentity::Sequenced(new);
        true
    }
    fn reset(&mut self) {
        self.voices = [Voice::EMPTY; MAX_INSTRUMENT_VOICES];
        self.sequence = 0;
    }
    fn reset_sequence(&mut self) {
        for voice in &mut self.voices {
            if voice.id.is_sequenced() {
                *voice = Voice::EMPTY;
            }
        }
    }
    fn reset_live(&mut self) {
        for voice in &mut self.voices {
            if !voice.id.is_sequenced() {
                *voice = Voice::EMPTY;
            }
        }
    }
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus {
        self.process_sources(ctx, audio, events, &[], true)
    }
    fn process_sources(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        sequencer_running: bool,
    ) -> ProcessStatus {
        let Ok(window) = SequenceRunWindow::new(
            audio.left.len() as u32,
            if sequencer_running {
                0
            } else {
                audio.left.len() as u32
            },
        ) else {
            crate::silence_bounded(audio);
            return ProcessStatus::InvalidBlock;
        };
        self.process_sources_window(ctx, audio, events, live, window)
    }
    fn process_sources_window(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        window: SequenceRunWindow,
    ) -> ProcessStatus {
        let frames = audio.left.len();
        let mut valid = frames == audio.right.len()
            && frames <= MAX_BLOCK_FRAMES
            && ctx.sample_rate == self.sample_rate
            && events.len() <= MAX_INSTRUMENT_EVENTS_PER_BLOCK
            && frames == window.frames() as usize
            && valid_live(live, frames);
        if valid {
            let mut previous = None;
            for event in events {
                let order = event_key(event);
                if !window.runs_at(order.0) || previous.is_some_and(|old| old > order) {
                    valid = false;
                    break;
                }
                previous = Some(order);
                let handle = match event {
                    Event::NoteOn {
                        id,
                        key,
                        velocity,
                        gain,
                        ..
                    } => {
                        if *key > 127
                            || !(1..=127).contains(velocity)
                            || !gain.is_finite()
                            || !(0.0..=4.0).contains(gain)
                        {
                            valid = false;
                            break;
                        }
                        Some(id)
                    }
                    Event::NoteOff { id, .. } => Some(id),
                    Event::AllNotesOff { .. } => None,
                };
                if handle.is_some_and(|id| id.clip == 0 || id.note == 0) {
                    valid = false;
                    break;
                }
            }
        }
        if !valid {
            crate::silence_bounded(audio);
            self.reset();
            return ProcessStatus::InvalidBlock;
        }
        audio.left.fill(0.0);
        audio.right.fill(0.0);
        let mut next = 0;
        let mut next_live = 0;
        for frame in 0..frames {
            while next < events.len() && event_key(&events[next]).0 as usize == frame {
                self.apply(events[next]);
                next += 1;
            }
            while next_live < live.len() && live[next_live].offset() as usize == frame {
                match live[next_live] {
                    LiveEvent::NoteOn {
                        id, key, velocity, ..
                    } => self.note_on(VoiceIdentity::Live(id), key, velocity, 1.0),
                    LiveEvent::NoteOff { id, .. } => self.note_off(VoiceIdentity::Live(id)),
                }
                next_live += 1;
            }
            let sample = self.sample(window.runs_at(frame as u32));
            audio.left[frame] = sample;
            audio.right[frame] = sample;
        }
        ProcessStatus::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{EngineFrame, RtNoteHandle, TransportPosition};

    #[test]
    fn voice_stealing_prefers_oldest_release_then_oldest_active() {
        let mut synth = SubtractiveSynth::prepare(48_000, SynthConfig::default()).unwrap();
        let id = |note| RtNoteHandle { clip: 1, note };
        let on = |note| Event::NoteOn {
            offset: 0,
            id: id(note),
            key: 60,
            velocity: 100,
            gain: 1.0,
        };
        let context = ProcessContext {
            engine_frame: EngineFrame(0),
            transport: TransportPosition(0),
            sample_rate: 48_000,
        };
        let events: [_; MAX_INSTRUMENT_VOICES] = std::array::from_fn(|i| on(i as u64 + 1));
        let mut left = [0.0; 1];
        let mut right = [0.0; 1];
        let mut process = |synth: &mut SubtractiveSynth, events: &[Event]| {
            assert_eq!(
                synth.process(
                    &context,
                    &mut AudioBlock {
                        left: &mut left,
                        right: &mut right
                    },
                    events
                ),
                ProcessStatus::Ok
            );
        };
        process(&mut synth, &events);
        process(
            &mut synth,
            &[
                Event::NoteOff {
                    offset: 0,
                    id: id(5),
                },
                Event::NoteOff {
                    offset: 0,
                    id: id(9),
                },
            ],
        );
        process(&mut synth, &[on(17)]);
        assert!(
            !synth
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(5)))
        );
        assert!(
            synth
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(1)))
        );
        process(&mut synth, &[on(18)]);
        assert!(
            !synth
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(9)))
        );
        process(&mut synth, &[on(19)]);
        assert!(
            !synth
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(1)))
        );
        assert_eq!(synth.stolen_voices(), 3);
        process(&mut synth, &[on(19)]);
        assert_eq!(synth.stolen_voices(), 3);
        synth.reset();
        assert!(synth.voices.iter().all(|v| v.stage == Stage::Idle));
    }
}
