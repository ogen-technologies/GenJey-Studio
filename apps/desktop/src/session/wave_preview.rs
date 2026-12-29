//! Source previews live outside playback, edits and save. Each surface owns
//! its latest request; only the verified descriptors and tiles are shared.
use super::*;
use std::{
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use studio_domain::{ClipInstance, MediaAsset};
use studio_media::{MEDIA_BLOCK_FRAMES, VerifiedWav, WavExpectation};

mod cache;
#[cfg(test)]
mod progressive_tests;
mod tiles;
mod views;
mod worker;

use cache::Cache;
use worker::{Job, Worker};

const MAX_WINDOW: usize = 262_144;
const MAX_POINTS: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    generation: u64,
    revision: u64,
}

struct Source {
    asset: MediaAsset,
    clip: Range<usize>,
    reverse: bool,
}

impl Source {
    fn new(clip: &ClipInstance, asset: &MediaAsset) -> Option<Self> {
        let start = usize::try_from(clip.source_offset()?.0).ok()?;
        let length = usize::try_from(clip.source_length()?.0).ok()?;
        let end = start.checked_add(length)?;
        (length > 0 && end as u64 <= asset.frames().0).then(|| Self {
            asset: asset.clone(),
            clip: start..end,
            reverse: clip.reverse(),
        })
    }

    // The local view goes forward in playback order, the cache always goes
    // forward on the absolute source grid, including for trimmed reverses.
    fn window(&self, local: Range<usize>) -> Range<usize> {
        if self.reverse {
            self.clip.end - local.end..self.clip.end - local.start
        } else {
            self.clip.start + local.start..self.clip.start + local.end
        }
    }
}

struct Request {
    key: String,
    dir: PathBuf,
    source: Source,
    local: Range<usize>,
}

impl Request {
    fn render(self, cache: &Cache, cancel: &AtomicBool) -> String {
        let raw = self.local.len() <= MAX_POINTS;
        let result = cache.read(&self.dir, &self.source.asset, cancel, |reader| {
            let window = self.source.window(self.local);
            let mut frames = if raw {
                // Step one is also the editor's exact sample cache.
                cache.tiles.samples(reader, window)?
            } else {
                let mut frames = vec![[0.; 2]; window.len()];
                for (i, page) in frames.chunks_mut(MEDIA_BLOCK_FRAMES).enumerate() {
                    reader.read_block(window.start + i * MEDIA_BLOCK_FRAMES, page)?;
                }
                frames
            };
            if self.source.reverse {
                frames.reverse();
            }
            Ok(frames)
        });
        if cancel.load(Ordering::Acquire) {
            return String::new();
        }
        let key = self.key;
        match result {
            Ok(frames) if raw => serde_json::json!({"key":key, "raw":true, "points":frames}),
            Ok(frames) => serde_json::json!({"key":key, "raw":false, "points":studio_media::waveform(&frames,MAX_POINTS)}),
            Err(_) => serde_json::json!({"key":key, "failed":true}),
        }.to_string()
    }
}

#[derive(Default)]
pub(super) struct Preview {
    cache: Arc<Cache>,
    worker: Option<Worker>,
    selected: String,
    views: [Option<Worker>; 3],
    next: usize,
}

impl Session {
    fn wave_scope(&self) -> Scope {
        Scope {
            generation: self.generation,
            revision: self.document_revision(),
        }
    }

    pub(super) fn request_wave(&mut self, id: &str, first: f64, last: f64) -> Result<(), String> {
        if id != self.selected
            || first.fract() != 0.
            || last.fract() != 0.
            || first < 0.
            || last <= first
            || last - first > MAX_WINDOW as f64
        {
            return Err("Fenêtre audio invalide".into());
        }
        let d = &self.controller.snapshot().document;
        let c = d
            .clip(ClipId::new(id.parse().map_err(|_| "Clip invalide")?))
            .ok_or("Clip absent")?;
        let source = c
            .asset()
            .and_then(|a| d.asset(a))
            .and_then(|a| Source::new(c, a))
            .ok_or("Aperçu sans source simple")?;
        if last > source.clip.len() as f64 {
            return Err("Fenêtre hors du clip".into());
        }
        let scope = self.wave_scope();
        let request = Request {
            key: format!(
                "{}:{}:{}:{}:{}",
                scope.generation, scope.revision, id, first as usize, last as usize
            ),
            dir: self.dir.clone(),
            source,
            local: first as usize..last as usize,
        };
        self.preview.selected = id.to_owned();
        Worker::submit(
            &mut self.preview.worker,
            &self.preview.cache,
            scope,
            Job::Legacy(request),
        )
    }

