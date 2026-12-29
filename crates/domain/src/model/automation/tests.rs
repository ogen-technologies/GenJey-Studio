use super::*;
use studio_realtime_contracts::{EffectProgram, LaunchQuantization};

fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}

fn audio() -> (ProjectDocument, ClipId, TrackId) {
    let mut d = ProjectDocument::new("Enveloppes");
    let hash = "b".repeat(64);
    let asset = MediaAsset::new(
        AssetId::new(123),
        hash.clone(),
        format!("media/{hash}.wav"),
        44100,
        2,
        SourceFrame(88200),
    )
    .unwrap();
    let clip = d.import_audio(asset, "A".into(), beat(2)).unwrap();
    let track = d.placement(clip).unwrap().track();
    (d, clip, track)
}

fn point(n: i64, value: f32) -> AutomationPointInput {
    AutomationPointInput {
        id: None,
        position: beat(n),
        value,
    }
}

fn local(track: TrackId, clip: ClipId) -> ParameterAddress {
    ParameterAddress::ClipControl {
        track,
        clip,
        parameter: TrackControlParameter::Gain,
    }
}

fn curve(d: &mut ProjectDocument, track: TrackId, clip: ClipId, shape: AutomationInterpolation) {
    d.set_automation(
        local(track, clip),
        true,
        shape,
        vec![point(0, 0.1), point(1, 0.7), point(3, 0.5), point(4, 1.)],
    )
    .unwrap();
}

fn lane(d: &ProjectDocument, clip: ClipId) -> &AutomationLane {
    d.automation()
        .iter()
        .find(|l| l.address().clip() == Some(clip))
        .unwrap()
}

fn sample(points: &[(i64, f32)], shape: AutomationInterpolation, n: i64) -> f32 {
    let next = points.partition_point(|p| p.0 <= n);
    if next == 0 {
        return points[0].1;
    }
    let (a, v) = points[next - 1];
    if next == points.len() || shape == AutomationInterpolation::Step {
        return v;
    }
    let (b, w) = points[next];
    v + (w - v) * (n - a) as f32 / (b - a) as f32
}

#[test]
fn clip_cut_preserves_ramp_or_step_even_at_non_integral_source_boundaries() {
    for shape in [
        AutomationInterpolation::Step,
        AutomationInterpolation::Linear,
    ] {
        let (mut d, clip, track) = audio();
        curve(&mut d, track, clip, shape);
        d.set_audio_timing(clip, 1_187_656, None, None).unwrap();
        d.set_tempo_preserving_audio(137_125).unwrap();
        let forward = lane(&d, clip).frame_points(&d, 48000);
        let end = audio_output_frame(88200, 44100, 48000, 1_187_656);
        for reverse in [false, true] {
            let mut project = d.clone();
            project.set_clip_properties(clip, 1.0, reverse).unwrap();
            let right = project
                .split_clip(clip, BeatTime::from_ticks(2 * TICKS_PER_BEAT + 73))
                .unwrap();
            let l = lane(&project, clip);
            let r = lane(&project, right);
            assert_ne!(l.id(), r.id());
            assert!(
                l.points()
                    .iter()
                    .zip(r.points())
                    .all(|(a, b)| a.id() != b.id())
            );
            let frames = project.clip(clip).unwrap().source_length().unwrap().0;
            let split = if reverse {
                end - audio_output_frame(88200 - frames as i64, 44100, 48000, 1_187_656)
            } else {
                audio_output_frame(frames as i64, 44100, 48000, 1_187_656)
            };
            let left = l.frame_points(&project, 48000);
            let right = r.frame_points(&project, 48000);
            for n in 0..end {
                let actual = if n < split {
                    sample(&left, shape, n)
                } else {
                    sample(&right, shape, n - split)
                };
                let expected = sample(&forward, shape, if reverse { end - 1 - n } else { n });
                assert!(
                    (actual - expected).abs() < 2e-7,
                    "{shape:?} at {n} reversed={reverse}"
                );
            }
            project.validate().unwrap();
        }
    }
}

#[test]
fn trim_and_visible_edit_keep_hidden_anchors_through_extension_and_retiming() {
    let (mut d, clip, track) = audio();
    curve(&mut d, track, clip, AutomationInterpolation::Linear);
    let original = lane(&d, clip).clone();
    d.trim_clip(clip, beat(1), beat(1)).unwrap();
    assert_eq!(lane(&d, clip).points()[0].position(), beat(-1));
    let mut updated = point(0, 0.3);
    updated.id = Some(original.points()[1].id());
    d.set_automation(
        local(track, clip),
        true,
        AutomationInterpolation::Linear,
        vec![updated, point(2, 0.6)],
    )
    .unwrap();
    d.set_audio_timing(clip, 1_250_000, None, None).unwrap();
    d.set_clip_properties(clip, 1., true).unwrap();
    d.set_tempo_preserving_audio(120_001).unwrap();
    d.set_tempo_preserving_audio(120_000).unwrap();
    d.set_audio_timing(clip, 1_000_000, None, None).unwrap();
    d.set_clip_properties(clip, 1., false).unwrap();
    d.resize_audio_clip(clip, beat(-1), beat(-1)).unwrap();
    let now = lane(&d, clip).points();
    assert_eq!(now[0], original.points()[0]);
    assert_eq!(now[3], original.points()[3]);
    assert_eq!(now[1].id(), original.points()[1].id());
    assert_eq!(now[1].value(), 0.3);
    assert_eq!(now[2].source_frame(), Some(SourceFrame(66150)));
    d.validate().unwrap();
}

