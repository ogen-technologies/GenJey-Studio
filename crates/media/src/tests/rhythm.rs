use super::*;
use std::sync::atomic::AtomicBool;

#[test]
fn periodic_attacks_preserve_absolute_phase_and_sub_bin_tempo() {
    let cancel = AtomicBool::new(false);
    for (rate, bpm) in [(8_000, 120), (11_025, 90), (44_100, 128), (48_000, 137)] {
        let sr = rate as usize;
        let mut frames = vec![[0.0; 2]; sr * 5];
        let first = sr / 3 + 17;
        frames[1] = [1., 1.]; // outside the trim
        frames[127] = [0.65, 0.]; // inside the trim, off the pulse
        for i in 0..7 {
            let frame = first + (i * 60 * sr + bpm / 2) / bpm;
            frames[frame] = [0.7, -0.7];
        }
        let (_dir, mut reader) = verified_signal(rate, &frames);
        let estimate = estimate_beats(&mut reader, rate, 79..frames.len(), &cancel).unwrap();
        assert!(
            estimate.bpm_milli.abs_diff(bpm as u32 * 1000) <= 3,
            "{estimate:?}"
        );
        assert_eq!(estimate.first_frame, first as u64);
        assert!((0.7..=1.0).contains(&estimate.confidence));
    }
}

#[test]
fn silence_sparse_peaks_and_stationary_noise_do_not_suggest_a_grid() {
    let cancel = AtomicBool::new(false);
    let mut frames = vec![[0.0; 2]; 4 * 8_000];
    for pass in 0..3 {
        if pass == 1 {
            for i in [3, 4000, 8000] {
                frames[i] = [0.9, 0.9];
            }
        } else if pass == 2 {
            let mut state = 17_u32;
            for x in frames.iter_mut().flatten() {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *x = (state as i32) as f32 / i32::MAX as f32;
            }
        }
        let (_dir, mut reader) = verified_signal(8_000, &frames);
        let outcome = estimate_beats(&mut reader, 8_000, 0..frames.len(), &cancel);
        assert!(outcome.is_err(), "{outcome:?}");
    }
}

#[test]
fn complete_source_bounds_survive_fractional_resampling_without_rounding_twice() {
    let cancel = AtomicBool::new(false);
    // At 125% each exact source endpoint rounds to one frame more than
    // ceil(1.25 * round(source_frames * output_rate / source_rate)).
    for (source_rate, output_rate, source_frames, nominal, min, max) in [
        (44_100, 48_000, 44_196, 48_104, 38_484, 60_131),
        (48_000, 44_100, 4_019, 3_692, 2_954, 4_616),
        (44_100, 96_000, 4_017, 8_744, 6_996, 10_931),
    ] {
        let (_dir, mut reader) = verified_signal(source_rate, &vec![[0.0; 2]; source_frames]);
        for target in [min, max] {
            let output =
                stretch_window(&mut reader, output_rate, 0..nominal, target, &cancel).unwrap();
            assert_eq!(output.len(), target);
            assert!(output.iter().flatten().all(|sample| sample.abs() < 0.00001));
        }
        for target in [min - 1, max + 1] {
            assert!(stretch_window(&mut reader, output_rate, 0..nominal, target, &cancel).is_err());
        }
        // A prefix and an equally sized suffix are still bounded by their
        // own duration. Neither can borrow a frame from the full-file limit.
        let len = nominal - 4;
        for range in [0..len, 4..nominal] {
            for target in [4 * len / 5 - 1, 5 * len / 4 + 1] {
                assert!(
                    stretch_window(&mut reader, output_rate, range.clone(), target, &cancel)
                        .is_err()
                );
            }
        }
    }
}

#[test]
fn subframe_source_can_reach_one_frame_at_maximum_stretch() {
    let cancel = AtomicBool::new(false);
    let (_dir, mut reader) = verified_signal(96_000, &[[0.25, -0.5]]);
    // At 44.1 kHz the nominal endpoint rounds to zero. The reader keeps
    // one available input frame, and the stretched endpoint rounds to one.
    assert_eq!(reader.resampled_frames(44_100, 1_000_000), 0);
    assert_eq!(reader.resampled_frames(44_100, 1_250_000), 1);
    assert_eq!(
        stretch_window(&mut reader, 44_100, 0..1, 1, &cancel).unwrap(),
        [[0.25, -0.5]]
    );
    assert!(stretch_window(&mut reader, 44_100, 0..1, 2, &cancel).is_err());
}

#[test]
fn stretch_preserves_stereo_pitch_duration_and_source_at_both_limits() {
    let cancel = AtomicBool::new(false);
    let samples: Vec<_> = (0..45_000)
        .map(|i| {
            [440., 880.].map(|hz| (std::f32::consts::TAU * hz * i as f32 / 44_100.).sin() * 0.3)
        })
        .collect();
    let (dir, mut reader) = verified_signal(44_100, &samples);
    let path = dir.file("signal.wav");
    let hash = content_hash(&path).unwrap();
    let range = 409..48_409;
    let original = reader
        .resample_window(48_000, range.clone(), &cancel)
        .unwrap();
    assert_eq!(
        stretch_window(&mut reader, 48_000, range.clone(), 48_000, &cancel).unwrap(),
        original
    );
    for target in [38_400, 60_000] {
        let frames = stretch_window(&mut reader, 48_000, range.clone(), target, &cancel).unwrap();
        assert_stereo_tones(&frames, target, 440.);
    }
    assert_eq!(hash, content_hash(&path).unwrap());
    assert_eq!(
        reader.resample_window(48_000, range, &cancel).unwrap(),
        original
    );
}

