//! Prepared immutable samples and sampler contracts. Preparation is control-only.
use std::sync::Arc;

pub const MAX_DRUM_PADS: usize = 16;
pub const MAX_SAMPLE_SECONDS: u32 = 60;

/// Immutable source frames may be shared by independent live/offline processors.
/// Clone/drop the bank on the control thread; voices must retain numeric handles.
#[derive(Clone, Debug)]
pub struct SampleBank {
    source_rate: u32,
    frames: Arc<[[f32; 2]]>,
}
impl SampleBank {
    pub fn new(source_rate: u32, frames: Vec<[f32; 2]>) -> Result<Self, String> {
        if !(8000..=192000).contains(&source_rate)
            || frames.len() < 2
            || frames.len() as u64 > u64::from(source_rate) * u64::from(MAX_SAMPLE_SECONDS)
            || !frames
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() <= 16.0)
        {
            return Err(
                "Sample bank requires 8–192 kHz, 2 frames–60 seconds, finite samples within ±16"
                    .into(),
            );
        }
        Ok(Self {
            source_rate,
            frames: Arc::from(frames.into_boxed_slice()),
        })
    }
    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }
    pub fn frames(&self) -> &[[f32; 2]] {
        &self.frames
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerConfig {
    pub root_key: u8,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub gain: f32,
    pub pan: f32,
    pub looping: bool,
}
impl Default for SamplerConfig {
    fn default() -> Self {
        Self {
            root_key: 60,
            attack_ms: 1.0,
            release_ms: 30.0,
            gain: 1.0,
            pan: 0.0,
            looping: false,
        }
    }
}
impl SamplerConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.root_key > 127
            || ![self.attack_ms, self.release_ms, self.gain, self.pan]
                .iter()
                .all(|v| v.is_finite())
            || !(0.5..=5000.0).contains(&self.attack_ms)
            || !(0.5..=10000.0).contains(&self.release_ms)
            || !(0.0..=1.0).contains(&self.gain)
            || !(-1.0..=1.0).contains(&self.pan)
        {
            return Err("Invalid sampler root/attack/release/gain/pan".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct DrumPadConfig {
    pub note: u8,
    pub sample: SampleBank,
    pub config: SamplerConfig,
}

use crate::sources::{VoiceIdentity, remap_voice_index, valid_live};
use studio_realtime_contracts::{
    AudioBlock, Event, EventSlice, LiveEvent, MAX_BLOCK_FRAMES, MAX_INSTRUMENT_EVENTS_PER_BLOCK,
    MAX_INSTRUMENT_VOICES, ProcessContext, ProcessStatus, RtNoteHandle, RtProcessor,
    SequenceRunWindow,
};

struct PreparedPad {
    bank: SampleBank,
    steps: [f64; 128],
    attack: u32,
    release: u32,
    channel_gain: [f32; 2],
    looping: bool,
}

impl PreparedPad {
    fn prepare(rate: u32, bank: SampleBank, config: SamplerConfig) -> Result<Self, String> {
        config.validate()?;
        let frames = |ms: f32| (f64::from(ms) * f64::from(rate) / 1000.0).round().max(1.0) as u32;
        let ratio = f64::from(bank.source_rate()) / f64::from(rate);
        let steps = std::array::from_fn(|key| {
            ratio * 2.0_f64.powf((key as f64 - f64::from(config.root_key)) / 12.0)
        });
        Ok(Self {
            bank,
            steps,
            attack: frames(config.attack_ms),
            release: frames(config.release_ms),
            channel_gain: crate::pan_coefficients(config.pan).map(|v| v * config.gain),
            looping: config.looping,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Attack,
    Sustain,
    Release,
}

#[derive(Clone, Copy)]
struct SampleVoice {
    id: VoiceIdentity,
    pad: usize,
    position: f64,
    step: f64,
    amplitude: f32,
    level: f32,
    stage: Stage,
    elapsed: u32,
    release_start: f32,
    age: u64,
    release_age: u64,
}

impl SampleVoice {
    const EMPTY: Self = Self {
        id: VoiceIdentity::EMPTY,
        pad: 0,
        position: 0.0,
        step: 0.0,
        amplitude: 0.0,
        level: 0.0,
        stage: Stage::Idle,
        elapsed: 0,
        release_start: 0.0,
        age: 0,
        release_age: 0,
    };
}

/// Banks stay owned by prepared pads; voices contain only bounded numeric
/// indices. Clearing or stealing a voice cannot decrement an Arc or free data.
struct SampleEngine {
    rate: u32,
    pads: Vec<PreparedPad>,
    mapping: [Option<usize>; 128],
    voices: [SampleVoice; MAX_INSTRUMENT_VOICES],
    sequence: u64,
    stolen: u64,
    unmapped: u64,
}

impl SampleEngine {
    fn new(rate: u32, pads: Vec<PreparedPad>, mapping: [Option<usize>; 128]) -> Self {
        Self {
            rate,
            pads,
            mapping,
            voices: [SampleVoice::EMPTY; MAX_INSTRUMENT_VOICES],
            sequence: 0,
            stolen: 0,
            unmapped: 0,
        }
    }
    fn reset(&mut self) {
        self.voices = [SampleVoice::EMPTY; MAX_INSTRUMENT_VOICES];
        self.sequence = 0;
    }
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
    fn reset_sequence(&mut self) {
        for voice in &mut self.voices {
            if voice.id.is_sequenced() {
                *voice = SampleVoice::EMPTY;
            }
        }
    }
    fn reset_live(&mut self) {
        for voice in &mut self.voices {
            if !voice.id.is_sequenced() {
                *voice = SampleVoice::EMPTY;
            }
        }
    }
    fn next_sequence(&mut self) -> u64 {
        self.sequence = self.sequence.saturating_add(1);
        self.sequence
    }
    fn note_on(&mut self, id: VoiceIdentity, key: u8, velocity: u8, gain: f32) {
        let Some(pad) = self.mapping[usize::from(key)] else {
            self.unmapped = self.unmapped.saturating_add(1);
            return;
        };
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
        self.voices[index] = SampleVoice {
            id,
            pad,
            position: 0.0,
            step: self.pads[pad].steps[usize::from(key)],
            amplitude: f32::from(velocity) / 127.0 * gain,
            level: 0.0,
            stage: Stage::Attack,
            elapsed: 0,
            release_start: 0.0,
            age,
            release_age: 0,
        };
    }
    fn note_off(&mut self, id: VoiceIdentity) {
        let age = self.next_sequence();
        for voice in &mut self.voices {
            if voice.id == id && !matches!(voice.stage, Stage::Idle | Stage::Release) {
                voice.stage = Stage::Release;
                voice.elapsed = 0;
                voice.release_start = voice.level;
                voice.release_age = age;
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
    fn sample(&mut self, sequencer_running: bool) -> [f32; 2] {
        let mut output = [0.0; 2];
        for voice in &mut self.voices {
            if !sequencer_running && voice.id.is_sequenced() {
                continue;
            }
            if voice.stage == Stage::Idle {
                continue;
            }
            let pad = &self.pads[voice.pad];
            let frames = pad.bank.frames();
            // position is prepared/reset to zero and wrapped or retired after
            // every advance. No voice can read beyond the immutable source.
            let index = voice.position as usize;
            let next = if index + 1 < frames.len() {
                index + 1
            } else if pad.looping {
                0
            } else {
                index
            };
            let fraction = (voice.position - index as f64) as f32;
            let amplitude = voice.amplitude * voice.level;
            for channel in 0..2 {
                let value = frames[index][channel]
                    + (frames[next][channel] - frames[index][channel]) * fraction;
                output[channel] += value * amplitude * pad.channel_gain[channel];
            }
            voice.position += voice.step;
            if pad.looping {
                // Large pitch/rate ratios wrap once by modulo, never by a loop.
                voice.position %= frames.len() as f64;
            } else if voice.position >= frames.len() as f64 {
                *voice = SampleVoice::EMPTY;
                continue;
            }
            match voice.stage {
                Stage::Attack => {
                    voice.elapsed += 1;
                    voice.level = (voice.elapsed as f32 / pad.attack as f32).min(1.0);
                    if voice.elapsed == pad.attack {
                        voice.stage = Stage::Sustain;
                    }
                }
                Stage::Release => {
                    voice.elapsed += 1;
                    if voice.elapsed == pad.release {
                        *voice = SampleVoice::EMPTY;
                    } else {
                        voice.level =
                            voice.release_start * (1.0 - voice.elapsed as f32 / pad.release as f32);
                    }
                }
                Stage::Sustain | Stage::Idle => {}
            }
        }
        output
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
            && ctx.sample_rate == self.rate
            && events.len() <= MAX_INSTRUMENT_EVENTS_PER_BLOCK
            && frames == window.frames() as usize
            && valid_live(live, frames);
        if valid {
            let mut previous = None;
            for event in events {
                let order = event_order(*event);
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
        let mut next = 0;
        let mut next_live = 0;
        for frame in 0..frames {
            while next < events.len() && event_order(events[next]).0 as usize == frame {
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
            audio.left[frame] = sample[0];
            audio.right[frame] = sample[1];
        }
        ProcessStatus::Ok
    }
}

fn event_order(event: Event) -> (u32, u8, RtNoteHandle) {
    match event {
        Event::AllNotesOff { offset } => (offset, 0, RtNoteHandle { clip: 0, note: 0 }),
        Event::NoteOff { offset, id } => (offset, 1, id),
        Event::NoteOn { offset, id, .. } => (offset, 2, id),
    }
}
fn validate_rate(rate: u32) -> Result<(), String> {
    if !(8_000..=192_000).contains(&rate) {
        return Err("Sampler engine frequency must be 8–192 kHz".into());
    }
    Ok(())
}

/// Polyphonic sample playback with immutable source data. The first attack
/// sample has gain0; unity is reached after the prepared attack duration.
/// One-shot holds the last source frame for interpolation up to its duration;
/// loop interpolation joins the last frame to the first and NoteOff releases.
pub struct Sampler {
    engine: SampleEngine,
}
impl Sampler {
    pub fn prepare(rate: u32, bank: SampleBank, config: SamplerConfig) -> Result<Self, String> {
        validate_rate(rate)?;
        let pad = PreparedPad::prepare(rate, bank, config)?;
        Ok(Self {
            engine: SampleEngine::new(rate, vec![pad], [Some(0); 128]),
        })
    }
    pub fn stolen_voices(&self) -> u64 {
        self.engine.stolen
    }
}
impl RtProcessor for Sampler {
    fn remap_sequence_note(&mut self, old: RtNoteHandle, new: RtNoteHandle) -> bool {
        self.engine.remap_sequence_note(old, new)
    }
    fn reset(&mut self) {
        self.engine.reset();
    }
    fn reset_sequence(&mut self) {
        self.engine.reset_sequence();
    }
    fn reset_live(&mut self) {
        self.engine.reset_live();
    }
    fn process_sources(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        sequencer_running: bool,
    ) -> ProcessStatus {
        self.engine
            .process_sources(ctx, audio, events, live, sequencer_running)
    }
    fn process_sources_window(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        window: SequenceRunWindow,
    ) -> ProcessStatus {
        self.engine
            .process_sources_window(ctx, audio, events, live, window)
    }
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus {
        self.engine.process_sources(ctx, audio, events, &[], true)
    }
}

/// One instrument with a shared16-voice pool, at most16 mapped pads and no
/// per-pad sequencer. The mapped note and configured pitch root are independent.
pub struct DrumRack {
    engine: SampleEngine,
}
impl DrumRack {
    pub fn prepare(rate: u32, pads: Vec<DrumPadConfig>) -> Result<Self, String> {
        validate_rate(rate)?;
        if pads.is_empty() || pads.len() > MAX_DRUM_PADS {
            return Err("Drum rack requires 1–16 pads".into());
        }
        let mut mapping = [None; 128];
        let mut prepared = Vec::with_capacity(pads.len());
        for pad in pads {
            if pad.note > 127 || mapping[usize::from(pad.note)].is_some() {
                return Err("Drum pad note must be unique within 0–127".into());
            }
            mapping[usize::from(pad.note)] = Some(prepared.len());
            prepared.push(PreparedPad::prepare(rate, pad.sample, pad.config)?);
        }
        Ok(Self {
            engine: SampleEngine::new(rate, prepared, mapping),
        })
    }
    pub fn stolen_voices(&self) -> u64 {
        self.engine.stolen
    }
    pub fn unmapped_notes(&self) -> u64 {
        self.engine.unmapped
    }
}
impl RtProcessor for DrumRack {
    fn remap_sequence_note(&mut self, old: RtNoteHandle, new: RtNoteHandle) -> bool {
        self.engine.remap_sequence_note(old, new)
    }
    fn reset(&mut self) {
        self.engine.reset();
    }
    fn reset_sequence(&mut self) {
        self.engine.reset_sequence();
    }
    fn reset_live(&mut self) {
        self.engine.reset_live();
    }
    fn process_sources(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        sequencer_running: bool,
    ) -> ProcessStatus {
        self.engine
            .process_sources(ctx, audio, events, live, sequencer_running)
    }
    fn process_sources_window(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
        live: &[LiveEvent],
        window: SequenceRunWindow,
    ) -> ProcessStatus {
        self.engine
            .process_sources_window(ctx, audio, events, live, window)
    }
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        events: EventSlice<'_>,
    ) -> ProcessStatus {
        self.engine.process_sources(ctx, audio, events, &[], true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_realtime_contracts::{EngineFrame, TransportPosition};

    #[test]
    fn oldest_release_then_active_is_stolen_without_changing_bank_refcount() {
        let bank = SampleBank::new(8000, vec![[1.0; 2]; 128]).unwrap();
        let retained = bank.clone();
        let mut sampler = Sampler::prepare(
            8000,
            bank,
            SamplerConfig {
                attack_ms: 0.5,
                release_ms: 20.0,
                looping: true,
                ..SamplerConfig::default()
            },
        )
        .unwrap();
        let ctx = ProcessContext {
            engine_frame: EngineFrame(0),
            transport: TransportPosition(0),
            sample_rate: 8000,
        };
        let id = |note| RtNoteHandle { clip: 1, note };
        let on = |note| Event::NoteOn {
            offset: 0,
            id: id(note),
            key: 60,
            velocity: 127,
            gain: 1.0,
        };
        let initial: [Event; 16] = std::array::from_fn(|i| on(i as u64 + 1));
        let mut left = [0.0; 8];
        let mut right = [0.0; 8];
        assert_eq!(
            sampler.process(
                &ctx,
                &mut AudioBlock {
                    left: &mut left,
                    right: &mut right
                },
                &initial
            ),
            ProcessStatus::Ok
        );
        assert_eq!(Arc::strong_count(&retained.frames), 2);
        let mut process = |sampler: &mut Sampler, events: &[Event]| {
            assert_eq!(
                sampler.process(
                    &ctx,
                    &mut AudioBlock {
                        left: &mut left[..1],
                        right: &mut right[..1]
                    },
                    events
                ),
                ProcessStatus::Ok
            );
        };
        process(
            &mut sampler,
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
        process(&mut sampler, &[on(17)]);
        assert!(
            !sampler
                .engine
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(5)))
        );
        assert!(
            sampler
                .engine
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(1)))
        );
        process(&mut sampler, &[on(18)]);
        assert!(
            !sampler
                .engine
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(9)))
        );
        process(&mut sampler, &[on(19)]);
        assert!(
            !sampler
                .engine
                .voices
                .iter()
                .any(|v| v.id == VoiceIdentity::Sequenced(id(1)))
        );
        assert_eq!(sampler.stolen_voices(), 3);
        process(&mut sampler, &[on(19)]);
        assert_eq!(sampler.stolen_voices(), 3);
        sampler.reset();
        assert!(sampler.engine.voices.iter().all(|v| v.stage == Stage::Idle));
        assert_eq!(Arc::strong_count(&retained.frames), 2);
    }
}
