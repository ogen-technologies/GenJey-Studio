//! Canonical durable project. Qt, storage and audio handles never enter here.
/// Logical source duration budget, separate from the resident working set.
/// At most one hour per track at the maximum supported stereo-f32 rate.
pub const MAX_PROJECT_DECODED_BYTES: u64 = studio_realtime_contracts::MAX_TRACKS as u64
    * studio_realtime_contracts::MAX_PROJECT_SECONDS
    * 192_000
    * 8;
mod imports;
mod model;
mod notes;
mod routing;
mod samples;
pub use imports::*;
pub use model::*;
pub use notes::*;
pub use routing::*;
pub use samples::*;

#[cfg(test)]
mod punch_tests;
