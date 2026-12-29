//! One audio preparation path for arrangement placements and local launcher
//! instances. All decoding, resampling, comp and allocations happen off RT.
use super::{MAX_DECODED_BYTES, cancelled, comp};
use std::{collections::BTreeMap, sync::Arc};
use std::{collections::VecDeque, path::Path, sync::atomic::AtomicBool};
use studio_audio_engine::{PageReader, PreparedClip, PreparedSource};
mod paged;
use studio_domain::{
    ClipContent, ClipInstance, MediaAsset, NOMINAL_STRETCH_PPM, ProjectDocument, TrackId,
    audio_output_frame, audio_source_frame, audio_source_time,
};
use studio_media::{VerifiedWav, WavExpectation, resample_linear};
use studio_realtime_contracts::{BeatTime, MAX_PROJECT_SECONDS, SourceFrame};

/// Control-side projection of a forward, source-aligned audio placement.
pub fn audio_placement_frame(
    start: BeatTime,
    source_offset: SourceFrame,
    source_rate: u32,
    rate: u32,
    tempo: u32,
) -> Result<i64, String> {
    SourceGrid {
        stretch: NOMINAL_STRETCH_PPM,
        source_rate,
        rate,
        tempo,
    }
    .placement(start, source_offset, None)
}

/// Shared by the plan and the inspector. The first boundary heard in reverse
/// is the exclusive end of the window, measured against the complete media.
pub fn audio_clip_placement_frame(
    start: BeatTime,
    clip: &ClipInstance,
    source_rate: u32,
    source_frames: SourceFrame,
    rate: u32,
    tempo: u32,
) -> Result<i64, String> {
    let offset = clip.source_offset().ok_or("Clip sans source audio")?;
    let length = clip.source_length().ok_or("Clip sans source audio")?;
    let end = offset
        .0
        .checked_add(length.0)
        .ok_or("Fin source hors limites")?;
    if length.0 == 0
        || end > source_frames.0
        || source_frames.0 > u64::from(source_rate) * MAX_PROJECT_SECONDS
    {
        return Err("Fenêtre audio hors limites".into());
    }
    let grid = SourceGrid {
        source_rate,
        rate,
        tempo,
        stretch: clip.stretch_ppm(),
    };
    if clip.reverse() {
        grid.placement(start, SourceFrame(end), Some(source_frames))
    } else {
        grid.placement(start, offset, None)
    }
}

struct SourceGrid {
    source_rate: u32,
    rate: u32,
    tempo: u32,
    stretch: u32,
}

impl SourceGrid {
    fn ticks(&self, frame: i64) -> i64 {
        audio_source_time(frame, self.source_rate, self.tempo, self.stretch).ticks()
    }
    fn output(&self, frame: i64) -> i64 {
        audio_output_frame(frame, self.source_rate, self.rate, self.stretch)
    }
    fn frame(&self, time: BeatTime) -> i64 {
        audio_source_frame(time, self.source_rate, self.tempo, self.stretch)
    }

    fn placement(
        &self,
        start: BeatTime,
        edge: SourceFrame,
        reverse_end: Option<SourceFrame>,
    ) -> Result<i64, String> {
        if !(8000..=192000).contains(&self.source_rate)
            || !(8000..=192000).contains(&self.rate)
            || !(20000..=300000).contains(&self.tempo)
            || start.ticks() < 0
            || start.ticks() > i64::from(self.tempo) * 57_600
            || edge.0 > u64::from(self.source_rate) * MAX_PROJECT_SECONDS
        {
            return Err("Contexte de placement audio invalide".into());
        }
        let edge = edge.0 as i64;
        // The source coordinate at project zero is common to every piece.
        // In reverse, moving the start right decreases the source end by the
        // same number of ticks. Never round the hidden tail as a duration.
        let zero = BeatTime::from_ticks(if reverse_end.is_some() {
            self.ticks(edge) + start.ticks()
        } else {
            self.ticks(edge) - start.ticks()
        });
        // A cropped clip can be moved to project zero. Recover that source
        // boundary for *all* its fragments. Rounding just the first start to
        // zero can otherwise leave a one-frame gap or overlap at a later cut.
        let frame = self.frame(zero);
        let at_zero = if frame >= 0
            && reverse_end.is_none_or(|end| frame <= end.0 as i64)
            && self.ticks(frame) == zero.ticks()
        {
            self.output(frame)
        } else {
            zero.to_frames(self.rate, self.tempo)
        };
        Ok((self.output(edge) - at_zero).abs())
    }

