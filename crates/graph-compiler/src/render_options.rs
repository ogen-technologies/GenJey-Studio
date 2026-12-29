//! Offline output policy. These values never enter the realtime callback.
use studio_audio_engine::RenderPlan;
use studio_media::{Dither, WavEncoding};

/// A half-open window of the complete mix, in WAV frames at sample_rate.
/// The engine processes the prefix from zero so existing voices/effect state
/// reach the selected start unchanged. This is not a source trim or a seek.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderWindow {
    pub start_frame: u64,
    pub end_frame: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderTail {
    #[default]
    Natural,
    /// Continue for this many frames after the actual musical end, replacing
    /// the natural DSP release duration. Zero cuts at the musical end.
    FixedFrames(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderOptions {
    pub sample_rate: u32,
    pub encoding: WavEncoding,
    pub dither: Dither,
    pub window: Option<RenderWindow>,
    pub tail: RenderTail,
}
impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            sample_rate: 48000,
            encoding: WavEncoding::Pcm16,
            dither: Dither::None,
            window: None,
            tail: RenderTail::Natural,
        }
    }
}
impl RenderOptions {
    /// Validate options before queuing I/O; plan-dependent bounds are checked at preparation.
    pub fn validate(&self) -> Result<(), String> {
        if !(8000..=192000).contains(&self.sample_rate) {
            return Err("Fréquence attendue : 8–192 kHz".into());
        }
        if self.encoding == WavEncoding::Float32 && self.dither != Dither::None {
            return Err("Le dither est réservé aux exports PCM entiers".into());
        }
        if let RenderTail::FixedFrames(frames) = self.tail
            && frames
                > u64::from(self.sample_rate)
                    * u64::from(studio_realtime_contracts::MAX_RELEASE_SECONDS)
        {
            return Err("La résonance doit durer entre 0 et 60 secondes".into());
        }
        if let Some(window) = self.window {
            if window.start_frame >= window.end_frame {
                return Err(
                    "Plage export invalide : début strictement avant la fin exclusive".into(),
                );
            }
            if self.tail != RenderTail::Natural {
                return Err(
                    "Choisir une plage explicite ou une release fixe, sans les combiner".into(),
                );
            }
            self.validate_span(window.start_frame, window.end_frame)?;
        }
        Ok(())
    }

    pub(crate) fn span(&self, plan: &RenderPlan) -> Result<RenderWindow, String> {
        self.validate()?;
        let frames = |end: i64| {
            let input = u64::from(plan.sample_rate());
            let scaled = (end.max(0) as u64 * u64::from(self.sample_rate) + input / 2) / input;
            scaled.max(u64::from(end > 0))
        };
        let window = if let Some(window) = self.window {
            window
        } else {
            RenderWindow {
                start_frame: 0,
                end_frame: match self.tail {
                    RenderTail::Natural => frames(plan.end_frame()),
                    RenderTail::FixedFrames(tail) => frames(plan.musical_end_frame())
                        .checked_add(tail)
                        .ok_or("Fin de release hors limites")?,
                },
            }
        };
        self.validate_span(window.start_frame, window.end_frame)?;
        Ok(window)
    }

    fn validate_span(&self, start: u64, end: u64) -> Result<(), String> {
        if end > u64::from(self.sample_rate) * studio_media::MAX_STREAM_SECONDS + 2 {
            return Err("Export dépassant une heure plus soixante secondes de release".into());
        }
        if end.saturating_sub(start) > self.encoding.max_frames() {
            return Err(
                "Export trop volumineux pour RIFF/WAV32 ; réduire la durée ou la fréquence".into(),
            );
        }
        Ok(())
    }
}
