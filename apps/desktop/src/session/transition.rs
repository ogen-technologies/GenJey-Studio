//! One off-thread rhythm analysis or audition. Discarding a draft never
//! publishes a document, appends to history or changes the live transport.
use super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use studio_application::{BeatAnchor, SyncTransition};
use studio_domain::{MarkerId, ProjectSnapshot};
use studio_media::{VerifiedWav, WavExpectation};
use studio_realtime_contracts::SourceFrame;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Pair {
    session: String,
    revision: String,
    first: String,
    second: String,
    first_bpm: f64,
    second_bpm: f64,
    first_cue: f64,
    second_cue: f64,
    seconds: f64,
    offset_ms: f64,
    power: bool,
}

fn anchor(d: &ProjectDocument, id: ClipId, bpm: f64, cue: f64) -> Result<BeatAnchor, String> {
    let clip = d.clip(id).ok_or("Clip absent")?;
    let asset = clip
        .asset()
        .and_then(|a| d.asset(a))
        .ok_or("Choisissez deux clips audio simples")?;
    if !(20.0..=300.0).contains(&bpm) || !(0.0..=3600.).contains(&cue) || clip.reverse() {
        return Err(
            "Indiquez 20 à 300 BPM et un premier temps valide sur un clip à l’endroit".into(),
        );
    }
    let frame =
        clip.source_offset().unwrap().0 + (cue * f64::from(asset.sample_rate())).round() as u64;
    Ok(BeatAnchor {
        clip: id,
        bpm_milli: (bpm * 1000.).round() as u32,
        cue: SourceFrame(frame),
    })
}

fn analyse(
    dir: &Path,
    d: &ProjectDocument,
    id: ClipId,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let clip = d.clip(id).ok_or("Extrait supprimé")?;
    let asset = clip
        .asset()
        .and_then(|a| d.asset(a))
        .ok_or("Analyse réservée aux sources audio simples")?;
    let path = studio_graph_compiler::checked_media_path(dir, asset)?;
    let rate = asset.sample_rate();
    let mut wav = VerifiedWav::open(
        &path,
        WavExpectation {
            frames: asset.frames().0,
            sample_rate: rate,
            channels: asset.channels(),
        },
        asset.hash(),
        cancel,
    )?;
    let from = clip.source_offset().unwrap().0 as usize;
    let end = from + clip.source_length().unwrap().0 as usize;
    match studio_media::estimate_beats(&mut wav, rate, from..end, cancel) {
        Ok(guess) => Ok(json!({"bpm":f64::from(guess.bpm_milli)/1000.,
            "cue":guess.first_frame.saturating_sub(from as u64) as f64/f64::from(rate),
            "confidence":guess.confidence})),
        Err(message) => Ok(json!({"error":message})),
    }
}