    /// A cut at the first legal boundary outside the fade must preserve its
    /// slope. The locally rounded duration may exceed that window by a frame.
    fn fade_frames(&self, fade: BeatTime, edge: i64, from_end: bool) -> u64 {
        if fade == BeatTime::ZERO {
            return 0;
        }
        let direction = if from_end { -1 } else { 1 };
        let limit = BeatTime::from_ticks(self.ticks(edge) + direction * fade.ticks());
        let mut frame = self.frame(limit);
        if direction * (self.ticks(frame) - limit.ticks()) < 0 {
            frame += direction;
        }
        let available = self.output(edge).abs_diff(self.output(frame));
        available.min(fade.to_frames(self.rate, self.tempo) as u64)
    }
}

// File handles and verification receipts are job-local and never reach the
// engine. Reuse across slices of the same immutable WAV, with bounded eviction.
const OPEN_MEDIA_LIMIT: usize = 16;
struct OpenMedia {
    hash: String,
    dimensions: WavExpectation,
    reader: VerifiedWav,
}

// Rate and revision belong to this preparation. Equal source windows share
// one immutable PCM allocation, including duplicates at other placements.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Window {
    hash: String,
    rate: u32,
    stretch: u32,
    pitch: i16,
    source_rate: u32,
    channels: u16,
    frames: u64,
    start: usize,
    end: usize,
}

impl Window {
    /// Long audio lives on its full output grid. A cut, trim or inversion does
    /// not change the reader or split one long source into many resident ones.
    fn for_clip(c: &ClipInstance, asset: &MediaAsset, rate: u32) -> Result<Self, String> {
        let source_rate = asset.sample_rate();
        let stretch = c.stretch_ppm();
        let output = |f: u64| audio_output_frame(f as i64, source_rate, rate, stretch) as usize;
        let offset = c.source_offset().ok_or("Clip sans source audio")?.0;
        let length = c.source_length().ok_or("Clip sans source audio")?.0;
        let mut key = Self {
            hash: asset.hash().to_owned(),
            rate,
            stretch,
            pitch: c.pitch_cents(),
            source_rate,
            channels: asset.channels(),
            frames: asset.frames().0,
            start: 0,
            end: output(asset.frames().0),
        };
        if !key.paged() && !key.transformed() {
            key.start = output(offset);
            key.end = output(offset + length);
        }
        Ok(key)
    }
    fn transformed(&self) -> bool {
        self.stretch != NOMINAL_STRETCH_PPM || self.pitch != 0
    }
    fn paged(&self) -> bool {
        const THRESHOLD: u64 = 16 * 1024 * 1024 / 8;
        self.frames > THRESHOLD || self.end as u64 > THRESHOLD
    }
    fn open(
        &self,
        dir: &Path,
        asset: &MediaAsset,
        cancel: &AtomicBool,
    ) -> Result<VerifiedWav, String> {
        let expected = WavExpectation {
            sample_rate: self.source_rate,
            channels: self.channels,
            frames: self.frames,
        };
        let path = comp::checked_path(dir, asset)?;
        VerifiedWav::open(&path, expected, &self.hash, cancel)
            .map_err(|e| format!("{e} — {}", asset.relative_path()))
    }
}

