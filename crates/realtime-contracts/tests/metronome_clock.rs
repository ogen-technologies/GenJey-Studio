use studio_realtime_contracts::{
    MetronomeControl, MetronomeProgram, MusicalClockError, TransportPosition,
};
#[test]
fn quarter_and_seven_eighth_pulses_have_exact_frames_and_negative_accents() {
    let p = MetronomeProgram::default();
    assert_eq!(p.pulse_frame(1, 48000).unwrap(), TransportPosition(24000));
    assert_eq!(p.pulse_frame(-1, 48000).unwrap(), TransportPosition(-24000));
    let p = MetronomeProgram::new(120000, 7, 8).unwrap();
    assert_eq!(p.pulse_frame(1, 48000).unwrap(), TransportPosition(12000));
    assert!(p.accented(0) && p.accented(7) && p.accented(-7));
    assert!(!p.accented(-1));
    assert_eq!(
        p.pulse_at_or_before(TransportPosition(-1), 48000).unwrap(),
        (-1, TransportPosition(-12000))
    );
}
#[test]
fn pulse_lookup_matches_integer_oracle_across_fractional_tempo_rates_and_negative_times() {
    for rate in [8000, 44100, 48000, 192000] {
        for tempo in [20000, 123456, 300000] {
            for den in [1, 2, 4, 8, 16, 32] {
                let p = MetronomeProgram::new(tempo, 7, den).unwrap();
                for index in -30..30 {
                    let at = p.pulse_frame(index, rate).unwrap();
                    for offset in [-1, 0, 1] {
                        let frame = TransportPosition(at.0 + offset);
                        let (actual, start) = p.pulse_at_or_before(frame, rate).unwrap();
                        let expected = if offset < 0 { index - 1 } else { index };
                        assert_eq!(
                            actual, expected,
                            "Fs{rate} tempo{tempo} den{den} frame{}",
                            frame.0
                        );
                        assert!(start.0 <= frame.0);
                        assert!(p.pulse_frame(actual + 1, rate).unwrap().0 > frame.0);
                    }
                }
            }
        }
    }
}
#[test]
fn invalid_clock_controls_and_unrepresentable_positions_are_explicit() {
    for tempo in [0, 19999, 300001, u32::MAX] {
        assert_eq!(
            MetronomeProgram::new(tempo, 4, 4),
            Err(MusicalClockError::Tempo)
        );
    }
    for (n, d) in [(0, 4), (33, 4), (4, 0), (4, 3), (4, 64)] {
        assert_eq!(
            MetronomeProgram::new(120000, n, d),
            Err(MusicalClockError::Meter)
        );
    }
    let p = MetronomeProgram::default();
    assert_eq!(p.pulse_frame(0, 0), Err(MusicalClockError::Rate));
    assert_eq!(
        p.pulse_frame(i64::MAX, 48000),
        Err(MusicalClockError::Unrepresentable)
    );
    assert_eq!(
        p.pulse_at_or_before(TransportPosition(i64::MAX), 48000),
        Err(MusicalClockError::Unrepresentable)
    );
    assert_eq!(
        MetronomeControl::new(true, 1001),
        Err(MusicalClockError::Level)
    );
    assert!(!MetronomeControl::default().enabled());
    assert_eq!(MetronomeControl::new(true, 1000).unwrap().gain(), 1.0);
}
