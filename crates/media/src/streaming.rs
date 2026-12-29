//! Incremental WAV encoding on an I/O worker; never called from audio callback.
use crate::{O_NOFOLLOW, checked_parent, error};
use hound::{SampleFormat, WavSpec, WavWriter};
use std::{
    fs::{self, File, OpenOptions},
    io::BufWriter,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
};

/// One-hour project plus at most sixty seconds of release, with two rounded frames.
/// Offline output is streamed; this limit does not enlarge the decode RAM budget.
pub const MAX_STREAM_SECONDS: u64 = 3660;

/// Stereo RIFF/WAVE encodings; RF64 and integer PCM32 are not exported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WavEncoding {
    #[default]
    Pcm16,
    Pcm24,
    Float32,
}
impl WavEncoding {
    pub const fn bits_per_sample(self) -> u16 {
        match self {
            Self::Pcm16 => 16,
            Self::Pcm24 => 24,
            Self::Float32 => 32,
        }
    }

    /// Exact size for the pinned stereo WAV encoder, before writing samples.
    fn file_size(self, frames: u64) -> Result<u64, String> {
        if frames > self.max_frames() {
            return Err("Rendu trop long pour le format WAV".into());
        }
        let header = if self == Self::Pcm16 { 44 } else { 68 };
        Ok(header + frames * u64::from(self.bits_per_sample()) / 4)
    }

    /// Maximum stereo frames fitting the pinned encoder's 32-bit RIFF size.
    /// Hound 3.5.1 emits a 44-byte PCM16 or 68-byte extensible 24/32-bit header.
    /// The RIFF size excludes its first 8 bytes. Check before allocating output.
    pub const fn max_frames(self) -> u64 {
        let overhead = match self {
            Self::Pcm16 => 36,
            Self::Pcm24 | Self::Float32 => 60,
        };
        (u32::MAX as u64 - overhead) / (2 * (self.bits_per_sample() as u64 / 8))
    }
}

/// TPDF adds the difference of two independent U[0,1) values before rounding:
/// peak amplitude below 1 LSB, variance 1/6 LSB², no noise shaping. Seeded SplitMix64
/// makes the interleaved L/R sequence reproducible and independent of block size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dither {
    #[default]
    None,
    Tpdf {
        seed: u64,
    },
}

struct DitherState(Option<u64>);
impl DitherState {
    fn new(dither: Dither) -> Self {
        Self(match dither {
            Dither::None => None,
            Dither::Tpdf { seed } => Some(seed),
        })
    }
    fn uniform(state: &mut u64) -> f64 {
        *state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut bits = *state;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
        bits ^= bits >> 31;
        (bits >> 11) as f64 * (1.0 / 9007199254740992.0)
    }
    fn noise(&mut self) -> f64 {
        self.0
            .as_mut()
            .map_or(0.0, |state| Self::uniform(state) - Self::uniform(state))
    }
}

/// Pins the exact inode across finalization, publication and cancellation.
/// A renamed temporary cannot give its replacement the same inode while held.
#[derive(Clone)]
pub struct WavOutput {
    file: Arc<File>,
}

impl WavOutput {
    fn owns(&self, path: &Path) -> bool {
        let (Ok(actual), Ok(expected)) = (fs::symlink_metadata(path), self.file.metadata()) else {
            return false;
        };
        actual.is_file() && (actual.dev(), actual.ino()) == (expected.dev(), expected.ino())
    }

    /// Never follow a substituted symlink or remove an observed replacement.
    pub fn clean_temporary(&self, path: &Path) -> Result<(), String> {
        if self.owns(path) {
            fs::remove_file(path).map_err(|e| error("Nettoyage du WAV temporaire", e))?;
        }
        Ok(())
    }

    /// Refuse a displaced temporary and preserve any existing destination.
    pub fn publish(&self, temporary: &Path, destination: &Path) -> Result<(), String> {
        let replaced = "WAV temporaire déplacé ou remplacé. Export interrompu.";
        if !self.owns(temporary) {
            return Err(replaced.into());
        }
        #[cfg(target_os = "linux")]
        {
            use std::{
                ffi::CString,
                os::{fd::AsRawFd, unix::ffi::OsStrExt},
            };
            let descriptor = format!("/proc/self/fd/{}", self.file.as_raw_fd());
            if Path::new(&descriptor).exists() {
                let from = CString::new(descriptor).map_err(|e| e.to_string())?;
                let to =
                    CString::new(destination.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
                // SAFETY: both strings and the descriptor remain live. linkat
                // follows only the source descriptor, and cannot overwrite to.
                if unsafe {
                    libc::linkat(
                        libc::AT_FDCWD,
                        from.as_ptr(),
                        libc::AT_FDCWD,
                        to.as_ptr(),
                        libc::AT_SYMLINK_FOLLOW,
                    )
                } != 0
                {
                    return Err(error("Publication WAV", std::io::Error::last_os_error()));
                }
                return Ok(());
            }
        }
        // On systems without procfs, recheck the name immediately before linking.
        if !self.owns(temporary) {
            return Err(replaced.into());
        }
        fs::hard_link(temporary, destination).map_err(|e| error("Publication WAV", e))?;
        if !self.owns(destination) {
            return Err("Destination WAV remplacée pendant la publication.".into());
        }
        Ok(())
    }
}

/// Owns a newly created file. Caller owns temporary publication/cleanup.
pub struct WavStreamWriter {
    writer: WavWriter<BufWriter<File>>,
    output: WavOutput,
    frames: u64,
    sample_rate: u32,
    encoding: WavEncoding,
    dither: DitherState,
}
impl WavStreamWriter {
    /// Retain the output inode when finish() consumes this stream.
    pub fn output(&self) -> WavOutput {
        self.output.clone()
    }
    pub fn check_storage(&self, frames: u64) -> Result<(), String> {
        crate::check_storage(&self.output.file, self.encoding.file_size(frames)?)
    }

