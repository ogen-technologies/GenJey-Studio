//! Original five-track reference project: real media, notes and common-engine render.
use super::*;
use studio_domain::{SynthParameters, SynthWaveform};
use studio_realtime_contracts::{EffectProgram, TICKS_PER_BEAT};
fn beat(value: f64) -> BeatTime {
    BeatTime::from_ticks((value * TICKS_PER_BEAT as f64).round() as i64)
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("Choisir un nouveau dossier ; aucun projet existant remplacé".into());
    }
    let document = studio_application::create_document(
        "Atelier — cinq pistes originales",
        &LinuxProjectIdentity,
    )
    .map_err(|e| e.to_string())?;
    let mut controller = ProjectController::new(document).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("sources")).map_err(|e| e.to_string())?;
    for (voice, name, color, start, length) in [
        (0, "Drums", "#35bfe8", 0.0, 16.0),
        (1, "Bass", "#f06e96", 2.0, 24.0),
        (2, "Synth Lead", "#64d792", 6.0, 32.0),
        (3, "Texture synthétique", "#e4ba61", 20.0, 28.0),
        (4, "Impact FX", "#b38ae6", 16.0, 20.0),
    ] {
        if voice == 1 || voice == 2 {
            controller
                .execute(EditCommand::CreateInstrumentClip {
                    name: name.into(),
                    start: beat(start),
                    length: beat(length),
                    params: SynthParameters {
                        waveform: if voice == 1 {
                            SynthWaveform::Square
                        } else {
                            SynthWaveform::Saw
                        },
                        attack_ms: 6.0,
                        decay_ms: 120.0,
                        sustain: 0.45,
                        release_ms: 110.0,
                        cutoff_hz: if voice == 1 { 950.0 } else { 2400.0 },
                        gain: 0.12,
                    },
                })
                .map_err(|e| e.to_string())?;
            let clip = controller
                .snapshot()
                .document
                .clips()
                .last()
                .ok_or("Pattern absent")?
                .id();
            let keys = if voice == 1 {
                [36, 36, 43, 41, 36, 38, 43, 41]
            } else {
                [60, 64, 67, 71, 69, 67, 64, 62]
            };
            for step in 0..(length as usize) {
                controller
                    .execute(EditCommand::AddNote {
                        clip,
                        key: keys[step % keys.len()],
                        velocity: if step % 4 == 0 { 108 } else { 84 },
                        start: beat(step as f64),
                        length: beat(if voice == 1 { 0.65 } else { 0.85 }),
                    })
                    .map_err(|e| e.to_string())?;
            }
        } else {
            let rate = 44_100_u32;
            let frame_count = (length * 0.5 * f64::from(rate)) as usize;
            let mut frames = Vec::with_capacity(frame_count);
            for i in 0..frame_count {
                let time = i as f32 / rate as f32;
                let phase = (time * 2.0).fract();
                let noise = ((i as u32)
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223)
                    >> 8) as f32
                    / 8_388_608.0
                    - 1.0;
                let value = match voice {
                    0 => {
                        (TAU * (48.0 * time + 10.0 * (1.0 - (-phase * 30.0).exp()))).sin()
                            * (-phase * 18.0).exp()
                            * 0.4
                            + noise * (-(time * 4.0).fract() * 45.0).exp() * 0.08
                    }
                    3 => {
                        ((TAU * 220.0 * time).sin() + (TAU * 329.63 * time).sin() * 0.6)
                            * (0.15 + 0.04 * (TAU * 1.5 * time).sin())
                    }
                    _ => {
                        noise * (-time * 2.5).exp() * 0.4
                            + (TAU * 60.0 * time).sin() * (-time * 3.5).exp() * 0.12
                    }
                };
                frames.push([value, value]);
            }
            let source = dir.join("sources").join(format!("{voice}.wav"));
            studio_media::write_wav(&source, rate, &frames)?;
            let asset = DirectoryRepository::new()
                .import_wav(dir, &source)
                .map_err(|e| e.to_string())?;
            controller
                .execute(EditCommand::ImportAudio {
                    asset,
                    name: name.into(),
                    start: beat(start),
                })
                .map_err(|e| e.to_string())?;
        }
        let track = controller
            .snapshot()
            .document
            .tracks()
            .last()
            .ok_or("Piste absente")?
            .id();
        controller
            .execute(EditCommand::SetTrackIdentity {
                track,
                name: name.into(),
                color: color.into(),
            })
            .map_err(|e| e.to_string())?;
        controller
            .execute(EditCommand::SetTrackMix {
                track,
                gain: 0.55,
                pan: 0.0,
                muted: false,
            })
            .map_err(|e| e.to_string())?;
        if voice == 0 {
            for program in [
                EffectProgram::Delay {
                    time_ms: 250.0,
                    feedback: 0.32,
                    mix: 0.22,
                },
                EffectProgram::Reverb {
                    room_size: 0.6,
                    damping: 0.35,
                    mix: 0.18,
                },
            ] {
                controller
                    .execute(EditCommand::AddEffect { track, program })
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    let repo = DirectoryRepository::new();
    repo.save(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    let reopened = repo.load(dir).map_err(|e| e.to_string())?;
    if &reopened != controller.snapshot() {
        return Err("Réouverture de la démo différente".into());
    }
    let result =
        studio_graph_compiler::render(&reopened, dir, &dir.join("reference-mix.wav"), 48000)?;
    if result.peak <= 0.01 || result.clipped {
        return Err("Rendu référence silencieux ou écrêté".into());
    }
    println!(
        "Référence réelle :5pistes/5clips, Delay→Reverb, {}frames, pic{:.6}, sources44,1kHz et rendu48kHz",
        result.frames, result.peak
    );
    Ok(())
}
