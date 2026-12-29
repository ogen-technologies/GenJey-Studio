//! Control-thread translation from canonical project to prepared audio.
mod admission;
mod audio_sources;
mod automation;
pub use audio_sources::{audio_clip_placement_frame, audio_placement_frame, clip_peak_gain};
mod comp;
mod controllers;
pub use admission::validate_capture_memory;
pub use comp::checked_path as checked_media_path;
mod freeze;
pub use freeze::freeze_track;
mod instruments;
mod launcher;
mod routing;
mod samples;
mod tracks;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
static EXPORT_ID: AtomicU64 = AtomicU64::new(0);
use studio_audio_engine::{AudioEngine, RenderPlan};
use studio_domain::{ClipContent, ProjectSnapshot};
use studio_media::WavStreamWriter;
use studio_realtime_contracts::{EngineEpoch, ProjectRevision, TransportPosition};
const MAX_DECODED_BYTES: usize = 512 * 1024 * 1024;
pub fn compile(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    rate: u32,
    epoch: EngineEpoch,
) -> Result<RenderPlan, String> {
    compile_with_cancel(snapshot, dir, rate, epoch, &AtomicBool::new(false))
}
/// Cooperative cancellation between bounded media tasks; a single decoder/hash
/// call may finish before it observes cancellation. This runs outside the GUI/RT.
pub fn compile_with_cancel(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    rate: u32,
    epoch: EngineEpoch,
    cancel: &AtomicBool,
) -> Result<RenderPlan, String> {
    compile_with_output_budget(snapshot, dir, rate, epoch, cancel, 0)
}
fn compile_with_output_budget(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    rate: u32,
    epoch: EngineEpoch,
    cancel: &AtomicBool,
    output_bytes: usize,
) -> Result<RenderPlan, String> {
    cancelled(cancel)?;
    snapshot.document.validate().map_err(|e| e.to_string())?;
    if !(8000..=192000).contains(&rate) {
        return Err("Fréquence attendue : 8–192 kHz".into());
    }
    let d = &snapshot.document;
    let mut prepared = Vec::new();
    let (tracks, mut bytes) = tracks::prepare(d, rate, cancel)?;
    // A comp's admission reserves the complete pre-existing 64MiB alignment
    // ceiling before allocating media. The reservation is conservative: rings
    // are prepared later, after the temporary source/cache buffers are gone.
    let alignment_reserve = if d.clips().iter().any(|c| c.take_set().is_some()) {
        studio_realtime_contracts::MAX_EFFECT_MEMORY_BYTES
    } else {
        0
    };
    let schedule_reserve = admission::schedule_reserve(d)?
        .checked_add(studio_realtime_contracts::MAX_PLAYBACK_WORK_BYTES)
        .ok_or("Budget de transactions audio dépassé")?;
    bytes = bytes
        .checked_add(alignment_reserve)
        .and_then(|n| n.checked_add(schedule_reserve))
        .ok_or("Budget alignement/calendrier dépassé")?;
    if bytes > MAX_DECODED_BYTES {
        return Err("Calendriers et DSP dépassant512Mio".into());
    }
    // Both contexts share verified readers and one bounded pool. Only the
    // worker accesses streams. The launcher uses a local origin of zero.
    let mut audio = audio_sources::AudioPreparation::new(d, dir, rate, cancel, bytes);
    // Warm transformed sources in both contexts before ordinary PCM.
    // The effect scratch budget is released after each transformation.
    // Instance preparation then keeps the original playback/summation order.
    for c in d
        .clips()
        .iter()
        .filter(|c| c.stretch_ppm() != studio_domain::NOMINAL_STRETCH_PPM || c.pitch_cents() != 0)
    {
        let (track, start) = if let Some(p) = d.placement(c.id()) {
            (p.track(), p.start())
        } else {
            let slot = d
                .launcher_slots()
                .iter()
                .find(|s| s.clip() == Some(c.id()))
                .ok_or("Placement de source transformée absent")?;
            (slot.track(), studio_realtime_contracts::BeatTime::ZERO)
        };
        if d.frozen_track(track).is_none() {
            audio.clip(c, track, start)?;
        }
    }
    for frozen in d.frozen_tracks() {
        let c = d
            .frozen_source(frozen.track())
            .ok_or("Rendu de piste absent")?;
        prepared.push(audio.clip(
            &c,
            frozen.track(),
            studio_realtime_contracts::BeatTime::ZERO,
        )?);
    }
    for p in d
        .placements()
        .iter()
        .filter(|p| d.frozen_track(p.track()).is_none())
    {
        let c = d.clip(p.clip()).ok_or("Clip absent")?;
        if matches!(c.content(), ClipContent::Notes { .. }) {
            continue;
        }
        prepared.push(audio.clip(c, p.track(), p.start())?);
    }
    let musical_end =
        prepared
            .iter()
            .try_fold(d.end().to_frames(rate, d.tempo_milli_bpm()), |end, c| {
                c.start_frame
                    .checked_add(c.length_frames as i64)
                    .map(|source_end| end.max(source_end))
                    .ok_or("Fin audio hors limites")
            })?;
    let spans = d
        .performance_regions()
        .iter()
        .filter(|r| r.enabled() && d.frozen_track(r.track()).is_none())
        .map(|r| studio_audio_engine::PreparedRegion {
            track: r.track().get(),
            start: r.start().to_frames(rate, d.tempo_milli_bpm()),
            end: r.end().to_frames(rate, d.tempo_milli_bpm()),
            phase: r.phase().to_frames(rate, d.tempo_milli_bpm()) as u64,
            clip: r.clip().map(|c| c.get()),
        })
        .collect();
    let launcher_sources = launcher::prepare(d, &mut audio, cancel)?;
    let bytes = audio.admitted_bytes();
    let (instruments, bytes) = instruments::prepare(snapshot, dir, rate, cancel, bytes)?;
    cancelled(cancel)?;
    let (numerator, denominator) = d.time_signature();
    let metronome_program = studio_realtime_contracts::MetronomeProgram::new(
        d.tempo_milli_bpm(),
        numerator,
        denominator,
    )
    .map_err(|_| "Horloge musicale invalide")?;
    let plan = RenderPlan::with_instruments(snapshot.revision, epoch, rate, prepared, instruments)?
        .with_metronome_program(metronome_program)?
        .with_musical_end(musical_end)?
        .with_tracks(tracks)?
        .with_routing(routing::prepare(d)?)?
        .with_automation(automation::prepare(d, rate))?
        .with_launcher_sources(1, launcher_sources)?
        .with_local_controls(automation::clips(d, rate), automation::inserts(d, rate))?
        .with_performance(spans)?
        .with_controllers(controllers::prepare(d, rate))?
        .with_page_readers(audio.take_page_readers(), cancel)?;
    if bytes
        .checked_sub(alignment_reserve)
        .and_then(|n| n.checked_add(plan.routing_memory_bytes()))
        .and_then(|n| n.checked_add(output_bytes))
        .is_none_or(|n| n > MAX_DECODED_BYTES)
    {
        if output_bytes != 0 {
            return Err(
                "Mix et tampons de sortie au-delà de 512 Mio. Réduisez la préécoute ou utilisez la fréquence du moteur."
                    .into(),
            );
        }
        return Err("Plan dépassant 512 MiB avec alignement PDC".into());
    }
    Ok(plan)
}
mod delivery;
pub mod mastering;
mod peak;
pub use peak::{render_with_peak_ceiling, render_with_peak_ceiling_at_rate};
mod render_options;
pub use delivery::render_excerpt;
pub use render_options::{RenderOptions, RenderTail, RenderWindow};
mod stems;
pub use stems::{render_stems, render_stems_at_rate, stem_count};

