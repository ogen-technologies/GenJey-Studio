//! Audio-owned recording programme; pure preview and a single physical commit.
use super::*;
use studio_realtime_contracts::{
    PreparedRecording, RecordingLeadIn, RecordingPhase, RecordingProgramError,
};

#[derive(Clone, Copy)]
pub(super) struct RecordingProgramState {
    pub(super) program: PreparedRecording,
    pub(super) remaining_countin: u64,
    pub(super) phase: RecordingPhase,
}

impl AudioEngine {
    /// Audio owner only. All rejection paths precede transport mutation.
    pub fn arm_recording(
        &mut self,
        program: studio_realtime_contracts::PreparedRecording,
    ) -> Result<(), studio_realtime_contracts::RecordingProgramError> {
        program.validate()?;
        if self.recording.is_some() {
            return Err(RecordingProgramError::Busy);
        }
        let spec = program.spec();
        if spec.epoch != self.epoch()
            || spec.sample_rate != self.sample_rate()
            || program.revision() != self.revision()
            || program.clock() != self.plan.metronome_program()
            || spec.loop_range != self.loop_range()
            || !self.accepts_audio_input(spec.track)
        {
            return Err(RecordingProgramError::Mismatch);
        }
        if !matches!(program.lead_in(), RecordingLeadIn::None) && self.playing {
            return Err(RecordingProgramError::Busy);
        }
        let remaining_countin = if matches!(program.lead_in(), RecordingLeadIn::CountIn { .. }) {
            if !self.metronome_available() {
                return Err(RecordingProgramError::Unavailable);
            }
            program.lead_frames()?
        } else {
            0
        };
        let start = match program.lead_in() {
            RecordingLeadIn::PreRoll { start } => start,
            _ => program.record_at(),
        };
        // The only reposition/reset belongs to the admitted Arm, never its gate.
        self.seek(start);
        self.playing = true;
        self.recording = Some(RecordingProgramState {
            program,
            remaining_countin,
            phase: if remaining_countin != 0 {
                RecordingPhase::Counting
            } else if start < program.record_at() {
                RecordingPhase::Waiting
            } else {
                RecordingPhase::Capturing
            },
        });
        Ok(())
    }
    pub fn cancel_midi_countin(&mut self) {
        if self.midi_countin != 0 {
            self.midi_countin = 0;
            self.playing = false;
        }
    }
    pub fn cancel_recording_program(&mut self) {
        self.cancel_midi_countin();
        if let Some(state) = self.recording.take()
            && state.remaining_countin != 0
        {
            self.transport = state.program.record_at();
            self.playing = false;
        }
    }
    pub fn recording_phase(&self) -> Option<studio_realtime_contracts::RecordingPhase> {
        self.recording.map(|state| state.phase)
    }
    pub fn preview_block(
        &self,
        frames: u32,
    ) -> Result<
        studio_realtime_contracts::BlockClock,
        studio_realtime_contracts::RecordingProgramError,
    > {
        if self.recording.is_some_and(|state| {
            state.program.clock() != self.plan.metronome_program()
                || state.program.spec().epoch != self.epoch()
                || state.program.spec().sample_rate != self.sample_rate()
                || state.program.spec().loop_range != self.loop_range()
                || !self.accepts_audio_input(state.program.spec().track)
        }) {
            return Err(RecordingProgramError::Mismatch);
        }
        let remaining = self
            .recording
            .map_or(self.midi_countin, |state| state.remaining_countin);
        let held = remaining.min(u64::from(frames)) as u32;
        let virtual_start = TransportPosition(
            self.transport
                .0
                .checked_sub(remaining as i64)
                .ok_or(RecordingProgramError::InvalidPosition)?,
        );
        studio_realtime_contracts::BlockClock::new(
            studio_realtime_contracts::ProcessSpec {
                sample_rate: self.sample_rate(),
                epoch: self.epoch(),
                max_block_frames: MAX_BLOCK_FRAMES,
            },
            self.frame,
            frames,
            self.transport,
            self.playing,
            self.loop_range(),
            held,
            virtual_start,
        )
    }
    pub fn process_clocked_input_current(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        input: Option<studio_realtime_contracts::AudioInput<'_>>,
        clock: studio_realtime_contracts::BlockClock,
    ) -> studio_realtime_contracts::ProcessStatus {
        self.process_clocked_input_current_with_midi_capture(left, right, input, clock, None)
    }
    /// Endpoint is borrowed exclusively from the native runtime. Ownership and
    /// destruction remain on its non-RT owner after retirement/quiescence.
    pub fn process_clocked_input_current_with_midi_capture(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        input: Option<studio_realtime_contracts::AudioInput<'_>>,
        clock: studio_realtime_contracts::BlockClock,
        mut capture: Option<&mut crate::MidiCaptureRt>,
    ) -> studio_realtime_contracts::ProcessStatus {
        if left.len() != right.len()
            || left.len() > MAX_BLOCK_FRAMES
            || self.preview_block(left.len() as u32).ok() != Some(clock)
        {
            if let Some(capture) = &mut capture {
                let missing_frames = u32::try_from(left.len()).ok().filter(|n| *n != 0);
                capture.finish(
                    studio_realtime_contracts::MidiCaptureEndReason::InvalidInput,
                    self.frame,
                    self.transport,
                    missing_frames.map(|_| self.frame),
                    missing_frames,
                );
            }
            self.invalid_block(left, right);
            return ProcessStatus::InvalidBlock;
        }
        if left.is_empty()
            && let Some(capture) = &mut capture
        {
            capture.service_requested_stop(self.frame, self.transport);
        }
        self.render_clocked_block(left, right, input, clock, capture.as_deref_mut());
        self.midi_countin = self
            .midi_countin
            .saturating_sub(u64::from(clock.held_frames()));
        if let Some(capture) = capture {
            if let Some(reason) = self.midi_capture_problem(capture.spec()) {
                capture.finish(reason, self.frame, self.transport, None, None);
            }
            capture.service_requested_stop(self.frame, self.transport);
            if capture.control_ended() {
                self.cancel_midi_countin();
            }
        }
        if !left.is_empty()
            && let Some(state) = &mut self.recording
        {
            state.remaining_countin -= u64::from(clock.held_frames());
            if state.remaining_countin != 0 {
                state.phase = RecordingPhase::Counting;
            } else if self.transport < state.program.record_at() {
                state.phase = RecordingPhase::Waiting;
            } else if state
                .program
                .stop_at()
                .is_some_and(|end| self.transport >= end)
            {
                state.phase = RecordingPhase::Finishing;
            } else {
                state.phase = RecordingPhase::Capturing;
            }
        }
        ProcessStatus::Ok
    }
}
