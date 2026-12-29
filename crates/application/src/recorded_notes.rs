//! Pure frame-to-pattern conversion shared by desktop and reproducible CLI.
use studio_domain::{DomainError, NoteInput, NotePatternInput};
use studio_realtime_contracts::{BeatTime, MAX_PATTERN_NOTES, TransportPosition};
/// Consumption timestamps are converted as absolute endpoints, then subtracted.
/// No grid quantization, minimum-duration invention or device replacement.
pub fn recorded_note_pattern(
    name: String,
    origin: TransportPosition,
    end: TransportPosition,
    rate: u32,
    tempo: u32,
    input: impl IntoIterator<Item = (u8, u8, TransportPosition, TransportPosition)>,
) -> Result<(BeatTime, NotePatternInput, u32), DomainError> {
    if !(8000..=192000).contains(&rate)
        || !(20000..=300000).contains(&tempo)
        || name.len() > 512
        || origin.0 < 0
        || end.0 <= origin.0
        || end.0 > i64::from(rate) * 3600
    {
        return Err(DomainError(
            "Horloge ou plage de prise MIDI invalide".into(),
        ));
    }
    let convert = |frame| BeatTime::from_frames(frame, rate, tempo);
    let start = convert(origin.0);
    let stop = convert(end.0);
    let mut notes = Vec::new();
    let mut dropped = 0;
    let mut count = 0;
    for (key, velocity, on, off) in input {
        count += 1;
        if count > MAX_PATTERN_NOTES
            || key > 127
            || !(1..=127).contains(&velocity)
            || on.0 < origin.0
            || off.0 > end.0
            || off.0 < on.0
        {
            return Err(DomainError("Note enregistrée hors limites".into()));
        }
        let ns = convert(on.0);
        let ne = convert(off.0);
        if ne.ticks() <= ns.ticks() {
            dropped += 1;
            continue;
        }
        notes.push(NoteInput {
            key,
            velocity,
            start: BeatTime::from_ticks(ns.ticks() - start.ticks()),
            length: BeatTime::from_ticks(ne.ticks() - ns.ticks()),
        });
    }
    if notes.is_empty() {
        return Err(DomainError(format!(
            "Aucune note de durée positive ; {dropped} durées nulles conservées dans le journal"
        )));
    }
    Ok((
        start,
        NotePatternInput {
            channel: 0,
            controllers: vec![],
            name,
            length: BeatTime::from_ticks(stop.ticks() - start.ticks()),
            notes,
        },
        dropped,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_frames_keep_fifo_duplicates_silence_and_absolute_endpoint_rounding() {
        let rows = [
            (60, 100, TransportPosition(743), TransportPosition(1743)),
            (60, 80, TransportPosition(743), TransportPosition(1743)),
            (64, 90, TransportPosition(1000), TransportPosition(1000)),
        ];
        let (start, p, dropped) = recorded_note_pattern(
            "Prise".into(),
            TransportPosition(137),
            TransportPosition(1743),
            44100,
            137123,
            rows,
        )
        .unwrap();
        let tick = |f| BeatTime::from_frames(f, 44100, 137123).ticks();
        assert_eq!(dropped, 1);
        assert_eq!(p.notes.len(), 2);
        assert_eq!(start.ticks(), tick(137));
        assert_eq!(p.notes[0].start.ticks(), tick(743) - tick(137));
        assert_eq!(p.notes[0].length.ticks(), tick(1743) - tick(743));
        assert_eq!(p.notes[1].velocity, 80);
        assert_eq!(p.length.ticks(), tick(1743) - tick(137));
    }
    #[test]
    fn recorded_frames_reject_invalid_clocks_dimensions_and_excessive_notes() {
        let row = (60, 100, TransportPosition(0), TransportPosition(64));
        for (rate, tempo) in [(0, 120000), (48000, 0), (384000, 120000)] {
            assert!(
                recorded_note_pattern(
                    "Prise".into(),
                    TransportPosition(0),
                    TransportPosition(64),
                    rate,
                    tempo,
                    [row]
                )
                .is_err()
            );
        }
        assert!(
            recorded_note_pattern(
                "Prise".into(),
                TransportPosition(0),
                TransportPosition(64),
                48000,
                120000,
                std::iter::repeat_n(row, MAX_PATTERN_NOTES + 1)
            )
            .is_err()
        );
        assert!(
            recorded_note_pattern(
                "Prise".into(),
                TransportPosition(0),
                TransportPosition(64),
                48000,
                120000,
                [(60, 100, TransportPosition(50), TransportPosition(70))]
            )
            .is_err()
        );
    }
}