/// Prepare the exact float mix once. Effects, automation, notes and delay
/// compensation receive the same prefix as an offline export. Looping this
/// memory cannot feed a previous iteration's release back into the intro.
pub fn render_preview(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    rate: u32,
    window: RenderWindow,
    cancel: &AtomicBool,
) -> Result<Vec<[f32; 2]>, String> {
    cancelled(cancel)?;
    let options = RenderOptions {
        sample_rate: rate,
        window: Some(window),
        encoding: studio_media::WavEncoding::Float32,
        ..RenderOptions::default()
    };
    options.validate()?;
    let frames = usize::try_from(window.end_frame - window.start_frame)
        .map_err(|_| "Durée de préécoute invalide")?;
    let bytes = frames
        .checked_mul(8)
        .filter(|n| *n <= MAX_DECODED_BYTES)
        .ok_or("Préécoute trop longue, réduisez la transition")?;
    let plan = compile_with_output_budget(snapshot, dir, rate, EngineEpoch(1), cancel, bytes)?;
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(frames)
        .map_err(|e| format!("Mémoire de préécoute indisponible · {e}"))?;
    render_blocks(
        AudioEngine::new(plan),
        window,
        cancel,
        |_, _| {},
        |_, _, left, right| {
            buffer.extend(left.iter().zip(right).map(|(&l, &r)| [l, r]));
            Ok(())
        },
    )?;
    cancelled(cancel)?;
    Ok(buffer)
}

