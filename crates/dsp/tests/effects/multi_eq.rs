//! Exercise the real DSP and the common RT heap observer.
use super::*;
use studio_dsp::{EqPreview, clear_eq_preview, set_eq_preview};
use studio_realtime_contracts::{EQ_BANDS, EqBand, EqShape, RtProcessor};

fn point(shape: EqShape, gain_db: f32) -> EqBand {
    EqBand {
        shape,
        frequency_hz: 1000.0,
        gain_db,
        q: std::f32::consts::FRAC_1_SQRT_2,
        enabled: true,
    }
}

fn one(band: EqBand) -> EffectProgram {
    let mut bands = [None; EQ_BANDS];
    bands[0] = Some(band);
    EffectProgram::MultiEq { bands }
}

pub(super) fn seven_points() -> EffectProgram {
    use EqShape::*;
    let forms = [LowShelf, Bell, Bell, LowPass, Notch, HighPass, HighShelf];
    let freqs = [170., 350., 970., 18_000., 6400., 40., 12_000.];
    EffectProgram::MultiEq {
        bands: std::array::from_fn(|i| {
            Some(EqBand {
                frequency_hz: freqs[i],
                ..point(forms[i], 4.)
            })
        }),
    }
}

fn stereo(left_hz: f64, right_hz: f64) -> Vec<[f32; 2]> {
    (0..14400)
        .map(|i| {
            let w = std::f64::consts::TAU * f64::from(i) / f64::from(RATE);
            [left_hz, right_hz].map(|f| (0.05 * (w * f).sin()) as f32)
        })
        .collect()
}

fn gain(program: EffectProgram, left_hz: f64, right_hz: f64) -> [f64; 2] {
    let input = stereo(left_hz, right_hz);
    let output = render(program, &input, 157);
    [0, 1].map(|ch| {
        let energy = |x: &[[f32; 2]]| {
            x[4800..]
                .iter()
                .map(|s| f64::from(s[ch]).powi(2))
                .sum::<f64>()
        };
        10. * (energy(&output) / energy(&input)).log10()
    })
}

#[test]
fn multi_eq_all_seven_bands_add_in_db_and_bypass_independently() {
    let band = point(EqShape::Bell, 1.);
    let mut bands = [Some(band); EQ_BANDS];
    let assert_gain = |bands, expected: f64| {
        let [center, remote] = gain(EffectProgram::MultiEq { bands }, 1000., 12_000.);
        assert!((center - expected).abs() < 0.001, "{center} dB");
        assert!(remote.abs() < 0.1);
    };
    assert_gain(bands, 7.);
    bands[2] = Some(EqBand {
        enabled: false,
        ..band
    });
    bands[3] = None;
    assert_gain(bands, 5.);
    let input = stereo(1000., 2000.);
    let neutral = EffectProgram::MultiEq {
        bands: [None; EQ_BANDS],
    };
    assert_eq!(render(neutral, &input, 173), input);
    assert_eq!(
        prepare_effect(RATE, neutral).unwrap().automated_tail_frames,
        0
    );
}

#[test]
fn multi_eq_cutoffs_notch_and_shelves_match_their_acoustic_response() {
    use EqShape::*;
    for (shape, lo, hi) in [(LowShelf, 12., 0.), (HighShelf, 0., 12.)] {
        let p = one(point(shape, 12.));
        let [bass, treble] = gain(p, 100., 12000.);
        assert!((bass - lo).abs() < 0.02 && (treble - hi).abs() < 0.02);
        let [center, _] = gain(p, 1000., 100.);
        assert!((center - 6.).abs() < 0.001);
    }
    for (shape, stop) in [(HighPass, 0), (LowPass, 1)] {
        let p = one(point(shape, 24.));
        let db = gain(p, 100., 12000.);
        assert!(db[stop] < -39. && db[1 - stop].abs() < 0.01);
        let [center, _] = gain(p, 1000., 100.);
        assert!((center + 3.0103).abs() < 0.001);
    }
    let [center, bass] = gain(one(point(Notch, -24.)), 1000., 100.);
    assert!(center < -100. && bass.abs() < 0.2);
}

