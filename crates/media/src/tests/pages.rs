use super::*;
use std::os::unix::fs::FileExt;
use std::sync::atomic::AtomicBool;

fn signal() -> Vec<[f32; 2]> {
    (0..44_179)
        .map(|i| {
            let left = (i as f32 * 0.19).sin() * 0.25;
            [left, (i as f32 * 0.43).cos() * 0.5]
        })
        .collect()
}

#[test]
fn random_seeks_match_the_full_raster_on_both_sides_of_page_boundaries() {
    let cancel = AtomicBool::new(false);
    let (dir, mut source) = verified_signal(44_100, &signal());
    let decoded = decode_wav(&dir.file("signal.wav")).unwrap();
    assert_eq!(source.source_frames() as usize, decoded.frames.len());
    for rate in [8_000, 44_100, 48_000, 192_000] {
        let whole = resample_linear(&decoded, rate);
        let mut page = [[0.0; 2]; MEDIA_BLOCK_FRAMES];
        for i in 0..100 {
            let start = match i {
                0 => 0,
                1 => whole.len() - 3,
                2 => MEDIA_BLOCK_FRAMES - 1,
                _ => i * 13997 % whole.len(),
            };
            let n = MEDIA_BLOCK_FRAMES.min(whole.len() - start);
            source
                .read_block(rate, start, false, &mut page[..n], &cancel)
                .unwrap();
            assert_eq!(page[..n], whole[start..start + n]);
            source
                .read_block(rate, start, true, &mut page[..n], &cancel)
                .unwrap();
            assert!(page[..n].iter().rev().eq(whole[start..start + n].iter()));
        }
    }
}

#[test]
fn page_validation_rejects_bad_offsets_cancellation_and_changed_descriptors() {
    let cancel = AtomicBool::new(false);
    let (dir, mut source) = verified_signal(48_000, &[[0.; 2]; 64]);
    let mut page = [[0.0; 2]; MEDIA_BLOCK_FRAMES + 1];
    for (start, count) in [
        (0, 0),
        (usize::MAX, 1),
        (64, 1),
        (0, MEDIA_BLOCK_FRAMES + 1),
    ] {
        assert!(
            source
                .read_block(48_000, start, false, &mut page[..count], &cancel)
                .is_err()
        );
    }
    cancel.store(true, Ordering::Release);
    assert!(
        source
            .read_block(48_000, 0, true, &mut page[..10], &cancel)
            .unwrap_err()
            .contains("annulée")
    );
    cancel.store(false, Ordering::Release);
    fs::OpenOptions::new()
        .write(true)
        .open(dir.file("signal.wav"))
        .unwrap()
        .set_len(64)
        .unwrap();
    assert!(
        source
            .read_block(48_000, 0, true, &mut page[..10], &cancel)
            .is_err()
    );
}

#[test]
fn long_source_can_be_probed_without_admitting_a_resident_decode() {
    let dir = TestDir::new();
    let path = dir.file("long.wav");
    write_wav(&path, 48_000, &[[0.0; 2]]).unwrap();
    // Extend as a sparse file. No large read, write or allocation is necessary.
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let bytes = (MAX_FRAMES as u32 + 1) * 4;
    file.write_all_at(&(bytes + 36).to_le_bytes(), 4).unwrap();
    file.write_all_at(&bytes.to_le_bytes(), 40).unwrap();
    file.set_len(44 + u64::from(bytes)).unwrap();
    let dims = import_dimensions(&mut file, AudioImportFormat::Wav, &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(dims.frames, MAX_FRAMES + 1);
    assert!(decode_wav(&path).unwrap_err().contains("512 Mio"));
}

#[test]
fn last_page_of_a_large_output_and_short_circuit_after_first_page() {
    let dir = TestDir::new();
    let path = dir.file("sparse.wav");
    write_wav(&path, 8_000, &[[0.0; 2]]).unwrap();
    let frames = MAX_FRAMES as u32 / 24 + 2;
    let bytes = frames * 4;
    let file = OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all_at(&(bytes + 36).to_le_bytes(), 4).unwrap();
    file.write_all_at(&bytes.to_le_bytes(), 40).unwrap();
    file.write_all_at(&[0, 64, 0, 192], 40 + u64::from(bytes))
        .unwrap();
    drop(file);
    let cancel = AtomicBool::new(false);
    let spec = WavExpectation {
        sample_rate: 8000,
        channels: 2,
        frames: frames.into(),
    };
    let mut source =
        VerifiedWav::open(&path, spec, &content_hash(&path).unwrap(), &cancel).unwrap();
    let n = source.resampled_frames(192_000, 1_000_000) as usize;
    assert!(n > MAX_FRAMES as usize);
    assert!(source.resample_window(192_000, 0..n, &cancel).is_err());
    let mut page = [[0.0; 2]; 24];
    source
        .read_block(192_000, n - 24, true, &mut page, &cancel)
        .unwrap();
    assert_eq!(page, [[0.5, -0.5]; 24]);
    let mut emitted = 0;
    let err = transform_blocks(&mut source, 192_000, 0..n, n, 0, &cancel, |slice| {
        emitted += slice.len();
        Err("Espace disque insuffisant".into())
    })
    .unwrap_err();
    assert_eq!(emitted, MEDIA_BLOCK_FRAMES);
    assert_eq!(err, "Espace disque insuffisant");
}

#[test]
fn streaming_transform_preserves_resampling_phase_pitch_and_exact_tail() {
    let cancel = AtomicBool::new(false);
    let (dir, mut source) = verified_signal(44_100, &signal());
    let reference = resample_linear(&decode_wav(&dir.file("signal.wav")).unwrap(), 48_000);
    let n = reference.len();
    for (target, cents) in [(n, 0), (n, 350), (4 * n / 5 + 1, -200), (5 * n / 4, 750)] {
        let mut streamed = Vec::new();
        transform_blocks(&mut source, 48_000, 0..n, target, cents, &cancel, |block| {
            assert!((1..=MEDIA_BLOCK_FRAMES).contains(&block.len()));
            assert!(block.iter().flatten().all(|s| s.is_finite()));
            streamed.extend_from_slice(block);
            Ok(())
        })
        .unwrap();
        assert_eq!(streamed.len(), target);
        if cents == 0 {
            assert_eq!(streamed, reference);
        } else {
            assert_eq!(
                streamed,
                transform_window(&mut source, 48_000, 0..n, target, cents, &cancel).unwrap()
            );
        }
    }
}

#[test]
fn output_cancellation_and_storage_errors_abort_the_subprocess() {
    let (_dir, mut source) = verified_signal(44_100, &signal());
    for abort in [false, true] {
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let err = transform_blocks(&mut source, 44_100, 0..44_000, 50_000, 125, &cancel, |_| {
            calls += 1;
            if abort {
                cancel.store(true, Ordering::Release);
                Ok(())
            } else {
                Err("Disque plein".into())
            }
        })
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(if abort {
            err.contains("annulée")
        } else {
            err == "Disque plein"
        });
    }
}