/// Common admission for both compilation and capture preflight. Charge each
/// distinct audio window only once. Exclude the worker's temporary allowance
/// from the retained plan, but check it before any reader or process is opened.
pub(super) struct SourceBudget<T = ()> {
    pages: paged::Budget,
    windows: BTreeMap<Window, T>,
}
impl<T> Default for SourceBudget<T> {
    fn default() -> Self {
        Self {
            pages: paged::Budget::default(),
            windows: BTreeMap::new(),
        }
    }
}
impl<T> SourceBudget<T> {
    fn admit(&mut self, bytes: usize, key: &Window) -> Result<usize, String> {
        let retained = if key.paged() {
            self.pages.charge(key.end, key.transformed())?
        } else {
            (key.end - key.start + 2) * 8
        };
        let transient = if key.transformed() {
            studio_media::STRETCH_SCRATCH_BYTES
                + studio_media::STRETCH_PROCESS_DATA_BYTES
                + if key.paged() {
                    studio_audio_engine::PAGE_FRAMES * 8
                } else {
                    0
                }
        } else {
            VerifiedWav::SCRATCH_BYTES
        };
        bytes
            .checked_add(retained)
            .filter(|&n| n <= MAX_DECODED_BYTES - transient)
            .ok_or_else(|| {
                "Préparation dépassant 512 MiB avec lecteurs et buffers transitoires".into()
            })
    }
}
impl SourceBudget<()> {
    pub(super) fn estimate(
        &mut self,
        bytes: usize,
        c: &ClipInstance,
        asset: &MediaAsset,
        rate: u32,
    ) -> Result<usize, String> {
        let key = Window::for_clip(c, asset, rate)?;
        if self.windows.contains_key(&key) {
            return Ok(bytes);
        }
        let next = self.admit(bytes, &key)?;
        self.windows.insert(key, ());
        Ok(next)
    }
}

// Only weak references survive a job. Before reuse, the next job checks
// the open descriptor and content digest again. No cache access on RT.
type AudioBuffer = Vec<[f32; 2]>;
type WeakWindow = (Window, std::sync::Weak<AudioBuffer>);
static RECENT: std::sync::Mutex<VecDeque<WeakWindow>> = std::sync::Mutex::new(VecDeque::new());