pub(super) struct Background {
    tag: JobTag,
    mix_preview: bool,
    stop: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Value, String>>,
}
impl Drop for Background {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Session {
    pub(super) fn stop_mix_preview(&mut self) {
        if self
            .transition_job
            .as_ref()
            .is_some_and(|job| job.mix_preview)
        {
            self.stop_transition();
        }
    }
    pub(super) fn transition_job(
        &mut self,
        stage: &str,
        job: impl FnOnce(&AtomicBool) -> Result<Value, String> + Send + 'static,
    ) -> Result<(), String> {
        if self.transition_job.is_some() {
            return Err("Attendez la fin de la préparation en cours".into());
        }
        let (send, result) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        thread::Builder::new()
            .name("studio-transition".into())
            .spawn(move || {
                let _ = send.send(job(&flag));
            })
            .map_err(|e| format!("Préparation indisponible · {e}"))?;
        self.transition_job = Some(Background {
            tag: self.tag(),
            mix_preview: matches!(stage, "mixPreview" | "masterPreview"),
            stop,
            result,
        });
        self.transition_state = json!({"stage":stage}).to_string();
        Ok(())
    }
    pub(super) fn stop_transition(&mut self) {
        if let Some(job) = &self.transition_job {
            job.stop.store(true, Ordering::Release);
            self.master.player = None;
            self.transition_state = json!({"stage":"stopping"}).to_string();
        }
    }
    pub(super) fn poll_transition(&mut self) {
        let Some(job) = self.transition_job.as_ref() else {
            return;
        };
        if job.tag != self.tag() || self.closing || self.opening {
            self.stop_transition();
        }
        let job = self.transition_job.as_ref().unwrap();
        let reply = match job.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Préparation interrompue".into()),
            Ok(r) => r,
        };
        self.transition_state = if job.stop.load(Ordering::Acquire) {
            "{}".into()
        } else {
            reply.unwrap_or_else(|e| json!({"error":e})).to_string()
        };
        self.master.player = None;
        self.transition_job = None;
    }
    pub(super) fn dispatch_transition(
        &mut self,
        command: &str,
        target: &str,
        value: f64,
    ) -> Result<bool, String> {
        let edit = match command {
            "clip.pitch" => {
                let clip = ClipId::new(target.parse().map_err(|_| "Clip invalide")?);
                if value.fract() != 0. || !(-1200.0..=1200.).contains(&value) {
                    return Err("Transposition entre −12 et +12 demi-tons".into());
                }
                EditCommand::PitchClip {
                    clip,
                    cents: value as i16,
                }
            }
            "clip.stretch" => {
                let clip = ClipId::new(target.parse().map_err(|_| "Clip invalide")?);
                if value.fract() != 0. || !(800_000.0..=1_250_000.).contains(&value) {
                    return Err("La durée doit rester entre 80 et 125 % de l’original".into());
                }
                EditCommand::StretchClip {
                    clip,
                    ppm: value as u32,
                }
            }
            "marker.add" | "marker.update" | "marker.remove" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct MarkerRequest {
                    session: String,
                    revision: String,
                    id: String,
                    name: String,
                }
                if target.len() > 4096 {
                    return Err("Repère invalide".into());
                }
                let m: MarkerRequest =
                    serde_json::from_str(target).map_err(|_| "Repère invalide")?;
                if m.session != self.generation.to_string()
                    || m.revision != self.document_revision().to_string()
                {
                    return Err("Repères modifiés, rouvrez la liste".into());
                }
                let id = if command == "marker.add" {
                    None
                } else {
                    Some(MarkerId::new(
                        m.id.parse().map_err(|_| "Identifiant de repère invalide")?,
                    ))
                };
                EditCommand::Marker {
                    id,
                    name: m.name,
                    at: beat(value)?,
                    remove: command == "marker.remove",
                }
            }
            "sync.analyse" | "sync.preview" | "sync.apply" => {
                if target.len() > 2048 {
                    return Err("Transition trop longue".into());
                }
                let p: Pair = serde_json::from_str(target)
                    .map_err(|_| "Vérifiez les valeurs de la transition")?;
                if p.session != self.generation.to_string()
                    || p.revision != self.document_revision().to_string()
                {
                    return Err("Le projet a changé, choisissez à nouveau les deux clips".into());
                }
                let first = ClipId::new(p.first.parse().map_err(|_| "Référence invalide")?);
                let second = ClipId::new(p.second.parse().map_err(|_| "Second clip invalide")?);
                let d = &self.controller.snapshot().document;
                if first == second || d.placement(first).is_none() || d.placement(second).is_none()
                {
                    return Err("Sélectionnez deux clips distincts de l’arrangement".into());
                }
                let dir = self.dir.clone();
                if command == "sync.analyse" {
                    let snapshot = d.clone();
                    self.transition_job("analyse", move |cancel| {
                        let a = analyse(&dir, &snapshot, first, cancel)?;
                        let b = analyse(&dir, &snapshot, second, cancel)?;
                        Ok(json!({"first":a,"second":b}))
                    })?;
                    return Ok(true);
                }
                let clock = f64::from(d.tempo_milli_bpm()) / 60000.;
                let mut offset = beat(p.offset_ms.abs() * clock / 1000.)?;
                if p.offset_ms < 0. {
                    offset = BeatTime::from_ticks(-offset.ticks());
                }
                let edit = EditCommand::Synchronize(SyncTransition {
                    reference: anchor(d, first, p.first_bpm, p.first_cue)?,
                    incoming: anchor(d, second, p.second_bpm, p.second_cue)?,
                    overlap: beat(p.seconds * clock)?,
                    offset,
                    equal_power: p.power,
                });
                if command == "sync.preview" {
                    if self.playing || self.capture_busy() || self.audio_transport_pending() {
                        return Err(
                            "Mettez la lecture ou la prise en pause avant l’écoute isolée".into(),
                        );
                    }
                    let mut candidate =
                        ProjectController::from_snapshot(self.controller.snapshot().clone())
                            .map_err(|e| e.to_string())?;
                    candidate.execute(edit).map_err(|e| e.to_string())?;
                    let snapshot = candidate.snapshot().clone();
                    self.transition_job("preview", move |cancel| {
                        audition(&dir, &snapshot, first, second, cancel)
                    })?;
                    return Ok(true);
                }
                edit
            }
            _ => return Ok(false),
        };
        let a = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        self.stop_transition();
        self.queue_update(a)?;
        Ok(true)
    }
}