#[test]
fn multi_eq_first_bell_preserves_legacy_pcm_automation_and_tail_across_conversion() {
    let band = point(EqShape::Bell, 8.35);
    let old = EffectProgram::ParametricEq {
        frequency_hz: band.frequency_hz,
        q: band.q,
        gain_db: band.gain_db,
    };
    let new = one(band);
    let input = stereo(1100., 81.);
    let control: Vec<_> = (0..input.len())
        .map(|i| (i % 2049) as f32 * (48. / 2048.) - 24.)
        .collect();
    let reference = render(old, &input, 137);
    assert_eq!(render(new, &input, 512), reference);
    assert_eq!(
        automation::run(new, &input, &control, None, &[73, 512, 1]),
        automation::run(old, &input, &control, None, &[183])
    );
    let mut legacy = prepare_effect(RATE, old).unwrap();
    let mut modern = prepare_effect(RATE, new).unwrap();
    assert_eq!(modern.tail_frames, legacy.tail_frames);
    assert_eq!(modern.automated_tail_frames, legacy.automated_tail_frames);
    let mut left = input.iter().map(|x| x[0]).collect::<Vec<_>>();
    let mut right = input.iter().map(|x| x[1]).collect::<Vec<_>>();
    for (i, (l, r)) in left.chunks_mut(257).zip(right.chunks_mut(257)).enumerate() {
        let (current, previous) = if i % 2 == 0 {
            (&mut legacy, &mut modern)
        } else {
            (&mut modern, &mut legacy)
        };
        if i > 0 {
            assert!(rt_scope(|| current
                .processor
                .take_tail(&mut *previous.processor)));
        }
        let status = rt_scope(|| {
            current
                .processor
                .process(&context(), &mut AudioBlock { left: l, right: r }, &[])
        });
        assert_eq!(status, ProcessStatus::Ok);
    }
    assert!(
        left.into_iter()
            .zip(right)
            .zip(reference)
            .all(|((a, b), s)| [a, b] == s)
    );
}

#[test]
fn multi_eq_automation_never_changes_a_different_slot() {
    let input = stereo(100., 1800.);
    let values = vec![24.; input.len()];
    let active = point(EqShape::Bell, -7.);
    for first in [
        None,
        Some(EqBand {
            enabled: false,
            ..active
        }),
        Some(point(EqShape::HighPass, 3.)),
    ] {
        let mut bands = [None; EQ_BANDS];
        bands[0] = first;
        bands[4] = Some(active);
        let p = EffectProgram::MultiEq { bands };
        let effect = prepare_effect(RATE, p).unwrap();
        assert_eq!(effect.automated_tail_frames, effect.tail_frames);
        assert!(effect.memory_bytes < 4096);
        assert_eq!(
            automation::run(p, &input, &values, None, &[71, 137]),
            render(p, &input, 300)
        );
    }
    for shape in [EqShape::LowShelf, EqShape::HighShelf] {
        let flat = one(point(shape, 0.));
        let p = prepare_effect(RATE, flat).unwrap();
        assert_eq!(p.tail_frames, 0);
        assert!(p.automated_tail_frames > 0);
        assert_eq!(
            automation::run(flat, &input, &values, None, &[71, 137]),
            render(one(point(shape, 24.)), &input, 300)
        );
    }
}