    /// Legacy PCM16 saturation/rounding without dither, byte-for-byte unchanged.
    pub fn create_new(path: &Path, sample_rate: u32) -> Result<Self, String> {
        Self::create_new_with_options(path, sample_rate, WavEncoding::Pcm16, Dither::None)
    }
    pub fn create_new_with_options(
        path: &Path,
        sample_rate: u32,
        encoding: WavEncoding,
        dither: Dither,
    ) -> Result<Self, String> {
        if !(8000..=192000).contains(&sample_rate) {
            return Err("Fréquence WAV invalide".into());
        }
        if encoding == WavEncoding::Float32 && dither != Dither::None {
            return Err("Le dither est réservé aux exports PCM entiers".into());
        }
        checked_parent(path)?;
        let file = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .custom_flags(O_NOFOLLOW)
            .open(path)
            .map_err(|e| error("Création WAV streaming", e))?;
        let output = WavOutput {
            file: Arc::new(file),
        };
        let result = (|| {
            let file = output
                .file
                .try_clone()
                .map_err(|e| error("Handle WAV", e))?;
            let writer = WavWriter::new(
                BufWriter::with_capacity(64 * 1024, file),
                WavSpec {
                    channels: 2,
                    sample_rate,
                    bits_per_sample: encoding.bits_per_sample(),
                    sample_format: if encoding == WavEncoding::Float32 {
                        SampleFormat::Float
                    } else {
                        SampleFormat::Int
                    },
                },
            )
            .map_err(|e| error("Header WAV", e))?;
            Ok(Self {
                writer,
                output: output.clone(),
                frames: 0,
                sample_rate,
                encoding,
                dither: DitherState::new(dither),
            })
        })();
        if result.is_err() {
            let _ = output.clean_temporary(path);
        }
        result
    }
    /// Advance the deterministic noise stream without writing audio. Used by an
    /// offline output window to retain the same dither as the complete export.
    /// Each stereo frame consumes four SplitMix64 draws. This is O(1), changes
    /// neither WAV length nor the frame limit, and is a control/I/O-thread API.
    pub fn skip_dither_frames(&mut self, frames: u64) {
        if let Some(state) = &mut self.dither.0 {
            *state =
                state.wrapping_add(0x9e3779b97f4a7c15_u64.wrapping_mul(frames.wrapping_mul(4)));
        }
    }
    pub fn write_stereo(&mut self, left: &[f32], right: &[f32]) -> Result<(), String> {
        if left.len() != right.len() || left.iter().chain(right).any(|x| !x.is_finite()) {
            return Err("Bloc WAV stéréo invalide".into());
        }
        let next = self
            .frames
            .checked_add(left.len() as u64)
            .ok_or("Longueur WAV dépassée")?;
        if next > u64::from(self.sample_rate) * MAX_STREAM_SECONDS + 2 {
            return Err(
                "WAV streaming dépassant une heure plus soixante secondes de release".into(),
            );
        }
        if next > self.encoding.max_frames() {
            return Err(
                "Export trop volumineux pour RIFF/WAV32 ; réduire la durée ou la fréquence".into(),
            );
        }
        for (&l, &r) in left.iter().zip(right) {
            for sample in [l, r] {
                let result = match self.encoding {
                    WavEncoding::Pcm16 => {
                        let pcm = (f64::from(sample.clamp(-1.0, 1.0)) * 32768.0
                            + self.dither.noise())
                        .round()
                        .clamp(-32768.0, 32767.0) as i16;
                        self.writer.write_sample(pcm)
                    }
                    WavEncoding::Pcm24 => {
                        let pcm = (f64::from(sample.clamp(-1.0, 1.0)) * 8388608.0
                            + self.dither.noise())
                        .round()
                        .clamp(-8388608.0, 8388607.0) as i32;
                        self.writer.write_sample(pcm)
                    }
                    WavEncoding::Float32 => self.writer.write_sample(sample),
                };
                result.map_err(|e| error("Écriture WAV streaming", e))?;
            }
        }
        self.frames = next;
        Ok(())
    }
    pub fn finish(self) -> Result<u64, String> {
        self.writer
            .finalize()
            .map_err(|e| error("Finalisation WAV streaming", e))?;
        self.output
            .file
            .sync_all()
            .map_err(|e| error("Synchronisation WAV streaming", e))?;
        Ok(self.frames)
    }
}

#[test]
fn export_capacity_uses_the_actual_stereo_header_and_depth() {
    assert_eq!(WavEncoding::Pcm16.file_size(48000).unwrap(), 192044);
    assert_eq!(WavEncoding::Pcm24.file_size(48000).unwrap(), 288068);
    assert_eq!(WavEncoding::Float32.file_size(48000).unwrap(), 384068);
    assert!(WavEncoding::Float32.file_size(u64::MAX).is_err());
}
