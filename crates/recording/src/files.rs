//! Linux inode-anchored operations, with no symlink traversal or FIFO waits.
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Component, Path, PathBuf},
};
const O_NOFOLLOW: i32 = 0x20000;
const O_DIRECTORY: i32 = 0x10000;
const O_NONBLOCK: i32 = 0x800;

type CheckRoot = Box<dyn Fn(&File) -> Result<(), String> + Send>;

/// Standalone recorders may create their own parents. A project writer holds
/// the editing lease in its check closure through finalization and draining.
pub struct SpoolDestination {
    path: PathBuf,
    check_root: Option<CheckRoot>,
}

impl From<PathBuf> for SpoolDestination {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            check_root: None,
        }
    }
}

impl SpoolDestination {
    /// The writer calls `check_root` on the already opened project directory
    /// before creating any files, even when recordings/ does not exist.
    pub fn in_project(
        path: PathBuf,
        check_root: impl Fn(&File) -> Result<(), String> + Send + 'static,
    ) -> Self {
        Self {
            path,
            check_root: Some(Box::new(check_root)),
        }
    }

    fn parent_path(&self) -> &Path {
        self.path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }

    fn checked_root(&self) -> Result<Option<Directory>, String> {
        let Some(check) = &self.check_root else {
            return Ok(None);
        };
        let parent = self.parent_path();
        let project = parent
            .parent()
            .filter(|_| parent.file_name() == Some(OsStr::new("recordings")))
            .ok_or("La prise doit se trouver dans le dossier recordings du projet")?;
        let root = Directory::open(project)
            .map_err(|e| format!("Dossier projet indisponible pour la prise. {e}"))?;
        check(&root.file)?;
        Ok(Some(root))
    }

    /// Do not issue a receipt pointing into a new project after a rename
    /// during the take. The original, descriptor-anchored spool survives.
    pub(crate) fn check_receipt<T>(&self, receipt: T) -> Result<T, String> {
        self.checked_root()?;
        Ok(receipt)
    }

    fn parent(&self) -> Result<Directory, String> {
        let Some(root) = self.checked_root()? else {
            return Directory::open_impl(self.parent_path(), true);
        };
        // Descend from the validated descriptor even if the user's project
        // path now names a completely different directory.
        root.open_child(OsStr::new("recordings"), true)
    }
}

pub(crate) struct Directory {
    pub(crate) file: File,
    pub(crate) location: PathBuf,
}
impl Directory {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        Self::open_impl(path, false)
    }
    fn open_impl(path: &Path, create: bool) -> Result<Self, String> {
        let absolute = if path.is_absolute() {
            path.to_owned()
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(path)
        };
        if absolute
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err("Traversée parent de spool refusée".into());
        }
        let mut directory = Self {
            file: OpenOptions::new()
                .read(true)
                .custom_flags(O_DIRECTORY | O_NOFOLLOW)
                .open("/")
                .map_err(|e| e.to_string())?,
            location: PathBuf::from("/"),
        };
        for component in absolute.components() {
            if let Component::Normal(name) = component {
                directory = directory.open_child(name, create)?;
            }
        }
        Ok(directory)
    }
    fn open_child(&self, name: &OsStr, create: bool) -> Result<Self, String> {
        let path = PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd())).join(name);
        let mut options = OpenOptions::new();
        options.read(true).custom_flags(O_DIRECTORY | O_NOFOLLOW);
        let file = match options.open(&path) {
            Ok(file) => file,
            Err(e) if create && e.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(&path) {
                    Ok(()) => self.sync()?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(format!("Création parent de spool : {e}")),
                }
                options
                    .open(&path)
                    .map_err(|e| format!("Parent créé non régulier/lien : {e}"))?
            }
            Err(e) => return Err(format!("Parent de spool absent/non régulier/lien : {e}")),
        };
        Ok(Self {
            file,
            location: self.location.join(name),
        })
    }
    pub(crate) fn create_new(destination: &SpoolDestination) -> Result<Self, String> {
        let name = destination
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && *n != "." && *n != "..")
            .ok_or("Nom de spool invalide")?;
        let parent = destination.parent()?;
        fs::create_dir(parent.child(name))
            .map_err(|e| format!("Le dossier de prise doit être nouveau : {e}"))?;
        parent.sync()?;
        parent.open_child(OsStr::new(name), false)
    }
    pub(crate) fn child(&self, name: &str) -> PathBuf {
        debug_assert!(!name.contains('/') && name != "." && name != "..");
        PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd())).join(name)
    }
    pub(crate) fn create_file(&self, name: &str) -> Result<File, String> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(self.child(name))
            .map_err(|e| format!("Création de {name} : {e}"))
    }
    pub(crate) fn read_file(&self, name: &str, max_bytes: u64) -> Result<File, String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(self.child(name))
            .map_err(|e| format!("Lecture de {name} : {e}"))?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > max_bytes {
            return Err(format!("{name} non régulier ou hors limite"));
        }
        Ok(file)
    }
    pub(crate) fn read_optional_file(
        &self,
        name: &str,
        max_bytes: u64,
    ) -> Result<Option<File>, String> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK)
            .open(self.child(name))
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Lecture de {name} : {e}")),
        };
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > max_bytes {
            return Err(format!("{name} non régulier ou hors limite"));
        }
        Ok(Some(file))
    }
    pub(crate) fn sync(&self) -> Result<(), String> {
        self.file
            .sync_all()
            .map_err(|e| format!("Synchronisation dossier de prise : {e}"))
    }
}
