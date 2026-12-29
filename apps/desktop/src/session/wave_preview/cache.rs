//! One descriptor per immutable source. The pool mutex protects only the LRU.
//! On first use the descriptor mutex also serializes SHA verification of this
//! source. Once open, it is borrowed for at most one page per read.
use super::*;
use std::{
    collections::VecDeque,
    path::Path,
    sync::{MutexGuard, TryLockError},
    time::Duration,
};

const MAX_SOURCES: usize = 4;
type Handle = Arc<Mutex<Option<VerifiedWav>>>;

struct Entry {
    hash: [u8; 64],
    expected: WavExpectation,
    handle: Handle,
}

#[derive(Default)]
pub(super) struct Cache {
    sources: Mutex<VecDeque<Entry>>,
    pub(super) tiles: tiles::Tiles,
    #[cfg(test)]
    pub(super) opens: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pub(super) reads: std::sync::atomic::AtomicUsize,
}

pub(super) struct Reader<'a> {
    pub(super) hash: [u8; 64],
    pub(super) frames: usize,
    pub(super) cancel: &'a AtomicBool,
    handle: Handle,
    #[cfg(test)]
    reads: &'a std::sync::atomic::AtomicUsize,
}

impl Cache {
    fn checkout(&self, hash: [u8; 64], expected: WavExpectation) -> Result<Handle, String> {
        let mut pool = self.sources.lock().unwrap();
        let entry = if let Some(i) = pool
            .iter()
            .position(|e| e.hash == hash && e.expected == expected)
        {
            pool.remove(i).unwrap()
        } else {
            if pool.len() == MAX_SOURCES {
                // With one loan per worker there is always at least one idle
                // entry on a miss. Never open a fifth descriptor, even briefly.
                let i = pool
                    .iter()
                    .position(|e| Arc::strong_count(&e.handle) == 1)
                    .ok_or("Tous les lecteurs d’aperçu sont occupés")?;
                pool.remove(i);
            }
            Entry {
                hash,
                expected,
                handle: Arc::new(Mutex::new(None)),
            }
        };
        let handle = Arc::clone(&entry.handle);
        pool.push_back(entry);
        Ok(handle)
    }

    pub(super) fn read<T>(
        &self,
        dir: &Path,
        asset: &MediaAsset,
        cancel: &AtomicBool,
        work: impl FnOnce(&Reader<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let path = studio_graph_compiler::checked_media_path(dir, asset)?;
        let expected = WavExpectation {
            sample_rate: asset.sample_rate(),
            channels: asset.channels(),
            frames: asset.frames().0,
        };
        let hash = asset
            .hash()
            .as_bytes()
            .try_into()
            .map_err(|_| "Empreinte invalide")?;
        let reader = Reader {
            hash,
            frames: expected.frames as usize,
            cancel,
            handle: self.checkout(hash, expected)?,
            #[cfg(test)]
            reads: &self.reads,
        };
        {
            let mut slot = reader.acquire()?;
            if !slot
                .as_ref()
                .is_some_and(|wav| wav.verify_path(&path).is_ok())
            {
                *slot = None;
                #[cfg(test)]
                self.opens.fetch_add(1, Ordering::Relaxed);
                let wav = VerifiedWav::open(&path, expected, asset.hash(), cancel)?;
                wav.verify_path(&path)?;
                *slot = Some(wav);
            }
        }

        let result = work(&reader)?;
        // A tile hit did not touch the WAV, so recheck both the checked path
        // and the verified inode before permitting the reply in all cases.
        let path = studio_graph_compiler::checked_media_path(dir, asset)?;
        reader
            .acquire()?
            .as_ref()
            .ok_or("Source audio indisponible")?
            .verify_path(&path)?;
        Ok(result)
    }
}

impl Reader<'_> {
    fn acquire(&self) -> Result<MutexGuard<'_, Option<VerifiedWav>>, String> {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err("Aperçu audio annulé".into());
            }
            match self.handle.try_lock() {
                Ok(slot) => return Ok(slot),
                // Another surface may be hashing a long WAV. Remain cancellable
                // without holding up the next request for a different source.
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
                Err(TryLockError::Poisoned(_)) => return Err("Lecteur d’aperçu interrompu".into()),
            }
        }
    }

    pub(super) fn read_block(&self, start: usize, page: &mut [[f32; 2]]) -> Result<(), String> {
        let mut slot = self.acquire()?;
        let wav = slot.as_mut().ok_or("Source audio indisponible")?;
        #[cfg(test)]
        self.reads.fetch_add(1, Ordering::Relaxed);
        wav.read_block(wav.source_rate(), start, false, page, self.cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_descriptors_are_shared_and_eviction_skips_active_loans() {
        let cache = Cache::default();
        let metadata = WavExpectation {
            frames: 44100,
            sample_rate: 44100,
            channels: 2,
        };
        let open = |n| cache.checkout([n; 64], metadata).unwrap();
        let active = open(0);
        let stale = Arc::downgrade(&open(1));
        let touched = Arc::downgrade(&open(2));
        drop(open(3));
        assert!(Arc::ptr_eq(&open(2), &touched.upgrade().unwrap()));
        drop(open(4));
        assert!(stale.upgrade().is_none());
        assert!(Arc::ptr_eq(&open(0), &active));
        assert!(touched.upgrade().is_some());
        assert_eq!(cache.sources.lock().unwrap().len(), MAX_SOURCES);
    }
}
