//! Exclusive binary export publication on an I/O/control thread.
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::Write,
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
const O_DIRECTORY: i32 = 0x10000;
const O_NOFOLLOW: i32 = 0x20000;
const AT_FDCWD: i32 = -100;
const AT_SYMLINK_FOLLOW: i32 = 0x400;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
unsafe extern "C" {
    fn linkat(
        olddirfd: i32,
        oldpath: *const std::ffi::c_char,
        newdirfd: i32,
        newpath: *const std::ffi::c_char,
        flags: i32,
    ) -> i32;
}

/// Publish the open inode through /proc/self/fd, not a replaceable temporary
/// pathname. Linux linkat follows this descriptor symlink and refuses an existing
/// destination. The file and directory stay owned until the syscall returns.
fn publish_open(file: &File, directory: &File, name: &std::ffi::OsStr) -> Result<(), String> {
    let source =
        CString::new(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|e| e.to_string())?;
    let destination = CString::new(name.as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: both C strings live for the call, destination is a single filename,
    // descriptors refer to the still-owned regular file and directory. No RT call.
    if unsafe {
        linkat(
            AT_FDCWD,
            source.as_ptr(),
            directory.as_raw_fd(),
            destination.as_ptr(),
            AT_SYMLINK_FOLLOW,
        )
    } != 0
    {
        return Err(format!(
            "Publication export refusée, destination préservée : {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
pub(super) fn write_new_bytes(
    output: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return Err("Export binaire hors limites (1octet à8MiB)".into());
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Export annulé".into());
    }
    let name = output.file_name().ok_or("Nom de fichier export attendu")?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW)
        .open(parent)
        .map_err(|e| format!("Répertoire export : {e}"))?;
    let anchor = std::path::PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let mut owned = None;
    for _ in 0..32 {
        let path = anchor.join(format!(
            ".studio-midi-{}-{}.partial",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(O_NOFOLLOW)
            .open(&path)
        {
            Ok(file) => {
                owned = Some((path, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Création export temporaire : {e}")),
        }
    }
    let (temporary, mut file) =
        owned.ok_or("Trop de collisions de fichiers temporaires ; export différé")?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let identity = (meta.dev(), meta.ino());
    let result = (|| {
        let total = bytes.len() as u64;
        let mut done = 0u64;
        progress(0, total);
        for block in bytes.chunks(16384) {
            if cancel.load(Ordering::Acquire) {
                return Err("Export annulé avant publication".into());
            }
            file.write_all(block)
                .map_err(|e| format!("Écriture export : {e}"))?;
            done += block.len() as u64;
            progress(done, total);
        }
        file.sync_all()
            .map_err(|e| format!("Synchronisation export : {e}"))?;
        if cancel.load(Ordering::Acquire) {
            return Err("Export annulé avant publication".into());
        }
        publish_open(&file, &directory, name)?;
        // Publication commits the export. A later cancellation must not remove it.
        directory.sync_all().map_err(|e| {
            format!("Export publié et préservé, synchronisation du répertoire non confirmée : {e}")
        })?;
        Ok(())
    })();
    // A competing process may replace the visible temporary name. Never delete
    // its replacement; the original open inode is released when this function ends.
    if let Ok(meta) = std::fs::symlink_metadata(&temporary)
        && (meta.dev(), meta.ino()) == identity
    {
        let cleanup = std::fs::remove_file(&temporary);
        if result.is_ok() {
            cleanup.map_err(|e| format!("Export publié, nettoyage temporaire : {e}"))?;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    static ID: AtomicU64 = AtomicU64::new(0);
    #[test]
    fn publication_never_overwrites_and_cancellation_preserves_source_and_its_competing_inode() {
        let dir = std::env::temp_dir().join(format!(
            "studio-binary-export-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let output = dir.join("source.mid");
        std::fs::write(&output, b"original").unwrap();
        let cancel = AtomicBool::new(false);
        assert!(write_new_bytes(&output, b"new", &cancel, |_, _| {}).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"original");
        let fresh = dir.join("cancelled.mid");
        assert!(
            write_new_bytes(&fresh, &vec![1; 32768], &cancel, |done, _| {
                if done > 0 {
                    cancel.store(true, Ordering::Release);
                }
            })
            .is_err()
        );
        assert!(!fresh.exists());
        assert!(
            std::fs::read_dir(&dir).unwrap().all(|p| !p
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("partial"))
        );
        cancel.store(false, Ordering::Release);
        let exported = dir.join("new.mid");
        let mut replaced = None;
        write_new_bytes(&exported, b"encoded", &cancel, |done, _| {
            if done > 0 && replaced.is_none() {
                let path = std::fs::read_dir(&dir)
                    .unwrap()
                    .map(|p| p.unwrap().path())
                    .find(|p| p.extension().is_some_and(|e| e == "partial"))
                    .unwrap();
                std::fs::rename(&path, dir.join("displaced-original")).unwrap();
                std::fs::write(&path, b"other writer").unwrap();
                replaced = Some(path);
            }
        })
        .unwrap();
        assert_eq!(std::fs::read(&exported).unwrap(), b"encoded");
        assert_eq!(std::fs::read(replaced.unwrap()).unwrap(), b"other writer");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