#[test]
fn independent_clipboard_linked_launcher_and_track_copies_renew_point_ids() {
    let (mut d, clip, track) = audio();
    curve(&mut d, track, clip, AutomationInterpolation::Step);
    let scene = d
        .create_scene("Intro".into(), LaunchQuantization::Immediate)
        .unwrap();
    let slot = d.duplicate_clip_to_launcher(clip, track, scene).unwrap();
    let slot_clip = d.launcher_slot(slot).unwrap().clip().unwrap();
    let linked = d.duplicate_clip_linked(clip, beat(8)).unwrap();
    let duplicate = d.duplicate_track(track).unwrap();
    assert_eq!(d.automation().len(), 6);
    assert_eq!(
        d.automation()
            .iter()
            .filter(|l| l.address().track() == duplicate)
            .count(),
        3
    );
    d.move_clip_to_track(linked, duplicate, beat(9)).unwrap();
    assert_eq!(lane(&d, linked).address().track(), duplicate);
    let pasted = d.clone();
    d.remove_clip(clip).unwrap();
    d.paste_selection(&pasted, &[clip], beat(0)).unwrap();
    assert!(
        d.automation()
            .iter()
            .all(|l| l.address().clip() != Some(clip))
    );
    assert_eq!(d.automation().len(), 6);
    d.clear_launcher_slot(slot).unwrap();
    assert!(!d.has_clip_automation(slot_clip));
    d.remove_scene(scene).unwrap();
    assert_eq!(d.automation().len(), 4);
    d.remove_track(duplicate).unwrap();
    assert_eq!(d.automation().len(), 1);
    let new = &d.automation()[0];
    assert_ne!(new.id(), lane(&pasted, clip).id());
    assert_eq!(
        new.frame_points(&d, 44100),
        lane(&pasted, clip).frame_points(&pasted, 44100)
    );
    d.validate().unwrap();
}

#[test]
fn copied_insert_automation_uses_device_identity_and_survives_reordering() {
    let (mut d, clip, track) = audio();
    curve(&mut d, track, clip, AutomationInterpolation::Linear);
    let filter = EffectProgram::LowPass { cutoff_hz: 1200. };
    let fx = d.add_effect(track, filter).unwrap();
    let second = d.add_effect(track, filter).unwrap();
    let address = |track, device| ParameterAddress::EffectControl {
        track,
        device,
        parameter: EffectControlParameter::CutoffHz,
    };
    d.set_automation(
        address(track, fx),
        true,
        AutomationInterpolation::Linear,
        vec![point(0, 350.), point(2, 10_000.)],
    )
    .unwrap();
    d.move_effect(track, second, Some(fx)).unwrap();
    let copy = d.isolate_audio_clip(clip).unwrap();
    assert_eq!(lane(&d, clip).address().track(), copy);
    let copied_fx = d.track(copy).unwrap().effects()[1];
    let original = d
        .automation()
        .iter()
        .find(|l| l.address() == address(track, fx))
        .unwrap();
    let copied = d
        .automation()
        .iter()
        .find(|l| l.address() == address(copy, copied_fx))
        .unwrap();
    assert_ne!(original.id(), copied.id());
    assert_eq!(
        original.frame_points(&d, 48000),
        copied.frame_points(&d, 48000)
    );
    let before = d.clone();
    assert!(
        d.set_effect(
            fx,
            EffectProgram::Drive {
                amount: 2.,
                mix: 1.
            },
            false
        )
        .is_err()
    );
    assert_eq!(d, before);
    d.remove_effect(track, fx).unwrap();
    assert_eq!(d.automation().len(), 2);
    assert!(d.automation().iter().all(|l| l.address().track() == copy));
    d.validate().unwrap();
}

#[test]
fn stale_targets_range_errors_and_collapsed_source_points_are_atomic() {
    let (mut d, clip, track) = audio();
    let other = d.create_audio_track("B".into()).unwrap();
    let fx = d
        .add_effect(
            track,
            EffectProgram::Drive {
                amount: 2.,
                mix: 1.,
            },
        )
        .unwrap();
    let mix = |track, parameter| ParameterAddress::EffectControl {
        track,
        device: fx,
        parameter,
    };
    let before = d.clone();
    let close = AutomationPointInput {
        position: BeatTime::from_ticks(1),
        ..point(0, 0.3)
    };
    for (address, points) in [
        (local(other, clip), vec![point(0, 0.3)]),
        (local(track, clip), vec![point(5, 0.3)]),
        (local(track, clip), vec![point(0, 0.4), close]),
        (mix(other, EffectControlParameter::Mix), vec![point(0, 0.8)]),
        (
            mix(track, EffectControlParameter::EqGainDb),
            vec![point(0, 0.5)],
        ),
        (mix(track, EffectControlParameter::Mix), vec![point(0, 1.1)]),
    ] {
        assert!(
            d.set_automation(address, true, AutomationInterpolation::Linear, points)
                .is_err()
        );
        assert_eq!(d, before);
    }
    curve(&mut d, track, clip, AutomationInterpolation::Step);
    let mut bad = d.clone();
    bad.automation[0].points[0].source_frame = Some(SourceFrame(31));
    assert!(bad.validate().is_err());
    d.automation[0].points[0].source_frame = None;
    assert!(d.validate().is_err());
}

