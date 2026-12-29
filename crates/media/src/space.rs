//! I/O workers only. Inspect the open destination, never the source volume.
//! A preflight is advisory. Concurrent writers, quotas and delayed allocations
//! can still cause write or sync to fail. All publication checks stay in place.
use std::{fs::File, mem::MaybeUninit, os::fd::AsRawFd};

pub fn available_bytes(destination: &File) -> Option<u64> {
    let mut stats = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the live File owns the descriptor for this call. fstatvfs writes
    // a complete statvfs on success. Never read the buffer on an error.
    let stats = unsafe {
        if libc::fstatvfs(destination.as_raw_fd(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        stats.assume_init()
    };
    (stats.f_blocks != 0 && stats.f_frsize != 0)
        .then(|| stats.f_bavail.saturating_mul(stats.f_frsize))
}

fn admit(bytes: u64, available: Option<u64>) -> Result<(), String> {
    if let Some(free) = available
        && bytes > free
    {
        let needed = bytes.div_ceil(1 << 20);
        return Err(format!(
            "Espace disque insuffisant. Il faut environ {needed} Mio et il reste {} Mio sur la destination.",
            free >> 20
        ));
    }
    Ok(())
}

pub fn check_storage(destination: &File, bytes: u64) -> Result<(), String> {
    admit(bytes, available_bytes(destination))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_counts_available_bytes_without_creating_a_large_file() {
        let dir = File::open(std::env::temp_dir()).unwrap();
        assert!(available_bytes(&dir).is_some());
        assert!(check_storage(&dir, u64::MAX).unwrap_err().contains("Mio"));
        assert!(admit(11, Some(10)).is_err());
        assert!(admit(10, Some(10)).is_ok());
        assert!(admit(1, None).is_ok());
    }
}
