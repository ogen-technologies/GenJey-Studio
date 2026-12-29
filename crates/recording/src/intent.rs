use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use studio_realtime_contracts::{
    CaptureTerminal, PreparedRecording, PunchMask, RecordingProgramError, SourceFrame,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingIntent {
    program: PreparedRecording,
    punch: Option<PunchMask>,
}
impl RecordingIntent {
    pub fn new(
        program: PreparedRecording,
        punch: Option<PunchMask>,
    ) -> Result<Self, RecordingProgramError> {
        program.validate()?;
        if let Some(mask) = punch {
            let range = program
                .spec()
                .loop_range
                .ok_or(RecordingProgramError::InvalidPosition)?;
            PunchMask::new(
                mask.start(),
                mask.end(),
                SourceFrame((range.end.0 - range.start.0) as u64),
            )?;
        }
        Ok(Self { program, punch })
    }
    pub fn program(self) -> PreparedRecording {
        self.program
    }
    pub fn punch(self) -> Option<PunchMask> {
        self.punch
    }
    pub fn validate(self) -> Result<(), RecordingProgramError> {
        Self::new(self.program, self.punch).map(|_| ())
    }
}
#[derive(Debug)]
pub struct EmptyRecordingReceipt {
    pub spool: PathBuf,
    pub terminal: CaptureTerminal,
    pub intent: Option<RecordingIntent>,
}
#[derive(Debug)]
pub enum RecordingOutcome {
    Completed(super::RecordingReceipt),
    Empty(EmptyRecordingReceipt),
}
