//! Worker-side readers. Ordinary sources never create temporary media.
//! Nonlinear transformations keep one continuous DSP history, including
//! portions hidden by trims. Only a fully rendered file can be shared.
use super::{Window, cancelled};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError, Weak};
use studio_audio_engine::{MAX_PAGES, PAGE_FRAMES, PageReader};
use studio_media::VerifiedWav;

const CACHE_BYTES: usize = 640 * 1024 * 1024;
static RESERVED: AtomicUsize = AtomicUsize::new(0);
static RECENT: Mutex<BTreeMap<Window, Weak<Temporary>>> = Mutex::new(BTreeMap::new());

/// Charge the pool once per plan, one 16-bit index per logical page and
/// a conservative envelope for both queues, slot metadata and one read buffer.
#[derive(Default)]
pub(super) struct Budget {
    pages: usize,
    transformed: usize,
}
impl Budget {
    pub(super) fn charge(&mut self, frames: usize, transform: bool) -> Result<usize, String> {
        let pages = frames.div_ceil(PAGE_FRAMES);
        let total = self
            .pages
            .checked_add(pages)
            .filter(|&n| n <= 2_097_152)
            .ok_or("Index de lecture hors limites")?;
        if transform {
            self.transformed = self
                .transformed
                .checked_add(size(frames)?)
                .filter(|&n| n <= CACHE_BYTES)
                .ok_or("Transformations au-delà du cache temporaire de 640 Mio")?;
        }
        let fixed = if self.pages == 0 {
            512 * 1024 + VerifiedWav::SCRATCH_BYTES
        } else {
            0
        };
        let added = total.min(MAX_PAGES) - self.pages.min(MAX_PAGES);
        self.pages = total;
        Ok(fixed + added * PAGE_FRAMES * 8 + 2 * pages + 1024)
    }
}

fn size(frames: usize) -> Result<usize, String> {
    frames
        .checked_mul(8)
        .filter(|&n| n <= CACHE_BYTES)
        .ok_or_else(|| "Transformation au-delà du cache temporaire de 640 Mio".into())
}

struct Reservation(usize);
impl Reservation {
    fn new(bytes: usize) -> Result<Self, String> {
        let acquired = RESERVED.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            n.checked_add(bytes).filter(|&sum| sum <= CACHE_BYTES)
        });
        if let Err(used) = acquired {
            return Err(format!(
                "Cache de transformation plein. {} Mio utilisés sur 640 Mio, {} Mio supplémentaires requis.",
                used.div_ceil(1 << 20),
                bytes.div_ceil(1 << 20)
            ));
        }
        Ok(Self(bytes))
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        RESERVED.fetch_sub(self.0, Ordering::AcqRel);
    }
}

// O_TMPFILE has no pathname or public lifetime. Closing the final descriptor
// releases the file even on abnormal termination. Readers use pread, so two
// independent plans cannot move each other's file position.
struct Temporary {
    file: File,
    _reservation: Reservation,
}
impl Temporary {
    fn prepare(
        key: &Window,
        reader: &mut VerifiedWav,
        cancel: &AtomicBool,
    ) -> Result<Arc<Self>, String> {
        // Serialize expensive passes, including identical requests from
        // concurrent preview/export workers. Cancellation remains bounded.
        let mut files = loop {
            cancelled(cancel)?;
            match RECENT.try_lock() {
                Ok(cache) => break cache,
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(TryLockError::Poisoned(_)) => {
                    return Err("Cache de transformation indisponible".into());
                }
            }
        };
        files.retain(|_, f| f.strong_count() != 0);
        if let Some(shared) = files.get(key).and_then(Weak::upgrade) {
            return Ok(shared);
        }
        let bytes = size(key.end)?;
        let reservation = Reservation::new(bytes)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
            .open(std::env::temp_dir())
            .map_err(|e| format!("Le volume temporaire ne permet pas le cache audio privé. {e}"))?;
        studio_media::check_storage(&file, bytes as u64)?;
        let mut output = [0u8; PAGE_FRAMES * 8];
        let mut written = 0;
        let nominal = reader
            .resampled_frames(key.rate, studio_domain::NOMINAL_STRETCH_PPM)
            .max(1) as usize;
        studio_media::transform_blocks(
            reader,
            key.rate,
            0..nominal,
            key.end,
            key.pitch,
            cancel,
            |block| {
                cancelled(cancel)?;
                let n = block.len() * 8;
                if n > output.len() || n > bytes - written {
                    return Err("Taille de bloc de cache invalide".into());
                }
                for (dest, value) in output[..n]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(block.iter().flatten())
                {
                    if !value.is_finite() || value.abs() > 16.0 {
                        return Err("Amplitude transformée hors limites".into());
                    }
                    dest.copy_from_slice(&value.to_le_bytes());
                }
                file.write_all(&output[..n])
                    .map_err(|e| format!("Écriture du cache audio impossible. {e}"))?;
                written += n;
                Ok(())
            },
        )?;
        cancelled(cancel)?;
        if written != bytes {
            return Err("Transformation audio incomplète".into());
        }
        let result = Arc::new(Self {
            file,
            _reservation: reservation,
        });
        files.insert(key.clone(), Arc::downgrade(&result));
        Ok(result)
    }
}

