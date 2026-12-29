use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use studio_domain::{ProjectDocument, ProjectSnapshot};
use studio_project_worker::*;
use studio_realtime_contracts::{BeatTime, EngineEpoch, ProjectRevision};
static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn receive(w: &mut ProjectWorker) -> JobResult {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(r) = w.try_recv() {
            return r;
        }
        assert!(Instant::now() < deadline, "worker timeout");
        std::thread::yield_now();
    }
}

#[test]
fn sample_batches_preserve_sources_validate_amplitude_and_return_no_partial_batch() {
    let root = std::env::temp_dir().join(format!(
        "studio-sample-import-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let _fixture = Fixture(root.clone());
    fn float_wav(path: &std::path::Path, values: &[f32]) {
        let bytes = (values.len() * 4) as u32;
        let mut data = Vec::new();
        data.extend(b"RIFF");
        data.extend((36 + bytes).to_le_bytes());
        data.extend(b"WAVEfmt ");
        data.extend(16u32.to_le_bytes());
        data.extend(3u16.to_le_bytes());
        data.extend(1u16.to_le_bytes());
        data.extend(48000u32.to_le_bytes());
        data.extend(192000u32.to_le_bytes());
        data.extend(4u16.to_le_bytes());
        data.extend(32u16.to_le_bytes());
        data.extend(b"data");
        data.extend(bytes.to_le_bytes());
        for value in values {
            data.extend(value.to_le_bytes());
        }
        std::fs::write(path, data).unwrap();
    }
    let valid = root.join(format!("{}.wav", "é".repeat(64)));
    float_wav(&valid, &[16.0, -16.0, 0.25, -0.25]);
    let invalid = root.join("too-loud.wav");
    float_wav(&invalid, &[17.0, -17.0]);
    let short = root.join("one-frame.wav");
    float_wav(&short, &[0.25]);
    let original = std::fs::read(&valid).unwrap();
    let project = root.join("project");
    let tag = JobTag {
        session: 3,
        revision: ProjectRevision(0),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
    };
    let mut worker = ProjectWorker::new().unwrap();
    let batches = [
        vec![],
        vec![valid.clone(); 17],
        vec![valid.clone(), invalid.clone()],
        vec![short],
    ];
    for sources in batches {
        worker
            .submit(
                worker.reserve().unwrap(),
                tag,
                Task::ImportSamples {
                    dir: project.clone(),
                    sources,
                },
            )
            .unwrap();
        assert!(receive(&mut worker).output.is_err());
        assert_eq!(std::fs::read(&valid).unwrap(), original);
        assert!(!project.join("project.json").exists());
        assert!(!project.join("journal.bin").exists());
        if project.join("media").exists() {
            assert_eq!(std::fs::read_dir(project.join("media")).unwrap().count(), 0);
        }
    }
    worker
        .submit(
            worker.reserve().unwrap(),
            tag,
            Task::ImportSamples {
                dir: project.clone(),
                sources: vec![valid.clone(); 16],
            },
        )
        .unwrap();
    let JobOutput::SamplesImported { samples } = receive(&mut worker).output.unwrap() else {
        panic!("sample batch expected")
    };
    assert_eq!(samples.len(), 16);
    for sample in samples {
        assert_eq!(sample.name, "é".repeat(32));
        assert_eq!(sample.asset.frames().0, 4);
        assert!(!sample.waveform.is_empty());
        assert_eq!(
            std::fs::read(project.join(sample.asset.relative_path())).unwrap(),
            original
        );
    }
    assert_eq!(worker.outstanding(), 0);
    assert_eq!(
        std::fs::read(&invalid).unwrap()[44..48],
        17.0f32.to_le_bytes()
    );
}
#[test]
fn real_import_prepare_save_reopen_and_frozen_export_use_disk_and_engine() {
    let root = std::env::temp_dir().join(format!(
        "studio-worker-local-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let fixture = Fixture(root.clone());
    let source = root.join("source.wav");
    let project = root.join("project");
    let output = root.join("mix.wav");
    let samples: Vec<_> = (0..1000)
        .map(|n| {
            let value = (n as f32 * 0.123).sin() * 0.2;
            [value, -value]
        })
        .collect();
    studio_media::write_wav(&source, 48000, &samples).unwrap();
    let original = std::fs::read(&source).unwrap();
    let mut w = ProjectWorker::new().unwrap();
    let mut tag = JobTag {
        session: 1,
        revision: ProjectRevision(0),
        epoch: EngineEpoch(1),
        sample_rate: 48000,
    };
    w.submit(
        w.reserve().unwrap(),
        tag,
        Task::Import {
            dir: project.clone(),
            source: source.clone(),
        },
    )
    .unwrap();
    let JobOutput::Imported { asset, waveform } = receive(&mut w).output.unwrap() else {
        panic!("import output");
    };
    assert!(!waveform.is_empty());
    assert!(project.join(asset.relative_path()).is_file());
    let mut document = ProjectDocument::new("Real worker");
    document
        .import_audio(asset, "Source".into(), BeatTime::ZERO)
        .unwrap();
    tag.revision = ProjectRevision(1);
    let mut snapshot = ProjectSnapshot {
        revision: tag.revision,
        document,
    };
    w.submit(
        w.reserve().unwrap(),
        tag,
        Task::Update {
            dir: project.clone(),
            snapshot: snapshot.clone(),
            rate: Some(48000),
            cursor: 0,
            epoch: tag.epoch,
        },
    )
    .unwrap();
    let JobOutput::Updated { journal, plan } = receive(&mut w).output.unwrap() else {
        panic!("update output");
    };
    let journal = journal.unwrap();
    assert!(journal.durable);
    assert_eq!(journal.revision, tag.revision);
    assert_eq!(plan.unwrap().unwrap().revision(), tag.revision);
    // Before any manifest save, opening must restore the acknowledged journal.
    w.submit(
        w.reserve().unwrap(),
        tag,
        Task::Open {
            dir: project.clone(),
            allow_missing: false,
        },
    )
    .unwrap();
    let JobOutput::Opened {
        recovery: Some(recovery),
        ..
    } = receive(&mut w).output.unwrap()
    else {
        panic!("unsaved journal recovery output");
    };
    assert!(recovery.recovered);
    assert_eq!(recovery.snapshot, snapshot);
    w.submit(
        w.reserve().unwrap(),
        tag,
        Task::Save {
            dir: project.clone(),
            snapshot: snapshot.clone(),
        },
    )
    .unwrap();
    let JobOutput::Saved(receipt) = receive(&mut w).output.unwrap() else {
        panic!("save output");
    };
    assert!(receipt.durable);
    w.submit(
        w.reserve().unwrap(),
        tag,
        Task::Open {
            dir: project.clone(),
            allow_missing: false,
        },
    )
    .unwrap();
    let JobOutput::Opened { recovery, .. } = receive(&mut w).output.unwrap() else {
        panic!("open output");
    };
    assert_eq!(recovery.unwrap().snapshot, snapshot);
    w.submit(
        w.reserve().unwrap(),
        tag,
        Task::Render {
            dir: project,
            snapshot: snapshot.clone(),
            output: output.clone(),
            rate: 48000,
        },
    )
    .unwrap();
    // Edits made after submission cannot alter the captured render revision/DSP.
    let track = snapshot.document.tracks()[0].id();
    snapshot
        .document
        .set_track_mix(track, 0.0, 0.0, false)
        .unwrap();
    snapshot.revision = ProjectRevision(2);
    let JobOutput::Rendered { receipt, .. } = receive(&mut w).output.unwrap() else {
        panic!("render output");
    };
    assert_eq!(receipt.revision, 1);
    assert_eq!(receipt.frames, 1000);
    assert!(receipt.peak > 0.1);
    assert_eq!(
        studio_media::decode_wav(&output).unwrap().frames.len(),
        1000
    );
    assert_eq!(std::fs::read(source).unwrap(), original);
    drop(fixture);
}

#[test]
fn import_estimate_and_mixed_batch_recheck_unknown_duration_against_project_budget() {
    let root = std::env::temp_dir().join(format!(
        "studio-import-budget-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let _fixture = Fixture(root.clone());
    let wav = root.join("first.wav");
    studio_media::write_wav(&wav, 48_000, &[[0.25, -0.5]; 128]).unwrap();
    let mp3 = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio/synthetic-mono-44100.mp3");
    let sources = vec![wav, mp3];
    let dir = root.join("project");
    let tag = JobTag {
        session: 9,
        revision: ProjectRevision(0),
        epoch: EngineEpoch(1),
        sample_rate: 48_000,
    };
    let mut worker = ProjectWorker::new().unwrap();
    let mut run = |task| {
        worker.submit(worker.reserve().unwrap(), tag, task).unwrap();
        receive(&mut worker).output
    };
    let JobOutput::ImportEstimated(estimate) = run(Task::EstimateAudioImport {
        dir: dir.clone(),
        sources: sources.clone(),
    })
    .unwrap() else {
        panic!("estimate expected")
    };
    assert_eq!((estimate.files, estimate.unknown_durations), (2, 1));
    assert_eq!(estimate.decoded_bytes, 128 * 8);
    assert_eq!(
        estimate.permanent_bytes,
        std::fs::metadata(&sources[0]).unwrap().len()
    );
    assert_eq!(
        estimate.peak_bytes,
        estimate.permanent_bytes + std::fs::metadata(&sources[1]).unwrap().len()
    );
    assert!(!dir.exists());

    let request = |existing_decoded_bytes| Task::ImportAudioBatch {
        dir: dir.clone(),
        sources: sources.clone(),
        existing_decoded_bytes,
    };
    let exact = studio_domain::MAX_PROJECT_DECODED_BYTES - (128 + 4410) * 8;
    assert!(matches!(run(request(exact + 8)), Err(message) if message.contains("Budget cumulé")));
    assert_eq!(std::fs::read_dir(dir.join("media")).unwrap().count(), 0);
    let JobOutput::AudioFilesImported { files } = run(request(exact)).unwrap() else {
        panic!("whole batch expected")
    };
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].name, "first");
    assert_eq!(files[1].name, "synthetic-mono-44100");
    let mut document = ProjectDocument::new("Mixed batch");
    for file in files {
        let path = dir.join(file.asset.relative_path());
        assert_eq!(
            file.waveform,
            studio_media::waveform(&studio_media::decode_wav(&path).unwrap().frames, 4096)
        );
        document
            .import_audio(file.asset, file.name, BeatTime::ZERO)
            .unwrap();
    }
    assert_eq!(existing_decoded_bytes(&document), (128 + 4410) * 8);
    let track = |estimate| Task::TrackAudioBatch {
        dir: dir.clone(),
        sources: sources.clone(),
        existing_decoded_bytes: studio_domain::MAX_PROJECT_DECODED_BYTES,
        known_hashes: document
            .assets()
            .iter()
            .map(|a| a.hash().to_owned())
            .collect(),
        estimate,
    };
    let JobOutput::ImportEstimated(estimate) = run(track(true)).unwrap() else {
        panic!("existing track estimate expected")
    };
    assert_eq!((estimate.decoded_bytes, estimate.unknown_durations), (0, 1));
    let JobOutput::AudioFilesImported { files } = run(track(false)).unwrap() else {
        panic!("both known WAV and MP3 inputs should reuse their assets")
    };
    assert_eq!(files.len(), 2);
    assert_eq!(std::fs::read_dir(dir.join("media")).unwrap().count(), 2);
}
