//! Time and pitch preparation on a worker, before a clip can reach the
//! audio engine. The adapter only exchanges stereo f32le samples over pipes.
use crate::{MAX_FRAMES, MEDIA_BLOCK_FRAMES, VerifiedWav, error, window::checkpoint};
use std::{
    io, ops::Range, os::unix::process::CommandExt, process::Command, sync::atomic::AtomicBool,
    time::Duration,
};
mod pipe;

/// Includes the 64 KiB VerifiedWav buffer, one 32 KiB resampled block,
/// two 32 KiB pipe buffers and headroom. Admit the returned Vec separately.
pub const STRETCH_SCRATCH_BYTES: usize = 192 * 1024;
/// Child data limit. This excludes executable mappings, libraries and stacks.
pub const STRETCH_PROCESS_DATA_BYTES: usize = 128 * 1024 * 1024;

/// Stretch [start, end) in the raster already resampled to `rate`. Read the
/// original in increasing order. The caller applies direction, gain and fades.
pub fn stretch_window(
    reader: &mut VerifiedWav,
    rate: u32,
    range: Range<usize>,
    output_frames: usize,
    cancel: &AtomicBool,
) -> Result<Vec<[f32; 2]>, String> {
    transform_window(reader, rate, range, output_frames, 0, cancel)
}

/// Time and pitch are independent. Apply both in one filter pass over the
/// resampled source range, keeping exactly the requested output frame count.
pub fn transform_window(
    reader: &mut VerifiedWav,
    rate: u32,
    range: Range<usize>,
    output_frames: usize,
    pitch_cents: i16,
    cancel: &AtomicBool,
) -> Result<Vec<[f32; 2]>, String> {
    if range.len() as u64 > MAX_FRAMES || output_frames as u64 > MAX_FRAMES {
        return Err(
            "Étirement résident au-delà de 512 Mio, utiliser le traitement par blocs".into(),
        );
    }
    let mut result = Vec::new();
    transform_blocks(
        reader,
        rate,
        range,
        output_frames,
        pitch_cents,
        cancel,
        |block| {
            if result.is_empty() {
                result
                    .try_reserve_exact(output_frames)
                    .map_err(|e| error("Mémoire d’étirement", e))?;
            }
            result.extend_from_slice(block);
            Ok(())
        },
    )?;
    Ok(result)
}

/// Produce exactly `output_frames` in ordered blocks of 1..=MEDIA_BLOCK_FRAMES.
/// The input range uses absolute output frames before time scaling. To preserve
/// filter phase between fragments, process their full source once from zero.
/// Runs on the I/O worker. Supply a bounded, cancellable sink writing to a
/// private destination. Publish only after Ok, discard all blocks on error.
pub fn transform_blocks(
    reader: &mut VerifiedWav,
    rate: u32,
    range: Range<usize>,
    output_frames: usize,
    pitch_cents: i16,
    cancel: &AtomicBool,
    mut emit: impl FnMut(&[[f32; 2]]) -> Result<(), String>,
) -> Result<(), String> {
    checkpoint(cancel)?;
    reader.ensure_immutable()?;
    if !(-1200..=1200).contains(&pitch_cents) {
        return Err("Transposition limitée à une octave dans chaque sens".into());
    }
    reader.validate_window(rate, &range)?;
    let len = range.len();
    // For the entire file the original endpoint is known. Computing 125%
    // of an already rounded nominal length can reject the last legal frame.
    // Crops have only the caller's resampled bounds, rounded independently.
    let (min_frames, max_frames) = if range.start == 0
        && range.end as u64 == reader.resampled_frames(rate, 1_000_000).max(1)
    {
        (
            reader.resampled_frames(rate, 800_000),
            reader.resampled_frames(rate, 1_250_000),
        )
    } else {
        ((4 * len as u64) / 5, (5 * len as u64).div_ceil(4))
    };
    if output_frames == 0 || !(min_frames..=max_frames).contains(&(output_frames as u64)) {
        return Err("Durée étirée hors limites (80 à 125 %)".into());
    }
    if len == output_frames && pitch_cents == 0 {
        let mut frames = [[0.0; 2]; MEDIA_BLOCK_FRAMES];
        for start in range.clone().step_by(MEDIA_BLOCK_FRAMES) {
            let block = &mut frames[..(range.end - start).min(MEDIA_BLOCK_FRAMES)];
            reader.read_block(rate, start, false, block, cancel)?;
            emit(block)?;
            checkpoint(cancel)?;
        }
        return reader.ensure_immutable();
    }
    let tempo = (len as f64 / output_frames as f64).clamp(0.8, 1.25);
    let pitch = (f64::from(pitch_cents) / 1200.0).exp2();
    let command = rubberband(rate, tempo, pitch, output_frames);
    pipe::exchange(
        command,
        reader,
        rate,
        range,
        cancel,
        pipe::Output {
            expected: output_frames,
            timeout: Duration::from_secs(120),
            emit,
        },
    )?;
    checkpoint(cancel)?;
    reader.ensure_immutable()
}

/// No filenames, URLs, external metadata, environment flags or caller-provided
/// filter syntax are passed to FFmpeg. Pad one half-window before the attack
/// and flush with silence so a trim at the exact output length is possible.
fn rubberband(rate: u32, tempo: f64, pitch: f64, output_frames: usize) -> Command {
    let pad = (rate as usize * 1024 / 48_000).next_power_of_two();
    // Rubber Band's leading delay is measured after pitch conversion. At
    // +1200 cents the padded half-window occupies half as many output frames.
    let delay = (pad as f64 / pitch).round() as usize;
    let filter = format!(
        "adelay={pad}S:all=1,apad=pad_len={},rubberband=tempo={tempo:.12}:pitch={pitch:.12}:channels=together,atrim=start_sample={delay}:end_sample={}",
        // The streaming filter retains multiple windows. Flush past the
        // longest latency even for a block-aligned tail at 48 kHz.
        pad * 12,
        delay + output_frames,
    );
    let rate = rate.to_string();
    let mut command = Command::new("/usr/bin/ffmpeg");
    command.env_clear().env("MALLOC_ARENA_MAX", "2").args([
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-filter_threads",
        "1",
        "-threads",
        "1",
        "-protocol_whitelist",
        "pipe",
        "-f",
        "f32le",
        "-ar",
        &rate,
        "-ac",
        "2",
        "-i",
        "pipe:0",
        "-af",
        &filter,
        "-f",
        "f32le",
        "-c:a",
        "pcm_f32le",
        "-ar",
        &rate,
        "-ac",
        "2",
        "-threads",
        "1",
        "pipe:1",
    ]);
    // SAFETY: the child performs only async-signal-safe setrlimit calls and
    // plain stack operations between fork and exec. No parent limit changes.
    unsafe {
        command.pre_exec(|| {
            for (resource, bytes) in [
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_FSIZE, 0),
                (
                    libc::RLIMIT_DATA,
                    STRETCH_PROCESS_DATA_BYTES as libc::rlim_t,
                ),
            ] {
                let limit = libc::rlimit {
                    rlim_cur: bytes,
                    rlim_max: bytes,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command
}
