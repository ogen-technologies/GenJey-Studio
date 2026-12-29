//! Audio-owned admission and observation of the validated live MIDI batch.
//! Endpoint ownership remains in the backend; all payloads are bounded Copy.
use super::*;

impl AudioEngine {
    /// Audio-thread admission before consuming this block's live messages.
    /// Linear recording starts in place. Loop recording starts at its first
    /// frame and preserves the independent live monitoring path.
    pub fn arm_midi_capture(
        &mut self,
        spec: studio_realtime_contracts::MidiRecordingSpec,
    ) -> Result<
        studio_realtime_contracts::MidiCaptureStart,
        studio_realtime_contracts::MidiCaptureArmRejection,
    > {
        use studio_realtime_contracts::MidiCaptureArmRejection as R;
        if spec.validate().is_err() {
            return Err(R::InvalidSpec);
        }
        if spec.route().epoch != self.epoch() || spec.route().sample_rate != self.sample_rate() {
            return Err(R::StaleTag);
        }
        if spec.revision() != self.revision() {
            return Err(R::WrongRevision);
        }
        if self.loop_range() != spec.options().loop_range {
            return Err(R::LoopUnsupported);
        }
        if self.recording.is_some() {
            return Err(R::Busy);
        }
        if spec.clock() != self.plan.metronome_program()
            || self.transport.0 < 0
            || self.transport.0 >= i64::from(self.sample_rate()) * 3600
        {
            return Err(R::InvalidSpec);
        }
        if self.midi_capture_problem(spec).is_some() {
            return Err(R::Unavailable);
        }
        if self.live.held_count() != 0 {
            return Err(R::NotesHeld);
        }
        if spec.options().count_in != 0 && (self.playing || !self.metronome_available()) {
            return Err(R::Unavailable);
        }
        if spec.options().loop_range.is_none()
            && spec
                .options()
                .punch
                .is_some_and(|p| self.transport >= p.end)
        {
            return Err(R::InvalidSpec);
        }
        if let Some(range) = spec.options().loop_range {
            self.seek(range.start);
        }
        self.midi_countin = spec.count_in_frames();
        self.playing = true;
        Ok(studio_realtime_contracts::MidiCaptureStart {
            engine_frame: self.frame,
            transport: self.transport,
        })
    }
    pub(super) fn midi_capture_problem(
        &self,
        spec: studio_realtime_contracts::MidiRecordingSpec,
    ) -> Option<studio_realtime_contracts::MidiCaptureEndReason> {
        use studio_realtime_contracts::{LiveFault, MidiCaptureEndReason as E};
        if spec.route().epoch != self.epoch() || spec.route().sample_rate != self.sample_rate() {
            return Some(E::InvalidEpoch);
        }
        if spec.clock() != self.plan.metronome_program() {
            return Some(E::ProgramChanged);
        }
        if self.loop_range() != spec.options().loop_range {
            return Some(E::LoopChanged);
        }
        if self.recording.is_some() {
            return Some(E::InvalidInput);
        }
        let Some(input) = &self.live_input else {
            return Some(E::InputLost);
        };
        if input.is_abandoned() {
            return Some(E::InputLost);
        }
        if spec.route().session != input.session {
            return Some(E::InvalidEpoch);
        }
        if self.live.capture_route() != Some(spec.route())
            || self.live.capture_serial() != spec.cut_serial()
            || input.safety.serial() != spec.cut_serial()
            || input.safety.active_stream() != spec.route().stream
        {
            return Some(match input.safety.fault() {
                LiveFault::Disabled | LiveFault::Panic => E::Cancelled,
                LiveFault::ProgramChanged => E::ProgramChanged,
                LiveFault::InputLost | LiveFault::Saturated => E::InputLost,
                _ => E::InvalidInput,
            });
        }
        None
    }
    pub(super) fn observe_midi_capture(
        &self,
        clock: studio_realtime_contracts::BlockClock,
        capture: &mut crate::MidiCaptureRt,
    ) {
        use studio_realtime_contracts::{MidiCaptureEndReason as E, MidiCaptureStamp};
        if capture.service_requested_stop(clock.engine_start(), clock.transport_start()) {
            return;
        }
        let problem = self.midi_capture_problem(capture.spec()).or_else(|| {
            if !clock.playing() {
                Some(E::TransportStopped)
            } else if clock.held_frames() != 0 && capture.spec().options().count_in == 0 {
                Some(E::InvalidInput)
            } else if clock.transport_start().0 < 0
                || clock.loop_range().is_none()
                    && clock
                        .transport_start()
                        .0
                        .checked_add(i64::from(clock.frames()))
                        .is_none_or(|end| end > i64::from(self.sample_rate()) * 3600)
            {
                Some(E::DurationLimit)
            } else {
                None
            }
        });
        if let Some(reason) = problem {
            capture.finish(
                reason,
                clock.engine_start(),
                clock.transport_start(),
                Some(clock.engine_start()),
                Some(clock.frames()),
            );
            return;
        }
        capture.push_block(
            MidiCaptureStamp {
                spec: capture.spec(),
                sequence: capture.next_sequence(),
                engine_start: clock.engine_start(),
                transport_start: clock.transport_start(),
                frames: clock.frames(),
            },
            self.live.events_for(capture.spec().route().target),
        );
    }
}
