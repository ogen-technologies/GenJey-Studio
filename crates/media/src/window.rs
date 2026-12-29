//! Verified worker-side WAV windows. The descriptor used for verification
//! stays open until the caller finishes preparing its clips or evicts it.
use super::*;
use hound::Sample;
use sha2::{Digest, Sha256};
use std::{
    io::{Seek, SeekFrom},
    ops::Range,
    os::unix::fs::MetadataExt,
    sync::atomic::AtomicBool,
};

const BLOCK: usize = 65_536;

pub(super) fn checkpoint(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Préparation audio annulée".into());
    }
    Ok(())
}

// Hound may skip a large metadata chunk before reaching the samples.
struct Header<'a> {
    file: &'a File,
    cancel: &'a AtomicBool,
}
impl Read for Header<'_> {
    fn read(&mut self, data: &mut [u8]) -> std::io::Result<usize> {
        checkpoint(self.cancel).map_err(std::io::Error::other)?;
        self.file.read(data)
    }
}

// The data segment has its own block boundaries. Every f32, including samples
// outside the requested slice, is validated during the single whole-file pass.
pub(super) fn hash_file(
    file: &mut File,
    floats: Range<u64>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let bytes = file
        .metadata()
        .map_err(|e| error("Dimensions WAV", e))?
        .len();
    if bytes > MAX_WAV_BYTES || floats.end > bytes {
        return Err("Dimensions du média modifiées".into());
    }
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; BLOCK];
    let mut pos = 0;
    for (end, check_float) in [(floats.start, false), (floats.end, true), (bytes, false)] {
        while pos < end {
            checkpoint(cancel)?;
            let n = (end - pos).min(BLOCK as u64) as usize;
            file.read_exact(&mut buffer[..n])
                .map_err(|e| error("Lecture SHA-256", e))?;
            if check_float
                && buffer[..n]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|s| !f32::from_le_bytes(*s).is_finite())
            {
                return Err("WAV float contenant une valeur non finie".into());
            }
            digest.update(&buffer[..n]);
            pos += n as u64;
        }
    }
    if file
        .read(&mut buffer[..1])
        .map_err(|e| error("Lecture SHA-256", e))?
        != 0
    {
        return Err("Média agrandi pendant sa lecture".into());
    }
    Ok(format!("{:x}", digest.finalize()))
}

// A descriptor cannot switch to another inode. Check for writes to that inode
// across verification and each read, including writes that preserve file size.
#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    identity: (u64, u64),
    bytes: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
impl Stamp {
    fn read(file: &File) -> Result<Self, String> {
        let m = file
            .metadata()
            .map_err(|e| error("Métadonnées du média", e))?;
        Ok(Self::from_metadata(&m))
    }

