//! Advisory Linux project ownership. Work on the I/O thread only. Flock is
//! attached to the open file description, so a crash leaves no stale marker.
use super::*;
use std::{fs::TryLockError, os::unix::fs::MetadataExt, sync::Arc};

/// Keep an open directory descriptor for the whole editing session, including
/// the tail of each asynchronous write. Renaming a manifest cannot unlock it.
#[derive(Clone)]
pub struct ProjectLease(pub(super) Arc<Directory>);

impl ProjectLease {
    pub fn acquire(
        path: &Path,
        create: bool,
        current: Option<&Self>,
    ) -> Result<Self, StorageError> {
        let directory = Directory::open(path, create)?;
        // Opening the same project in its own session must retain its lock.
        if let Some(held) = current
            && held.matches(&directory.file)?
        {
            return Ok(held.clone());
        }
        Self::lock_file(&directory.file)?;
        Ok(Self(Arc::new(directory)))
    }

    pub(super) fn lock_file(file: &File) -> Result<(), StorageError> {
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => StorageError(
                "Projet déjà ouvert. Fermez l’autre instance ou choisissez un autre projet.".into(),
            ),
            error => err("Impossible de verrouiller ce dossier projet", error),
        })
    }

    fn matches(&self, directory: &File) -> Result<bool, StorageError> {
        let identity = |file: &File| {
            file.metadata()
                .map(|m| (m.dev(), m.ino()))
                .map_err(|e| err("Identification du dossier projet", e))
        };
        Ok(identity(&self.0.file)? == identity(directory)?)
    }

    /// Do not recreate, or write into a replacement for, a moved directory.
    pub fn verify(&self, path: &Path) -> Result<(), StorageError> {
        self.verify_directory(&Directory::open(path, false)?.file)
    }

    /// Validate the open descriptor that an independent writer will use for
    /// all child operations. Do not resolve the path again after this check.
    pub fn verify_directory(&self, directory: &File) -> Result<(), StorageError> {
        if !self.matches(directory)? {
            return Err(StorageError(
                "Dossier projet remplacé. Rétablissez le dossier d’origine avant toute écriture."
                    .into(),
            ));
        }
        Ok(())
    }

    pub fn has_project(&self) -> Result<bool, StorageError> {
        Ok(self.0.regular_exists("project.json")? || self.0.regular_exists("journal.bin")?)
    }
}
