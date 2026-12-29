use std::{fs::File, io::Read};
use studio_application::{ProjectIdentitySource, StorageError};
use studio_domain::ProjectId;

/// OS identity adapter, called on control/startup, never from the audio callback.
pub struct LinuxProjectIdentity;
impl ProjectIdentitySource for LinuxProjectIdentity {
    fn fresh_id(&self) -> Result<ProjectId, StorageError> {
        let mut bytes = [0u8; 8];
        File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .map_err(|e| StorageError(format!("Création de l'identité projet : {e}")))?;
        // Separate fresh project identities from the small monotone entity
        // counters. Domain allocation also explicitly skips its ProjectId.
        Ok(ProjectId::new(u64::from_le_bytes(bytes) | (1u64 << 63)))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_project_identities_are_injected_without_shared_constant() {
        let first = studio_application::create_document("A", &LinuxProjectIdentity).unwrap();
        let second = studio_application::create_document("B", &LinuxProjectIdentity).unwrap();
        assert_ne!(first.id(), second.id());
        assert_ne!(first.id().get(), 1);
        assert!(first.id().get() >= 1u64 << 63);
        first.validate().unwrap();
        second.validate().unwrap();
    }
}