pub(super) struct AudioPreparation<'a> {
    budget: SourceBudget<PreparedSource>,
    readers: Vec<Box<dyn PageReader>>,
    document: &'a ProjectDocument,
    dir: &'a Path,
    rate: u32,
    cancel: &'a AtomicBool,
    bytes: usize,
    opened: VecDeque<OpenMedia>,
}
impl<'a> AudioPreparation<'a> {
    pub(super) fn new(
        document: &'a ProjectDocument,
        dir: &'a Path,
        rate: u32,
        cancel: &'a AtomicBool,
        bytes: usize,
    ) -> Self {
        Self {
            document,
            dir,
            rate,
            cancel,
            bytes,
            opened: VecDeque::new(),
            budget: SourceBudget::default(),
            readers: Vec::new(),
        }
    }
    pub(super) fn admitted_bytes(&self) -> usize {
        self.bytes
    }
    pub(super) fn take_page_readers(&mut self) -> Vec<Box<dyn PageReader>> {
        std::mem::take(&mut self.readers)
    }
    fn audio_window(
        &mut self,
        asset: &MediaAsset,
        key: &Window,
    ) -> Result<Arc<AudioBuffer>, String> {
        let expected = WavExpectation {
            sample_rate: asset.sample_rate(),
            channels: asset.channels(),
            frames: asset.frames().0,
        };
        let hit = self
            .opened
            .iter()
            .position(|entry| entry.hash == asset.hash() && entry.dimensions == expected);
        if let Some(i) = hit {
            self.opened.make_contiguous()[..=i].rotate_right(1);
        } else {
            if self.opened.len() == OPEN_MEDIA_LIMIT {
                self.opened.pop_back();
            }
            let reader = key.open(self.dir, asset, self.cancel)?;
            self.opened.push_front(OpenMedia {
                hash: asset.hash().to_owned(),
                dimensions: expected,
                reader,
            });
        }
        let reader = &mut self.opened[0].reader;
        if let Ok(cache) = RECENT.lock()
            && let Some(data) = cache
                .iter()
                .find_map(|(k, w)| if k == key { w.upgrade() } else { None })
        {
            return Ok(data);
        }
        let decoded = if key.stretch == NOMINAL_STRETCH_PPM && key.pitch == 0 {
            reader.resample_window(self.rate, key.start..key.end, self.cancel)?
        } else {
            // Process a continuous source once, so a cut or reverse cannot
            // restart the stretcher in the middle of a transient.
            let nominal = audio_output_frame(
                asset.frames().0 as i64,
                asset.sample_rate(),
                self.rate,
                NOMINAL_STRETCH_PPM,
            )
            .max(1) as usize;
            studio_media::transform_window(
                reader,
                self.rate,
                0..nominal,
                key.end,
                key.pitch,
                self.cancel,
            )?
        };
        let samples = Arc::new(decoded);
        if let Ok(mut cache) = RECENT.lock() {
            cache.retain(|(k, w)| k != key && w.strong_count() > 0);
            if cache.len() >= 64 {
                cache.pop_back();
            }
            cache.push_front((key.clone(), Arc::downgrade(&samples)));
        }
        Ok(samples)
    }
    pub(super) fn clip(
        &mut self,
        c: &ClipInstance,
        track: TrackId,
        start: BeatTime,
    ) -> Result<PreparedClip, String> {
        cancelled(self.cancel)?;
        let d = self.document;
        let dir = self.dir;
        let rate = self.rate;
        let cancel = self.cancel;
        let mut bytes = self.bytes;
        let source = match *c.content() {
            ClipContent::Audio { asset, .. } => {
                comp::Source::Audio(d.asset(asset).ok_or("Média absent")?)
            }
            ClipContent::CompAudio { take_set, .. } => comp::Source::Comp {
                set: d.take_set(take_set).ok_or("Jeu de prises absent")?,
                clip: c,
            },
            ClipContent::Notes { .. } => return Err("Contenu audio attendu".into()),
        };
        let source_rate = source.sample_rate();
        let source_frames = match &source {
            comp::Source::Audio(asset) => asset.frames(),
            comp::Source::Comp { set, .. } => set.length(),
        };
        let grid = SourceGrid {
            stretch: c.stretch_ppm(),
            source_rate,
            rate,
            tempo: d.tempo_milli_bpm(),
        };
        let start_frame =
            audio_clip_placement_frame(start, c, source_rate, source_frames, rate, grid.tempo)?;
        let offset = c.source_offset().ok_or("Clip sans source audio")?.0 as i64;
        let length = c.source_length().ok_or("Clip sans source audio")?.0 as i64;
        let end = offset + length;
        let source_start = grid.output(offset) as usize;
        let source_end = grid.output(end) as usize;
        let length_frames = (source_end - source_start) as u64;
        if length_frames == 0 {
            return Err("Extrait plus court qu’une trame à la fréquence de sortie".into());
        }
        let t = d.track(track).ok_or("Piste absente")?;
        let (samples, source_offset) = if let comp::Source::Audio(asset) = source {
            let key = Window::for_clip(c, asset, rate)?;
            let source_offset = source_start - key.start;
            let prepared = if let Some(existing) = self.budget.windows.get(&key) {
                existing.clone()
            } else {
                bytes = self.budget.admit(bytes, &key)?;
                let prepared = if key.paged() {
                    let reader = self.readers.len();
                    let wav = key.open(dir, asset, cancel)?;
                    self.readers
                        .push(Box::new(paged::Reader::new(wav, &key, cancel)?));
                    PreparedSource::Paged {
                        reader,
                        frames: key.end,
                    }
                } else {
                    PreparedSource::Resident(self.audio_window(asset, &key)?)
                };
                self.budget.windows.insert(key, prepared.clone());
                prepared
            };
            (prepared, source_offset as u64)
        } else {
            bytes = bytes
                .checked_add((length_frames as usize + 2) * 8)
                .ok_or("Budget dépassé")?;
            let transient = source.transient_bytes(d, rate)?;
            if bytes
                .checked_add(transient)
                .is_none_or(|n| n > MAX_DECODED_BYTES)
            {
                return Err("Préparation dépassant 512 MiB avec buffers transitoires".into());
            }
            let audio = source.decode(d, dir, cancel)?;
            cancelled(cancel)?;
            let resampled = resample_linear(&audio, rate);
            cancelled(cancel)?;
            if resampled.is_empty() {
                return Err("Resampling impossible ou budget dépassé".into());
            }
            if source_end > resampled.len().saturating_add(1) {
                return Err("Clip au-delà de la source resamplée".into());
            }
            let mut samples = resampled
                .get(source_start..source_end.min(resampled.len()))
                .ok_or("Bornes du clip hors source resamplée")?
                .to_vec();
            if samples.len() < length_frames as usize {
                samples.resize(length_frames as usize, [0.0, 0.0]);
            }
            (samples.into(), 0)
        };
        let (first, last) = if c.reverse() {
            (end, offset)
        } else {
            (offset, end)
        };
        let prepared = PreparedClip {
            id: c.id().get(),
            track_id: t.id().get(),
            start_frame,
            source_offset,
            length_frames,
            fade_in_frames: grid
                .fade_frames(c.fade_in(), first, c.reverse())
                .min(length_frames),
            fade_out_frames: grid
                .fade_frames(c.fade_out(), last, !c.reverse())
                .min(length_frames),
            power_in: c.power_in(),
            power_out: c.power_out(),
            gain: c.gain(),
            pan: 0.0,
            muted: false,
            reverse: c.reverse(),
            samples,
        };
        self.bytes = bytes;
        Ok(prepared)
    }
}