/// A separate engine instance renders a frozen revision; live DSP/transport are untouched.
pub fn render(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    rate: u32,
) -> Result<RenderReceipt, String> {
    render_with_control(
        snapshot,
        dir,
        output,
        rate,
        &AtomicBool::new(false),
        |_, _| {},
    )
}
fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Opération annulée".into())
    } else {
        Ok(())
    }
}
/// Incremental offline output with private processors and cooperative cancellation.
/// progress(0,0) means preparation; other calls report actual rendered frames.
/// Cancellation before publication never touches an existing destination.
pub fn render_with_control(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    rate: u32,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    render_with_options(
        snapshot,
        dir,
        output,
        &RenderOptions {
            sample_rate: rate,
            ..RenderOptions::default()
        },
        cancel,
        progress,
    )
}
/// Render a frozen mix with explicit encoding, output window and release policy.
/// progress(0,0) denotes preparation. Then progress(done,total) counts frames
/// actually processed from zero, INCLUDING the discarded prefix of a window.
/// This keeps delay/reverb/voice state identical to the corresponding full mix.
pub fn render_with_options(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    options: &RenderOptions,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    render_at_rate(
        snapshot,
        dir,
        output,
        options.sample_rate,
        options,
        cancel,
        progress,
    )
}

/// Run the graph at the listening rate and convert the finished stereo mix
/// to the requested file rate. All options and receipts remain in file frames.
pub fn render_at_rate(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    mix_rate: u32,
    options: &RenderOptions,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    let plan = prepare_mix(
        snapshot,
        dir,
        output,
        mix_rate,
        options,
        cancel,
        &mut progress,
    )?;
    render_prepared_with_options(snapshot.revision, plan, output, options, cancel, progress)
}

fn prepare_mix(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    mix_rate: u32,
    options: &RenderOptions,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64, u64),
) -> Result<RenderPlan, String> {
    cancelled(cancel)?;
    options.validate()?;
    if output.try_exists().map_err(|e| e.to_string())? {
        return Err("Export existant : choisir un nouveau nom pour préserver le fichier".into());
    }
    progress(0, 0);
    compile_delivery(snapshot, dir, mix_rate, options, 1, cancel)
}

fn compile_delivery(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    mix_rate: u32,
    options: &RenderOptions,
    streams: usize,
    cancel: &AtomicBool,
) -> Result<RenderPlan, String> {
    let scratch = delivery::scratch(mix_rate, options.sample_rate, streams)?;
    compile_with_output_budget(snapshot, dir, mix_rate, EngineEpoch(1), cancel, scratch)
}
/// Separate preparation from rendering while retaining one engine and one
/// exclusively owned processor set. Also allows controlled DSP error fixtures.
#[cfg(test)]
fn render_prepared(
    revision: ProjectRevision,
    plan: RenderPlan,
    output: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    let rate = plan.sample_rate();
    render_prepared_with_options(
        revision,
        plan,
        output,
        &RenderOptions {
            sample_rate: rate,
            ..RenderOptions::default()
        },
        cancel,
        progress,
    )
}
fn render_prepared_with_options(
    revision: ProjectRevision,
    plan: RenderPlan,
    output: &Path,
    options: &RenderOptions,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    let window = options.span(&plan)?;
    publish_mix(revision, output, options, window, cancel, |writer| {
        let engine = AudioEngine::new(plan);
        let mut peak = 0.0_f32;
        delivery::render_mix(
            engine,
            window,
            options.sample_rate,
            cancel,
            progress,
            |left, right| {
                for (&l, &r) in left.iter().zip(right) {
                    peak = peak.max(l.abs()).max(r.abs());
                }
                writer.write_stereo(left, right)
            },
        )?;
        Ok(MixLevel { peak, gain_db: 0.0 })
    })
}

struct MixLevel {
    peak: f32,
    gain_db: f32,
}

