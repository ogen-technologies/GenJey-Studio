//! Force the paging threshold by upsampling a small input. Compare against
//! the existing resident converter, including page boundaries and both ends.
use std::{path::PathBuf, sync::atomic::AtomicBool};
use studio_audio_engine::{AudioEngine, PAGE_FRAMES};
use studio_domain::{ProjectDocument, ProjectSnapshot};
use studio_graph_compiler::{clip_peak_gain, compile};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EngineEpoch, ProjectRevision, TransportPosition};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn absolute_pages_match_resident_pcm_across_seek_split_reverse_and_normalization() {
    let dir = std::env::temp_dir().join(format!("studio-seek-pages-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let _owned = Fixture(dir.clone());
    let file = dir.join("input.wav");
    let samples = (0..92021)
        .map(|i| {
            let x = (i as f32 * 0.034).sin() * 0.43;
            [x, -0.75 * x]
        })
        .collect::<Vec<_>>();
    studio_media::write_wav(&file, 8000, &samples).unwrap();
    let asset = DirectoryRepository::new().import_wav(&dir, &file).unwrap();
    let path = dir.join(asset.relative_path());
    let mut document = ProjectDocument::new("Pages");
    let id = document
        .import_audio(asset, "Entrée".into(), BeatTime::ZERO)
        .unwrap();
    let rate = 192000;
    let reference = studio_media::resample_linear(&studio_media::decode_wav(&file).unwrap(), rate);
    let cancel = AtomicBool::new(false);
    let peak = reference
        .iter()
        .flatten()
        .map(|x| x.abs())
        .fold(0f32, f32::max);
    assert_eq!(
        clip_peak_gain(&document, id, &dir, rate, &cancel).unwrap(),
        10f32.powf(-1. / 20.) / peak
    );
    for reverse in [false, true] {
        let mut d = document.clone();
        d.set_clip_properties(id, 1., reverse).unwrap();
        let cut = BeatTime::from_frames(500003, rate, d.tempo_milli_bpm());
        d.split_clip(id, cut).unwrap();
        let snapshot = ProjectSnapshot {
            document: d,
            revision: ProjectRevision(1),
        };
        let plan = compile(&snapshot, &dir, rate, EngineEpoch(1)).unwrap();
        // Both fragments must address the same full raster.
        assert_eq!(
            plan.page_pool_bytes(),
            reference.len().div_ceil(PAGE_FRAMES) * PAGE_FRAMES * 8
        );
        let mut engine = AudioEngine::new(plan);
        engine.play(true);
        let mut left = [0.; PAGE_FRAMES];
        let mut right = [0.; PAGE_FRAMES];
        for i in 0..100 {
            let n = [64, 77, 256, 1024, 4096][i % 5];
            let start = match i {
                0 => 0,
                1 => PAGE_FRAMES - 3,
                2 => 500003 - 100,
                3 => reference.len() - n,
                _ => i * 38909 % (reference.len() - n),
            };
            engine.seek(TransportPosition(start as i64));
            engine.wait_for_media(n, &cancel).unwrap();
            engine.process(&mut left[..n], &mut right[..n]);
            for j in 0..n {
                let target = if reverse {
                    reference.len() - 1 - start - j
                } else {
                    start + j
                };
                assert_eq!(
                    [left[j], right[j]],
                    reference[target],
                    "seek={i} offset={j} reverse={reverse}"
                );
            }
        }
        assert_eq!(engine.metrics().missing_frames, 0);
    }
    // A changed file must not masquerade as an offline silent page.
    let snapshot = ProjectSnapshot {
        document,
        revision: ProjectRevision(1),
    };
    let mut engine = AudioEngine::new(compile(&snapshot, &dir, rate, EngineEpoch(1)).unwrap());
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_len(64)
        .unwrap();
    engine.seek(TransportPosition(100000));
    assert!(engine.wait_for_media(128, &cancel).is_err());
    engine.play(true);
    let mut l = [1.; 128];
    let mut r = [1.; 128];
    engine.process(&mut l, &mut r);
    assert_eq!(engine.metrics().missing_frames, 128);
    assert_eq!(l, [0.; 128]);
    assert_eq!(r, [0.; 128]);
}
