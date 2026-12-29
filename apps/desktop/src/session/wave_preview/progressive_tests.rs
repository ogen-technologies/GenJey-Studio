use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::symlink,
    time::{Duration, Instant},
};
use studio_domain::AssetId;
use studio_realtime_contracts::SourceFrame;

struct Fixture {
    session: Session,
    id: ClipId,
    file: PathBuf,
    signal: Vec<[f32; 2]>,
}

impl Fixture {
    fn new(mono: bool) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "studio-wave-{}-{:?}-{}",
            std::process::id(),
            std::thread::current().id(),
            mono
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("media")).unwrap();
        let source = dir.join("signal.wav");
        let mut signal: Vec<_> = (0..20_001)
            .map(|i| {
                let left = ((i % 79) as f32 - 40.) / 128.;
                let right = ((i % 107) as f32 - 30.) / 256.;
                [left, right]
            })
            .collect();
        signal[3996] = [-1., 0.875];
        signal[16007] = [0.875, -1.];
        if mono {
            // PCM16 mono; the desktop writer is deliberately stereo only.
            let size = (signal.len() * 2) as u32;
            let mut wav = b"RIFF".to_vec();
            wav.extend_from_slice(&(size + 36).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
            wav.extend_from_slice(&8000_u32.to_le_bytes());
            wav.extend_from_slice(&16000_u32.to_le_bytes());
            wav.extend_from_slice(b"\x02\0\x10\0data");
            wav.extend_from_slice(&size.to_le_bytes());
            for frame in &mut signal {
                frame[1] = frame[0];
                wav.extend_from_slice(&((frame[0] * 32768.) as i16).to_le_bytes());
            }
            fs::write(&source, wav).unwrap();
        } else {
            studio_media::write_wav(&source, 8000, &signal).unwrap();
        }
        let hash = studio_media::content_hash(&source).unwrap();
        let name = format!("media/{hash}.wav");
        let file = dir.join(&name);
        fs::rename(source, &file).unwrap();
        let asset = MediaAsset::new(
            AssetId::new(0),
            hash,
            name,
            8000,
            if mono { 1 } else { 2 },
            SourceFrame(signal.len() as u64),
        )
        .unwrap();
        let mut doc = ProjectDocument::new("Wave views");
        let id = doc.import_audio(asset, "A".into(), BeatTime::ZERO).unwrap();
        let mut session = Session::new(dir, Err("No storage worker".into()));
        session.controller = ProjectController::new(doc).unwrap();
        Self {
            session,
            id,
            file,
            signal,
        }
    }

    fn item(&self, from: usize, to: usize, width: usize) -> Value {
        json!({"id": self.id.get().to_string(), "from":from, "to":to, "width":width})
    }

    fn query(&self, view: &str, serial: u64, items: Value) -> Value {
        json!({"view":view, "serial":serial, "items":items, "session":self.session.generation.to_string(),
            "revision":self.session.document_revision().to_string()})
    }

    fn submit(&mut self, view: &str, serial: u64, items: Value) {
        let query = self.query(view, serial, items).to_string();
        self.session.request_wave_views(&query).unwrap();
    }

    fn next(&mut self) -> Value {
        let start = Instant::now();
        loop {
            if let Some(reply) = self.session.take_wave_views() {
                let value: Value = serde_json::from_str(&reply).unwrap();
                assert_eq!(value["session"], self.session.generation.to_string());
                assert_eq!(
                    value["revision"],
                    self.session.document_revision().to_string()
                );
                return value;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "wave view timeout"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.session.preview = Preview::default();
        fs::remove_dir_all(&self.session.dir).unwrap();
    }
}

fn reference(frames: &[[f32; 2]]) -> [f32; 6] {
    let mut result = [0.; 6];
    for c in 0..2 {
        let values = frames.iter().map(|f| f[c]);
        result[3 * c] = values.clone().fold(f32::INFINITY, f32::min);
        result[3 * c + 1] = values.clone().fold(f32::NEG_INFINITY, f32::max);
        let squares = values.map(|v| f64::from(v).powi(2)).sum::<f64>();
        result[3 * c + 2] = (squares / frames.len() as f64).sqrt() as f32;
    }
    result
}

#[test]
fn odd_cuts_recompute_only_clip_edges_and_keep_the_same_grid_under_pan_and_reverse() {
    for mono in [false, true] {
        let f = Fixture::new(mono);
        let s = &f.session;
        let cache = &s.preview.cache;
        let asset = &s.controller.snapshot().document.assets()[0];
        let source = |clip, reverse| Source {
            asset: asset.clone(),
            clip,
            reverse,
        };
        let full = source(0..f.signal.len(), false);
        let cancel = AtomicBool::new(false);
        cache
            .read(&s.dir, asset, &cancel, |r| {
                for step in [2, 8, 64, 256, 1024, 16384, 1 << 30] {
                    // Warm the cache including two outliers just outside the cut.
                    let (_, before) = cache.tiles.render(r, &full, 2000..18000, step)?;
                    for reverse in [false, true] {
                        let trimmed = source(3997..16007, reverse);
                        let len = trimmed.clip.len();
                        for local in [0..len, 1..13, 4201..4410, len - 89..len] {
                            let (first, points) =
                                cache.tiles.render(r, &trimmed, local.clone(), step)?;
                            let grid = if reverse {
                                16007_i64 - (16007 - local.start).next_multiple_of(step) as i64
                            } else {
                                ((3997 + local.start) / step * step) as i64 - 3997
                            };
                            assert_eq!(first, grid);
                            assert_eq!(
                                points.len(),
                                ((local.end as i64 - grid) as usize).div_ceil(step)
                            );
                            for (i, point) in points.iter().enumerate() {
                                let start = grid + (i * step) as i64;
                                let end = (start + step as i64).min(len as i64) as usize;
                                let start = start.max(0) as usize;
                                let samples = if reverse {
                                    &f.signal[16007 - end..16007 - start]
                                } else {
                                    &f.signal[3997 + start..3997 + end]
                                };
                                assert_eq!(*point, reference(samples));
                            }
                        }
                    }
                    let (_, after) = cache.tiles.render(r, &full, 2000..18000, step)?;
                    assert_eq!(before, after);
                }
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn views_share_one_verification_and_the_raw_reader_reuses_step_one() {
    let mut f = Fixture::new(false);
    let request = json!([f.item(7, 518, 900)]);
    for (view, serial) in [("editor", 4), ("arrangement", 90), ("browser", 1)] {
        f.submit(view, serial, request.clone());
    }
    // A changed selection leaves the three requested windows intact.
    f.session.selected = "unrelated".to_owned();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let reply = f.next();
        let item = &reply["items"][0];
        assert_eq!(item["step"], 1);
        assert_eq!(item["first"], 7);
        let point: [f32; 6] = serde_json::from_value(item["points"][0].clone()).unwrap();
        assert_eq!(point, reference(&f.signal[7..8]));
        seen.push((
            reply["view"].as_str().unwrap().to_owned(),
            reply["serial"].as_u64().unwrap(),
        ));
    }
    seen.sort();
    assert_eq!(
        seen,
        [
            ("arrangement".to_owned(), 90),
            ("browser".to_owned(), 1),
            ("editor".to_owned(), 4)
        ]
    );
    assert_eq!(f.session.preview.cache.opens.load(Ordering::Relaxed), 1);
    let reads = f.session.preview.cache.reads.load(Ordering::Relaxed);
    let id = f.id.get().to_string();
    f.session.selected.clone_from(&id);
    f.session.request_wave(&id, 7., 518.).unwrap();
    let start = Instant::now();
    loop {
        if let Some(raw) = f.session.take_wave_preview() {
            let raw: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(raw["raw"], true);
            assert_eq!(raw["points"], json!(f.signal[7..518]));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(f.session.preview.cache.reads.load(Ordering::Relaxed), reads);
    assert!(!f.session.dirty && !f.session.busy && !f.session.controller.can_undo());
}

#[test]
fn hot_tiles_never_hide_deleted_replaced_symlinked_or_modified_media() {
    let mut f = Fixture::new(false);
    let original = fs::read(&f.file).unwrap();
    let mut changed = original.clone();
    *changed.last_mut().unwrap() ^= 1; // Even outside the visible window.
    let mut serial = 0;
    let mut read = |f: &mut Fixture| {
        serial += 1;
        f.submit("arrangement", serial, json!([f.item(0, 512, 16)]));
        f.next()["items"][0].clone()
    };
    let hot = read(&mut f);
    assert_eq!(hot["step"], 32);
    let reads = f.session.preview.cache.reads.load(Ordering::Relaxed);
    assert_eq!(read(&mut f), hot);
    assert_eq!(f.session.preview.cache.reads.load(Ordering::Relaxed), reads);
    let other = f.session.dir.join("original.wav");
    fs::rename(&f.file, &other).unwrap();
    assert_eq!(read(&mut f)["failed"], true);
    symlink(&other, &f.file).unwrap();
    assert_eq!(read(&mut f)["failed"], true);
    fs::remove_file(&f.file).unwrap();
    fs::write(&f.file, &changed).unwrap();
    assert_eq!(read(&mut f)["failed"], true);
    fs::rename(&other, &f.file).unwrap();
    assert_eq!(read(&mut f), hot);
    fs::write(&f.file, &changed).unwrap();
    fs::File::open(&f.file)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    assert_eq!(read(&mut f)["failed"], true);
    fs::write(&f.file, original).unwrap();
    assert_eq!(read(&mut f), hot);
}

#[test]
fn replies_are_bounded_by_items_and_points_and_keep_other_items_after_a_failure() {
    let mut f = Fixture::new(true);
    let mut item = f.item(1, 16_385, 2);
    item["step"] = json!(2);
    let mut items = vec![item.clone(), item];
    items.extend([f.item(0, 0, 1), f.item(0, 2, 8193), f.item(0, 20_002, 3)]);
    for bad_step in [0_u64, 3, 1 << 31, 1] {
        let mut bad = f.item(0, 8193, 4096);
        bad["step"] = json!(bad_step);
        items.push(bad);
    }
    items.push(json!({"id":"999999","from":0,"to":1,"width":1}));
    items.extend(vec![f.item(0, 99, 32); 65]);
    f.submit("browser", 23, json!(items));
    let mut seen = Vec::new();
    while seen.len() < items.len() {
        let reply = f.next();
        assert_eq!(reply["serial"], 23);
        let group = reply["items"].as_array().unwrap();
        assert!((1..=32).contains(&group.len()));
        let count = group
            .iter()
            .filter_map(|item| item["points"].as_array())
            .map(Vec::len)
            .sum::<usize>();
        assert!(count <= 8193);
        seen.extend(group.iter().cloned());
    }
    assert_eq!(seen.len(), items.len());
    for first in &seen[..2] {
        assert_eq!(first["first"], 0);
        assert_eq!(first["step"], 2);
        assert_eq!(first["points"].as_array().unwrap().len(), 8193);
    }
    assert!(seen[2..10].iter().all(|i| i["failed"] == true));
    assert!(seen[10..].iter().all(|i| i["step"] == 4));
}

#[test]
fn viewport_replacement_empty_release_and_stale_scope_discard_pending_work() {
    let mut f = Fixture::new(false);
    let items = json!([f.item(31, 135, 23)]);
    let valid = f.query("editor", 1, items.clone());
    for (key, bad) in [
        ("session", json!("999")),
        ("revision", json!("999")),
        ("serial", json!(1_u64 << 53)),
        ("view", json!("unknown")),
        ("extra", json!(0)),
        ("items", json!(vec![f.item(0, 1, 1); 2049])),
    ] {
        let mut query = valid.clone();
        query[key] = bad;
        assert!(f.session.request_wave_views(&query.to_string()).is_err());
    }
    assert!(
        f.session
            .request_wave_views(&" ".repeat(256 * 1024 + 1))
            .is_err()
    );

    f.submit("browser", 1, items.clone());
    f.submit("editor", 1, items.clone());
    for serial in 1..=64 {
        f.submit("arrangement", serial, items.clone());
    }
    f.submit("browser", 2, json!([]));
    let mut serials = [
        f.next()["serial"].as_u64().unwrap(),
        f.next()["serial"].as_u64().unwrap(),
    ];
    serials.sort();
    assert_eq!(serials, [1, 64]);
    assert!(f.session.take_wave_views().is_none());

    f.submit("editor", 2, items);
    let start = Instant::now();
    let worker = f.session.preview.views.iter().flatten().next().unwrap();
    while worker.slots.reply.lock().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    f.session
        .controller
        .execute(EditCommand::SetClipProperties {
            clip: f.id,
            gain: 1.,
            reverse: true,
        })
        .unwrap();
    assert!(f.session.take_wave_views().is_none());
    assert!(f.session.request_wave_views(&valid.to_string()).is_err());
}

#[test]
fn cancellation_even_on_a_hot_source_drops_the_window() {
    let f = Fixture::new(false);
    let s = &f.session;
    let cache = &s.preview.cache;
    let asset = &s.controller.snapshot().document.assets()[0];
    let flag = AtomicBool::new(false);
    let result = cache.read(&s.dir, asset, &flag, |reader| {
        cache.tiles.samples(reader, 0..1024)?;
        flag.store(true, Ordering::Release);
        cache.tiles.samples(reader, 0..1024)
    });
    assert!(result.is_err());
    assert!(cache.read(&s.dir, asset, &flag, |_| Ok(())).is_err());
}
