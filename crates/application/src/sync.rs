//! Tempo estimates are user-editable suggestions. Resolve every timing
//! decision here so the audition and the durable command share one result.
use super::*;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct BeatAnchor {
    pub clip: ClipId,
    /// Original source tempo, before applying this instance's stretch.
    pub bpm_milli: u32,
    /// Offset in the complete source, before any trimming or stretching.
    pub cue: SourceFrame,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SyncTransition {
    pub reference: BeatAnchor,
    pub incoming: BeatAnchor,
    pub overlap: BeatTime,
    pub offset: BeatTime,
    pub equal_power: bool,
}

impl SyncTransition {
    pub(super) fn apply(self, document: &mut ProjectDocument) -> Result<(), DomainError> {
        let a = self.reference;
        let b = self.incoming;
        if a.clip == b.clip || self.overlap <= BeatTime::ZERO {
            return Err(DomainError(
                "Choisissez deux clips et une durée positive".into(),
            ));
        }
        let reference = document
            .clip(a.clip)
            .ok_or_else(|| DomainError("Référence absente".into()))?;
        let ppm = reference.stretch_ppm();
        document.set_audio_timing(a.clip, ppm, Some(a.bpm_milli), Some(a.cue))?;
        let ppm_b = ((u64::from(ppm) * u64::from(b.bpm_milli) + u64::from(a.bpm_milli) / 2)
            / u64::from(a.bpm_milli)) as u32;
        // The timing edit validates both its input and result. On this private
        // candidate, use zero while changing B's duration so neither the old
        // start with the new length nor the new start with the old length
        // can trip the one-hour limit. Crossfade validates the final placement.
        document.move_clip(b.clip, BeatTime::ZERO)?;
        document.set_audio_timing(b.clip, ppm_b, Some(b.bpm_milli), Some(b.cue))?;

        let local = |anchor: BeatAnchor| -> Result<i64, DomainError> {
            let clip = document
                .clip(anchor.clip)
                .ok_or_else(|| DomainError("Clip absent".into()))?;
            let asset = clip
                .asset()
                .and_then(|id| document.asset(id))
                .ok_or_else(|| {
                    DomainError("Synchronisation réservée aux clips audio simples".into())
                })?;
            let lo = clip.source_offset().unwrap().0;
            let hi = lo + clip.source_length().unwrap().0;
            if clip.reverse() || !(lo..hi).contains(&anchor.cue.0) {
                return Err(DomainError(
                    "Placez les deux premiers temps dans des extraits lus à l’endroit".into(),
                ));
            }
            let ticks = |frame| {
                studio_domain::audio_source_time(
                    frame,
                    asset.sample_rate(),
                    document.tempo_milli_bpm(),
                    clip.stretch_ppm(),
                )
                .ticks()
            };
            Ok(ticks(anchor.cue.0 as i64) - ticks(lo as i64))
        };
        let start = document
            .placement(a.clip)
            .ok_or_else(|| DomainError("Référence hors arrangement".into()))?
            .start()
            .ticks();
        let end = start + document.clip(a.clip).unwrap().length().ticks();
        let origin = start + local(a)? - local(b)?;
        let clock = f64::from(document.tempo_milli_bpm()) / f64::from(a.bpm_milli) * f64::from(ppm)
            / 1_000_000.;
        let (numerator, denominator) = document.time_signature();
        let bar =
            clock * studio_realtime_contracts::TICKS_PER_BEAT as f64 * f64::from(numerator) * 4.
                / f64::from(denominator);
        if self.overlap.ticks() >= end - start
            || self.offset.ticks().unsigned_abs() > bar.ceil() as u64
        {
            return Err(DomainError(
                "Raccourcissez la transition ou réduisez le décalage à une mesure".into(),
            ));
        }
        // Place the incoming downbeat on the nearest reference downbeat,
        // keeping any pickup before it. Round the absolute endpoint only once.
        let bars = ((end - self.overlap.ticks() - origin) as f64 / bar).round();
        let proposed = origin + (bar * bars).round() as i64 + self.offset.ticks();
        if proposed <= start || proposed >= end {
            return Err(DomainError(
                "Aucune mesure superposée à cet endroit. Ajustez les repères ou la durée.".into(),
            ));
        }
        document.move_clip(b.clip, BeatTime::from_ticks(proposed))?;
        document.crossfade_clips(a.clip, b.clip)?;
        set_curve(document, a.clip, b.clip, self.equal_power)
    }
}

pub(super) fn set_curve(
    document: &mut ProjectDocument,
    first: ClipId,
    second: ClipId,
    power: bool,
) -> Result<(), DomainError> {
    let a = document
        .clip(first)
        .ok_or_else(|| DomainError("Premier clip absent".into()))?
        .power_in();
    let b = document
        .clip(second)
        .ok_or_else(|| DomainError("Second clip absent".into()))?
        .power_out();
    document.set_fade_power(first, a, power)?;
    document.set_fade_power(second, power, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_domain::AssetId;
    use studio_realtime_contracts::TICKS_PER_BEAT;
    fn fixture() -> (ProjectController, SyncTransition) {
        let mut d = ProjectDocument::new("Deux titres");
        let mut make = |digit: &str, rate: u32| {
            let hash = digit.repeat(64);
            let asset = MediaAsset::new(
                AssetId::new(0),
                hash.clone(),
                format!("media/{hash}.wav"),
                rate,
                2,
                SourceFrame(32 * u64::from(rate)),
            )
            .unwrap();
            d.import_audio(asset, "Test".into(), BeatTime::ZERO)
                .unwrap()
        };
        let a = make("a", 44100);
        let b = make("b", 48000);
        (
            ProjectController::new(d).unwrap(),
            SyncTransition {
                reference: BeatAnchor {
                    clip: a,
                    bpm_milli: 120000,
                    cue: SourceFrame(0),
                },
                incoming: BeatAnchor {
                    clip: b,
                    bpm_milli: 125000,
                    cue: SourceFrame(0),
                },
                overlap: BeatTime::from_ticks(16 * TICKS_PER_BEAT),
                offset: BeatTime::ZERO,
                equal_power: true,
            },
        )
    }

    #[test]
    fn aligns_125_to_120_and_undo_restores_both_sources() {
        let (mut c, s) = fixture();
        let before = c.snapshot().document.clone();
        c.execute(EditCommand::Synchronize(s)).unwrap();
        let d = &c.snapshot().document;
        let b = d.clip(s.incoming.clip).unwrap();
        assert_eq!(b.stretch_ppm(), 1_041_667);
        assert!(b.power_in() && d.clip(s.reference.clip).unwrap().power_out());
        assert_eq!(b.fade_in(), s.overlap);
        assert_eq!(
            d.placement(b.id()).unwrap().start().ticks(),
            48 * TICKS_PER_BEAT
        );
        assert_eq!(d.assets(), before.assets());
        assert_eq!(c.snapshot().revision.0, 1);
        assert!(c.undo());
        assert_eq!(c.snapshot().document, before);
        assert!(c.redo());
    }

    #[test]
    fn incoming_can_grow_after_moving_away_from_the_hour_boundary() {
        let (c, mut s) = fixture();
        s.incoming.bpm_milli = 150_000;
        let mut d = c.snapshot().document.clone();
        let b = s.incoming.clip;
        d.move_clip(b, BeatTime::from_ticks((3600 - 32) * 2 * TICKS_PER_BEAT))
            .unwrap();
        assert_eq!(d.end().ticks(), 3600 * 2 * TICKS_PER_BEAT);
        let mut c = ProjectController::new(d.clone()).unwrap();
        c.execute(EditCommand::Synchronize(s)).unwrap();
        let result = &c.snapshot().document;
        assert_eq!(result.clip(b).unwrap().stretch_ppm(), 1_250_000);
        assert_eq!(
            result.placement(b).unwrap().start().ticks(),
            24 * 2 * TICKS_PER_BEAT
        );
        assert_eq!(result.end().ticks(), 64 * 2 * TICKS_PER_BEAT);
        assert_eq!(result.assets(), d.assets());
        assert!(c.undo());
        assert_eq!(c.snapshot().document, d);
    }

    #[test]
    fn incoming_can_shrink_into_the_last_seconds_but_cannot_overrun_the_hour() {
        // A ends 32 s after its start. B enters 8 s earlier and shrinks
        // from 32 to 25.6 s. Only the final start and duration matter.
        for start in [3550, 3551] {
            let (c, mut s) = fixture();
            s.incoming.bpm_milli = 96_000;
            let mut d = c.snapshot().document.clone();
            d.move_clip(
                s.reference.clip,
                BeatTime::from_ticks(start * 2 * TICKS_PER_BEAT),
            )
            .unwrap();
            let mut c = ProjectController::new(d).unwrap();
            let before = c.snapshot().clone();
            let result = c.execute(EditCommand::Synchronize(s));
            if start == 3550 {
                result.unwrap();
                let d = &c.snapshot().document;
                assert_eq!(d.clip(s.incoming.clip).unwrap().stretch_ppm(), 800_000);
                assert_eq!(d.end().ticks(), 35_996 * 2 * TICKS_PER_BEAT / 10);
            } else {
                assert!(result.is_err());
                assert_eq!(c.snapshot(), &before);
                assert!(!c.can_undo());
            }
        }
    }

    #[test]
    fn invalid_tempo_or_cue_is_atomic() {
        for (rate, frame) in [(0, 0), (190000, 0), (120000, 32 * 48000)] {
            let (mut c, mut s) = fixture();
            let saved = c.snapshot().clone();
            s.incoming.bpm_milli = rate;
            s.incoming.cue = SourceFrame(frame);
            assert!(c.execute(EditCommand::Synchronize(s)).is_err());
            assert_eq!(c.snapshot(), &saved);
            assert!(!c.can_undo());
        }
    }
}