/// Both modes reserve one output inode. The callback must finish all
/// measurement and consistency checks before publication can begin.
fn publish_mix(
    revision: ProjectRevision,
    output: &Path,
    options: &RenderOptions,
    window: RenderWindow,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut WavStreamWriter) -> Result<MixLevel, String>,
) -> Result<RenderReceipt, String> {
    let rate = options.sample_rate;
    let start = usize::try_from(window.start_frame).map_err(|_| "Début export hors limites")?;
    let end = usize::try_from(window.end_frame).map_err(|_| "Fin export hors limites")?;
    cancelled(cancel)?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = parent.join(format!(
        ".studio-export-{}-{}-{}.partial",
        std::process::id(),
        revision.0,
        EXPORT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    // Reserve an exclusive inode once; never remove a collision owned by another job.
    let mut writer =
        WavStreamWriter::create_new_with_options(&temp, rate, options.encoding, options.dither)?;
    let staged = writer.output();
    writer.skip_dither_frames(window.start_frame);
    let result = (|| {
        writer.check_storage(window.end_frame - window.start_frame)?;
        let MixLevel { peak, gain_db } = write(&mut writer)?;
        if writer.finish()? != window.end_frame - window.start_frame {
            return Err("Longueur du WAV incohérente. Aucun fichier publié.".into());
        }
        cancelled(cancel)?;
        // Publication is the commit point. A cancellation arriving afterwards
        // cannot retract the finished export: the successful receipt wins.
        staged.publish(&temp, output)?;
        std::fs::File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(RenderReceipt {
            revision: revision.0,
            frames: end - start,
            sample_rate: rate,
            peak,
            gain_db,
            clipped: options.encoding != studio_media::WavEncoding::Float32 && peak > 1.0,
            encoding: options.encoding,
            dither: options.dither,
            start_frame: window.start_frame,
        })
    })();
    // Only the exclusively created temporary is cleaned up, including cancellation.
    let cleanup = staged.clean_temporary(&temp);
    if result.is_ok() {
        cleanup?;
    }
    result
}

const OFFLINE_QUANTUM: usize = 256;

/// One offline clock for mix and stems. The sink runs only after a complete,
/// validated block. Its offset also selects the matching portion of each stem.
fn render_blocks(
    mut engine: AudioEngine,
    window: RenderWindow,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
    mut write: impl FnMut(&AudioEngine, usize, &[f32], &[f32]) -> Result<(), String>,
) -> Result<(), String> {
    engine.play(true);
    engine.seek(TransportPosition(0));
    let mut left = [0.0; OFFLINE_QUANTUM];
    let mut right = [0.0; OFFLINE_QUANTUM];
    let mut done = 0u64;
    progress(0, window.end_frame);
    while done < window.end_frame {
        cancelled(cancel)?;
        let n = (window.end_frame - done).min(OFFLINE_QUANTUM as u64) as usize;
        engine.wait_for_media(n, cancel)?;
        engine.process(&mut left[..n], &mut right[..n]);
        let metrics = engine.metrics();
        if engine.position().0 != (done + n as u64) as i64 {
            return Err("Horloge du rendu désynchronisée. Aucun WAV publié.".into());
        }
        if metrics.missing_frames != 0 {
            return Err("Rendu interrompu, source paginée indisponible".into());
        }
        if metrics.sequence_overflows != 0 || metrics.invalid_blocks != 0 {
            return Err(format!(
                "Export interrompu : {} rejets de densité instrument/bloc et {} blocs DSP invalides ; aucun WAV publié",
                metrics.sequence_overflows, metrics.invalid_blocks
            ));
        }
        let first = window.start_frame.saturating_sub(done).min(n as u64) as usize;
        if first < n {
            write(&engine, first, &left[first..n], &right[first..n])?;
        }
        done += n as u64;
        progress(done, window.end_frame);
    }
    Ok(())
}
#[derive(Debug)]
pub struct RenderReceipt {
    pub revision: u64,
    pub frames: usize,
    pub sample_rate: u32,
    /// Absolute sample peak after output gain, before quantization and dither.
    pub peak: f32,
    /// Uniform gain applied to this WAV only, zero for an untouched mix.
    pub gain_db: f32,
    pub clipped: bool,
    pub encoding: studio_media::WavEncoding,
    pub dither: studio_media::Dither,
    /// Output frame zero corresponds to this absolute frame of the complete mix.
    pub start_frame: u64,
}

#[cfg(test)]
mod render_error_tests {
    use super::*;
    use studio_audio_engine::{PreparedInstrument, ProgramKey};
    use studio_realtime_contracts::{
        AudioBlock, EventSlice, ProcessContext, ProcessStatus, RtProcessor,
    };
    struct Fault;
    impl RtProcessor for Fault {
        fn process(
            &mut self,
            _: &ProcessContext,
            audio: &mut AudioBlock<'_>,
            _: EventSlice<'_>,
        ) -> ProcessStatus {
            audio.left.fill(0.0);
            audio.right.fill(0.0);
            ProcessStatus::InvalidBlock
        }
    }
    #[test]
    fn actual_engine_dsp_failure_removes_owned_temporary_without_publishing_success() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "studio-render-fault-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let owned_by_user = dir.join(".studio-export-user.partial");
        std::fs::write(&owned_by_user, b"preserved").unwrap();
        let output = dir.join("fault.wav");
        let plan = RenderPlan::with_instruments(
            ProjectRevision(7),
            EngineEpoch(1),
            48000,
            vec![],
            vec![PreparedInstrument {
                track_id: 1,
                device_id: 2,
                program_key: ProgramKey::synth([1; 8]),
                gain: 1.0,
                pan: 0.0,
                muted: false,
                notes: vec![],
                processor: Box::new(Fault),
                end_frame: 64,
            }],
        )
        .unwrap();
        let error = render_prepared(
            ProjectRevision(7),
            plan,
            &output,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap_err();
        assert!(error.contains("1 blocs DSP invalides"), "{error}");
        assert!(!output.exists());
        assert_eq!(std::fs::read(&owned_by_user).unwrap(), b"preserved");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
