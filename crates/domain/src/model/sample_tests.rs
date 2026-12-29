use super::*;

fn beats(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn asset(id: u64, hash: u64, frames: u64) -> MediaAsset {
    let hash = format!("{hash:064x}");
    MediaAsset::new(
        AssetId::new(id),
        hash.clone(),
        format!("media/{hash}.wav"),
        8000,
        2,
        SourceFrame(frames),
    )
    .unwrap()
}
fn pad(note: u8, asset: MediaAsset) -> DrumPadImport {
    DrumPadImport {
        note,
        name: format!("Pad {note}"),
        asset,
        params: SampleParameters {
            root_key: note,
            ..SampleParameters::default()
        },
    }
}

#[test]
fn sampler_and_rack_share_immutable_asset_but_have_one_track_pattern_and_stable_pad_ids() {
    let mut document = ProjectDocument::new("Samples");
    let sampler = document
        .create_sampler_clip(
            asset(u64::MAX, 7, 4),
            "Sampler".into(),
            BeatTime::ZERO,
            beats(4),
            SampleParameters::default(),
        )
        .unwrap();
    document
        .add_note(sampler, 60, 97, BeatTime::from_ticks(137), beats(1))
        .unwrap();
    let copy = document.duplicate_clip(sampler, beats(4)).unwrap();
    assert_ne!(
        document.pattern_for_clip(sampler).unwrap().id(),
        document.pattern_for_clip(copy).unwrap().id()
    );
    let rack = document
        .create_drum_rack_clip(
            vec![pad(36, asset(0, 7, 4)), pad(38, asset(99, 7, 4))],
            "Rack".into(),
            BeatTime::ZERO,
            beats(4),
        )
        .unwrap();
    assert_eq!(document.assets.len(), 1);
    assert_eq!(document.tracks.len(), 2);
    assert!(
        document
            .tracks
            .iter()
            .all(|t| t.kind == TrackKind::Instrument)
    );
    let sampler_device = document
        .track(document.placement(sampler).unwrap().track())
        .unwrap()
        .device()
        .unwrap();
    let rack_device = document
        .track(document.placement(rack).unwrap().track())
        .unwrap()
        .device()
        .unwrap();
    let DeviceKind::DrumRack(pads) = document.device(rack_device).unwrap().kind() else {
        panic!("rack");
    };
    assert_ne!(pads[0].id(), pads[1].id());
    assert!(
        pads.iter()
            .all(|p| p.program().asset() == document.assets[0].id())
    );
    let target = pads[0].id();
    let before = document.clone();
    let params = SampleParameters {
        root_key: 72,
        gain: 0.37,
        pan: -0.4,
        looping: true,
        ..SampleParameters::default()
    };
    document
        .set_sampler_parameters(sampler_device, params)
        .unwrap();
    document
        .set_drum_pad_parameters(rack_device, target, params)
        .unwrap();
    assert_eq!(document.next_id, before.next_id);
    assert_eq!(document.patterns(), before.patterns());
    assert_eq!(document.clips(), before.clips());
    assert_eq!(document.assets(), before.assets());
    let DeviceKind::DrumRack(pads) = document.device(rack_device).unwrap().kind() else {
        panic!("rack");
    };
    let DeviceKind::DrumRack(old_pads) = before.device(rack_device).unwrap().kind() else {
        panic!("rack");
    };
    assert_eq!(
        (
            pads[0].id(),
            pads[0].note(),
            pads[0].name(),
            pads[0].program().asset()
        ),
        (
            old_pads[0].id(),
            old_pads[0].note(),
            old_pads[0].name(),
            old_pads[0].program().asset()
        )
    );
    assert_eq!(pads[1], old_pads[1]);
    assert_eq!(pads[0].program().params(), params);
    document.validate().unwrap();
}

#[test]
fn invalid_batch_dimensions_metadata_and_parameters_are_atomic() {
    let mut document = ProjectDocument::new("Atomic samples");
    document
        .create_sampler_clip(
            asset(0, 1, 4),
            "Source".into(),
            BeatTime::ZERO,
            beats(4),
            SampleParameters::default(),
        )
        .unwrap();
    let before = document.clone();
    for pads in [
        vec![],
        (0..17).map(|n| pad(n, asset(0, 2, 4))).collect(),
        vec![pad(36, asset(0, 2, 4)), pad(36, asset(0, 3, 4))],
        vec![pad(36, asset(0, 2, 4)), pad(38, asset(0, 1, 5))],
        vec![pad(36, asset(0, 2, 4)), pad(38, asset(0, 2, 5))],
        vec![pad(128, asset(0, 2, 4))],
        vec![DrumPadImport {
            name: "é".repeat(33),
            ..pad(36, asset(0, 2, 4))
        }],
        vec![DrumPadImport {
            params: SampleParameters {
                gain: f32::NAN,
                ..SampleParameters::default()
            },
            ..pad(36, asset(0, 2, 4))
        }],
    ] {
        assert!(
            document
                .create_drum_rack_clip(pads, "Bad".into(), BeatTime::ZERO, beats(4))
                .is_err()
        );
        assert_eq!(document, before);
    }
    for source in [asset(0, 2, 1), asset(0, 2, 480_001), asset(0, 1, 5)] {
        assert!(
            document
                .create_sampler_clip(
                    source,
                    "Bad".into(),
                    BeatTime::ZERO,
                    beats(4),
                    SampleParameters::default()
                )
                .is_err()
        );
        assert_eq!(document, before);
    }
    for (start, length) in [
        (BeatTime::from_ticks(-1), beats(4)),
        (BeatTime::ZERO, BeatTime::ZERO),
        (BeatTime::ZERO, BeatTime::from_ticks(i64::MAX)),
    ] {
        assert!(
            document
                .create_sampler_clip(
                    asset(0, 2, 4),
                    "Bad".into(),
                    start,
                    length,
                    SampleParameters::default()
                )
                .is_err()
        );
        assert_eq!(document, before);
    }
    // Validate every existing asset of a hash, not just the first matching row.
    let mut conflicting = before.clone();
    let id = AssetId::new(conflicting.next());
    conflicting.assets.push(asset(id.get(), 1, 5));
    conflicting.validate().unwrap();
    let before = conflicting.clone();
    assert!(
        conflicting
            .create_sampler_clip(
                asset(0, 1, 4),
                "Bad".into(),
                BeatTime::ZERO,
                beats(4),
                SampleParameters::default()
            )
            .is_err()
    );
    assert_eq!(conflicting, before);
}

#[test]
fn sample_setters_reject_wrong_device_foreign_pad_and_each_invalid_scalar_without_mutation() {
    let mut document = ProjectDocument::new("Type guards");
    document
        .create_instrument_clip(
            "Synth".into(),
            BeatTime::ZERO,
            beats(4),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .create_sampler_clip(
            asset(0, 1, 4),
            "Sampler".into(),
            BeatTime::ZERO,
            beats(4),
            SampleParameters::default(),
        )
        .unwrap();
    for _ in 0..2 {
        document
            .create_drum_rack_clip(
                vec![pad(36, asset(0, 1, 4))],
                "Rack".into(),
                BeatTime::ZERO,
                beats(4),
            )
            .unwrap();
    }
    let synth = document.devices[0].id;
    let sampler = document.devices[1].id;
    let rack = document.devices[2].id;
    let DeviceKind::DrumRack(pads) = &document.devices[2].kind else {
        panic!("rack");
    };
    let target = pads[0].id();
    let DeviceKind::DrumRack(pads) = &document.devices[3].kind else {
        panic!("rack");
    };
    let foreign = pads[0].id();
    let before = document.clone();
    for id in [DeviceId::new(0), DeviceId::new(u64::MAX), synth, rack] {
        assert!(
            document
                .set_sampler_parameters(id, SampleParameters::default())
                .is_err()
        );
        assert_eq!(document, before);
    }
    for (id, pad) in [
        (synth, target),
        (sampler, target),
        (rack, foreign),
        (rack, PadId::new(0)),
        (DeviceId::new(0), target),
    ] {
        assert!(
            document
                .set_drum_pad_parameters(id, pad, SampleParameters::default())
                .is_err()
        );
        assert_eq!(document, before);
    }
    for id in [sampler, rack] {
        assert!(
            document
                .set_synth_parameters(id, SynthParameters::default())
                .is_err()
        );
        assert_eq!(document, before);
    }
    for (index, (low, high)) in [
        (0.49, 5000.5),
        (0.49, 10000.5),
        (-0.001, 1.001),
        (-1.001, 1.001),
    ]
    .into_iter()
    .enumerate()
    {
        for value in [low, high, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut params = SampleParameters::default();
            *match index {
                0 => &mut params.attack_ms,
                1 => &mut params.release_ms,
                2 => &mut params.gain,
                _ => &mut params.pan,
            } = value;
            assert!(document.set_sampler_parameters(sampler, params).is_err());
            assert!(
                document
                    .set_drum_pad_parameters(rack, target, params)
                    .is_err()
            );
            assert_eq!(document, before);
        }
    }
    let params = SampleParameters {
        root_key: 128,
        ..SampleParameters::default()
    };
    assert!(document.set_sampler_parameters(sampler, params).is_err());
    assert_eq!(document, before);
}

#[test]
fn invalid_pad_ids_mappings_and_sample_references_cannot_be_validated() {
    let mut document = ProjectDocument::new("Untrusted");
    let clip = document
        .create_drum_rack_clip(
            vec![pad(36, asset(0, 1, 4)), pad(38, asset(0, 1, 4))],
            "Rack".into(),
            BeatTime::ZERO,
            beats(4),
        )
        .unwrap();
    document
        .add_note(clip, 36, 127, BeatTime::ZERO, beats(1))
        .unwrap();
    let note_id = document.pattern_for_clip(clip).unwrap().notes()[0]
        .id()
        .get();
    for case in 0..11 {
        let mut parsed = document.clone();
        let DeviceKind::DrumRack(pads) = &mut parsed.devices[0].kind else {
            panic!("rack");
        };
        match case {
            0 => pads.clear(),
            1 => pads[0].id = PadId::new(0),
            2 => pads[0].id = PadId::new(note_id),
            3 => pads[1].id = pads[0].id,
            4 => pads[0].id = PadId::new(parsed.next_id),
            5 => pads[1].note = 36,
            6 => pads[0].note = 128,
            7 => pads[0].program.asset = AssetId::new(999),
            8 => pads[0].name = "x".repeat(65),
            9 => parsed.assets[0].frames = SourceFrame(1),
            _ => pads[0].program.params.gain = f32::NAN,
        }
        assert!(parsed.validate().is_err(), "case {case}");
    }
}

#[test]
fn creation_reserves_all_ids_and_reuses_media_at_the_asset_capacity() {
    let mut document = ProjectDocument::new("Capacity");
    document.next_id = u64::MAX - 11;
    let before = document.clone();
    assert!(
        document
            .create_sampler_clip(
                asset(0, 1, 4),
                "Bad".into(),
                BeatTime::ZERO,
                beats(4),
                SampleParameters::default()
            )
            .is_err()
    );
    assert!(
        document
            .create_drum_rack_clip(
                vec![pad(36, asset(0, 1, 4))],
                "Bad".into(),
                BeatTime::ZERO,
                beats(4)
            )
            .is_err()
    );
    assert_eq!(document, before);
    let mut document = ProjectDocument::new("Media capacity");
    for n in 0..MAX_CLIPS {
        let id = document.next();
        document.assets.push(asset(id, n as u64, 4));
    }
    document.validate().unwrap();
    document
        .create_sampler_clip(
            asset(0, 0, 4),
            "Existing".into(),
            BeatTime::ZERO,
            beats(4),
            SampleParameters::default(),
        )
        .unwrap();
    assert_eq!(document.assets.len(), MAX_CLIPS);
    let before = document.clone();
    assert!(
        document
            .create_sampler_clip(
                asset(0, u64::MAX, 4),
                "Fresh".into(),
                BeatTime::ZERO,
                beats(4),
                SampleParameters::default()
            )
            .is_err()
    );
    assert_eq!(document, before);
}
