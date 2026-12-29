//! Compressed decoding is a bounded, cancellable control/I/O-worker operation.
//! The decoder sees regular descriptors, never a project-provided URL or program.
use std::{
    fs::File,
    io::{Seek, SeekFrom},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::MAX_WAV_BYTES;
mod flac;

pub(super) fn flac_dimensions(
    file: &File,
    bytes: u64,
) -> Result<Option<crate::WavExpectation>, String> {
    Ok(flac::StreamInfo::read(file, bytes)?.dimensions())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressedFormat {
    Mp3,
    Flac,
}
impl CompressedFormat {
    fn demuxer(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
        }
    }
}

/// Variation point for compressed codecs. Called and destroyed on an I/O worker;
/// it never belongs to the GUI or audio callback. The caller owns the source
/// snapshot and exclusive, initially empty destination until completion.
pub trait CompressedAudioDecoder {
    fn decode_mp3(
        &self,
        source: &File,
        destination: &File,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String>;

    /// Native FLAC only. Existing MP3-only adapters reject it by default.
    fn decode_flac(
        &self,
        _source: &File,
        _destination: &File,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        Err("Décodeur FLAC indisponible".into())
    }
}

/// Installed Linux FFmpeg adapter. Only the trusted absolute executable is used.
/// Import publishes nothing until the caller validates the resulting float WAV.
#[derive(Debug)]
pub struct FfmpegDecoder {
    executable: PathBuf,
    timeout: Duration,
    maximum_output_bytes: u64,
}
impl Default for FfmpegDecoder {
    fn default() -> Self {
        Self {
            executable: PathBuf::from("/usr/bin/ffmpeg"),
            timeout: Duration::from_secs(60),
            maximum_output_bytes: MAX_WAV_BYTES,
        }
    }
}

// Linux x86_64/aarch64 ABI. Resource limits are set only between fork and exec,
// in the child; the Studio process and other processes keep their current limits.
#[repr(C)]
struct ResourceLimit {
    current: u64,
    maximum: u64,
}
unsafe extern "C" {
    fn setrlimit(resource: i32, limit: *const ResourceLimit) -> i32;
}
const RLIMIT_FSIZE: i32 = 1;
const RLIMIT_CORE: i32 = 4;

/// Also covers early errors from try_wait: never detach a decoder still writing
/// a temporary file. Destruction and wait happen only on the I/O worker.
struct DecoderChild(Child);
impl Drop for DecoderChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl CompressedAudioDecoder for FfmpegDecoder {
    fn decode_mp3(
        &self,
        source: &File,
        destination: &File,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        self.decode(CompressedFormat::Mp3, source, destination, cancelled)
    }
    fn decode_flac(
        &self,
        source: &File,
        destination: &File,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        self.decode(CompressedFormat::Flac, source, destination, cancelled)
    }
}

impl FfmpegDecoder {
    fn decode(
        &self,
        format: CompressedFormat,
        source: &File,
        destination: &File,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let label = format.demuxer().to_ascii_uppercase();
        if cancelled() {
            return Err(format!("Import {label} annulé"));
        }
        let input = source
            .metadata()
            .map_err(|e| format!("Métadonnées {label} : {e}"))?;
        let output = destination
            .metadata()
            .map_err(|e| format!("Métadonnées WAV temporaire : {e}"))?;
        if !input.is_file() || input.len() == 0 || input.len() > MAX_WAV_BYTES {
            return Err(format!("Source {label} vide, non régulière ou trop grande"));
        }
        if !output.is_file()
            || output.len() != 0
            || (input.dev() == output.dev() && input.ino() == output.ino())
        {
            return Err(
                "Destination du décodeur non régulière, non vide ou identique à la source".into(),
            );
        }
        let stream_info = match format {
            CompressedFormat::Mp3 => None,
            CompressedFormat::Flac => Some(flac::StreamInfo::read(source, input.len())?),
        };
        // A declared duration gives a lower bound before decoding. MP3 and
        // open-ended FLAC are bounded by the remaining capacity as well.
        if let Some(info) = &stream_info {
            crate::check_storage(destination, info.pcm_bytes())?;
        }
        let mut input = source
            .try_clone()
            .map_err(|e| format!("Descripteur {label} : {e}"))?;
        let mut output = destination
            .try_clone()
            .map_err(|e| format!("Descripteur WAV temporaire : {e}"))?;
        input
            .seek(SeekFrom::Start(0))
            .map_err(|e| format!("Position {label} : {e}"))?;
        output
            .seek(SeekFrom::Start(0))
            .map_err(|e| format!("Position WAV temporaire : {e}"))?;
        let mut command = Command::new(&self.executable);
        if format == CompressedFormat::Flac {
            command.args(["-err_detect", "crccheck+explode", "-threads", "1"]);
        }
        command
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-y",
                "-xerror",
                "-protocol_whitelist",
                "fd",
                "-f",
                format.demuxer(),
                "-i",
                "fd:",
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-map_metadata",
                "-1",
                "-c:a",
                "pcm_f32le",
                "-threads",
                "1",
                "-f",
                "wav",
                "fd:",
            ])
            .stdin(Stdio::from(input))
            .stdout(Stdio::from(output))
            .stderr(Stdio::null());
        // The largest accepted MP3 decodes to 48 kHz stereo for an hour.
        // Leave a bounded metadata allowance even for an unknown duration.
        let format_limit = stream_info
            .as_ref()
            .map_or(48_000 * 3600 * 8 + 1024 * 1024, |info| {
                info.maximum_wav_bytes()
            });
        let limit = self.maximum_output_bytes.min(format_limit);
        let free = crate::space::available_bytes(destination);
        let space_limited = free.is_some_and(|bytes| bytes < limit);
        let limit = free.map_or(limit, |bytes| bytes.min(limit));
        // SAFETY: pre_exec runs in the child. The closure only constructs a plain
        // stack value and invokes async-signal-safe setrlimit; it allocates no
        // memory, takes no lock, and changes no parent-process resource limit.
        unsafe {
            command.pre_exec(move || {
                let limit = ResourceLimit {
                    current: limit,
                    maximum: limit,
                };
                let no_core = ResourceLimit {
                    current: 0,
                    maximum: 0,
                };
                if setrlimit(RLIMIT_CORE, &no_core) == 0 && setrlimit(RLIMIT_FSIZE, &limit) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        let started = Instant::now();
        let mut child = DecoderChild(command.spawn().map_err(|e| {
            format!("Import {label} : FFmpeg avec protocole fd requis dans /usr/bin/ffmpeg ; démarrage impossible : {e}")
        })?);
        loop {
            if cancelled() {
                return Err(format!("Import {label} annulé, décodeur arrêté"));
            }
            if started.elapsed() >= self.timeout {
                return Err(format!(
                    "Import {label} interrompu, délai maximal de décodage de 60 s dépassé"
                ));
            }
            if let Some(status) = child
                .0
                .try_wait()
                .map_err(|e| format!("Supervision du décodeur {label} : {e}"))?
            {
                if !status.success() {
                    if space_limited && destination.metadata().is_ok_and(|m| m.len() >= limit) {
                        return Err("Espace disque insuffisant pour le WAV décodé".into());
                    }
                    return Err(format!(
                        "Décodage {label} refusé ou interrompu ({status}) ; fichier invalide, trop grand ou FFmpeg sans protocole fd"
                    ));
                }
                let bytes = destination
                    .metadata()
                    .map_err(|e| format!("Dimensions WAV décodé : {e}"))?
                    .len();
                if bytes == 0 || bytes > limit {
                    return Err("Dimensions WAV décodé hors limites".into());
                }
                if let Some(info) = stream_info {
                    info.check_wav(destination, bytes)?;
                }
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod tests;
