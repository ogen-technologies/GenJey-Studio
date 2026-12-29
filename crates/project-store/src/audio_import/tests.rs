use super::*;
use crate::tests::TestDir;
use std::{cell::Cell, os::unix::fs::symlink};
use studio_application::{EditCommand, ProjectController, ProjectRepository};
use studio_domain::ProjectDocument;
use studio_realtime_contracts::BeatTime;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio")
        .join(name)
}

#[test]
fn mp3_import_is_gapless_float_wav_deduplicated_and_portable_without_original() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let source = dir.path("Sample été #1.MP3");
    fs::copy(fixture("synthetic-stereo-48000.mp3"), &source).unwrap();
    let original = fs::read(&source).unwrap();
    let repo = DirectoryRepository::new();
    let asset = repo.import_audio(&root, &source, &|| false).unwrap();
    assert_eq!(
        (asset.sample_rate(), asset.channels(), asset.frames().0),
        (48_000, 2, 12_000)
    );
    assert_eq!(asset.id(), AssetId::new(0));
    assert!(asset.relative_path().ends_with(".wav"));
    let media = root.join(asset.relative_path());
    assert_eq!(asset.hash(), content_hash(&media).unwrap());
    assert_eq!(fs::read(&source).unwrap(), original);
    let reader = hound::WavReader::open(&media).unwrap();
    assert_eq!(
        (reader.spec().sample_format, reader.spec().bits_per_sample),
        (hound::SampleFormat::Float, 32)
    );
    assert_eq!(repo.import_audio(&root, &source, &|| false).unwrap(), asset);
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    let mut controller = ProjectController::new(ProjectDocument::new("MP3 portable")).unwrap();
    controller
        .execute(EditCommand::ImportAudio {
            asset,
            name: "Source MP3".into(),
            start: BeatTime::ZERO,
        })
        .unwrap();
    let snapshot = controller.snapshot().clone();
    assert!(repo.save(&root, &snapshot).unwrap().durable);
    fs::remove_file(&source).unwrap();
    let moved = dir.path("moved-project");
    fs::rename(&root, &moved).unwrap();
    assert_eq!(repo.load(&moved).unwrap(), snapshot);
    assert!(repo.missing_media(&moved, &snapshot).unwrap().is_empty());
    let audio = decode_wav(&moved.join(snapshot.document.assets()[0].relative_path())).unwrap();
    assert_eq!(audio.frames.len(), 12_000);
}

#[test]
fn mono_mp3_retains_channel_layout_and_wav_import_keeps_original_bytes() {
    let dir = TestDir::new();
    let repo = DirectoryRepository::new();
    let root = dir.path("project");
    let mono = repo
        .import_audio(&root, &fixture("synthetic-mono-44100.mp3"), &|| false)
        .unwrap();
    assert_eq!(
        (mono.sample_rate(), mono.channels(), mono.frames().0),
        (44_100, 1, 4410)
    );
    let source = dir.fixture();
    let upper = dir.path("Signal.WAV");
    fs::copy(&source, &upper).unwrap();
    let imported = repo.import_audio(&root, &upper, &|| false).unwrap();
    assert_eq!(
        fs::read(root.join(imported.relative_path())).unwrap(),
        fs::read(source).unwrap()
    );
}

#[test]
fn malformed_unsupported_symlink_fifo_and_oversized_sources_publish_nothing() {
    let dir = TestDir::new();
    let repo = DirectoryRepository::new();
    let root = dir.path("project");
    let malformed = dir.path("bad.mp3");
    fs::write(&malformed, b"not an mp3").unwrap();
    let link = dir.path("linked.mp3");
    symlink(fixture("synthetic-stereo-48000.mp3"), &link).unwrap();
    let huge = dir.path("huge.mp3");
    File::create(&huge)
        .unwrap()
        .set_len(MAX_WAV_BYTES + 1)
        .unwrap();
    let empty = dir.path("empty.mp3");
    File::create(&empty).unwrap();
    let unsupported = dir.path("file.m3u8");
    fs::write(&unsupported, b"not supported").unwrap();
    let fifo = dir.path("fifo.mp3");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    for source in [&malformed, &link, &huge, &empty, &unsupported, &fifo] {
        assert!(
            repo.import_audio(&root, source, &|| false).is_err(),
            "Accepted {source:?}"
        );
        if root.join("media").exists() {
            assert_eq!(
                fs::read_dir(root.join("media")).unwrap().count(),
                0,
                "Partial import survived {source:?}"
            );
        }
    }
}