#[test]
fn multi_eq_extreme_parameters_are_finite_and_block_independent() {
    let mut impulse = vec![[0.; 2]; 6001];
    impulse[0] = [0.1, -0.2];
    let input = stereo(1000., 11500.);
    let values: Vec<_> = (0..input.len())
        .map(|i| if (i / 7) % 2 == 0 { -24. } else { 24. })
        .collect();
    let p = seven_points();
    let varied = automation::run(p, &input, &values, None, &[7, 257, 1536]);
    assert!(
        varied
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() < 50.)
    );
    assert_eq!(varied, automation::run(p, &input, &values, None, &[1]));
    for rate in [8000, 384000] {
        for (freq, q) in [(20., 18.), (20000., 0.1)] {
            let EffectProgram::MultiEq { mut bands } = p else {
                unreachable!()
            };
            for band in bands.iter_mut().flatten() {
                band.gain_db = 24.;
                band.q = q;
                band.frequency_hz = freq;
            }
            let program = EffectProgram::MultiEq { bands };
            let fx = prepare_effect(rate, program).unwrap();
            assert_eq!(fx.latency_frames, 0);
            assert!(fx.tail_frames > 0 && fx.tail_frames <= fx.automated_tail_frames);
            assert!(fx.automated_tail_frames <= 8 * u64::from(rate));
            let out = render_mix(rate, program, &impulse, None, 137);
            assert!(out.iter().flatten().all(|v| v.is_finite()));
            assert_eq!(out, render_mix(rate, program, &impulse, None, 4096));
        }
    }
}

fn block(processor: &mut dyn RtProcessor, input: &[[f32; 2]], values: &[f32]) -> Vec<[f32; 2]> {
    let mut left = input.iter().map(|x| x[0]).collect::<Vec<_>>();
    let mut right = input.iter().map(|x| x[1]).collect::<Vec<_>>();
    let status = rt_scope(|| {
        processor.process_automated(
            &context(),
            &mut AudioBlock {
                left: &mut left,
                right: &mut right,
            },
            None,
            values,
        )
    });
    assert_eq!(status, ProcessStatus::Ok);
    left.into_iter().zip(right).map(|(l, r)| [l, r]).collect()
}

#[test]
fn eq_preview_rejects_bad_points_and_incompatible_processors() {
    assert!(std::mem::size_of::<EqPreview>() <= 64);
    let band = point(EqShape::Bell, 6.);
    for bad in [
        EqBand {
            enabled: false,
            ..band
        },
        EqBand { q: 0.09, ..band },
        EqBand {
            gain_db: 24.01,
            ..band
        },
        EqBand {
            frequency_hz: f32::NAN,
            ..band
        },
    ] {
        assert!(EqPreview::new(RATE, 0, bad).is_err());
    }
    assert!(EqPreview::new(7999, 0, band).is_err());
    assert!(EqPreview::new(384001, 0, band).is_err());
    assert!(EqPreview::new(RATE, EQ_BANDS, band).is_err());
    let mut other = prepare_effect(RATE, compressor(0., 1.)).unwrap();
    let change = EqPreview::new(RATE, 0, band).unwrap();
    rt_scope(|| {
        assert!(!set_eq_preview(&mut *other.processor, Some(change)));
        assert!(!set_eq_preview(&mut *other.processor, None));
        clear_eq_preview(&mut *other.processor);
    });
}

