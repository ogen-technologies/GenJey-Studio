//! Transport-indexed listening click. Prepare/destroy tables on the control thread.
use studio_realtime_contracts::{
    AudioBlock, CaptureLoop, EventSlice, MAX_BLOCK_FRAMES, MetronomeProgram, ProcessContext,
    ProcessSpec, ProcessStatus, RtProcessor, TransportCursor, TransportPosition,
};

pub struct Metronome {
    program: MetronomeProgram,
    sample_rate: u32,
    max_block_frames: usize,
    accent: Vec<f32>,
    ordinary: Vec<f32>,
}
impl Metronome {
    /// Control-thread only: prepare exclusive 10 ms tables at unit peak gain.
    pub fn prepare(spec: &ProcessSpec, program: MetronomeProgram) -> Result<Self, &'static str> {
        if !(8000..=384000).contains(&spec.sample_rate)
            || !(1..=MAX_BLOCK_FRAMES).contains(&spec.max_block_frames)
        {
            return Err("Metronome rate/block outside prepared contract");
        }
        let frames = spec.sample_rate as usize / 100;
        let table = |frequency: f64| {
            (0..frames)
                .map(|n| {
                    // A short cosine transient has a nonzero first sample so a
                    // one-frame loop can actually retrigger at every sample.
                    let envelope =
                        0.5 * (1.0 + (std::f64::consts::PI * n as f64 / (frames - 1) as f64).cos());
                    let phase =
                        std::f64::consts::TAU * frequency * n as f64 / f64::from(spec.sample_rate);
                    (phase.cos() * envelope) as f32
                })
                .collect()
        };
        Ok(Self {
            program,
            sample_rate: spec.sample_rate,
            max_block_frames: spec.max_block_frames,
            accent: table(1800.0),
            ordinary: table(1100.0),
        })
    }
    /// Audio-owned, Copy-only program update; no heap or processor reset.
    pub fn set_program(&mut self, program: MetronomeProgram) {
        self.program = program;
    }
    pub fn program(&self) -> MetronomeProgram {
        self.program
    }
    fn silence(&self, audio: &mut AudioBlock<'_>) {
        let left = audio.left.len().min(self.max_block_frames);
        let right = audio.right.len().min(self.max_block_frames);
        audio.left[..left].fill(0.0);
        audio.right[..right].fill(0.0);
    }
    /// Replace buffers with the transport-indexed click only. The caller gates
    /// listening/play state, which ProcessContext intentionally does not carry.
    /// A seek or compatible program update recomputes the correct table phase;
    /// neither an old click nor mutable voice state can leak across positions.
    /// Off-grid wraps truncate the old tail and resume/repeat the table phase
    /// at the loop destination; tails do not continue on EngineFrame time.
    pub fn render(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        range: Option<CaptureLoop>,
    ) -> ProcessStatus {
        self.silence(audio);
        if audio.left.len() != audio.right.len()
            || audio.left.len() > self.max_block_frames
            || ctx.sample_rate != self.sample_rate
        {
            return ProcessStatus::InvalidBlock;
        }
        let Ok(mut cursor) = TransportCursor::new(ctx.transport, range) else {
            return ProcessStatus::InvalidBlock;
        };
        let mut done = 0;
        while done < audio.left.len() {
            let Some(segment) = cursor.next_segment((audio.left.len() - done) as u32) else {
                self.silence(audio);
                return ProcessStatus::InvalidBlock;
            };
            let frames = segment.frames() as usize;
            if self
                .render_segment(
                    segment.start(),
                    &mut audio.left[done..done + frames],
                    &mut audio.right[done..done + frames],
                )
                .is_err()
            {
                self.silence(audio);
                return ProcessStatus::InvalidBlock;
            }
            done += frames;
        }
        ProcessStatus::Ok
    }
    // Each iteration consumes >=1 frame. Pulse positions are independently
    // rounded by the integer clock; silent gaps do not run a per-sample clock.
    fn render_segment(
        &self,
        start: TransportPosition,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), ()> {
        let (mut pulse, mut onset) = self
            .program
            .pulse_at_or_before(start, self.sample_rate)
            .map_err(|_| ())?;
        let mut done = 0;
        while done < left.len() {
            let position = start.0.checked_add(done as i64).ok_or(())?;
            let phase = i128::from(position) - i128::from(onset.0);
            if phase < 0 {
                return Err(());
            }
            let next = pulse
                .checked_add(1)
                .and_then(|n| self.program.pulse_frame(n, self.sample_rate).ok());
            let count = if let Some(next) = next {
                let distance = i128::from(next.0) - i128::from(position);
                if distance <= 0 {
                    return Err(());
                }
                distance.min((left.len() - done) as i128) as usize
            } else {
                // The next musical pulse may be unrepresentable even when the
                // current tail remains valid. Check only the requested last
                // frame rather than rejecting a valid tail speculatively.
                let end = start.0.checked_add((left.len() - 1) as i64).ok_or(())?;
                let (last, _) = self
                    .program
                    .pulse_at_or_before(TransportPosition(end), self.sample_rate)
                    .map_err(|_| ())?;
                if last != pulse {
                    return Err(());
                }
                left.len() - done
            };
            let table = if self.program.accented(pulse) {
                &self.accent
            } else {
                &self.ordinary
            };
            if phase < table.len() as i128 {
                let phase = phase as usize;
                let audible = count.min(table.len() - phase);
                left[done..done + audible].copy_from_slice(&table[phase..phase + audible]);
                right[done..done + audible].copy_from_slice(&table[phase..phase + audible]);
            }
            done += count;
            if done < left.len() {
                pulse = pulse.checked_add(1).ok_or(())?;
                onset = next.ok_or(())?;
            }
        }
        Ok(())
    }
}
impl RtProcessor for Metronome {
    fn process(
        &mut self,
        ctx: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _events: EventSlice<'_>,
    ) -> ProcessStatus {
        self.render(ctx, audio, None)
    }
}
