//! Bounded WAV/MP3/FLAC decoding and media analysis, exclusively on control/I/O workers.
//! Mono is duplicated into stereo frames; the original channel count is retained.
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
mod beats;
pub use beats::{BEAT_ANALYSIS_SCRATCH_BYTES, BeatEstimate, estimate_beats};
mod bytes;
mod compressed;
pub use compressed::{CompressedAudioDecoder, CompressedFormat, FfmpegDecoder};
mod import;
pub use import::{ImportAnalysis, import_dimensions, inspect_import_wav};
mod peaks;
mod space;
pub use space::{available_bytes, check_storage};
mod streaming;
mod stretch;
pub use stretch::{
    STRETCH_PROCESS_DATA_BYTES, STRETCH_SCRATCH_BYTES, stretch_window, transform_blocks,
    transform_window,
};
mod window;
pub use bytes::read_small_source;
pub use peaks::waveform_wav_expected;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
pub use streaming::{Dither, MAX_STREAM_SECONDS, WavEncoding, WavStreamWriter};
pub use window::VerifiedWav;

/// Maximum stereo-f32 allocation for the resident decoding APIs.
pub const MAX_DECODED_BYTES: u64 = 512 * 1024 * 1024;
/// RIFF32 stores the file length excluding the initial tag and size field.
/// This is an upper bound for streamed media, never an allocation budget.
pub const MAX_WAV_BYTES: u64 = u32::MAX as u64 + 8;
/// Largest block delivered to a page reader or a transformation consumer.
pub const MEDIA_BLOCK_FRAMES: usize = 4096;
const MAX_FRAMES: u64 = MAX_DECODED_BYTES / 8;
const MAX_WAVEFORM_BINS: usize = 1_048_576;
const O_NOFOLLOW: i32 = 0x20000; // Linux ABI, x86_64 and aarch64.
const O_NONBLOCK: i32 = 0x800; // Refuse FIFOs/devices without waiting for a peer.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Shared extension gate for GUI admission and local storage. The decoder
/// still validates the contents independently on the worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioImportFormat {
    Wav,
    Compressed(CompressedFormat),
}
impl AudioImportFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("wav") {
            Some(Self::Wav)
        } else if extension.eq_ignore_ascii_case("mp3") {
            Some(Self::Compressed(CompressedFormat::Mp3))
        } else if extension.eq_ignore_ascii_case("flac") {
            Some(Self::Compressed(CompressedFormat::Flac))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: Vec<[f32; 2]>,
}

fn error(context: &str, e: impl std::fmt::Display) -> String {
    format!("{context} : {e}")
}
fn open_regular(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
        .map_err(|e| error("Ouverture du média", e))?;
    let meta = file
        .metadata()
        .map_err(|e| error("Métadonnées du média", e))?;
    if !meta.is_file() || meta.len() > MAX_WAV_BYTES {
        return Err("Média non régulier ou trop volumineux pour RIFF32".into());
    }
    Ok(file)
}

/// WAV PCM 8/16/24/32-bit or IEEE float32, mono/stereo, 8–192 kHz.
/// Dimensions are checked before allocating, including the 512 MiB stereo RAM cap.
/// Truncation, unsupported encodings and non-finite float samples are errors.
pub fn decode_wav(path: &Path) -> Result<DecodedAudio, String> {
    decode_checked(path, None)
}
/// Metadata expected by a prepared project. Checked against the actual header
/// on the decoder's open file BEFORE allocating the stereo frame buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavExpectation {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
}
pub fn decode_wav_expected(path: &Path, expected: WavExpectation) -> Result<DecodedAudio, String> {
    decode_checked(path, Some(expected))
}
fn decode_checked(path: &Path, expected: Option<WavExpectation>) -> Result<DecodedAudio, String> {
    let file = open_regular(path)?;
    let file_bytes = file
        .metadata()
        .map_err(|e| error("Dimensions WAV", e))?
        .len();
    let mut reader = checked_reader(BufReader::new(file), file_bytes, expected)?;
    let spec = reader.spec();
    let frame_count = reader.duration() as usize;
    if frame_count as u64 > MAX_FRAMES {
        return Err("Décodage résident au-delà de 512 Mio, utiliser la lecture par blocs".into());
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(frame_count)
        .map_err(|e| error("Mémoire WAV", e))?;
    let mut left = None;
    let append = |sample: f32| -> Result<(), String> {
        if !sample.is_finite() {
            return Err("WAV float contenant une valeur non finie".into());
        }
        if spec.channels == 1 {
            output.push([sample, sample]);
        } else if let Some(l) = left.take() {
            output.push([l, sample]);
        } else {
            left = Some(sample);
        }
        Ok(())
    };
    read_samples(&mut reader, append)?;
    if output.len() != frame_count || left.is_some() {
        return Err("WAV tronqué ou canaux incomplets".into());
    }
    Ok(DecodedAudio {
        sample_rate: spec.sample_rate,
        channels: spec.channels,
        frames: output,
    })
}

fn read_samples<R: Read>(
    reader: &mut WavReader<R>,
    mut append: impl FnMut(f32) -> Result<(), String>,
) -> Result<(), String> {
    let spec = reader.spec();
    match spec.sample_format {
        SampleFormat::Int => {
            let divisor = (1_u64 << (spec.bits_per_sample - 1)) as f64;
            for sample in reader.samples::<i32>() {
                append(
                    (f64::from(sample.map_err(|e| error("Échantillon WAV", e))?) / divisor) as f32,
                )?;
            }
        }
        SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                append(sample.map_err(|e| error("Échantillon WAV", e))?)?;
            }
        }
    }
    Ok(())
}