    fn from_metadata(m: &fs::Metadata) -> Self {
        Self {
            identity: (m.dev(), m.ino()),
            bytes: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}

/// A verified immutable WAV. Owns no decoded audio and performs no background
/// work. This descriptor belongs solely to a non-realtime preparation job.
#[derive(Debug)]
pub struct VerifiedWav {
    file: File,
    stamp: Stamp,
    spec: WavSpec,
    frames: u64,
    data_start: u64,
    sample_bytes: u16,
}

impl VerifiedWav {
    /// Scratch for a descriptor used sequentially. Hash and sample buffers
    /// never coexist; the returned clip frames have a separate admission.
    pub const SCRATCH_BYTES: usize = BLOCK;

    pub fn open(
        path: &Path,
        expected: WavExpectation,
        hash: &str,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        checkpoint(cancel)?;
        let mut file = open_regular(path)?;
        let stamp = Stamp::read(&file)?;
        // Read the header directly from File so the cursor identifies the
        // physical start. A sample may use four bytes even for 24-bit PCM.
        let mut reader = checked_reader(
            Header {
                file: &file,
                cancel,
            },
            stamp.bytes,
            Some(expected),
        )?;
        let spec = reader.spec();
        let data_start = (&file)
            .stream_position()
            .map_err(|e| error("Position WAV", e))?;
        match spec.sample_format {
            SampleFormat::Int => reader.samples::<i32>().next().map(|s| s.map(|_| ())),
            SampleFormat::Float => reader.samples::<f32>().next().map(|s| s.map(|_| ())),
        }
        .ok_or("WAV vide")?
        .map_err(|e| error("Format échantillon WAV", e))?;
        let width = file
            .stream_position()
            .map_err(|e| error("Position WAV", e))?
            - data_start;
        let data_end = data_start + width * expected.frames * u64::from(spec.channels);
        if !(1..=4).contains(&width) || data_end > stamp.bytes {
            return Err("Données WAV tronquées".into());
        }
        let floats = match spec.sample_format {
            SampleFormat::Float => data_start..data_end,
            SampleFormat::Int => 0..0,
        };
        file.rewind()
            .map_err(|e| error("Retour au début du média", e))?;
        if hash_file(&mut file, floats, cancel)? != hash {
            return Err("Empreinte média sélectionnée modifiée".into());
        }
        let wav = Self {
            file,
            stamp,
            spec,
            frames: expected.frames,
            data_start,
            sample_bytes: width as u16,
        };
        wav.ensure_immutable()?;
        Ok(wav)
    }

    pub(super) fn ensure_immutable(&self) -> Result<(), String> {
        if self.stamp != Stamp::read(&self.file)? {
            return Err("Média modifié pendant la préparation".into());
        }
        Ok(())
    }

    /// A preview can outlive a rename or removal. Even a cache hit must still
    /// refer to the regular file whose bytes were verified on this descriptor.
    /// As at open, the caller checks the parent directories separately.
    pub fn verify_path(&self, path: &Path) -> Result<(), String> {
        self.ensure_immutable()?;
        let current = fs::symlink_metadata(path).map_err(|e| error("Chemin du média", e))?;
        if !current.is_file() || Stamp::from_metadata(&current) != self.stamp {
            return Err("Fichier du média remplacé".into());
        }
        Ok(())
    }

    pub fn source_frames(&self) -> u64 {
        self.frames
    }

    pub fn source_rate(&self) -> u32 {
        self.spec.sample_rate
    }

    /// Round the complete source endpoint once, including any time scaling.
    /// The worker and compiler must agree even at a non-integral rate ratio.
    pub fn resampled_frames(&self, rate: u32, stretch_ppm: u32) -> u64 {
        let n = u128::from(self.frames) * u128::from(rate) * u128::from(stretch_ppm);
        let d = u128::from(self.source_rate()) * 1_000_000;
        ((n + d / 2) / d) as u64
    }

    pub(super) fn validate_window(&self, rate: u32, window: &Range<usize>) -> Result<(), String> {
        if !(8_000..=192_000).contains(&rate)
            || window.is_empty()
            || window.end as u64 > self.resampled_frames(rate, 1_000_000).max(1)
        {
            return Err("Fenêtre de rééchantillonnage WAV hors limites ou vide".into());
        }
        Ok(())
    }

    /// Fill a worker-owned page of 1..=MEDIA_BLOCK_FRAMES stereo frames.
    /// `start` is the lower bound on the absolute resampled output grid in
    /// both directions. Reverse visits [start, start + out.len()) backwards.
    /// The caller must discard the whole page on error.
    pub fn read_block(
        &mut self,
        rate: u32,
        start: usize,
        reverse: bool,
        out: &mut [[f32; 2]],
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        if out.len() > MEDIA_BLOCK_FRAMES {
            return Err("Bloc WAV au-delà de 4 096 trames".into());
        }
        let end = start
            .checked_add(out.len())
            .ok_or("Position WAV hors limites")?;
        self.validate_window(rate, &(start..end))?;
        self.read_range(rate, start..end, cancel, |index, frame| {
            out[index] = frame;
        })?;
        if reverse {
            out.reverse();
        }
        Ok(())
    }

    /// Return [start, end) in absolute *output* frames. Interpolation retains
    /// the full source's phase and can read neighbours across either cut.
    pub fn resample_window(
        &mut self,
        rate: u32,
        window: Range<usize>,
        cancel: &AtomicBool,
    ) -> Result<Vec<[f32; 2]>, String> {
        checkpoint(cancel)?;
        self.validate_window(rate, &window)?;
        if window.len() as u64 > MAX_FRAMES {
            return Err(
                "Fenêtre résidente au-delà de 512 Mio, utiliser la lecture par blocs".into(),
            );
        }
        self.ensure_immutable()?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(window.len())
            .map_err(|e| error("Mémoire WAV", e))?;
        self.read_range(rate, window, cancel, |_, frame| output.push(frame))?;
        Ok(output)
    }

    // Both entry points validate bounds before seeking or reserving output.
    fn read_range(
        &mut self,
        rate: u32,
        window: Range<usize>,
        cancel: &AtomicBool,
        mut put: impl FnMut(usize, [f32; 2]),
    ) -> Result<(), String> {
        checkpoint(cancel)?;
        self.ensure_immutable()?;
        let src = u64::from(self.spec.sample_rate);
        let dst = u64::from(rate);
        let first = (window.start as u64 * src / dst).min(self.frames - 1);
        let pos =
            self.data_start + first * u64::from(self.sample_bytes) * u64::from(self.spec.channels);
        self.file
            .seek(SeekFrom::Start(pos))
            .map_err(|e| error("Accès à la plage WAV", e))?;
        let end = (((window.end as u64 - 1) * src / dst) + 2).min(self.frames);
        let sample_bytes =
            (end - first) * u64::from(self.sample_bytes) * u64::from(self.spec.channels);
        let mut reader = BufReader::with_capacity(
            BLOCK.min(sample_bytes as usize),
            (&self.file).take(sample_bytes),
        );
        let format = self.spec.sample_format;
        let bits = self.spec.bits_per_sample;
        let width = self.sample_bytes;
        let divisor = (1_u64 << (bits - 1)) as f64;
        let mut sample = || {
            match format {
                SampleFormat::Int => i32::read(&mut reader, format, width, bits)
                    .map(|s| (f64::from(s) / divisor) as f32),
                SampleFormat::Float => f32::read(&mut reader, format, width, bits),
            }
            .map_err(|e| error("Échantillon WAV", e))
        };
        let mut read_frame = || {
            let l = sample()?;
            let r = if self.spec.channels == 2 {
                sample()?
            } else {
                l
            };
            Ok::<_, String>([l, r])
        };

        let mut index = first;
        let mut a = read_frame()?;
        let mut b = if index + 1 < self.frames {
            read_frame()?
        } else {
            a
        };
        for (local, i) in window.enumerate() {
            if i.is_multiple_of(MEDIA_BLOCK_FRAMES) {
                checkpoint(cancel)?;
            }
            let numerator = i as u64 * src;
            let target = (numerator / dst).min(self.frames - 1);
            while index < target {
                index += 1;
                a = b;
                b = if index + 1 < self.frames {
                    read_frame()?
                } else {
                    a
                };
            }
            let fraction = (numerator % dst) as f64 / dst as f64;
            put(local, interpolate(a, b, fraction));
        }
        checkpoint(cancel)?;
        self.ensure_immutable()
    }
}
