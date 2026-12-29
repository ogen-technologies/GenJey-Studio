//! Original, deterministic samples composed through the canonical instruments.
use super::*;
use studio_domain::{DrumPadImport, MediaAsset, SampleParameters, SynthParameters, SynthWaveform};
use studio_realtime_contracts::TICKS_PER_BEAT;
fn beat(value: f64) -> BeatTime {
    BeatTime::from_ticks((value * TICKS_PER_BEAT as f64).round() as i64)
}
fn noise(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*state >> 8) as f32 / 16777216.0) * 2.0 - 1.0
}
fn source(dir: &Path, name: &str, rate: u32, frames: Vec<[f32; 2]>) -> Result<MediaAsset, String> {
    let file = dir.join("sources").join(format!("{name}.wav"));
    studio_media::write_wav(&file, rate, &frames)?;
    DirectoryRepository::new()
        .import_wav(dir, &file)
        .map_err(|e| e.to_string())
}
pub(super) fn demo(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("Le dossier démo doit être nouveau".into());
    }
    let document = studio_application::create_document(
        "Boucle originale — samples et pads",
        &LinuxProjectIdentity,
    )
    .map_err(|e| e.to_string())?;
    let mut controller = ProjectController::new(document).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("sources")).map_err(|e| e.to_string())?;
    let mut pads = Vec::new();
    for (note, name, seconds) in [
        (36, "Grosse caisse", 0.30),
        (38, "Caisse claire", 0.18),
        (42, "Charleston", 0.055),
    ] {
        let rate = 48000;
        let mut seed = 7u32;
        let mut phase = 0.0_f32;
        let frames = (0..(rate as f32 * seconds) as usize)
            .map(|i| {
                let time = i as f32 / rate as f32;
                let value = match note {
                    36 => {
                        phase += TAU * (45.0 + 70.0 * (-time * 35.0).exp()) / rate as f32;
                        phase.sin() * (-time * 18.0).exp() * 0.38
                    }
                    38 => noise(&mut seed) * (-time * 35.0).exp() * 0.2,
                    _ => noise(&mut seed) * (-time * 85.0).exp() * 0.1,
                };
                [value, value]
            })
            .collect();
        pads.push(DrumPadImport {
            note,
            name: name.into(),
            asset: source(dir, name, rate, frames)?,
            params: SampleParameters {
                root_key: note,
                ..SampleParameters::default()
            },
        });
    }
    controller
        .execute(EditCommand::CreateDrumRackClip {
            pads,
            name: "Batterie · 36 / 38 / 42".into(),
            start: BeatTime::ZERO,
            length: beat(8.0),
        })
        .map_err(|e| e.to_string())?;
    let drum = controller.snapshot().document.clips().last().unwrap().id();
    for step in 0..16 {
        for (key, length, velocity) in [
            (42, 0.12, if step % 2 == 0 { 85 } else { 62 }),
            (if step % 4 == 0 { 36 } else { 38 }, 0.5, 100),
        ] {
            if key != 42 && step % 4 != 0 && step % 4 != 2 {
                continue;
            }
            controller
                .execute(EditCommand::AddNote {
                    clip: drum,
                    key,
                    velocity,
                    start: beat(step as f64 * 0.5),
                    length: beat(length),
                })
                .map_err(|e| e.to_string())?;
        }
    }
    let rate = 44100;
    let frames = (0..rate)
        .map(|i| {
            let time = i as f32 / rate as f32;
            let value = (TAU * 261.62555 * time).sin() * 0.10;
            [value, value]
        })
        .collect();
    let asset = source(dir, "Note C4 originale", rate, frames)?;
    controller
        .execute(EditCommand::CreateSamplerClip {
            asset,
            name: "Sampler · source C4 / 44,1 kHz".into(),
            start: BeatTime::ZERO,
            length: beat(8.0),
            params: SampleParameters {
                looping: true,
                gain: 0.8,
                ..SampleParameters::default()
            },
        })
        .map_err(|e| e.to_string())?;
    let melody = controller.snapshot().document.clips().last().unwrap().id();
    for (step, key) in [60, 64, 67, 64, 62, 65, 69, 65].into_iter().enumerate() {
        controller
            .execute(EditCommand::AddNote {
                clip: melody,
                key,
                velocity: 96,
                start: beat(step as f64),
                length: beat(0.65),
            })
            .map_err(|e| e.to_string())?;
    }
    controller
        .execute(EditCommand::CreateInstrumentClip {
            name: "Basse synthé".into(),
            start: BeatTime::ZERO,
            length: beat(8.0),
            params: SynthParameters {
                waveform: SynthWaveform::Sine,
                gain: 0.11,
                cutoff_hz: 1400.0,
                ..SynthParameters::default()
            },
        })
        .map_err(|e| e.to_string())?;
    let bass = controller.snapshot().document.clips().last().unwrap().id();
    for (step, key) in [36, 36, 38, 38].into_iter().enumerate() {
        controller
            .execute(EditCommand::AddNote {
                clip: bass,
                key,
                velocity: 105,
                start: beat(step as f64 * 2.0),
                length: beat(1.5),
            })
            .map_err(|e| e.to_string())?;
    }
    let repository = DirectoryRepository::new();
    repository
        .save(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    let reopened = repository.load(dir).map_err(|e| e.to_string())?;
    if reopened != *controller.snapshot() {
        return Err("Démo samples round-trip différent".into());
    }
    let output = dir.join("samples-mix.wav");
    let receipt = studio_graph_compiler::render(&reopened, dir, &output, 48000)?;
    if receipt.frames != 192000 || !(0.02..1.0).contains(&receipt.peak) {
        return Err("Signal démo samples hors bornes".into());
    }
    println!(
        "Projet samples durable {} : {} tracks / {} notes, {} frames, pic {:.6}, {}",
        receipt.revision,
        reopened.document.tracks().len(),
        reopened
            .document
            .patterns()
            .iter()
            .map(|p| p.notes().len())
            .sum::<usize>(),
        receipt.frames,
        receipt.peak,
        output.display()
    );
    Ok(())
}