enum Stream {
    Original(VerifiedWav),
    Rendered(Arc<Temporary>),
}
pub(super) struct Reader {
    input: Stream,
    rate: u32,
    frames: usize,
}
impl Reader {
    pub(super) fn new(
        mut wav: VerifiedWav,
        key: &Window,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        let input = if key.transformed() {
            Stream::Rendered(Temporary::prepare(key, &mut wav, cancel)?)
        } else {
            Stream::Original(wav)
        };
        Ok(Self {
            input,
            rate: key.rate,
            frames: key.end,
        })
    }
}
impl PageReader for Reader {
    fn frames(&self) -> usize {
        self.frames
    }
    fn read(
        &mut self,
        start: usize,
        out: &mut [[f32; 2]],
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        cancelled(cancel)?;
        if out.is_empty()
            || out.len() > PAGE_FRAMES
            || start.checked_add(out.len()).is_none_or(|n| n > self.frames)
        {
            return Err("Plage de page audio invalide".into());
        }
        match &mut self.input {
            Stream::Original(wav) => wav.read_block(self.rate, start, false, out, cancel),
            Stream::Rendered(data) => {
                let mut raw = [0u8; PAGE_FRAMES * 8];
                let block = &mut raw[..out.len() * 8];
                data.file
                    .read_exact_at(block, (start * 8) as u64)
                    .map_err(|e| format!("Lecture du cache audio impossible. {e}"))?;
                for (value, bytes) in out.iter_mut().flatten().zip(block.as_chunks::<4>().0) {
                    *value = f32::from_le_bytes(*bytes);
                }
                cancelled(cancel)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    use studio_media::WavExpectation;

    #[test]
    fn bounded_page_table_and_scratch_quota() {
        let mut budget = Budget::default();
        let frames = 600 * 48000 * 5 / 4;
        let first = budget.charge(frames, true).unwrap();
        assert!(first > studio_audio_engine::PAGE_POOL_BYTES);
        let second = budget.charge(frames, true).unwrap();
        assert!(second < 32768);
        assert!(budget.charge(frames, true).unwrap_err().contains("640"));
        assert!(size(usize::MAX).is_err());
        assert!(Budget::default().charge(usize::MAX, false).is_err());
    }

    #[test]
    fn continuous_transform_is_shared_anonymous_bounded_and_released() {
        let path =
            std::env::temp_dir().join(format!("studio-private-cache-{}.wav", std::process::id()));
        let signal: Vec<_> = (0..48000)
            .map(|i| {
                let x = (i as f32 * 0.052).sin() * 0.22;
                [x, -x * 0.6]
            })
            .collect();
        studio_media::write_wav(&path, 48000, &signal).unwrap();
        let hash = studio_media::content_hash(&path).unwrap();
        let mut key = Window {
            hash,
            rate: 48000,
            stretch: 1_250_000,
            pitch: 100,
            source_rate: 48000,
            channels: 2,
            frames: 48000,
            start: 0,
            end: 60000,
        };
        let cancel = AtomicBool::new(false);
        let open = |key: &Window| {
            VerifiedWav::open(
                &path,
                WavExpectation {
                    sample_rate: 48000,
                    channels: 2,
                    frames: 48000,
                },
                &key.hash,
                &cancel,
            )
            .unwrap()
        };
        let mut source = open(&key);
        let reference =
            studio_media::transform_window(&mut source, 48000, 0..48000, 60000, 100, &cancel)
                .unwrap();
        let mut a = Reader::new(open(&key), &key, &cancel).unwrap();
        let mut b = Reader::new(open(&key), &key, &cancel).unwrap();
        if let (Stream::Rendered(first), Stream::Rendered(second)) = (&a.input, &b.input) {
            assert!(Arc::ptr_eq(first, second));
            assert_eq!(first.file.metadata().unwrap().nlink(), 0);
            assert_eq!(first.file.metadata().unwrap().len(), 60000 * 8);
        } else {
            panic!("transformed source was not cached")
        }
        let mut block = [[0.; 2]; 127];
        for i in [59999 - 126, 0, 4094, 24080] {
            a.read(i, &mut block, &cancel).unwrap();
            assert_eq!(&block[..], &reference[i..i + 127]);
        }
        assert!(a.read(60000, &mut block, &cancel).is_err());
        assert!(b.read(0, &mut block, &true.into()).is_err());
        drop(a);
        b.read(4200, &mut block, &cancel).unwrap();
        assert_eq!(&block[..], &reference[4200..4327]);
        assert_eq!(RESERVED.load(Ordering::Acquire), 60000 * 8);
        assert!(Reservation::new(CACHE_BYTES).is_err());
        drop(b);
        assert_eq!(RESERVED.load(Ordering::Acquire), 0);
        key.pitch = 1201;
        assert!(Reader::new(open(&key), &key, &cancel).is_err());
        assert_eq!(RESERVED.load(Ordering::Acquire), 0);
        std::fs::remove_file(path).unwrap();
    }
}