/// Measure the exact audible source range after rate, pitch and time conversion.
/// Normalization is a local clip gain, before fades, faders, inserts and sends.
pub fn clip_peak_gain(
    document: &ProjectDocument,
    id: studio_domain::ClipId,
    dir: &Path,
    rate: u32,
    cancel: &AtomicBool,
) -> Result<f32, String> {
    let clip = document.clip(id).ok_or("Clip absent")?;
    let place = document
        .placement(id)
        .ok_or("Sélectionnez un clip de l’arrangement")?;
    if !(8000..=192000).contains(&rate) {
        return Err("Fréquence invalide".into());
    }
    let mut prepare = AudioPreparation::new(document, dir, rate, cancel, 0);
    let source = prepare.clip(clip, place.track(), place.start())?;
    let start = source.source_offset as usize;
    let end = start + source.length_frames as usize;
    let mut peak = 0f32;
    let mut measure = |block: &[[f32; 2]]| -> Result<(), String> {
        cancelled(cancel)?;
        for sample in block.iter().flatten() {
            if !sample.is_finite() {
                return Err("Niveau non fini".into());
            }
            peak = peak.max(sample.abs());
        }
        Ok(())
    };
    match source.samples {
        PreparedSource::Resident(samples) => {
            let window = samples
                .get(start..end)
                .ok_or("Fenêtre de normalisation invalide")?;
            for block in window.chunks(studio_audio_engine::PAGE_FRAMES) {
                measure(block)?
            }
        }
        PreparedSource::Paged { reader, .. } => {
            let mut buffer = [[0.; 2]; studio_audio_engine::PAGE_FRAMES];
            for frame in (start..end).step_by(buffer.len()) {
                let n = buffer.len().min(end - frame);
                let block = &mut buffer[..n];
                prepare.readers[reader].read(frame, block, cancel)?;
                measure(block)?;
            }
        }
    }
    if peak == 0. {
        return Err("Extrait silencieux, gain inchangé".into());
    }
    let gain = 10f32.powf(-1. / 20.) / peak;
    if gain > 4. {
        return Err("La cible de −1 dBFS dépasserait le gain maximal du clip (×4)".into());
    }
    Ok(gain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_domain::AssetId;

    #[test]
    fn reverse_placement_at_slow_tempo_rounds_the_shared_origin_only_once() {
        let grid = SourceGrid {
            stretch: NOMINAL_STRETCH_PPM,
            source_rate: 44_100,
            rate: 96_000,
            tempo: 20_000,
        };
        let start = BeatTime::from_ticks(6_975_078);
        let full = SourceFrame(961_253);
        let edge = SourceFrame(939_773);
        let placed = grid.placement(start, edge, Some(full)).unwrap();
        // The source origin lies at output frame 4_138_288. Rounding the
        // hidden tail separately would yield 2_092_525, two frames late.
        assert_eq!(placed, 4_138_288 - 2_045_764);
        assert_eq!(placed - start.to_frames(grid.rate, grid.tempo), 1);
        assert_eq!(grid.placement(BeatTime::ZERO, edge, Some(full)), Ok(0));
    }

    #[test]
    fn copied_windows_share_one_allocation_and_admission_across_placements() {
        let dir =
            std::env::temp_dir().join(format!("studio-prepared-copies-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let wav = dir.join("source.wav");
        studio_media::write_wav(&wav, 44100, &[[0.125, -0.25]; 441]).unwrap();
        let asset = studio_project_store::DirectoryRepository::new()
            .import_wav(&dir, &wav)
            .unwrap();
        let mut d = ProjectDocument::new("Fenêtre partagée");
        let first = d.import_audio(asset, "A".into(), BeatTime::ZERO).unwrap();
        let second = d
            .duplicate_clip(first, BeatTime::from_ticks(960000))
            .unwrap();
        let flag = AtomicBool::new(false);
        let mut reader = AudioPreparation::new(
            &d,
            &dir,
            48000,
            &flag,
            MAX_DECODED_BYTES - VerifiedWav::SCRATCH_BYTES - 482 * 8,
        );
        let mut read = |id| {
            let place = d.placement(id).unwrap();
            reader
                .clip(d.clip(id).unwrap(), place.track(), place.start())
                .unwrap()
        };
        let a = read(first);
        let b = read(second);
        assert!(std::ptr::eq(a.samples.resident(), b.samples.resident()));
        assert_ne!(a.start_frame, b.start_frame);
        assert_ne!(a.id, b.id);
        assert_eq!(
            reader.admitted_bytes(),
            MAX_DECODED_BYTES - VerifiedWav::SCRATCH_BYTES
        );
        drop(reader);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn short_slices_of_long_media_pay_for_the_window_before_io() {
        // A resident 30 s source pays for the 1 s trimmed window.
        // A 15 min source uses the bounded page pool across all its cuts.
        for duration in [30u64, 900] {
            let rate = 48_000;
            let hash = "b".repeat(64);
            let asset = MediaAsset::new(
                AssetId::new(0),
                hash.clone(),
                format!("media/{hash}.wav"),
                rate,
                2,
                SourceFrame(duration * u64::from(rate)),
            )
            .unwrap();
            let mut d = ProjectDocument::new("Fenêtre");
            let id = d
                .import_audio(asset, "Morceau".into(), BeatTime::ZERO)
                .unwrap();
            let trim = BeatTime::from_frames(
                (duration as i64 - 1) * i64::from(rate),
                rate,
                d.tempo_milli_bpm(),
            );
            d.trim_clip(id, trim, BeatTime::ZERO).unwrap();
            let place = d.placement(id).unwrap();
            let cancel = AtomicBool::new(false);
            let run = |used| {
                let mut reader =
                    AudioPreparation::new(&d, Path::new("/dev/null"), rate, &cancel, used);
                reader
                    .clip(d.clip(id).unwrap(), place.track(), place.start())
                    .err()
                    .unwrap()
            };
            let retained = if duration == 30 {
                (rate as usize + 2) * 8
            } else {
                let frames = duration as usize * rate as usize;
                let reserved = paged::Budget::default().charge(frames, false).unwrap();
                assert!(
                    reserved > studio_audio_engine::PAGE_POOL_BYTES && reserved < 65 * 1024 * 1024
                );
                reserved
            };
            let used = MAX_DECODED_BYTES - VerifiedWav::SCRATCH_BYTES - retained;
            assert!(run(used).contains("manquant"));
            assert!(run(used + 1).contains("512 MiB"));
        }
    }
}
