//! Control-thread preparation from canonical patterns to exclusive DSP instances.
use std::path::Path;
use std::sync::atomic::AtomicBool;
use studio_audio_engine::{PreparedInstrument, PreparedNote, ProgramKey};
use studio_domain::{ClipContent, DeviceKind, ProjectSnapshot, SynthWaveform, TrackKind};
use studio_dsp::synth::{SubtractiveSynth, SynthConfig, SynthWaveform as DspWaveform};
use studio_realtime_contracts::{BeatTime, RtNoteHandle};

pub(super) fn prepare(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    rate: u32,
    cancel: &AtomicBool,
    audio_bytes: usize,
) -> Result<(Vec<PreparedInstrument>, usize), String> {
    let document = &snapshot.document;
    let tempo = document.tempo_milli_bpm();
    let mut instruments = Vec::new();
    let mut banks = super::samples::Banks::new(document, dir, cancel, audio_bytes);
    for track in document
        .tracks()
        .iter()
        .filter(|t| t.kind() == TrackKind::Instrument && document.frozen_track(t.id()).is_none())
    {
        super::cancelled(cancel)?;
        let device = track
            .device()
            .and_then(|id| document.device(id))
            .ok_or("Device instrument absent")?;
        let (processor, program_key, release_ms): (
            Box<dyn studio_realtime_contracts::RtProcessor>,
            ProgramKey,
            f32,
        ) = match device.kind() {
            DeviceKind::Effect { .. } => {
                return Err("Un effet ne peut servir de source instrument".into());
            }
            DeviceKind::Sampler(program) => {
                let prepared = banks.sampler(rate, program)?;
                (prepared.processor, prepared.key, prepared.release_ms)
            }
            DeviceKind::DrumRack(pads) => {
                let prepared = banks.rack(rate, pads)?;
                (prepared.processor, prepared.key, prepared.release_ms)
            }
            DeviceKind::SubtractiveSynth(params) => {
                let waveform = match params.waveform {
                    SynthWaveform::Sine => DspWaveform::Sine,
                    SynthWaveform::Saw => DspWaveform::Saw,
                    SynthWaveform::Square => DspWaveform::Square,
                };
                let config = SynthConfig {
                    waveform,
                    attack_ms: params.attack_ms,
                    decay_ms: params.decay_ms,
                    sustain: params.sustain,
                    release_ms: params.release_ms,
                    cutoff_hz: params.cutoff_hz,
                    gain: params.gain,
                };
                let program_key = [
                    match waveform {
                        DspWaveform::Sine => 0,
                        DspWaveform::Saw => 1,
                        DspWaveform::Square => 2,
                    },
                    config.attack_ms.to_bits(),
                    config.decay_ms.to_bits(),
                    config.sustain.to_bits(),
                    config.release_ms.to_bits(),
                    config.cutoff_hz.to_bits(),
                    config.gain.to_bits(),
                    1,
                ];
                (
                    Box::new(SubtractiveSynth::prepare(rate, config)?),
                    ProgramKey::synth(program_key),
                    params.release_ms,
                )
            }
        };
        let mut notes = Vec::new();
        let mut end_frame = 0;
        for placement in document
            .placements()
            .iter()
            .filter(|p| p.track() == track.id())
        {
            super::cancelled(cancel)?;
            let clip = document
                .clip(placement.clip())
                .ok_or("Clip instrument absent")?;
            let ClipContent::Notes { pattern, offset } = clip.content() else {
                return Err("Contenu incompatible avec piste instrument".into());
            };
            let pattern = document.pattern(*pattern).ok_or("Pattern absent")?;
            let clip_end = BeatTime::from_ticks(placement.start().ticks() + clip.length().ticks())
                .to_frames(rate, tempo);
            end_frame = end_frame.max(clip_end);
            let pedal = super::controllers::Sustain::new(pattern);
            for note in pattern.notes() {
                let position = placement.start().ticks() + note.start().ticks() - offset.ticks();
                let start = BeatTime::from_ticks(position).to_frames(rate, tempo);
                let release = pedal.release(note.start().ticks() + note.length().ticks());
                let end =
                    BeatTime::from_ticks(placement.start().ticks() + release - offset.ticks())
                        .to_frames(rate, tempo)
                        .min(clip_end);
                if end <= start {
                    return Err("Note plus courte qu'un sample : augmenter sa durée".into());
                }
                notes.push(PreparedNote {
                    id: RtNoteHandle {
                        clip: clip.id().get(),
                        note: note.id().get(),
                    },
                    key: note.key(),
                    velocity: note.velocity(),
                    gain: clip.gain(),
                    start,
                    end,
                });
                let tail = (release_ms as f64 * f64::from(rate) / 1000.0).ceil() as i64 + 2;
                end_frame = end_frame.max(end.saturating_add(tail));
            }
        }
        instruments.push(PreparedInstrument {
            track_id: track.id().get(),
            device_id: device.id().get(),
            program_key,
            gain: 1.0,
            pan: 0.0,
            muted: false,
            notes,
            processor,
            end_frame,
        });
    }
    Ok((instruments, banks.admitted_bytes()))
}