struct FailureDecoder;
impl CompressedAudioDecoder for FailureDecoder {
    fn decode_mp3(
        &self,
        _: &File,
        mut destination: &File,
        _: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        destination.write_all(b"partial output").unwrap();
        Err("Injected decoder failure".into())
    }
}
struct InvalidFloatDecoder;
impl CompressedAudioDecoder for InvalidFloatDecoder {
    fn decode_mp3(&self, _: &File, destination: &File, _: &dyn Fn() -> bool) -> Result<(), String> {
        let mut writer = hound::WavWriter::new(
            destination,
            hound::WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        writer.write_sample(f32::NAN).unwrap();
        writer.finalize().unwrap();
        Ok(())
    }
}
#[test]
fn failed_or_invalid_decoder_and_cancelled_import_remove_all_temporaries() {
    let dir = TestDir::new();
    let repo = DirectoryRepository::new();
    let root = dir.path("project");
    let source = fixture("synthetic-mono-44100.mp3");
    for decoder in [
        &FailureDecoder as &dyn CompressedAudioDecoder,
        &InvalidFloatDecoder,
    ] {
        assert!(
            repo.import_one(&root, &source, &|| false, None, decoder)
                .is_err()
        );
        assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
    }
    assert!(repo.import_audio(&root, &source, &|| true).is_err());
    let polls = Cell::new(0);
    assert!(
        repo.import_audio(&root, &source, &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 2
        })
        .is_err()
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
}

#[test]
fn mp3_never_overwrites_corrupt_content_address_or_traverses_project_symlink() {
    let dir = TestDir::new();
    let repo = DirectoryRepository::new();
    let root = dir.path("project");
    let source = fixture("synthetic-mono-44100.mp3");
    let asset = repo.import_audio(&root, &source, &|| false).unwrap();
    let media = root.join(asset.relative_path());
    fs::write(&media, b"preserve corrupt file for diagnosis").unwrap();
    assert!(repo.import_audio(&root, &source, &|| false).is_err());
    assert_eq!(
        fs::read(&media).unwrap(),
        b"preserve corrupt file for diagnosis"
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    let linked = dir.path("linked-project");
    symlink(&root, &linked).unwrap();
    assert!(repo.import_audio(&linked, &source, &|| false).is_err());
}

// Tiny impulses only. The output descriptor is seekable so FFmpeg fills in
// STREAMINFO. All input PCM, encoded data and project copies live in TestDir.
fn flac_fixture(dir: &TestDir, channels: u16, rate: u32, bits: u16) -> PathBuf {
    let pcm = dir.path("impulses.wav");
    let mut writer = hound::WavWriter::create(
        &pcm,
        hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: bits,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for frame in 0..257 {
        let impulse: i32 = match frame {
            3 => (1 << (bits - 2)) + 1,
            43 => -236,
            _ => 0,
        };
        writer.write_sample(impulse).unwrap();
        if channels == 2 {
            writer.write_sample(-impulse).unwrap();
        }
    }
    writer.finalize().unwrap();
    let source = dir.path("impulsions été #1.FlAc");
    let status = std::process::Command::new("/usr/bin/ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-protocol_whitelist",
            "fd",
            "-f",
            "wav",
            "-i",
            "fd:",
            "-c:a",
            "flac",
            "-threads",
            "1",
            "-f",
            "flac",
            "fd:",
        ])
        .stdin(File::open(pcm).unwrap())
        .stdout(File::create(&source).unwrap())
        .status()
        .unwrap();
    assert!(status.success());
    source
}

#[test]
fn flac_import_preserves_exact_pcm_and_reopens_without_the_source() {
    for (channels, rate, bits) in [(1, 44_100, 16), (2, 48_000, 24)] {
        let dir = TestDir::new();
        let root = dir.path("project");
        let source = flac_fixture(&dir, channels, rate, bits);
        let original = fs::read(&source).unwrap();
        let expected = decode_wav(&dir.path("impulses.wav")).unwrap();
        let repo = DirectoryRepository::new();
        let asset = repo.import_audio(&root, &source, &|| false).unwrap();
        assert_eq!(
            (asset.sample_rate(), asset.channels(), asset.frames().0),
            (rate, channels, 257)
        );
        assert_eq!(asset.relative_path(), format!("media/{}.wav", asset.hash()));
        let media = root.join(asset.relative_path());
        let spec = hound::WavReader::open(&media).unwrap().spec();
        assert_eq!(
            (spec.sample_format, spec.bits_per_sample),
            (hound::SampleFormat::Float, 32)
        );
        assert_eq!(content_hash(&media).unwrap(), asset.hash());
        assert_eq!(fs::read(&source).unwrap(), original);

        // A non-seekable encoder can write a legal unknown sample count.
        let unknown = dir.path("unknown.FLAC");
        let mut bytes = original;
        bytes[12..18].copy_from_slice(&[0, 0, 0, 0, 0x6e, 0x5a]);
        bytes[21] &= 0xf0;
        bytes[22..26].fill(0);
        fs::write(&unknown, bytes).unwrap();
        assert_eq!(
            repo.import_audio(&root, &unknown, &|| false).unwrap(),
            asset
        );
        assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
        let mut controller = ProjectController::new(ProjectDocument::new("FLAC portable")).unwrap();
        controller
            .execute(EditCommand::ImportAudio {
                asset,
                name: "Impulsions".into(),
                start: BeatTime::ZERO,
            })
            .unwrap();
        let snapshot = controller.snapshot().clone();
        assert!(repo.save(&root, &snapshot).unwrap().durable);
        fs::remove_file(source).unwrap();
        fs::remove_file(unknown).unwrap();
        assert_eq!(repo.load(&root).unwrap(), snapshot);
        assert_eq!(decode_wav(&media).unwrap(), expected);
    }
}

#[test]
fn flac_import_rejects_bad_crc_wrong_count_and_cancellation_without_publication() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let source = flac_fixture(&dir, 2, 48_000, 24);
    let original = fs::read(&source).unwrap();
    let repo = DirectoryRepository::new();
    let invalid = dir.path("bad.flac");
    for offset in [25, original.len() - 1] {
        let mut corrupted = original.clone();
        corrupted[offset] ^= 1;
        fs::write(&invalid, &corrupted).unwrap();
        assert!(repo.import_audio(&root, &invalid, &|| false).is_err());
        assert_eq!(fs::read(&invalid).unwrap(), corrupted);
        assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
    }
    let polls = Cell::new(0);
    let result = repo.import_audio(&root, &source, &|| {
        polls.set(polls.get() + 1);
        polls.get() >= 5
    });
    assert!(result.unwrap_err().to_string().contains("annulé"));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
}

#[test]
fn batch_estimate_is_read_only_counts_one_snapshot_and_marks_unknown_durations() {
    let dir = TestDir::new();
    let root = dir.path("missing/project");
    let repository = DirectoryRepository::new();
    let wav = dir.fixture();
    let wav_bytes = fs::metadata(&wav).unwrap().len();
    let flac = flac_fixture(&dir, 1, 44_100, 16);
    let flac_bytes = fs::metadata(&flac).unwrap().len();
    let mp3 = fixture("synthetic-stereo-48000.mp3");
    let mp3_bytes = fs::metadata(&mp3).unwrap().len();
    let mut uncounted = fs::read(&flac).unwrap();
    uncounted[21] &= 0xf0;
    uncounted[22..26].fill(0);
    let unknown = dir.path("unknown.flac");
    fs::write(&unknown, uncounted).unwrap();
    let paths = vec![wav.clone(), flac, mp3, unknown];
    let estimate = repository
        .estimate_audio_import(&root, &paths, &|| false)
        .unwrap();
    assert_eq!((estimate.files, estimate.unknown_durations), (4, 2));
    assert_eq!(estimate.decoded_bytes, (480 + 257) * 8);
    assert_eq!(estimate.permanent_bytes, wav_bytes + 257 * 4 + 92);
    assert_eq!(
        estimate.peak_bytes,
        estimate.permanent_bytes + mp3_bytes.max(flac_bytes)
    );
    assert!(!dir.path("missing").exists());
    // A snapshot preceding the WAV is released before the next copy begins.
    let reversed = [paths[1].clone(), wav];
    let estimate = repository
        .estimate_audio_import(&root, &reversed, &|| false)
        .unwrap();
    assert_eq!(
        estimate.peak_bytes,
        flac_bytes.max(wav_bytes) + 257 * 4 + 92
    );
    let exact = ImportEstimate {
        available_bytes: Some(estimate.peak_bytes),
        ..estimate
    };
    exact.check_disk().unwrap();
    let short = ImportEstimate {
        available_bytes: Some(estimate.peak_bytes - 1),
        ..estimate
    };
    assert!(short.check_disk().unwrap_err().0.contains("disque"));
    assert!(check_budget(u64::MAX, exact.decoded_bytes).is_err());
    assert!(
        repository
            .estimate_audio_import(&root, &paths, &|| true)
            .is_err()
    );
    assert!(!dir.path("missing").exists());
}

#[test]
fn batch_reuses_hardlinks_and_content_but_preserves_clip_count_and_budget() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repository = DirectoryRepository::new();
    let wav = dir.fixture();
    let bytes = fs::metadata(&wav).unwrap().len();
    let hardlink = dir.path("linked.wav");
    let copied = dir.path("copied.wav");
    fs::hard_link(&wav, &hardlink).unwrap();
    fs::copy(&wav, &copied).unwrap();
    let sources = vec![wav.clone(), hardlink, copied];
    let estimate = repository
        .estimate_audio_import(&root, &sources, &|| false)
        .unwrap();
    assert_eq!(estimate.permanent_bytes, 2 * bytes);
    assert_eq!(estimate.peak_bytes, 2 * bytes);
    assert_eq!(estimate.decoded_bytes, 3 * 480 * 8);
    let remaining = studio_domain::MAX_PROJECT_DECODED_BYTES - estimate.decoded_bytes;
    assert!(
        repository
            .import_audio_batch(
                &root,
                &sources,
                ImportBudget::PerItem(remaining + 1),
                32,
                &|| false,
                &|_| Ok(())
            )
            .is_err()
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
    let files = repository
        .import_audio_batch(
            &root,
            &sources,
            ImportBudget::PerItem(remaining),
            32,
            &|| false,
            &|_| Ok(()),
        )
        .unwrap();
    assert_eq!(files.len(), 3);
    assert!(
        files
            .iter()
            .all(|f| f.asset == files[0].asset && f.waveform.len() == 32)
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    let published = root.join(files[0].asset.relative_path());
    assert_ne!(
        fs::metadata(&published).unwrap().ino(),
        fs::metadata(wav).unwrap().ino()
    );
}

#[test]
fn batch_failure_after_staging_preserves_existing_media_and_leaves_no_temporary() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repository = DirectoryRepository::new();
    let saved = dir.fixture();
    let snapshot = crate::tests::import_project(&repository, &root, &saved);
    repository.save(&root, &snapshot).unwrap();
    let first = dir.path("new.wav");
    studio_media::write_wav(&first, 48_000, &[[0.125, -0.5]; 32]).unwrap();
    let second = dir.path("bad.wav");
    let mut invalid = hound::WavWriter::create(
        &second,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            sample_format: hound::SampleFormat::Float,
            bits_per_sample: 32,
        },
    )
    .unwrap();
    invalid.write_sample(f32::NAN).unwrap();
    invalid.finalize().unwrap();

