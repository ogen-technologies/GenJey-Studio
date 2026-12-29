mod support;
use studio_midi_file::{
    BeatTime, ControllerInput,
    ExportPrecision::{Exact, Round},
    ImportPolicy::RejectUnsupported,
    encode_pattern, encode_patterns, parse_smf,
};
use support::*;

fn cc(tick: i64, channel: u8, controller: u8, value: u8) -> ControllerInput {
    ControllerInput {
        position: BeatTime::from_ticks(tick),
        channel,
        controller,
        value,
    }
}

#[test]
fn smf1_parts_preserve_controller_channel_order_and_controller_only_tracks() {
    let mut p = pattern(960000, vec![note(60, 100, 0, 480000)]);
    p.channel = 4;
    p.controllers = vec![
        cc(0, 4, 0, 1),
        cc(100, 4, 64, 127),
        cc(100, 4, 64, 63),
        cc(480000, 4, 64, 125),
        cc(960000, 4, 64, 0),
    ];
    let mut q = pattern(800, vec![]);
    q.channel = 15;
    q.controllers = vec![cc(100, 15, 127, 0), cc(200, 15, 1, 127)];
    let encoded = encode_patterns(&[p.clone(), q.clone()], Exact, 120000, (7, 8), &flag()).unwrap();
    assert_eq!(&encoded.bytes[8..12], &[0, 1, 0, 2]);
    assert!(
        encoded
            .bytes
            .windows(8)
            .any(|s| s == [1, 0xb4, 64, 127, 0, 0xb4, 64, 63])
    );
    assert_eq!(encoded.report.controller_count, 7);
    let parsed = parse_smf(&encoded.bytes, RejectUnsupported, &flag()).unwrap();
    assert_eq!(parsed.report.tempo_events, 1);
    assert_eq!(parsed.report.signature_events, 1);
    assert_eq!(parsed.patterns.len(), 2);
    for (restored, source) in parsed.patterns.iter().zip([p, q]) {
        assert_eq!(restored.channel, source.channel);
        assert_eq!(restored.length, source.length);
        assert_eq!(restored.notes, source.notes);
        assert_eq!(restored.controllers, source.controllers);
    }
}

#[test]
fn smf0_remaps_primary_channel_rounds_controller_positions_and_rejects_merges() {
    let mut p = pattern(1000, vec![note(60, 100, 0, 1000)]);
    p.channel = 7;
    p.controllers = vec![cc(149, 7, 64, 127), cc(150, 7, 64, 0)];
    assert!(encode_pattern(&p, spec(Exact), &flag()).is_err());
    let encoded = encode_pattern(&p, spec(Round), &flag()).unwrap();
    assert_eq!(encoded.report.rounded_positions, 2);
    assert_eq!(encoded.report.max_error_ticks, 50);
    let parsed = parse_smf(&encoded.bytes, RejectUnsupported, &flag()).unwrap();
    assert_eq!(
        parsed.patterns[0].controllers,
        [cc(100, 0, 64, 127), cc(200, 0, 64, 0)]
    );
    for invalid in [
        cc(200, 0, 64, 0),
        cc(200, 16, 64, 0),
        cc(200, 7, 128, 0),
        cc(200, 7, 64, 128),
        cc(100, 7, 64, 0),
        cc(1001, 7, 64, 0),
    ] {
        p.controllers.push(invalid);
        assert!(encode_pattern(&p, spec(Round), &flag()).is_err());
        p.controllers.pop();
    }
}

#[test]
fn smf0_running_status_carries_all_cc_without_conflating_channels() {
    let mut t = Vec::new();
    event(&mut t, 0, &[0xb5, 64, 120]);
    event(&mut t, 1, &[64, 60]);
    event(&mut t, 0, &[0xb1, 64, 66]);
    eot(&mut t, 1);
    let parsed = parse_smf(&smf(0, 480, &[t]), RejectUnsupported, &flag()).unwrap();
    assert_eq!(parsed.patterns.len(), 2);
    assert_eq!(parsed.patterns[0].controllers, [cc(2000, 1, 64, 66)]);
    assert_eq!(
        parsed.patterns[1].controllers,
        [cc(0, 5, 64, 120), cc(2000, 5, 64, 60)]
    );
}