#[test]
fn each_internal_insert_has_a_bounded_physical_automation_value() {
    use EffectControlParameter::*;
    for (effect, parameter, base) in [
        (EffectProgram::LowPass { cutoff_hz: 2000. }, CutoffHz, 2000.),
        (
            EffectProgram::ParametricEq {
                frequency_hz: 1200.,
                q: 1.0,
                gain_db: -6.,
            },
            EqGainDb,
            -6.,
        ),
        (
            EffectProgram::Compressor {
                threshold_db: -24.,
                ratio: 2.,
                attack_ms: 5.,
                release_ms: 80.,
                makeup_db: 0.,
                lookahead_ms: 0.,
                mix: 1.,
            },
            ThresholdDb,
            -24.,
        ),
        (
            EffectProgram::Drive {
                amount: 4.,
                mix: 0.3,
            },
            Mix,
            0.3,
        ),
        (
            EffectProgram::Delay {
                time_ms: 100.,
                feedback: 0.3,
                mix: 0.2,
            },
            Mix,
            0.2,
        ),
        (
            EffectProgram::Reverb {
                room_size: 0.3,
                damping: 0.5,
                mix: 0.2,
            },
            Mix,
            0.2,
        ),
    ] {
        assert_eq!(effect.automation_parameter(), parameter);
        assert_eq!(effect.automation_value(), base);
        let (min, max) = parameter.range();
        assert!(parameter.valid_value(base));
        assert!(parameter.valid_value(min));
        assert!(parameter.valid_value(max));
        assert!(!parameter.valid_value(max + 1.));
        assert!(!parameter.valid_value(f32::NAN));
    }
}

#[test]
fn automation_capacity_failure_rolls_back_cut_and_copy_including_ids() {
    let (mut d, clip, track) = audio();
    for parameter in [TrackControlParameter::Gain, TrackControlParameter::Pan] {
        d.set_automation(
            ParameterAddress::ClipControl {
                track,
                clip,
                parameter,
            },
            true,
            AutomationInterpolation::Linear,
            vec![point(0, 0.2)],
        )
        .unwrap();
    }
    for i in 1..MAX_AUTOMATION_LANES / 2 {
        d.duplicate_clip(clip, beat(5 * i as i64)).unwrap();
    }
    assert_eq!(d.automation().len(), MAX_AUTOMATION_LANES);
    let initial = d.clone();
    assert!(d.duplicate_clip(clip, beat(9)).is_err());
    assert_eq!(d, initial);
    assert!(d.split_clip(clip, beat(1)).is_err());
    assert_eq!(d, initial);
}

#[test]
fn legacy_track_bounds_and_rejection_of_polyphonic_clip_addresses() {
    let mut d = ProjectDocument::new("Notes");
    let clip = d
        .create_instrument_clip("Synth".into(), beat(2), beat(8), SynthParameters::default())
        .unwrap();
    let track = d.placement(clip).unwrap().track();
    let mut last = point(7200, 0.5);
    last.position = BeatTime::from_ticks(last.position.ticks() + 4);
    assert_eq!(last.position.to_frames(192000, 120000), 192000 * 3600);
    let global = ParameterAddress::TrackControl {
        track,
        parameter: TrackControlParameter::Pan,
    };
    d.set_automation(
        global,
        true,
        AutomationInterpolation::Step,
        vec![last.clone()],
    )
    .unwrap();
    last.position = BeatTime::from_ticks(last.position.ticks() + 1);
    assert!(
        d.set_automation(global, true, AutomationInterpolation::Step, vec![last])
            .is_err()
    );
    assert!(
        d.set_automation(
            local(track, clip),
            true,
            AutomationInterpolation::Step,
            vec![point(0, 0.1)]
        )
        .is_err()
    );
    d.validate().unwrap();
}

#[test]
fn comp_copies_keep_instance_gain_envelopes_when_using_shared_takes() {
    let (mut d, clip, track) = audio();
    curve(&mut d, track, clip, AutomationInterpolation::Linear);
    let set = d.create_take_set(clip).unwrap();
    let linked = d.duplicate_clip_linked(clip, beat(12)).unwrap();
    assert_eq!(d.clip(linked).unwrap().take_set(), Some(set));
    let before = lane(&d, clip).clone();
    assert_ne!(before.id(), lane(&d, linked).id());
    d.set_clip_properties(linked, 1., true).unwrap();
    d.remove_automation(local(track, linked)).unwrap();
    assert_eq!(lane(&d, clip), &before);
    d.validate().unwrap();
}