fn checked_reader<R: Read>(
    input: R,
    file_bytes: u64,
    expected: Option<WavExpectation>,
) -> Result<WavReader<R>, String> {
    let reader = WavReader::new(input).map_err(|e| error("Entête WAV", e))?;
    let spec = reader.spec();
    if !(8_000..=192_000).contains(&spec.sample_rate) || !(1..=2).contains(&spec.channels) {
        return Err("WAV attendu : mono/stéréo, fréquence 8 à 192 kHz".into());
    }
    match spec.sample_format {
        SampleFormat::Int if [8, 16, 24, 32].contains(&spec.bits_per_sample) => {}
        SampleFormat::Float if spec.bits_per_sample == 32 => {}
        _ => return Err("Encodage WAV non supporté (PCM 8/16/24/32 ou float32)".into()),
    }
    let frames = u64::from(reader.duration());
    let encoded_bytes = u64::from(reader.len()) * u64::from(spec.bits_per_sample / 8);
    if frames == 0 || frames > u64::from(spec.sample_rate) * 3600 || encoded_bytes > file_bytes {
        return Err("Dimensions WAV invalides, tronquées ou dépassant une heure".into());
    }
    if let Some(expected) = expected
        && (expected.sample_rate != spec.sample_rate
            || expected.channels != spec.channels
            || expected.frames != frames)
    {
        return Err("Métadonnées WAV modifiées ; rejet avant allocation des frames".into());
    }
    Ok(reader)
}

/// SHA-256 of the original bytes, streamed without loading the complete file.
/// Final symlinks and non-regular or oversized files are refused.
pub fn content_hash(path: &Path) -> Result<String, String> {
    window::hash_file(
        &mut open_regular(path)?,
        0..0,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

fn checked_parent(path: &Path) -> Result<PathBuf, String> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()
            .map_err(|e| error("Répertoire courant", e))?
            .join(path)
    };
    if absolute
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("Chemin avec traversée parent refusé".into());
    }
    let parent = absolute
        .parent()
        .ok_or("Répertoire export absent")?
        .to_owned();
    let mut current = PathBuf::new();
    for component in parent.components() {
        current.push(component.as_os_str());
        let meta = fs::symlink_metadata(&current).map_err(|e| error("Répertoire export", e))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("Répertoire export non régulier ou traversant un lien symbolique".into());
        }
    }
    match fs::symlink_metadata(&absolute) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            return Err("Destination export non régulière ou lien symbolique".into());
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(error("Inspection destination export", e)),
    }
    Ok(parent)
}