fn assert_stereo_tones(frames: &[[f32; 2]], target: usize, left_hz: f64) {
    assert_eq!(frames.len(), target);
    assert!(frames.iter().flatten().all(|x| x.is_finite()));
    let mid = &frames[target / 4..3 * target / 4];
    for (c, hz) in [(0, left_hz), (1, left_hz * 2.)] {
        let crossings = mid
            .windows(2)
            .filter(|v| v[0][c] < 0. && v[1][c] >= 0.)
            .count();
        let pitch = crossings as f64 * 48_000. / mid.len() as f64;
        assert!((pitch - hz).abs() < 0.02 * hz, "channel {c} at {pitch} Hz");
        let rms = (mid.iter().map(|v| v[c] * v[c]).sum::<f32>() / mid.len() as f32).sqrt();
        assert!((0.08..0.4).contains(&rms));
    }
}

#[test]
fn independent_pitch_and_combined_stretch_use_the_same_unmodified_stereo_source() {
    let cancel = AtomicBool::new(false);
    let samples: Vec<_> = (0..48_000)
        .map(|i| {
            [440., 880.].map(|hz| (std::f32::consts::TAU * hz * i as f32 / 48_000.).sin() * 0.3)
        })
        .collect();
    let (dir, mut reader) = verified_signal(48_000, &samples);
    let path = dir.file("signal.wav");
    let hash = content_hash(&path).unwrap();
    let original = reader.resample_window(48_000, 0..48_000, &cancel).unwrap();
    for (cents, target, left_hz) in [
        (-1200, 48_000, 220.),
        (1200, 48_000, 880.),
        (-450, 38_400, 339.286),
        (450, 60_000, 570.609),
    ] {
        let frames =
            transform_window(&mut reader, 48_000, 0..48_000, target, cents, &cancel).unwrap();
        assert_stereo_tones(&frames, target, left_hz);
    }
    assert_eq!(
        transform_window(&mut reader, 48_000, 0..48_000, 48_000, 0, &cancel).unwrap(),
        original
    );
    assert_eq!(hash, content_hash(&path).unwrap());
}

#[test]
fn transformed_first_attack_stays_at_the_leading_edge_in_both_octaves() {
    let cancel = AtomicBool::new(false);
    let mut samples = vec![[0.; 2]; 4098];
    samples[1] = [0.75, -0.75];
    let (_dir, mut reader) = verified_signal(8_000, &samples);
    for (cents, target) in [(-1200, 3278), (1200, 5121)] {
        let output = transform_window(&mut reader, 8_000, 1..4098, target, cents, &cancel).unwrap();
        assert_eq!(output.len(), target);
        assert!(
            output[..8]
                .iter()
                .any(|pair| pair[0] > 0.1 && pair[1] < -0.1)
        );
    }
}

#[test]
fn stretch_flushes_block_aligned_48khz_tail_at_125_to_120_bpm() {
    let cancel = AtomicBool::new(false);
    let (_dir, mut reader) = verified_signal(48_000, &vec![[0.; 2]; 384_000]);
    let output = stretch_window(&mut reader, 48_000, 0..384_000, 400_000, &cancel).unwrap();
    assert_eq!(output.len(), 400_000);
    assert!(output.iter().flatten().all(|x| x.abs() < 0.00001));
}

#[test]
fn stretch_flushes_silence_and_preserves_a_leading_attack() {
    let cancel = AtomicBool::new(false);
    let mut frames = vec![[0.; 2]; 4097];
    frames[0] = [0.75, -0.75];
    let (_dir, mut reader) = verified_signal(8_000, &frames);
    let output = stretch_window(&mut reader, 8_000, 1..4097, 5007, &cancel).unwrap();
    assert_eq!(output.len(), 5007);
    assert!(output.iter().flatten().all(|x| x.abs() < 0.00001));
    let output = stretch_window(&mut reader, 8_000, 0..4097, 3553, &cancel).unwrap();
    assert_eq!(output.len(), 3553);
    assert!(
        output[..8]
            .iter()
            .any(|pair| pair[0] > 0.2 && pair[1] < -0.2)
    );
}

#[test]
fn analysis_and_stretch_reject_bad_bounds_cancellation_and_changed_files() {
    let (dir, mut reader) = verified_signal(48_000, &[[0.0; 2]; 100]);
    let cancel = AtomicBool::new(false);
    for cents in [i16::MIN, -1201, 1201, i16::MAX] {
        assert!(transform_window(&mut reader, 48_000, 0..100, 100, cents, &cancel).is_err());
    }
    for target in [0, 79, 126, usize::MAX] {
        assert!(stretch_window(&mut reader, 48_000, 0..100, target, &cancel).is_err());
    }
    for range in [0..0, 0..101, 0..usize::MAX] {
        assert!(estimate_beats(&mut reader, 48_000, range.clone(), &cancel).is_err());
        assert!(stretch_window(&mut reader, 48_000, range, 90, &cancel).is_err());
    }
    assert!(
        estimate_beats(&mut reader, 96_000, 0..100, &cancel)
            .unwrap_err()
            .contains("fréquence")
    );
    cancel.store(true, Ordering::Release);
    assert!(
        estimate_beats(&mut reader, 48_000, 0..100, &cancel)
            .unwrap_err()
            .contains("annulée")
    );
    assert!(
        stretch_window(&mut reader, 48_000, 0..100, 94, &cancel)
            .unwrap_err()
            .contains("annulée")
    );
    cancel.store(false, Ordering::Release);
    OpenOptions::new()
        .write(true)
        .open(dir.file("signal.wav"))
        .unwrap()
        .set_len(10)
        .unwrap();
    assert!(estimate_beats(&mut reader, 48_000, 0..100, &cancel).is_err());
    assert!(stretch_window(&mut reader, 48_000, 0..100, 94, &cancel).is_err());
}
