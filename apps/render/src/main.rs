#[path = "../../legal.rs"]
mod legal;
use std::{
    f32::consts::TAU,
    path::{Path, PathBuf},
};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_platform_linux::{AudioBackend, JackBackend, LinuxProjectIdentity};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EngineEpoch};
mod capture;
mod effects;
mod groups;
mod launcher;
mod loop_capture;
mod midi;
mod midi_recording;
mod mixing;
mod music;
mod production;
mod punch;
mod reference_ui;
mod routing;
mod samples;
mod scenes;
mod takes;
mod ui_corpus;
fn main() {
    if legal::handle_option() {
        return;
    }
    if let Err(e) = run() {
        eprintln!("Studio : {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str){
        Some("reference-demo")=>reference_ui::demo(Path::new(args.get(1).ok_or("reference-demo DOSSIER_NOUVEAU")?)),
        Some("demo")=>demo(Path::new(args.get(1).ok_or("demo DOSSIER_NOUVEAU")?)),
        Some("effects-demo")=>effects::demo(Path::new(args.get(1).ok_or("effects-demo DOSSIER_NOUVEAU")?)),
        Some("launcher-demo")=>launcher::demo(Path::new(args.get(1).ok_or("launcher-demo DOSSIER_NOUVEAU")?)),
        Some("scenes-demo")=>scenes::demo(Path::new(args.get(1).ok_or("scenes-demo DOSSIER_NOUVEAU")?)),
        Some("groups-demo")=>groups::demo(Path::new(args.get(1).ok_or("groups-demo DOSSIER_NOUVEAU")?)),
        Some("mixing-demo")=>mixing::demo(Path::new(args.get(1).ok_or("mixing-demo DOSSIER_NOUVEAU")?)),
        Some("takes-demo")=>takes::demo(Path::new(args.get(1).ok_or("takes-demo DOSSIER_NOUVEAU")?)),
        Some("loop-capture-demo")=>loop_capture::command(&args[1..]),
        Some("punch-demo")=>punch::demo(Path::new(args.get(1).ok_or("punch-demo DOSSIER_NOUVEAU")?)),
        Some("capture-demo")=>capture::demo(Path::new(args.get(1).ok_or("capture-demo DOSSIER_NOUVEAU")?)),
        Some("recover-capture")=>{let receipt=studio_recording::recover(Path::new(args.get(1).ok_or("recover-capture DOSSIER_PRISE")?))?;println!("Préfixe récupéré : {} frames durables, {} Hz, {:?}, nouveau WAV {} ; originaux conservés",receipt.durable_frames,receipt.spec.sample_rate,receipt.terminal.reason,receipt.wav.display());Ok(())},
        Some("routing-demo")=>routing::demo(Path::new(args.get(1).ok_or("routing-demo DOSSIER_NOUVEAU")?)),
        Some("compose-demo")=>music::demo(Path::new(args.get(1).ok_or("compose-demo DOSSIER_NOUVEAU")?)),
        Some("samples-demo")=>samples::demo(Path::new(args.get(1).ok_or("samples-demo DOSSIER_NOUVEAU")?)),
        Some("midi-demo")=>midi::demo(Path::new(args.get(1).ok_or("midi-demo DOSSIER_NOUVEAU")?)),
        Some("midi-recording-demo")=>midi_recording::demo(Path::new(args.get(1).ok_or("midi-recording-demo DOSSIER_NOUVEAU")?)),
        Some("recover-midi")=>{
            let receipt=studio_recording::recover_midi(Path::new(args.get(1).ok_or("recover-midi DOSSIER_PRISE")?))?;
            println!("Préfixe MIDI : {} notes, {} durées nulles, séquence{} ; {:?} ; journal{} ; originaux conservés",receipt.notes.len(),receipt.zero_duration_notes,receipt.durable_sequence,receipt.terminal.map(|t|t.reason),receipt.journal.display());
            if receipt.incomplete {println!("Récupération incomplète : vérifier la frontière de fin et les notes fermées au préfixe");}Ok(())
        },
        Some("ui-corpus")=>ui_corpus::create(Path::new(args.get(1).ok_or("ui-corpus DOSSIER_NOUVEAU")?)),
        Some("import-midi")=>{if args.len()>4 || args.get(3).is_some_and(|s|s!="--notes-only"){return Err("import-midi PROJET SOURCE.mid [--notes-only]".into());}midi::import(Path::new(args.get(1).ok_or("Projet absent")?),Path::new(args.get(2).ok_or("Source MIDI absente")?),args.get(3).is_some())},
        Some("export-midi")=>{if args.len()>6 || args.get(4).is_some_and(|s|s!="--round"&&s!="--exact"){return Err("export-midi PROJET CLIP_ID SORTIE.mid [--exact|--round] [CANAL1..16]".into());}midi::export(Path::new(args.get(1).ok_or("Projet absent")?),args.get(2).ok_or("ClipId absent")?.parse().map_err(|_|"ClipId entier attendu")?,Path::new(args.get(3).ok_or("Sortie MIDI absente")?),args.get(4).is_some_and(|s|s=="--round"),args.get(5).map(|s|s.parse().map_err(|_|"Canal MIDI entier attendu")).transpose()?.unwrap_or(1))},
        Some("export")=>production::export(&args[1..]),
        Some("portable")=>production::portable(&args[1..]),
        Some("automation-demo")=>production::demo(Path::new(args.get(1).ok_or("automation-demo DOSSIER_NOUVEAU")?)),
        Some("inspect")=>{let dir=Path::new(args.get(1).ok_or("inspect PROJET")?);let repo=DirectoryRepository::new();let s=repo.load(dir).map_err(|e|e.to_string())?;println!("{} • révision {} • {:.3} BPM • {} pistes / {} clips",s.document.name(),s.revision.0,s.document.tempo_milli_bpm() as f64/1000.0,s.document.tracks().len(),s.document.clips().len());for clip in s.document.clips(){if let Some(p)=s.document.pattern_for_clip(clip.id()){println!("Clip MIDI {} : {} ({} notes)",clip.id().get(),p.name(),p.notes().len());}}for missing in repo.missing_media(dir,&s).map_err(|e|e.to_string())?{println!("Média manquant : {missing}");}Ok(())},
        Some("audio-check")=>{let dir=Path::new(args.get(1).ok_or("audio-check PROJET")?);let s=DirectoryRepository::new().load(dir).map_err(|e|e.to_string())?;let mut b=JackBackend::open(|rate|studio_graph_compiler::compile(&s,dir,rate,EngineEpoch(1)))?;let status=b.status();if status.outputs.is_empty(){return Err("NOT_RUN_ENVIRONMENT : aucune sortie JACK connectée".into());}println!("JACK {} Hz / {} frames → {:?}, essai sonore 10 s",status.sample_rate,status.quantum,status.outputs);b.set_loop(Some((0,s.document.end().to_frames(status.sample_rate,s.document.tempo_milli_bpm()))))?;b.play(true)?;std::thread::sleep(std::time::Duration::from_secs(10));let after=b.status();b.play(false)?;if after.fault||after.shutdown{return Err("Moteur interrompu durant l'essai".into());}println!("{} xruns observés, position {} frames ; ce test ne mesure pas la latence physique",after.xruns,after.position);Ok(())},
        _=>Err("Commandes : --version | --license | reference-demo|demo|effects-demo|mixing-demo|groups-demo|launcher-demo|scenes-demo|takes-demo|capture-demo|punch-demo|routing-demo|compose-demo|samples-demo|midi-demo|midi-recording-demo|ui-corpus DOSSIER_NOUVEAU | loop-capture-demo DOSSIER_NOUVEAU [--short] | recover-capture|recover-midi DOSSIER_PRISE | import-midi PROJET SOURCE.mid [--notes-only] | export-midi PROJET CLIP_ID SORTIE.mid [--exact|--round] [CANAL1..16] | inspect PROJET | portable PROJET NOUVEAU_DOSSIER | automation-demo DOSSIER_NOUVEAU | export PROJET SORTIE.wav [Fs] [--mix-rate Hz] [--format pcm16|pcm24|float32] [--dither none|tpdf] [--start-beat N --end-beat N | --tail SECONDES] | audio-check PROJET".into())
    }
}
fn demo(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        return Err("Le dossier démo doit être nouveau ; aucun contenu existant remplacé".into());
    }
    let document =
        studio_application::create_document("Boucle originale — 120 BPM", &LinuxProjectIdentity)
            .map_err(|e| e.to_string())?;
    let mut c = ProjectController::new(document).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let rate: u32 = 48000;
    let total = rate * 4;
    let names = ["Batterie", "Accords", "Basse"];
    let fixtures = dir.join("sources");
    std::fs::create_dir(&fixtures).map_err(|e| e.to_string())?;
    for (voice, name) in names.iter().enumerate() {
        let mut frames = Vec::with_capacity(total as usize);
        for i in 0..total {
            let time = i as f32 / rate as f32;
            let beat = time * 2.0;
            let phase = beat.fract();
            let sample = match voice {
                0 => {
                    let kick = (TAU * (45.0 * time + 12.0 * (1.0 - (-phase * 30.0).exp()))).sin()
                        * (-phase * 18.0).exp()
                        * 0.48;
                    let h = (beat * 2.0).fract();
                    let noise = ((i.wrapping_mul(1664525).wrapping_add(1013904223) >> 8) as f32
                        / 16777216.0
                        * 2.0
                        - 1.0)
                        * (-h * 70.0).exp()
                        * 0.09;
                    kick + noise
                }
                1 => {
                    let env = (time * 0.25 * std::f32::consts::PI).sin().max(0.0);
                    [(130.8128), (164.8138), (195.9977)]
                        .iter()
                        .map(|f| (TAU * f * time).sin() * 0.055 * env)
                        .sum()
                }
                _ => {
                    let root = if (beat as usize / 2).is_multiple_of(2) {
                        65.4064
                    } else {
                        73.4162
                    };
                    ((TAU * root * time).sin() + 0.2 * (TAU * root * 2.0 * time).sin())
                        * (-phase * 3.0).exp()
                        * 0.18
                }
            };
            frames.push([sample, sample]);
        }
        let path = fixtures.join(format!("{voice}.wav"));
        studio_media::write_wav(&path, rate, &frames)?;
        let a = DirectoryRepository::new()
            .import_wav(dir, &path)
            .map_err(|e| e.to_string())?;
        c.execute(EditCommand::ImportAudio {
            asset: a,
            name: (*name).into(),
            start: BeatTime::ZERO,
        })
        .map_err(|e| e.to_string())?;
    }
    let r = DirectoryRepository::new()
        .save(dir, c.snapshot())
        .map_err(|e| e.to_string())?;
    let out: PathBuf = dir.join("demo-mix.wav");
    let audio = studio_graph_compiler::render(c.snapshot(), dir, &out, 48000)?;
    if !(0.01..1.0).contains(&audio.peak) {
        return Err("Assertion signal démo : pic hors intervalle".into());
    }
    println!(
        "Démo sauvée révision {}, export {} ({} frames, pic {:.3})",
        r.revision.0,
        out.display(),
        audio.frames,
        audio.peak
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn another_fresh_project_cannot_overwrite_a_saved_project() {
        let directory = std::env::temp_dir().join(format!(
            "studio-identity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let a = ProjectController::new(
            studio_application::create_document("A", &LinuxProjectIdentity).unwrap(),
        )
        .unwrap();
        let mut b = ProjectController::new(
            studio_application::create_document("B", &LinuxProjectIdentity).unwrap(),
        )
        .unwrap();
        assert_ne!(a.snapshot().document.id(), b.snapshot().document.id());
        for _ in 0..13 {
            b.execute(EditCommand::SetTempo { milli_bpm: 130000 })
                .unwrap();
        }
        let repository = DirectoryRepository::new();
        repository.save(&directory, a.snapshot()).unwrap();
        let manifest = std::fs::read(directory.join("project.json")).unwrap();
        assert!(repository.save(&directory, b.snapshot()).is_err());
        assert_eq!(
            std::fs::read(directory.join("project.json")).unwrap(),
            manifest
        );
        assert_eq!(repository.load(&directory).unwrap(), *a.snapshot());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