/// PCM16 stereo with explicit saturation and rounding (1.0 -> 32767, -1.0 -> -32768).
/// Writes a sibling temporary, finalizes and syncs it before atomic publication.
/// Invalid audio is rejected before touching an existing destination.
pub fn write_wav(path: &Path, sample_rate: u32, frames: &[[f32; 2]]) -> Result<(), String> {
    if !(8_000..=192_000).contains(&sample_rate)
        || frames.len() as u64 > MAX_FRAMES
        || frames.len() as u64 > u64::from(sample_rate) * 3600
        || frames.iter().flatten().any(|x| !x.is_finite())
    {
        return Err("Dimensions ou valeurs de rendu WAV invalides".into());
    }
    let parent = checked_parent(path)?;
    let (temporary, mut file) = loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".studio-wav-{}-{sequence}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(O_NOFOLLOW)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(error("Création du WAV temporaire", e)),
        }
    };
    let result = (|| {
        let spec = WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::new(&mut file, spec).map_err(|e| error("Création WAV", e))?;
        for frame in frames {
            for sample in frame {
                let pcm = (f64::from(sample.clamp(-1.0, 1.0)) * 32768.0)
                    .round()
                    .clamp(-32768.0, 32767.0) as i16;
                writer
                    .write_sample(pcm)
                    .map_err(|e| error("Écriture WAV", e))?;
            }
        }
        writer
            .finalize()
            .map_err(|e| error("Finalisation WAV", e))?;
        file.sync_all()
            .map_err(|e| error("Synchronisation WAV", e))?;
        checked_parent(path)?;
        fs::rename(&temporary, path).map_err(|e| error("Publication WAV", e))?;
        File::open(&parent)
            .and_then(|d| d.sync_all())
            .map_err(|e| error("Synchronisation répertoire WAV", e))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Display min/max over both channels; empty input/zero bins gives no points.
/// Number of bins is bounded by the input length and 1,048,576. Non-finite samples
/// are ignored for display, never converted into an audio signal.
pub fn waveform(samples: &[[f32; 2]], bins: usize) -> Vec<(f32, f32)> {
    let bins = bins.min(samples.len()).min(MAX_WAVEFORM_BINS);
    let mut result = Vec::new();
    if bins == 0 || result.try_reserve_exact(bins).is_err() {
        return result;
    }
    for bin in 0..bins {
        let start = (bin as u128 * samples.len() as u128 / bins as u128) as usize;
        let end = ((bin + 1) as u128 * samples.len() as u128 / bins as u128) as usize;
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for &sample in samples[start..end].iter().flatten() {
            if sample.is_finite() {
                lo = lo.min(sample);
                hi = hi.max(sample);
            }
        }
        result.push(if lo.is_finite() { (lo, hi) } else { (0.0, 0.0) });
    }
    result
}

/// Worker-only linear resampling, not pitch-preserving time-stretch.
/// Duration rounds to the nearest output frame, minimum one frame. Sample positions
/// use integer quotients/remainders; the final source frame is extended at the edge.
/// The fixed Vec API represents invalid input, RAM-limit or allocation failure with
/// an empty output. Callers must reject empty output before compiling an audio plan.
pub fn resample_linear(audio: &DecodedAudio, rate: u32) -> Vec<[f32; 2]> {
    if !(8_000..=192_000).contains(&rate)
        || !(8_000..=192_000).contains(&audio.sample_rate)
        || !(1..=2).contains(&audio.channels)
        || audio.frames.is_empty()
        || audio.frames.len() as u64 > MAX_FRAMES
        || audio.frames.len() as u64 > u64::from(audio.sample_rate) * 3600
        || audio.frames.iter().flatten().any(|x| !x.is_finite())
    {
        return Vec::new();
    }
    let count = ((audio.frames.len() as u64 * u64::from(rate) + u64::from(audio.sample_rate) / 2)
        / u64::from(audio.sample_rate))
    .max(1);
    if count > MAX_FRAMES {
        return Vec::new();
    }
    let mut result = Vec::new();
    if result.try_reserve_exact(count as usize).is_err() {
        return result;
    }
    for i in 0..count {
        let numerator = i * u64::from(audio.sample_rate);
        let index = (numerator / u64::from(rate)) as usize;
        let fraction = (numerator % u64::from(rate)) as f64 / f64::from(rate);
        let a = audio.frames[index.min(audio.frames.len() - 1)];
        let b = audio.frames[(index + 1).min(audio.frames.len() - 1)];
        result.push(interpolate(a, b, fraction));
    }
    result
}

fn interpolate(a: [f32; 2], b: [f32; 2], fraction: f64) -> [f32; 2] {
    [
        (f64::from(a[0]) * (1.0 - fraction) + f64::from(b[0]) * fraction) as f32,
        (f64::from(a[1]) * (1.0 - fraction) + f64::from(b[1]) * fraction) as f32,
    ]
}

#[cfg(test)]
mod tests;
