use crate::NotePatternInput;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPolicy {
    RejectUnsupported,
    NotesOnly,
}
#[derive(Debug)]
pub struct ImportReport {
    pub ppq: u16,
    pub source_tracks: u16,
    pub ignored_events: u64,
    pub tempo_events: u64,
    pub signature_events: u64,
    pub warnings: Vec<String>,
}
#[derive(Debug)]
pub struct ParsedMidi {
    pub patterns: Vec<NotePatternInput>,
    pub report: ImportReport,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportPrecision {
    Exact,
    Round,
}
#[derive(Debug)]
pub struct ExportSpec {
    pub channel: u8,
    pub precision: ExportPrecision,
    pub tempo_milli_bpm: u32,
    pub signature: (u8, u8),
}
#[derive(Debug)]
pub struct ExportReport {
    pub note_count: usize,
    pub controller_count: usize,
    pub rounded_positions: usize,
    pub max_error_ticks: u64,
    pub tempo_microseconds: u32,
}
#[derive(Debug)]
pub struct EncodedMidi {
    pub bytes: Vec<u8>,
    pub report: ExportReport,
}
