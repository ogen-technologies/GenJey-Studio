//! Bounded SMF note and controller adapter. No filesystem, Qt, native MIDI or realtime calls.
//! The wrapper validates framing/quotas before collecting any note payload.
mod export;
mod import;
mod model;
mod validation;
pub use export::{encode_pattern, encode_patterns};
pub use import::parse_smf;
pub use model::{
    EncodedMidi, ExportPrecision, ExportReport, ExportSpec, ImportPolicy, ImportReport, ParsedMidi,
};
pub use studio_domain::{ControllerInput, NoteInput, NotePatternInput};
pub use studio_realtime_contracts::BeatTime;
pub const MAX_SMF_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_PPQ: u16 = 9600;