const RATE: u32 = 48000;
fn audition(
    dir: &Path,
    snapshot: &ProjectSnapshot,
    first: ClipId,
    second: ClipId,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let d = &snapshot.document;
    let frames = |time: BeatTime| time.to_frames(RATE, d.tempo_milli_bpm());
    let start =
        (frames(d.placement(second).ok_or("Clip absent")?.start()) - 2 * i64::from(RATE)).max(0);
    let end = (frames(d.placement(first).ok_or("Référence absente")?.start())
        + frames(d.clip(first).ok_or("Référence absente")?.length())
        + 2 * i64::from(RATE))
    .min(frames(d.end()));
    let buffer = studio_graph_compiler::render_preview(
        snapshot,
        dir,
        RATE,
        studio_graph_compiler::RenderWindow {
            start_frame: start as u64,
            end_frame: end as u64,
        },
        cancel,
    )?;
    play_loop(&buffer, RATE, cancel)?;
    Ok(json!({}))
}

// Private PipeWire stream. No temporary file or transport change. A separate
// supervisor can close a stalled pipe even if the PCM writer is blocked.
pub(super) fn play_loop(frames: &[[f32; 2]], rate: u32, cancel: &AtomicBool) -> Result<(), String> {
    if frames.is_empty() {
        return Err("Aucun extrait à écouter".into());
    }
    let mut index = 0;
    play_stream(rate, Some(Duration::from_secs(300)), cancel, |block| {
        let n = (frames.len() - index).min(block.len());
        block[..n].copy_from_slice(&frames[index..index + n]);
        index = (index + n) % frames.len();
        Ok(n)
    })
}

/// The PCM writer is a private worker, never the audio engine callback.
/// A zero-length block ends finite playback. Close stdin and let PipeWire
/// drain the last samples instead of killing the player at the last write.
pub(super) fn play_stream(
    rate: u32,
    limit: Option<Duration>,
    cancel: &AtomicBool,
    mut fill: impl FnMut(&mut [[f32; 2]]) -> Result<usize, String> + Send,
) -> Result<(), String> {
    use std::sync::atomic::AtomicUsize;

    let mut player = Command::new("/usr/bin/pw-play")
        .args([
            "--raw",
            "--format=f32",
            &format!("--rate={rate}"),
            "--channels=2",
            "--latency=30ms",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Écoute indisponible · pw-play · {e}"))?;
    let mut pipe = player
        .stdin
        .take()
        .ok_or("Entrée de préécoute indisponible")?;
    let writes = AtomicUsize::new(0);
    thread::scope(|scope| {
        let completed = &writes;
        let writer = thread::Builder::new()
            .name("studio-preview-pcm".into())
            .spawn_scoped(scope, move || -> Result<(), String> {
                let mut samples = [[0f32; 2]; 512];
                let mut bytes = [0u8; 4096];
                let mut next = Instant::now();
                while !cancel.load(Ordering::Acquire) {
                    let n = fill(&mut samples)?;
                    if n == 0 {
                        break;
                    }
                    for (dst, sample) in bytes.chunks_exact_mut(8).zip(&samples[..n]) {
                        dst[..4].copy_from_slice(&sample[0].to_le_bytes());
                        dst[4..].copy_from_slice(&sample[1].to_le_bytes());
                    }
                    pipe.write_all(&bytes[..n * 8])
                        .map_err(|_| "Préécoute interrompue · vérifiez la sortie PipeWire")?;
                    completed.fetch_add(1, Ordering::Relaxed);
                    // Bound the lead even on systems with a large stdin pipe.
                    // A blocked sink supplies its own backpressure.
                    let now = Instant::now();
                    next = next.max(now) + Duration::from_secs_f64(n as f64 / rate as f64);
                    if let Some(wait) = next.checked_duration_since(now + Duration::from_millis(32))
                    {
                        thread::sleep(wait);
                    }
                }
                Ok(())
            });
        let start = Instant::now();
        let mut last_write = start;
        let mut count = 0;
        let mut drained = false;
        while writer.is_ok() && !cancel.load(Ordering::Acquire) {
            match player.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => {
                    drained = status.success();
                    break;
                }
                Err(_) => break,
            }
            let written = writes.load(Ordering::Relaxed);
            if written != count {
                count = written;
                last_write = Instant::now();
            }
            if last_write.elapsed() >= Duration::from_secs(10)
                || limit.is_some_and(|max| start.elapsed() >= max)
            {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = player.kill();
        let _ = player.wait();
        let result = writer
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "Écoute interrompue")?;
        if cancel.load(Ordering::Acquire) || limit.is_some_and(|max| start.elapsed() >= max) {
            return Ok(());
        }
        result?;
        if !drained {
            return Err("Préécoute indisponible · vérifiez la sortie PipeWire".into());
        }
        Ok(())
    })
}