    let assert_clean = || {
        assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
        assert_eq!(repository.load(&root).unwrap(), snapshot);
        assert_eq!(
            fs::read(root.join(snapshot.document.assets()[0].relative_path())).unwrap(),
            fs::read(&saved).unwrap()
        );
    };
    let sources = [first, second];
    assert!(
        repository
            .import_audio_batch(
                &root,
                &sources,
                ImportBudget::PerItem(0),
                32,
                &|| false,
                &|_| Ok(())
            )
            .is_err()
    );
    assert_clean();
    let cancel = Cell::new(false);
    let sources = [sources[0].clone(), saved.clone()];
    let result = repository.import_audio_batch(
        &root,
        &sources,
        ImportBudget::PerItem(0),
        32,
        &|| cancel.get(),
        &|_| {
            cancel.set(true);
            Ok(())
        },
    );
    assert!(result.unwrap_err().0.contains("annulé"));
    assert_clean();
    // Even a conflicting final content address is detected before the first link.
    let unexpected = root.join(snapshot.document.assets()[0].relative_path());
    fs::write(&unexpected, b"preserve for diagnosis").unwrap();
    assert!(
        repository
            .import_audio_batch(
                &root,
                &sources,
                ImportBudget::PerItem(0),
                32,
                &|| false,
                &|_| Ok(())
            )
            .is_err()
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    assert_eq!(fs::read(unexpected).unwrap(), b"preserve for diagnosis");
}

#[test]
fn batch_disk_full_during_second_decode_cleans_both_staged_files() {
    struct FullDisk;
    impl CompressedAudioDecoder for FullDisk {
        fn decode_mp3(&self, _: &File, mut out: &File, _: &dyn Fn() -> bool) -> Result<(), String> {
            out.write_all(b"partial decoded output").unwrap();
            Err(std::io::Error::from(std::io::ErrorKind::StorageFull).to_string())
        }
    }
    let dir = TestDir::new();
    let root = dir.path("project");
    let repository = DirectoryRepository::new();
    let sources = [dir.fixture(), fixture("synthetic-stereo-48000.mp3")];
    let originals = sources.each_ref().map(|p| fs::read(p).unwrap());
    let validated = Cell::new(0);
    let result = repository.import_files(
        &root,
        &sources,
        Batch {
            decoder: &FullDisk,
            cancelled: &|| false,
            validate: &|_| {
                validated.set(validated.get() + 1);
                Ok(())
            },
            budget: ImportBudget::PerItem(0),
            bins: 8,
            forced: None,
        },
    );
    assert!(result.is_err());
    assert_eq!(validated.get(), 1);
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 0);
    assert_eq!(originals, sources.each_ref().map(|p| fs::read(p).unwrap()));
}

