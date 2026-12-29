//! An original four-second musical project, performed by the live/offline synth.
use super::*;
use studio_domain::{SynthParameters, SynthWaveform};
use studio_realtime_contracts::TICKS_PER_BEAT;
fn beats(value: f64) -> BeatTime {
    BeatTime::from_ticks((value * TICKS_PER_BEAT as f64).round() as i64)
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("Le dossier démo doit être nouveau".into());
    }
    let document = studio_application::create_document(
        "Boucle originale — instruments éditables",
        &LinuxProjectIdentity,
    )
    .map_err(|e| e.to_string())?;
    let mut controller = ProjectController::new(document).map_err(|e| e.to_string())?;
    let programs = [
        (
            "Pulsations",
            SynthParameters {
                waveform: SynthWaveform::Sine,
                attack_ms: 0.5,
                decay_ms: 80.0,
                sustain: 0.0,
                release_ms: 10.0,
                cutoff_hz: 5000.0,
                gain: 0.35,
            },
        ),
        (
            "Mélodie",
            SynthParameters {
                waveform: SynthWaveform::Saw,
                attack_ms: 8.0,
                decay_ms: 140.0,
                sustain: 0.45,
                release_ms: 120.0,
                cutoff_hz: 2400.0,
                gain: 0.14,
            },
        ),
        (
            "Basse",
            SynthParameters {
                waveform: SynthWaveform::Square,
                attack_ms: 3.0,
                decay_ms: 200.0,
                sustain: 0.7,
                release_ms: 80.0,
                cutoff_hz: 1100.0,
                gain: 0.18,
            },
        ),
    ];
    for (voice, (name, params)) in programs.into_iter().enumerate() {
        controller
            .execute(EditCommand::CreateInstrumentClip {
                name: name.into(),
                start: BeatTime::ZERO,
                length: beats(8.0),
                params,
            })
            .map_err(|e| e.to_string())?;
        let clip = controller
            .snapshot()
            .document
            .clips()
            .last()
            .ok_or("Clip absent")?
            .id();
        match voice {
            0 => {
                for step in 0..16 {
                    controller
                        .execute(EditCommand::AddNote {
                            clip,
                            key: if step % 2 == 0 { 36 } else { 42 },
                            velocity: if step % 2 == 0 { 110 } else { 60 },
                            start: beats(step as f64 * 0.5),
                            length: beats(0.125),
                        })
                        .map_err(|e| e.to_string())?;
                }
            }
            1 => {
                for (step, key) in [60, 64, 67, 71, 69, 67, 64, 62].into_iter().enumerate() {
                    controller
                        .execute(EditCommand::AddNote {
                            clip,
                            key,
                            velocity: 90,
                            start: beats(step as f64),
                            length: beats(0.625),
                        })
                        .map_err(|e| e.to_string())?;
                }
            }
            _ => {
                for (step, key) in [36, 38, 41, 43].into_iter().enumerate() {
                    controller
                        .execute(EditCommand::AddNote {
                            clip,
                            key,
                            velocity: 100,
                            start: beats(step as f64 * 2.0),
                            length: beats(1.75),
                        })
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let saved = DirectoryRepository::new()
        .save(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    let output = dir.join("instruments-mix.wav");
    let rendered = studio_graph_compiler::render(controller.snapshot(), dir, &output, 48000)?;
    if rendered.frames != 192000 || !(0.01..1.0).contains(&rendered.peak) {
        return Err("Signal musical démo hors plage attendue".into());
    }
    println!(
        "Projet musical durable {} : 3 instruments / 28 notes, export {} ({} frames, pic {:.6})",
        saved.revision.0,
        output.display(),
        rendered.frames,
        rendered.peak
    );
    Ok(())
}
