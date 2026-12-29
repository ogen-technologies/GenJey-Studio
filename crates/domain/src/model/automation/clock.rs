//! An audio envelope follows the same absolute source boundaries as the clip.
//! A cut never rounds its right-hand fragment against a new, relative origin.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct SourceClock {
    edge: i64,
    frames: u64,
    rate: u32,
    tempo: u32,
    stretch: u32,
    pub(super) reverse: bool,
}
impl SourceClock {
    pub(super) fn for_clip(doc: &ProjectDocument, id: ClipId) -> Result<Self, DomainError> {
        let c = doc
            .clip(id)
            .ok_or_else(|| DomainError("Clip d’automation absent".into()))?;
        let frames = match c.content {
            ClipContent::Audio { asset, .. } => doc.asset(asset).map(MediaAsset::frames),
            ClipContent::CompAudio { take_set, .. } => doc.take_set(take_set).map(TakeSet::length),
            ClipContent::Notes { .. } => {
                return Err(DomainError(
                    "L’automation locale exige un clip audio ou une prise composite".into(),
                ));
            }
        }
        .ok_or_else(|| DomainError("Source d’automation absente".into()))?
        .0;
        let (rate, start, length) = doc.audio_range(c)?;
        // This check also runs on untrusted manifests, before validating clips.
        if !(8000..=192000).contains(&rate)
            || frames > u64::from(rate) * 3600
            || start.0.checked_add(length.0).is_none_or(|end| end > frames)
            || !(MIN_STRETCH_PPM..=MAX_STRETCH_PPM).contains(&c.stretch_ppm)
        {
            return Err(DomainError("Horloge d’automation hors limites".into()));
        }
        let edge = if c.reverse {
            start.0 + length.0
        } else {
            start.0
        };
        Ok(Self {
            edge: edge as i64,
            frames,
            rate,
            tempo: doc.tempo_milli_bpm,
            stretch: c.stretch_ppm,
            reverse: c.reverse,
        })
    }

    fn direction(self) -> i64 {
        if self.reverse { -1 } else { 1 }
    }

    fn ticks(self, frame: i64) -> i64 {
        audio_source_time(frame, self.rate, self.tempo, self.stretch).ticks()
    }

    pub(super) fn position(self, source: SourceFrame) -> Result<BeatTime, DomainError> {
        if source.0 > self.frames {
            return Err(DomainError("Point hors du média source".into()));
        }
        Ok(BeatTime::from_ticks(
            self.direction() * (self.ticks(source.0 as i64) - self.ticks(self.edge)),
        ))
    }

    pub(super) fn anchor(self, local: BeatTime) -> Result<SourceFrame, DomainError> {
        let ticks = self
            .ticks(self.edge)
            .checked_add(self.direction() * local.ticks())
            .ok_or_else(|| DomainError("Position d’automation hors limites".into()))?;
        let frame = audio_source_frame(
            BeatTime::from_ticks(ticks),
            self.rate,
            self.tempo,
            self.stretch,
        );
        if frame < 0 || frame as u64 > self.frames {
            return Err(DomainError("Point hors du média source".into()));
        }
        Ok(SourceFrame(frame as u64))
    }

    fn output(self, source: SourceFrame, rate: u32) -> i64 {
        let at = |f| audio_output_frame(f, self.rate, rate, self.stretch);
        self.direction() * (at(source.0 as i64) - at(self.edge))
    }
}

impl AutomationLane {
    /// For compilation from a validated document only. Track and effect times
    /// are absolute. Clip times are local, including points beyond either edge.
    /// Keep these neighbors until sampling so a split cannot flatten a ramp.
    pub fn frame_points(&self, document: &ProjectDocument, rate: u32) -> Vec<(i64, f32)> {
        let Some(clip) = self.address.clip() else {
            return self
                .points
                .iter()
                .map(|p| {
                    (
                        p.position.to_frames(rate, document.tempo_milli_bpm),
                        p.value,
                    )
                })
                .collect();
        };
        let clock = SourceClock::for_clip(document, clip).expect("validated clip address");
        let reversed = clock.reverse != self.written_reverse;
        let mut frames = Vec::with_capacity(self.points.len());
        let at = |p: &AutomationPoint| {
            clock.output(p.source_frame.expect("validated audio point"), rate)
        };
        if reversed && self.interpolation == AutomationInterpolation::Step {
            // The held side of each step changes on reversal. The final value
            // in the original direction is first, up to the mirrored boundary.
            frames.push((at(&self.points[0]) - 1, self.points[0].value));
            frames.extend(self.points.windows(2).map(|p| (at(&p[0]), p[1].value)));
        } else {
            // The reversed first sample is the last sample *before* the end.
            frames.extend(
                self.points
                    .iter()
                    .map(|p| (at(p) - i64::from(reversed), p.value)),
            );
            if reversed {
                // For multiple source knots collapsed onto one output sample,
                // preserve the same winning value as in forward playback.
                for group in frames.chunk_by_mut(|a, b| a.0 == b.0) {
                    group.reverse();
                }
            }
        }
        frames
    }
}
