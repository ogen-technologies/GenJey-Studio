//! Musical meter changes preserve quarter-note timing and every content identity.
use super::*;
impl ProjectDocument {
    /// Control thread. Validates before changing the two existing schema6 fields.
    pub fn set_time_signature(
        &mut self,
        numerator: u8,
        denominator: u8,
    ) -> Result<(), DomainError> {
        if !(1..=32).contains(&numerator) || ![1, 2, 4, 8, 16, 32].contains(&denominator) {
            return Err(DomainError(
                "Mesure attendue : numérateur de 1 à 32 et dénominateur 1, 2, 4, 8, 16 ou 32"
                    .into(),
            ));
        }
        self.validate()?;
        self.numerator = numerator;
        self.denominator = denominator;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn beat(n: i64) -> BeatTime {
        BeatTime::from_ticks(n * TICKS_PER_BEAT)
    }
    fn musical_document() -> ProjectDocument {
        let mut d = ProjectDocument::new("Mesure indépendante du contenu");
        d.set_tempo(123_456).unwrap();
        let asset = MediaAsset::new(
            AssetId::new(0),
            "a".repeat(64),
            format!("media/{}.wav", "a".repeat(64)),
            44100,
            2,
            SourceFrame(44100),
        )
        .unwrap();
        let audio = d
            .import_audio(asset, "Source originale".into(), beat(2))
            .unwrap();
        d.set_fades(audio, beat(0), BeatTime::from_ticks(137))
            .unwrap();
        d.create_take_set(audio).unwrap();
        let instrument = d
            .create_instrument_clip(
                "Notes hors grille".into(),
                beat(3),
                beat(4),
                SynthParameters::default(),
            )
            .unwrap();
        d.add_note(
            instrument,
            64,
            101,
            BeatTime::from_ticks(137),
            BeatTime::from_ticks(48001),
        )
        .unwrap();
        d.validate().unwrap();
        d
    }
    #[test]
    fn meter_all_supported_values_preserve_tempo_content_ids_and_quarter_timing() {
        let mut document = musical_document();
        let before = document.clone();
        let end = before.end();
        for numerator in 1..=32 {
            for denominator in [1, 2, 4, 8, 16, 32] {
                document.set_time_signature(numerator, denominator).unwrap();
                let mut expected = before.clone();
                expected.numerator = numerator;
                expected.denominator = denominator;
                assert_eq!(document, expected);
                assert_eq!(document.version(), 12);
                assert_eq!(document.end(), end);
                assert_eq!(
                    end.to_frames(48000, document.tempo_milli_bpm()),
                    end.to_frames(48000, before.tempo_milli_bpm())
                );
                document.validate().unwrap();
            }
        }
    }
    #[test]
    fn meter_invalid_values_refuse_before_mutation_of_a_non_default_measure() {
        let mut document = musical_document();
        document.set_time_signature(7, 8).unwrap();
        let before = document.clone();
        for numerator in [0, 33, u8::MAX] {
            for denominator in [1, 2, 4, 8, 16, 32] {
                assert!(document.set_time_signature(numerator, denominator).is_err());
                assert_eq!(document, before);
            }
        }
        for denominator in 0..=u8::MAX {
            if ![1, 2, 4, 8, 16, 32].contains(&denominator) {
                assert!(document.set_time_signature(7, denominator).is_err());
                assert_eq!(document, before);
            }
        }
    }
    #[test]
    fn meter_same_value_keeps_identifier_high_water_and_exact_document() {
        let mut document = musical_document();
        document.set_time_signature(32, 32).unwrap();
        let before = document.clone();
        document.set_time_signature(32, 32).unwrap();
        assert_eq!(document, before);
    }
    #[test]
    fn meter_cannot_mask_an_invalid_existing_document() {
        let mut document = musical_document();
        document.assets[0].hash.clear();
        let before = document.clone();
        assert!(document.set_time_signature(7, 8).is_err());
        assert_eq!(document, before);
    }
}
