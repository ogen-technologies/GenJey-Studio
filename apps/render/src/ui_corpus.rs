use super::*;
#[path = "../../../tests/fixtures/dense.rs"]
mod dense;
pub(super) fn create(dir: &Path) -> Result<(), String> {
    std::fs::create_dir(dir).map_err(|e| format!("Le dossier corpus doit être nouveau : {e}"))?;
    let id = studio_application::create_document("Identité corpus", &LinuxProjectIdentity)
        .map_err(|e| e.to_string())?
        .id();
    let document = dense::dense_document(id).map_err(|e| e.to_string())?;
    let snapshot = studio_domain::ProjectSnapshot {
        document,
        revision: studio_realtime_contracts::ProjectRevision(1),
    };
    let receipt = DirectoryRepository::new()
        .save(dir, &snapshot)
        .map_err(|e| e.to_string())?;
    println!(
        "Corpus canonique durable révision{} :64pistes/2000clips/100000notes, sans validation de performances matérielles",
        receipt.revision.0
    );
    Ok(())
}