#[test]
fn existing_track_charges_only_distinct_new_hashes_before_publication() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let repo = DirectoryRepository::new();
    let original = dir.fixture();
    let loaded = repo.import_wav(&root, &original).unwrap();
    let known = HashSet::from([loaded.hash().to_owned()]);
    let new = dir.path("new.wav");
    studio_media::write_wav(&new, 48_000, &[[0.125, -0.5]; 32]).unwrap();
    let copy = dir.path("copy.wav");
    fs::copy(&new, &copy).unwrap();
    let sources = [original, new, copy];
    let estimate = repo
        .estimate_track_audio_import(&root, &sources, &known, &|| false)
        .unwrap();
    assert_eq!(estimate.decoded_bytes, 32 * 8);
    assert!(!estimate.decoded_upper_bound);
    let remaining = studio_domain::MAX_PROJECT_DECODED_BYTES - 32 * 8;
    let import =
        |budget| repo.import_audio_batch(&root, &sources, budget, 8, &|| false, &|_| Ok(()));
    assert!(import(ImportBudget::PerItem(remaining)).is_err());
    assert!(
        import(ImportBudget::ExistingTrack {
            existing: remaining + 1,
            known: &known
        })
        .is_err()
    );
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    let files = import(ImportBudget::ExistingTrack {
        existing: remaining,
        known: &known,
    })
    .unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files[0].asset, loaded);
    assert_eq!(files[1].asset, files[2].asset);
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 2);
}

#[test]
fn exhausted_backup_reserve_after_staging_preserves_only_existing_media() {
    let dir = TestDir::new();
    let root = dir.path("project");
    let loaded = DirectoryRepository::new()
        .import_wav(&root, &dir.fixture())
        .unwrap();
    let project = Directory::open(&root, false).unwrap();
    let media = project.media(false).unwrap().unwrap();
    let staged = Temporary::new(&media, "pending").unwrap();
    let pending = vec![(format!("{}.wav", "0".repeat(64)), staged)];
    let error = publish(&media, pending, &|| false, &project, u64::MAX).unwrap_err();
    assert!(error.0.contains("disque"));
    assert_eq!(fs::read_dir(root.join("media")).unwrap().count(), 1);
    assert_eq!(
        content_hash(&root.join(loaded.relative_path())).unwrap(),
        loaded.hash()
    );
}
