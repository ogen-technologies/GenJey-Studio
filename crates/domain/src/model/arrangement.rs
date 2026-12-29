//! Non-destructive arrangement gestures. Beats are converted once at the
//! original source rate. Adjacent clips must agree on the very same frame.
use super::*;

pub(super) struct AudioBounds {
    rate: u32,
    tempo: u32,
    stretch_ppm: u32,
    start: i64,
    end: i64,
    frames: i64,
    reverse: bool,
}

impl AudioBounds {
    fn ticks(&self, frame: i64) -> i64 {
        audio_source_time(frame, self.rate, self.tempo, self.stretch_ppm).ticks()
    }

    pub(super) fn length_frames(&self) -> i64 {
        self.end - self.start
    }

    pub(super) fn duration_ticks(&self) -> i64 {
        self.ticks(self.end) - self.ticks(self.start)
    }

    pub(super) fn frames_for(&self, time: BeatTime, left: bool) -> i64 {
        // Convert the target boundary, not the gesture duration in isolation.
        // B(end) - B(start) may differ from B(end - start) by a tick.
        let from_start = left != self.reverse;
        let edge = if from_start { self.start } else { self.end };
        let ticks = if from_start {
            self.ticks(edge).saturating_add(time.ticks())
        } else {
            self.ticks(edge).saturating_sub(time.ticks())
        };
        let target = audio_source_frame(
            BeatTime::from_ticks(ticks),
            self.rate,
            self.tempo,
            self.stretch_ppm,
        );
        if from_start {
            target.saturating_sub(edge)
        } else {
            edge.saturating_sub(target)
        }
    }

    /// Cuts are in playback order. Source windows always stay ascending.
    pub(super) fn crop(&self, left: i64, right: i64) -> Result<Self, DomainError> {
        let (lo, hi) = if self.reverse {
            (right, left)
        } else {
            (left, right)
        };
        let start = self.start.saturating_add(lo);
        let end = self.end.saturating_sub(hi);
        if start < 0 || start >= end || end > self.frames || (left == 0 && right == 0) {
            return Err(DomainError(
                "Bord hors du média ou déplacement inférieur à un échantillon".into(),
            ));
        }
        Ok(Self {
            start,
            end,
            ..*self
        })
    }

    /// Difference of absolute boundaries so repeated cuts telescope exactly.
    pub(super) fn shift(&self, cropped: &Self) -> i64 {
        if self.reverse {
            self.ticks(self.end) - self.ticks(cropped.end)
        } else {
            self.ticks(cropped.start) - self.ticks(self.start)
        }
    }

    pub(super) fn apply(&self, clip: &mut ClipInstance) -> Result<(), DomainError> {
        clip.content = comp_editing::audio_content_range(
            clip.content,
            SourceFrame(self.start as u64),
            SourceFrame(self.length_frames() as u64),
        )?;
        clip.length = BeatTime::from_ticks(self.duration_ticks());
        Ok(())
    }
}

impl ProjectDocument {
    fn audio_bounds(&self, clip: &ClipInstance) -> Result<AudioBounds, DomainError> {
        let (rate, offset, length) = self.audio_range(clip)?;
        let frames = match clip.content {
            ClipContent::Audio { asset, .. } => self.asset(asset).map(|a| a.frames.0),
            ClipContent::CompAudio { take_set, .. } => {
                self.take_set(take_set).map(|s| s.length().0)
            }
            ClipContent::Notes { .. } => None,
        }
        .ok_or_else(|| DomainError("Source audio absente".into()))?;
        Ok(AudioBounds {
            rate,
            tempo: self.tempo_milli_bpm,
            stretch_ppm: clip.stretch_ppm,
            start: offset.0 as i64,
            end: (offset.0 + length.0) as i64,
            frames: frames as i64,
            reverse: clip.reverse,
        })
    }

    pub(super) fn cut_bounds(&self, clip: &ClipInstance) -> Result<AudioBounds, DomainError> {
        if clip.reverse && clip.take_set().is_some() {
            return Err(DomainError(
                "Découpe et rognage indisponibles pour une prise composite inversée".into(),
            ));
        }
        self.audio_bounds(clip)
    }

    /// The two outward handle limits, including project start and end. Round
    /// down to a real source boundary so a drag all the way to zero is legal.
    pub fn extension_limits(&self, id: ClipId) -> Option<(BeatTime, BeatTime)> {
        let clip = self.clip(id)?;
        let place = self.placement(id)?;
        let b = self.audio_bounds(clip).ok()?;
        let limit = |left: bool, available: i64| {
            let from_start = left != b.reverse;
            let source = if from_start {
                b.start
            } else {
                b.frames - b.end
            };
            let delta = |n| {
                if from_start {
                    b.ticks(b.start) - b.ticks(b.start - n)
                } else {
                    b.ticks(b.end + n) - b.ticks(b.end)
                }
            };
            let mut n = source.min(-b.frames_for(BeatTime::from_ticks(-available), left));
            if n > 0 && delta(n) > available {
                n -= 1;
            }
            BeatTime::from_ticks(delta(n))
        };
        let start = place.start.ticks();
        Some((
            limit(true, start),
            limit(
                false,
                i64::from(b.tempo) * 57_600 - start - clip.length.ticks(),
            ),
        ))
    }

    /// Unlike the strict numeric trim, an edge gesture moves the existing
    /// fades with the edges. Negative cuts reveal previously hidden frames.
    pub fn resize_audio_clip(
        &mut self,
        id: ClipId,
        left: BeatTime,
        right: BeatTime,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let clip = next
                .clip(id)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            let b = next.audio_bounds(clip)?;
            let cropped = b.crop(b.frames_for(left, true), b.frames_for(right, false))?;
            let place = next
                .placements
                .iter_mut()
                .find(|p| p.clip == id)
                .ok_or_else(|| DomainError("Redimensionnement réservé à l’arrangement".into()))?;
            let shifted = place.start.ticks() + b.shift(&cropped);
            if shifted < 0 {
                return Err(DomainError(
                    "Impossible de dépasser le début du projet".into(),
                ));
            }
            place.start = BeatTime::from_ticks(shifted);
            let clip = next.clips.iter_mut().find(|c| c.id == id).unwrap();
            cropped.apply(clip)?;
            clip.fit_fades();
            Ok(())
        })
    }

    /// Pair two ramp endpoints with the exact overlap on the project clock.
    /// No implicit movement or changes to the other two fades.
    pub fn crossfade_clips(&mut self, first: ClipId, second: ClipId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let interval = |id| {
                let start = next
                    .placement(id)
                    .ok_or_else(|| DomainError("Choisir deux clips de l’arrangement".into()))?
                    .start
                    .ticks();
                let c = next
                    .clip(id)
                    .ok_or_else(|| DomainError("Clip absent".into()))?;
                next.audio_range(c)?;
                Ok::<_, DomainError>((start, start + c.length.ticks(), c.fade_in, c.fade_out))
            };
            let (left, end, fade_in, _) = interval(first)?;
            let (start, right, _, fade_out) = interval(second)?;
            if !(left < start && start < end && end < right) {
                return Err(DomainError(
                    "Superposez la fin du premier clip au début du second".into(),
                ));
            }
            let duration = BeatTime::from_ticks(end - start);
            next.set_fades(first, fade_in, duration)?;
            next.set_fades(second, duration, fade_out)
        })
    }
}
