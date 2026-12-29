//! One signed, single-rounding raster for immutable source coordinates.
use super::*;

pub const NOMINAL_STRETCH_PPM: u32 = 1_000_000;
pub const MIN_STRETCH_PPM: u32 = 800_000;
pub const MAX_STRETCH_PPM: u32 = 1_250_000;
pub const MIN_PITCH_CENTS: i16 = -1200;
pub const MAX_PITCH_CENTS: i16 = 1200;

// Cancel the milli-BPM denominator before the i128 products.
const TICKS_PER_MILLI_BPM_SECOND: i128 = (TICKS_PER_BEAT / 60_000) as i128;
const _: () = assert!(TICKS_PER_BEAT % 60_000 == 0);

fn rounded(n: i128, d: i128) -> i64 {
    if d == 0 {
        return 0;
    }
    let value = n.saturating_abs().saturating_add(d / 2) / d * n.signum();
    value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

/// Absolute source frame to stretched project time. Subtract two such
/// endpoints to get a duration, never round the difference independently.
pub fn audio_source_time(
    frame: i64,
    source_rate: u32,
    tempo_milli_bpm: u32,
    stretch_ppm: u32,
) -> BeatTime {
    let n = i128::from(frame) * i128::from(tempo_milli_bpm) * TICKS_PER_MILLI_BPM_SECOND;
    BeatTime::from_ticks(rounded(
        n.saturating_mul(i128::from(stretch_ppm)),
        i128::from(source_rate) * i128::from(NOMINAL_STRETCH_PPM),
    ))
}

/// Inverse on the same origin. Signed coordinates also cover hidden media.
pub fn audio_source_frame(
    time: BeatTime,
    source_rate: u32,
    tempo_milli_bpm: u32,
    stretch_ppm: u32,
) -> i64 {
    rounded(
        i128::from(time.ticks()) * i128::from(source_rate) * i128::from(NOMINAL_STRETCH_PPM),
        i128::from(tempo_milli_bpm) * TICKS_PER_MILLI_BPM_SECOND * i128::from(stretch_ppm),
    )
}

/// Stretched output boundary without going through rounded musical time.
pub fn audio_output_frame(frame: i64, source_rate: u32, output_rate: u32, stretch_ppm: u32) -> i64 {
    rounded(
        i128::from(frame) * i128::from(output_rate) * i128::from(stretch_ppm),
        i128::from(source_rate) * i128::from(NOMINAL_STRETCH_PPM),
    )
}

fn rescale(time: BeatTime, old_tempo: u32, tempo: u32) -> BeatTime {
    BeatTime::from_ticks(rounded(
        i128::from(time.ticks()) * i128::from(tempo),
        i128::from(old_tempo),
    ))
}

impl ClipInstance {
    pub fn stretch_ppm(&self) -> u32 {
        self.stretch_ppm
    }

    /// Independent pitch offset in hundredths of a semitone.
    pub fn pitch_cents(&self) -> i16 {
        self.pitch_cents
    }

    pub fn source_bpm_milli(&self) -> Option<u32> {
        self.source_bpm_milli
    }

    /// Absolute first beat in the whole asset, even if a crop hides it.
    pub fn cue(&self) -> Option<SourceFrame> {
        self.cue
    }

    pub fn power_in(&self) -> bool {
        self.power_in
    }

    pub fn power_out(&self) -> bool {
        self.power_out
    }

    pub(super) fn has_audio_timing(&self) -> bool {
        self.stretch_ppm != NOMINAL_STRETCH_PPM
            || self.source_bpm_milli.is_some()
            || self.cue.is_some()
    }

    fn validate_audio_pitch(&self, cents: i16) -> Result<(), DomainError> {
        if !matches!(self.content, ClipContent::Audio { .. }) {
            return Err(DomainError(
                "Transposition réservée à l’audio simple".into(),
            ));
        }
        if !(MIN_PITCH_CENTS..=MAX_PITCH_CENTS).contains(&cents) {
            return Err(DomainError(
                "Transposition limitée à une octave dans chaque sens".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn validate_timing(&self) -> Result<(), DomainError> {
        if self.pitch_cents != 0 {
            self.validate_audio_pitch(self.pitch_cents)?;
        }
        if self.has_audio_timing() && !matches!(self.content, ClipContent::Audio { .. }) {
            return Err(DomainError(
                "Synchronisation réservée à l’audio simple".into(),
            ));
        }
        if !(MIN_STRETCH_PPM..=MAX_STRETCH_PPM).contains(&self.stretch_ppm) {
            return Err(DomainError("Étirement attendu entre 80 et 125 %".into()));
        }
        if self
            .source_bpm_milli
            .is_some_and(|bpm| !(20_000..=300_000).contains(&bpm))
        {
            return Err(DomainError(
                "Tempo source attendu entre 20 et 300 BPM".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn audio_duration(&self, rate: u32, tempo: u32) -> BeatTime {
        let start = self.source_offset().unwrap().0 as i64;
        let end = start + self.source_length().unwrap().0 as i64;
        let ticks = |frame| audio_source_time(frame, rate, tempo, self.stretch_ppm).ticks();
        BeatTime::from_ticks(ticks(end) - ticks(start))
    }

    // Keep existing fades until the available interval becomes shorter.
    pub(super) fn fit_fades(&mut self) {
        let duration = self.length.ticks();
        let fades = self.fade_in.ticks() + self.fade_out.ticks();
        if fades > duration {
            let fade_in = (i128::from(self.fade_in.ticks()) * i128::from(duration)
                / i128::from(fades)) as i64;
            self.fade_in = BeatTime::from_ticks(fade_in);
            self.fade_out = BeatTime::from_ticks(duration - fade_in);
        }
    }

    fn retimed_start(
        &self,
        start: BeatTime,
        rate: u32,
        frames: SourceFrame,
        old: u32,
        new: u32,
    ) -> BeatTime {
        // The source coordinate at project zero is common to all fragments.
        // Retiming each placement separately can open a gap at a split.
        let edge = self.source_offset().unwrap().0 as i64
            + if self.reverse {
                self.source_length().unwrap().0 as i64
            } else {
                0
            };
        let direction = if self.reverse { -1 } else { 1 };
        let boundary = |frame, tempo| audio_source_time(frame, rate, tempo, self.stretch_ppm);
        let origin = BeatTime::from_ticks(boundary(edge, old).ticks() - direction * start.ticks());
        let frame = audio_source_frame(origin, rate, old, self.stretch_ppm);
        let updated = if (0..=frames.0 as i64).contains(&frame) && boundary(frame, old) == origin {
            boundary(frame, new)
        } else {
            rescale(origin, old, new)
        };
        BeatTime::from_ticks(direction * (boundary(edge, new).ticks() - updated.ticks()))
    }
}

impl ProjectDocument {
    /// Transpose one simple audio instance without changing its time raster.
    pub fn set_audio_pitch(&mut self, id: ClipId, pitch_cents: i16) -> Result<(), DomainError> {
        let clip = self
            .clips
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        clip.validate_audio_pitch(pitch_cents)?;
        clip.pitch_cents = pitch_cents;
        Ok(())
    }

    pub fn set_audio_timing(
        &mut self,
        id: ClipId,
        stretch_ppm: u32,
        bpm_milli: Option<u32>,
        cue: Option<SourceFrame>,
    ) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let clip = next
                .clips
                .iter_mut()
                .find(|c| c.id == id)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            let ClipContent::Audio { asset, .. } = clip.content else {
                return Err(DomainError(
                    "Synchronisation réservée à l’audio simple".into(),
                ));
            };
            let media = next
                .assets
                .iter()
                .find(|a| a.id == asset)
                .ok_or_else(|| DomainError("Média absent".into()))?;
            clip.stretch_ppm = stretch_ppm;
            clip.source_bpm_milli = bpm_milli;
            clip.cue = cue;
            clip.validate_timing()?;
            clip.length = clip.audio_duration(media.sample_rate, next.tempo_milli_bpm);
            clip.fit_fades();
            Ok(())
        })
    }

    pub fn set_fade_power(
        &mut self,
        id: ClipId,
        power_in: bool,
        power_out: bool,
    ) -> Result<(), DomainError> {
        let clip = self
            .clips
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| DomainError("Clip absent".into()))?;
        if matches!(clip.content, ClipContent::Notes { .. }) {
            return Err(DomainError(
                "Fondus non pris en charge pour un clip de notes".into(),
            ));
        }
        clip.power_in = power_in;
        clip.power_out = power_out;
        Ok(())
    }

    /// Keep audio and markers on the physical clock. Notes and automation
    /// retain their musical positions as in the original tempo command.
    pub fn set_tempo_preserving_audio(&mut self, tempo: u32) -> Result<(), DomainError> {
        self.edit_tracks(|next| next.set_tempo_inner(tempo, true))
    }

    pub(super) fn set_tempo_inner(
        &mut self,
        tempo: u32,
        preserve_audio: bool,
    ) -> Result<(), DomainError> {
        if !(20_000..=300_000).contains(&tempo) {
            return Err(DomainError("Tempo attendu entre 20 et 300 BPM".into()));
        }
        let old = self.tempo_milli_bpm;
        for clip in &mut self.clips {
            let (rate, frames) = match clip.content {
                ClipContent::Audio { asset, .. } => self
                    .assets
                    .iter()
                    .find(|a| a.id == asset)
                    .map(|a| (a.sample_rate, a.frames))
                    .ok_or_else(|| DomainError("Média absent".into()))?,
                ClipContent::CompAudio { take_set, .. } => self
                    .take_sets
                    .iter()
                    .find(|t| t.id == take_set)
                    .map(|t| (t.sample_rate, t.length()))
                    .ok_or_else(|| DomainError("Jeu de prises absent".into()))?,
                ClipContent::Notes { .. } => continue,
            };
            if preserve_audio
                && let Some(place) = self.placements.iter_mut().find(|p| p.clip == clip.id)
            {
                place.start = clip.retimed_start(place.start, rate, frames, old, tempo);
            }
            clip.length = clip.audio_duration(rate, tempo);
            if preserve_audio || clip.stretch_ppm != NOMINAL_STRETCH_PPM {
                clip.fade_in = rescale(clip.fade_in, old, tempo);
                clip.fade_out = rescale(clip.fade_out, old, tempo);
                clip.fit_fades();
            } else {
                // Preserve the established set_tempo quantization on old projects.
                clip.fade_in =
                    BeatTime::from_frames(clip.fade_in.to_frames(rate, old), rate, tempo);
                clip.fade_out =
                    BeatTime::from_frames(clip.fade_out.to_frames(rate, old), rate, tempo);
            }
        }
        if preserve_audio {
            for marker in &mut self.markers {
                marker.position = rescale(marker.position, old, tempo);
            }
            self.sort_markers();
        }
        self.tempo_milli_bpm = tempo;
        Ok(())
    }
}