    pub(crate) fn take_wave_preview(&mut self) -> Option<String> {
        let scope = self.wave_scope();
        let worker = self.preview.worker.as_mut()?;
        if self.closing || self.preview.selected != self.selected {
            worker.cancel();
            return None;
        }
        worker.take(scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    use studio_domain::{AssetId, ProjectDocument};
    use studio_realtime_contracts::SourceFrame;

    fn wait(s: &mut Session) -> serde_json::Value {
        let begin = Instant::now();
        loop {
            if let Some(json) = s.take_wave_preview() {
                return serde_json::from_str(&json).unwrap();
            }
            assert!(
                begin.elapsed() < Duration::from_secs(5),
                "wave preview timeout"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn bounded_wave_reads_trimmed_stereo_in_both_directions_and_rejects_stale_results() {
        let dir = std::env::temp_dir().join(format!(
            "studio-view-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("media")).unwrap();
        let signal: Vec<_> = (0..16000)
            .map(|i| [i as f32 / 16384., -(i as f32) / 32768.])
            .collect();
        let file = dir.join("source.wav");
        studio_media::write_wav(&file, 8000, &signal).unwrap();
        let hash = studio_media::content_hash(&file).unwrap();
        let name = format!("media/{hash}.wav");
        fs::rename(&file, dir.join(&name)).unwrap();
        let asset = MediaAsset::new(
            AssetId::new(0),
            hash,
            name.clone(),
            8000,
            2,
            SourceFrame(16000),
        )
        .unwrap();
        let mut d = ProjectDocument::new("Preview");
        let id = d.import_audio(asset, "A".into(), BeatTime::ZERO).unwrap();
        d.trim_clip(id, BeatTime::from_ticks(TICKS_PER_BEAT), BeatTime::ZERO)
            .unwrap();
        let mut s = Session::new(dir.clone(), Err("No project worker".into()));
        s.controller = ProjectController::new(d).unwrap();
        let clip = id.get().to_string();
        s.selected = clip.clone();
        for (start, end) in [
            (0., 300_000.),
            (-1., 1.),
            (0., 12001.),
            (4., 4.),
            (0., f64::NAN),
            (1.2, 2.),
        ] {
            assert!(s.request_wave(&clip, start, end).is_err());
        }
        assert!(s.request_wave("998", 0., 3.).is_err());
        s.dispatch("clip.waveform", &clip, 0., 12000.).unwrap();
        let bins = wait(&mut s);
        assert_eq!(bins["raw"], false);
        assert_eq!(bins["points"].as_array().unwrap().len(), MAX_POINTS);
        for i in 0..16 {
            s.request_wave(&clip, i as f64, i as f64 + 3.).unwrap();
        }
        let frames = wait(&mut s);
        assert_eq!(frames["raw"], true);
        assert_eq!(frames["points"], serde_json::json!(signal[4015..4018]));
        assert!(!s.dirty && !s.busy && !s.controller.can_undo());
        s.request_wave(&clip, 0., 3.).unwrap();
        s.controller
            .execute(EditCommand::SetClipProperties {
                clip: id,
                gain: 1.,
                reverse: true,
            })
            .unwrap();
        let start = Instant::now();
        while s
            .preview
            .worker
            .as_ref()
            .unwrap()
            .slots
            .reply
            .lock()
            .unwrap()
            .is_none()
        {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(s.take_wave_preview().is_none());
        s.request_wave(&clip, 1., 4.).unwrap();
        assert_eq!(
            wait(&mut s)["points"],
            serde_json::json!([signal[15998], signal[15997], signal[15996]])
        );
        fs::write(dir.join(&name), b"invalid").unwrap();
        s.request_wave(&clip, 10., 15.).unwrap();
        assert_eq!(wait(&mut s)["failed"], true);
        s.dispatch("project.close", "", 0., 0.).unwrap();
        assert!(s.preview.worker.is_none());
        drop(s);
        fs::remove_dir_all(dir).unwrap();
    }
}
