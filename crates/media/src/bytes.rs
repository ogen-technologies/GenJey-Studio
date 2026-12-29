//! Small binary source reads on the I/O worker, before format-specific parsing.
use super::{O_NOFOLLOW, O_NONBLOCK, error};
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
/// Reject links/FIFOs/devices without waiting for a peer. The open descriptor's
/// metadata is authoritative; a growing file is also bounded during reading.
/// Caller supplies its format limit, at most 8 MiB. No source is ever written.
pub fn read_small_source(
    path: &Path,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if limit == 0 || limit > 8 * 1024 * 1024 {
        return Err("Limite de lecture binaire invalide".into());
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Lecture annulée".into());
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
        .map_err(|e| error("Ouverture source binaire", e))?;
    let meta = file
        .metadata()
        .map_err(|e| error("Métadonnées source binaire", e))?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("Source non régulière ou dépassant la limite binaire".into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(meta.len() as usize)
        .map_err(|e| error("Mémoire source binaire", e))?;
    let mut block = [0u8; 16384];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Lecture annulée".into());
        }
        let n = file
            .read(&mut block)
            .map_err(|e| error("Lecture source binaire", e))?;
        if n == 0 {
            return Ok(bytes);
        }
        if n > limit - bytes.len() {
            return Err("Source ayant dépassé la limite pendant la lecture".into());
        }
        bytes
            .try_reserve_exact(n)
            .map_err(|e| error("Mémoire source binaire", e))?;
        bytes.extend_from_slice(&block[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::symlink,
        sync::atomic::AtomicU64,
        time::{Duration, Instant},
    };
    static ID: AtomicU64 = AtomicU64::new(0);
    #[test]
    fn binary_limits_links_fifo_and_cancellation_preserve_source() {
        let dir = std::env::temp_dir().join(format!(
            "studio-small-source-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("source.mid");
        std::fs::write(&path, b"MThd").unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(read_small_source(&path, 4, &cancel).unwrap(), b"MThd");
        assert!(read_small_source(&path, 3, &cancel).is_err());
        let link = dir.join("link.mid");
        symlink(&path, &link).unwrap();
        assert!(read_small_source(&link, 4, &cancel).is_err());
        let fifo = dir.join("fifo.mid");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let start = Instant::now();
        assert!(read_small_source(&fifo, 4, &cancel).is_err());
        assert!(start.elapsed() < Duration::from_millis(100));
        cancel.store(true, Ordering::Release);
        assert!(read_small_source(&path, 4, &cancel).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"MThd");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
