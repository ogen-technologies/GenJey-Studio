//! Canonical document projections, prepared only on the GUI/control thread.
//! No Qt, audio processing, storage or durable duplicate model belongs here.
use std::collections::HashMap;
use studio_domain::{ClipId, ProjectSnapshot};
pub mod projection;
mod routing;
pub use routing::sound_path;
pub type SourcePeaks = HashMap<String, Vec<(f32, f32)>>;
pub struct PresentationContext<'a> {
    pub generation: u64,
    pub project_dir: &'a str,
    pub can_undo: bool,
    pub can_redo: bool,
    pub commands: &'a serde_json::Value,
    pub media_generation: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProjectionStats {
    pub project_builds: u64,
    pub selected_builds: u64,
}
/// Returned strings borrow the presenter's cache; callers publish owned copies
/// only when a projection changes. All allocations and invalidation are nonRT.
pub trait Presenter {
    fn project(
        &mut self,
        snapshot: &ProjectSnapshot,
        peaks: &SourcePeaks,
        context: &PresentationContext<'_>,
    ) -> &str;
    fn selected(
        &mut self,
        snapshot: &ProjectSnapshot,
        clip: Option<ClipId>,
        peaks: &SourcePeaks,
        context: &PresentationContext<'_>,
    ) -> &str;
    fn stats(&self) -> ProjectionStats;
}