#[test]
fn eq_preview_every_slot_matches_the_edited_chain_and_cancel_restores_exact_pcm() {
    let signal = stereo(1037., 3551.);
    let (a, b) = signal[..2048].split_at(1024);
    let base = seven_points();
    let values = [6.8; 2048];
    let reference = automation::run(base, &signal[..2048], &values, None, &[173]);
    for slot in 0..EQ_BANDS {
        let EffectProgram::MultiEq { mut bands } = base else {
            unreachable!()
        };
        let band = EqBand {
            frequency_hz: 1037.,
            q: 3.2,
            ..point(EqShape::Bell, -10.)
        };
        bands[slot] = Some(band);
        let edited = automation::run(
            EffectProgram::MultiEq { bands },
            a,
            if slot == 0 { &[] } else { &values[..1024] },
            None,
            &[79],
        );
        let mut processor = prepare_effect(RATE, base).unwrap().processor;
        let change = EqPreview::new(RATE, slot, band).unwrap();
        let wrong_rate = EqPreview::new(44_100, slot, band).unwrap();
        rt_scope(|| {
            assert!(set_eq_preview(&mut *processor, Some(change)));
            assert!(!set_eq_preview(&mut *processor, Some(wrong_rate)));
        });
        let actual = block(&mut *processor, a, &values[..1024]);
        assert_eq!(actual[0], reference[0]);
        assert_eq!(actual[192..], edited[192..]);
        assert_ne!(actual[192..], reference[192..1024]);
        assert!(rt_scope(|| set_eq_preview(&mut *processor, None)));
        let after = block(&mut *processor, b, &values[1024..]);
        assert_eq!(after[192..], reference[1024 + 192..]);
    }
}

#[test]
fn eq_preview_legacy_preserves_an_unchanged_bell_and_can_add_a_point() {
    let band = EqBand {
        frequency_hz: 70.,
        q: 18.,
        ..point(EqShape::Bell, 20.)
    };
    let legacy = EffectProgram::ParametricEq {
        frequency_hz: band.frequency_hz,
        q: band.q,
        gain_db: band.gain_db,
    };
    let signal = stereo(70., 3000.);
    let reference = render(legacy, &signal[..2048], 257);
    let mut fx = prepare_effect(RATE, legacy).unwrap().processor;
    let _ = block(&mut *fx, &signal[..1024], &[]);
    let same = EqPreview::new(RATE, 0, band).unwrap();
    assert!(rt_scope(|| set_eq_preview(&mut *fx, Some(same))));
    assert_eq!(block(&mut *fx, &signal[1024..2048], &[]), reference[1024..]);
    rt_scope(|| fx.reset());
    let mut bands = [None; EQ_BANDS];
    bands[0] = Some(band);
    let added = point(EqShape::HighShelf, -15.);
    bands[6] = Some(added);
    let expected = render(EffectProgram::MultiEq { bands }, &signal[..2048], 257);
    let edit = EqPreview::new(RATE, 6, added).unwrap();
    assert!(rt_scope(|| set_eq_preview(&mut *fx, Some(edit))));
    assert_eq!(
        block(&mut *fx, &signal[..2048], &[])[192..],
        expected[192..]
    );
}

#[test]
fn eq_preview_rapid_edits_leave_no_history_on_publish_or_tail_transfer() {
    let signal = stereo(81., 1072.);
    let legacy = EffectProgram::ParametricEq {
        frequency_hz: 701.,
        q: 2.,
        gain_db: 7.,
    };
    for base in [legacy, seven_points()] {
        let reference = render(base, &signal[..2048], 257);
        let mut fx = prepare_effect(RATE, base).unwrap();
        let mut next = prepare_effect(RATE, base).unwrap();
        for (i, chunk) in signal[..1024].chunks(16).enumerate() {
            let band = EqBand {
                frequency_hz: if i % 2 == 0 { 20. } else { 20_000. },
                q: 18.,
                ..point(EqShape::HighShelf, 24.)
            };
            let change = EqPreview::new(RATE, i % EQ_BANDS, band).unwrap();
            assert!(rt_scope(|| set_eq_preview(
                &mut *fx.processor,
                Some(change)
            )));
            let out = block(&mut *fx.processor, chunk, &[]);
            assert!(
                out.iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() < 100.)
            );
        }
        assert!(rt_scope(|| next.processor.take_tail(&mut *fx.processor)));
        rt_scope(|| clear_eq_preview(&mut *fx.processor));
        let after = block(&mut *next.processor, &signal[1024..2048], &[]);
        assert_eq!(after, reference[1024..]);
        assert_eq!(
            block(&mut *fx.processor, &signal[..1024], &[]),
            reference[..1024]
        );
    }
}
