//! Explicit offline output policies for the same project compiler and engine.
use std::{path::Path, sync::atomic::AtomicBool};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::{
    AutomationInterpolation, AutomationPointInput, ParameterAddress, TrackControlParameter,
};
use studio_graph_compiler::{RenderOptions, RenderTail, RenderWindow};
use studio_media::{Dither, WavEncoding};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, TICKS_PER_BEAT};
const HELP: &str = "export PROJET SORTIE.wav [Fs] [--mix-rate Hz] [--format pcm16|pcm24|float32] [--dither none|tpdf] [--start-beat N --end-beat N | --tail SECONDES]";
fn number(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Nombre fini attendu : {s}"))
}
fn options(args: &[String], tempo: u32) -> Result<(u32, RenderOptions), String> {
    let mut o = RenderOptions::default();
    let mut mix_rate = None;
    let mut i = 0;
    let mut start = None;
    let mut end = None;
    if args.first().is_some_and(|s| !s.starts_with("--")) {
        o.sample_rate = args[0].parse().map_err(|_| "Fréquence entière attendue")?;
        i = 1;
    }
    let mut seen = std::collections::HashSet::new();
    while i < args.len() {
        let flag = args[i].as_str();
        if !seen.insert(flag) {
            return Err(format!("Option répétée : {flag}"));
        }
        let value = args
            .get(i + 1)
            .ok_or_else(|| format!("Valeur requise pour {flag}. {HELP}"))?;
        match flag {
            "--mix-rate" => {
                mix_rate = Some(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|v| (8000..=192000).contains(v))
                        .ok_or("Fréquence de mixage attendue entre 8 000 et 192 000 Hz")?,
                );
            }
            "--format" => {
                o.encoding = match value.as_str() {
                    "pcm16" => WavEncoding::Pcm16,
                    "pcm24" => WavEncoding::Pcm24,
                    "float32" => WavEncoding::Float32,
                    _ => return Err("Format attendu pcm16|pcm24|float32".into()),
                }
            }
            "--dither" => {
                o.dither = match value.as_str() {
                    "none" => Dither::None,
                    "tpdf" => Dither::Tpdf {
                        seed: 0x53545544494f0026,
                    },
                    _ => return Err("Dither attendu none|tpdf".into()),
                }
            }
            "--start-beat" => start = Some(number(value)?),
            "--end-beat" => end = Some(number(value)?),
            "--tail" => {
                let v = number(value)?;
                if !(0.0..=f64::from(studio_realtime_contracts::MAX_RELEASE_SECONDS)).contains(&v) {
                    return Err("Résonance attendue entre 0 et 60 secondes".into());
                }
                o.tail = RenderTail::FixedFrames((v * f64::from(o.sample_rate)).round() as u64);
            }
            _ => return Err(format!("Option inconnue : {flag}. {HELP}")),
        }
        i += 2;
    }
    let frame = |v: f64| -> Result<u64, String> {
        if !(0.0..=32000.0).contains(&v) {
            return Err("Plage musicale hors limites".into());
        }
        Ok(
            BeatTime::from_ticks((v * TICKS_PER_BEAT as f64).round() as i64)
                .to_frames(o.sample_rate, tempo) as u64,
        )
    };
    o.window = match (start, end) {
        (None, None) => None,
        (Some(a), Some(b)) => Some(RenderWindow {
            start_frame: frame(a)?,
            end_frame: frame(b)?,
        }),
        _ => return Err("Début et fin requis ensemble".into()),
    };
    o.validate()?;
    Ok((mix_rate.unwrap_or(o.sample_rate), o))
}
pub fn export(args: &[String]) -> Result<(), String> {
    let dir = Path::new(args.first().ok_or(HELP)?);
    let output = Path::new(args.get(1).ok_or(HELP)?);
    let snapshot = DirectoryRepository::new()
        .recover(dir)
        .map_err(|e| e.to_string())?
        .snapshot;
    let (mix_rate, options) = options(&args[2..], snapshot.document.tempo_milli_bpm())?;
    let r = studio_graph_compiler::render_at_rate(
        &snapshot,
        dir,
        output,
        mix_rate,
        &options,
        &AtomicBool::new(false),
        |_, _| {},
    )?;
    println!(
        "Arrangement révision {} · mix {mix_rate} Hz · {} trames depuis {}, WAV {} Hz, {:?}, {:?}, stéréo, pic{:.6}, écrêtage{}",
        r.revision, r.frames, r.start_frame, r.sample_rate, r.encoding, r.dither, r.peak, r.clipped
    );
    Ok(())
}
pub fn portable(args: &[String]) -> Result<(), String> {
    if args.len() != 2 {
        return Err("portable PROJET NOUVEAU_DOSSIER (parent existant)".into());
    }
    let source = Path::new(&args[0]);
    let destination = Path::new(&args[1]);
    let repo = DirectoryRepository::new();
    let snapshot = repo.recover(source).map_err(|e| e.to_string())?.snapshot;
    let r = repo
        .prepare_portable_copy(
            source,
            &snapshot,
            destination,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .map_err(|e| e.to_string())?;
    println!(
        "Copie autonome durable révision{} : {}médias, {}octets → {} ; devices internes, aucun binaire tiers copié",
        r.revision.0,
        r.media_files,
        r.media_bytes,
        r.destination.display()
    );
    Ok(())
}
pub fn demo(dir: &Path) -> Result<(), String> {
    super::effects::demo(dir)?;
    let repo = DirectoryRepository::new();
    let snapshot = repo.recover(dir).map_err(|e| e.to_string())?.snapshot;
    let mut controller = ProjectController::from_snapshot(snapshot).map_err(|e| e.to_string())?;
    let track = controller.snapshot().document.tracks()[0].id();
    controller
        .execute(EditCommand::AddEffect {
            track,
            program: studio_realtime_contracts::EffectProgram::Reverb {
                room_size: 0.5,
                damping: 0.4,
                mix: 0.3,
            },
        })
        .map_err(|e| e.to_string())?;
    for (parameter, points) in [
        (
            TrackControlParameter::Gain,
            vec![(0, 0.1), (1, 1.0), (2, 0.25), (4, 0.8)],
        ),
        (
            TrackControlParameter::Pan,
            vec![(0, -0.75), (2, 0.75), (4, 0.0)],
        ),
    ] {
        controller
            .execute(EditCommand::SetAutomation {
                address: ParameterAddress::TrackControl { track, parameter },
                enabled: true,
                interpolation: AutomationInterpolation::Linear,
                points: points
                    .into_iter()
                    .map(|(beat, value)| AutomationPointInput {
                        id: None,
                        position: BeatTime::from_ticks(beat * TICKS_PER_BEAT),
                        value,
                    })
                    .collect(),
            })
            .map_err(|e| e.to_string())?;
    }
    repo.save(dir, controller.snapshot())
        .map_err(|e| e.to_string())?;
    let options = RenderOptions {
        encoding: WavEncoding::Pcm24,
        dither: Dither::Tpdf { seed: 26 },
        ..RenderOptions::default()
    };
    studio_graph_compiler::render_with_options(
        controller.snapshot(),
        dir,
        &dir.join("automation.wav"),
        &options,
        &AtomicBool::new(false),
        |_, _| {},
    )?;
    println!(
        "Automation Read volume/panoramique, Delay/Reverb → {}",
        dir.display()
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }
    #[test]
    fn parses_explicit_formats_windows_and_rejects_ambiguous_or_silent_options() {
        let (mix, o) = options(
            &args(
                "44100 --mix-rate 48000 --format pcm24 --dither tpdf --start-beat 1 --end-beat 3",
            ),
            120000,
        )
        .unwrap();
        assert_eq!(mix, 48000);
        assert_eq!(options(&args("44100"), 120000).unwrap().0, 44100);
        assert_eq!(
            o.window,
            Some(RenderWindow {
                start_frame: 22050,
                end_frame: 66150
            })
        );
        for a in [
            "--mix-rate 0",
            "--mix-rate 48000 --mix-rate 96000",
            "--format float32 --dither tpdf",
            "--start-beat 1",
            "--start-beat 2 --end-beat 1",
            "--start-beat 0 --end-beat 2 --tail 1",
            "--format pcm16 --format pcm24",
            "--tail NaN",
            "--tail 61",
            "--unknown 3",
            "--format",
        ] {
            assert!(options(&args(a), 120000).is_err(), "{a}");
        }
    }
}
