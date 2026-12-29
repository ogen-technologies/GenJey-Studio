//! Control creates the pool and retires it. Only a sole worker ever calls the
//! reader. A page has a single owner, alternating between the pool and two
//! bounded SPSC queues. The callback never frees memory or waits for a miss.
use crate::{AudioEngine, PreparedClip, RenderPlan, launcher_sources::LauncherContent};
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

pub const PAGE_FRAMES: usize = 4096;
pub const MAX_PAGES: usize = 2048;
pub const PAGE_POOL_BYTES: usize = MAX_PAGES * PAGE_FRAMES * 8;
const NONE: u16 = u16::MAX;

pub trait PageReader: Send {
    fn frames(&self) -> usize;
    fn read(
        &mut self,
        start: usize,
        out: &mut [[f32; 2]],
        cancel: &AtomicBool,
    ) -> Result<(), String>;
}

#[derive(Clone, Debug)]
pub enum PreparedSource {
    Resident(Arc<Vec<[f32; 2]>>),
    Paged { reader: usize, frames: usize },
}
impl From<Vec<[f32; 2]>> for PreparedSource {
    fn from(v: Vec<[f32; 2]>) -> Self {
        Self::Resident(Arc::new(v))
    }
}
impl PreparedSource {
    pub fn resident(&self) -> &[[f32; 2]] {
        if let Self::Resident(v) = self { v } else { &[] }
    }
    pub(crate) fn frames(&self) -> usize {
        match self {
            Self::Resident(v) => v.len(),
            Self::Paged { frames, .. } => *frames,
        }
    }
    pub(crate) fn bytes(&self) -> usize {
        if let Self::Resident(v) = self {
            v.capacity() * 8
        } else {
            0
        }
    }
    pub(crate) fn identity(&self) -> *const Vec<[f32; 2]> {
        if let Self::Resident(v) = self {
            Arc::as_ptr(v)
        } else {
            std::ptr::null()
        }
    }
    #[inline]
    pub(crate) fn sample(
        &self,
        bank: Option<&PageBank>,
        frame: usize,
        metrics: &mut crate::EngineMetrics,
    ) -> [f32; 2] {
        match self {
            Self::Resident(v) => v[frame],
            Self::Paged { reader, .. } => {
                if let Some(v) = bank.and_then(|b| b.lookup(*reader, frame)) {
                    return v;
                }
                metrics.missing_frames = metrics.missing_frames.saturating_add(1);
                [0.; 2]
            }
        }
    }
}

struct Ticket {
    reader: usize,
    page: usize,
    slot: usize,
    epoch: u64,
    data: Box<[[f32; 2]]>,
    valid: bool,
}
struct Slot {
    owner: Option<(usize, usize)>,
    data: Option<Box<[[f32; 2]]>>,
    touched: u64,
    ready: bool,
}
struct SourceIndex {
    map: Vec<u16>,
}
pub(crate) struct PageBank {
    index: Vec<SourceIndex>,
    slots: Vec<Slot>,
    next: usize,
    cycle: u64,
    quota: usize,
    requests: Producer<Ticket>,
    replies: Consumer<Ticket>,
    epoch: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    fault: bool,
}
impl std::fmt::Debug for PageBank {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageBank")
            .field("slots", &self.slots.len())
            .finish()
    }
}
impl Drop for PageBank {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl PageBank {
    fn new(mut readers: Vec<Box<dyn PageReader>>) -> Result<Self, String> {
        let mut total = 0usize;
        let mut index = Vec::new();
        for r in &readers {
            let count = r.frames().div_ceil(PAGE_FRAMES);
            total = total
                .checked_add(count)
                .ok_or("Dimensions de pages invalides")?;
            if count == 0 || total > 2_097_152 {
                return Err("Index de lecture hors limites".into());
            }
            index.push(SourceIndex {
                map: vec![NONE; count],
            });
        }
        let limit = total.min(MAX_PAGES);
        if limit == 0 {
            return Err("Aucun lecteur audio".into());
        }
        let slots = (0..limit)
            .map(|_| Slot {
                owner: None,
                data: Some(vec![[0.; 2]; PAGE_FRAMES].into_boxed_slice()),
                touched: 0,
                ready: false,
            })
            .collect();
        let (requests, mut work) = RingBuffer::<Ticket>::new(limit);
        let (mut ready, replies) = RingBuffer::<Ticket>::new(limit);
        let cancel = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicU64::new(1));
        let stop = cancel.clone();
        let current = epoch.clone();
        let worker = std::thread::Builder::new()
            .name("studio-pages".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    let Ok(mut job) = work.pop() else {
                        std::thread::sleep(Duration::from_micros(300));
                        continue;
                    };
                    if job.epoch == current.load(Ordering::Acquire) {
                        let r = &mut readers[job.reader];
                        let start = job.page * PAGE_FRAMES;
                        let count = (r.frames() - start).min(PAGE_FRAMES);
                        let dest = &mut job.data[..count];
                        job.valid = r.read(start, dest, &stop).is_ok()
                            && dest
                                .iter()
                                .flatten()
                                .all(|v| v.is_finite() && v.abs() <= 16.);
                    }
                    // At most one ticket exists for each slot.
                    if ready.push(job).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            index,
            slots,
            next: 0,
            cycle: 0,
            quota: 0,
            requests,
            replies,
            epoch,
            cancel,
            worker: Some(worker),
            fault: false,
        })
    }

    pub(crate) fn seek(&mut self) {
        self.epoch.fetch_add(1, Ordering::Release);
    }
    fn begin(&mut self) {
        self.cycle = self.cycle.wrapping_add(1);
        self.quota = 128;
        for _ in 0..128 {
            let Ok(ticket) = self.replies.pop() else {
                break;
            };
            let slot = &mut self.slots[ticket.slot];
            debug_assert!(slot.data.is_none());
            slot.data = Some(ticket.data);
            if ticket.epoch == self.epoch.load(Ordering::Acquire) {
                slot.ready = ticket.valid;
                self.fault |= !ticket.valid;
            } else {
                slot.owner = None;
                self.index[ticket.reader].map[ticket.page] = NONE;
            }
        }
    }
    #[inline]
    fn lookup(&self, reader: usize, frame: usize) -> Option<[f32; 2]> {
        let i = *self.index.get(reader)?.map.get(frame / PAGE_FRAMES)?;
        let slot = self.slots.get(i as usize)?;
        if !slot.ready {
            return None;
        }
        Some(slot.data.as_ref()?[frame % PAGE_FRAMES])
    }
    fn request(&mut self, reader: usize, page: usize) -> bool {
        let Some(entry) = self
            .index
            .get(reader)
            .and_then(|r| r.map.get(page))
            .copied()
        else {
            return false;
        };
        if entry != NONE {
            let slot = &mut self.slots[entry as usize];
            slot.touched = self.cycle;
            return slot.ready;
        }
        if self.quota == 0 {
            return false;
        }
        // Clock eviction skips pending slots and pages touched by this block.
        for _ in 0..self.slots.len().min(64) {
            let i = self.next;
            self.next = (self.next + 1) % self.slots.len();
            let slot = &mut self.slots[i];
            if slot.touched == self.cycle {
                continue;
            }
            let Some(data) = slot.data.take() else {
                continue;
            };
            if let Some((r, p)) = slot.owner.take() {
                self.index[r].map[p] = NONE
            }
            slot.ready = false;
            let ticket = Ticket {
                reader,
                page,
                slot: i,
                epoch: self.epoch.load(Ordering::Acquire),
                data,
                valid: false,
            };
            match self.requests.push(ticket) {
                Ok(()) => {
                    slot.owner = Some((reader, page));
                    slot.touched = self.cycle;
                    self.index[reader].map[page] = i as u16;
                    self.quota -= 1;
                }
                Err(PushError::Full(ticket)) => slot.data = Some(ticket.data),
            }
            break;
        }
        false
    }

    pub(crate) fn region(&mut self, clip: &PreparedClip, local: u64, count: u64) -> bool {
        let PreparedSource::Paged { reader, .. } = clip.samples else {
            return true;
        };
        if count == 0 || local >= clip.length_frames {
            return true;
        }
        let n = count.min(clip.length_frames - local);
        let first = clip.source_offset
            + if clip.reverse {
                clip.length_frames - local - n
            } else {
                local
            };
        let lo = first as usize / PAGE_FRAMES;
        let hi = (first + n - 1) as usize / PAGE_FRAMES;
        let mut all = true;
        for j in 0..=hi - lo {
            all &= self.request(reader, if clip.reverse { hi - j } else { lo + j });
        }
        all
    }
    pub(crate) fn looping(&mut self, clip: &PreparedClip, phase: u64, count: u64) -> bool {
        let local = phase % clip.length_frames;
        let count = count.min(clip.length_frames);
        let n = count.min(clip.length_frames - local);
        self.region(clip, local, n) & self.region(clip, 0, count - n)
    }
}

impl RenderPlan {
    /// Called only on a preparation worker, before publishing the plan.
    pub fn with_page_readers(
        mut self,
        readers: Vec<Box<dyn PageReader>>,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        let sources =
            self.clips
                .iter()
                .map(|u| &u.clip)
                .chain(
                    self.playback
                        .launcher
                        .iter()
                        .filter_map(|s| match &s.content {
                            LauncherContent::Audio(u) => Some(&u.clip),
                            _ => None,
                        }),
                );
        for clip in sources {
            if let PreparedSource::Paged { reader, frames } = clip.samples
                && readers.get(reader).is_none_or(|r| r.frames() != frames)
            {
                return Err("Source paginée incohérente".into());
            }
        }
        if !readers.is_empty() {
            self.playback.pages = Some(Box::new(PageBank::new(readers)?));
            // Prime the heads of a full scene before the plan goes live.
            // Requiring every slot at once could starve the arrangement.
            let until = std::time::Instant::now() + Duration::from_secs(10);
            if let Some(bank) = &mut self.playback.pages {
                loop {
                    bank.begin();
                    let mut ready = true;
                    for u in self
                        .playback
                        .launcher
                        .iter()
                        .filter_map(|s| match &s.content {
                            LauncherContent::Audio(u)
                                if matches!(u.clip.samples, PreparedSource::Paged { .. }) =>
                            {
                                Some(u)
                            }
                            _ => None,
                        })
                        .take(studio_realtime_contracts::MAX_TRACKS)
                    {
                        ready &= bank.looping(&u.clip, 0, PAGE_FRAMES as u64);
                    }
                    if ready {
                        break;
                    }
                    if cancel.load(Ordering::Acquire)
                        || bank.fault
                        || bank.replies.is_abandoned()
                        || std::time::Instant::now() >= until
                    {
                        return Err("Préparation des sources de scène interrompue".into());
                    }
                    std::thread::sleep(Duration::from_micros(150));
                }
            }
            self.wait_at(0, PAGE_FRAMES, cancel)?;
        }
        Ok(self)
    }
    pub fn page_pool_bytes(&self) -> usize {
        self.playback
            .pages
            .as_ref()
            .map_or(0, |p| p.slots.len() * PAGE_FRAMES * 8)
    }
    pub(crate) fn request_media(
        &mut self,
        start: i64,
        frames: usize,
        loop_range: Option<(i64, i64)>,
        allow_prefetch: bool,
    ) -> bool {
        let Some(bank) = self.playback.pages.as_deref_mut() else {
            return true;
        };
        bank.begin();
        let mut ready = true;
        let mut run = |at: i64, n: i64| {
            let mut all = true;
            for u in &self.clips {
                if u.clip.start_frame >= at.saturating_add(n) {
                    break;
                }
                if u.end <= at || u.clip.muted {
                    continue;
                }
                let local = at.saturating_sub(u.clip.start_frame).max(0);
                let length = at.saturating_add(n).min(u.end) - at.max(u.clip.start_frame);
                if length > 0 {
                    all &= bank.region(&u.clip, local as u64, length as u64);
                }
            }
            all & self
                .playback
                .performance
                .request(at, n, |index, phase, frames| {
                    match &self.playback.launcher[index].content {
                        LauncherContent::Audio(u) => bank.looping(&u.clip, phase, frames),
                        _ => true,
                    }
                })
        };
        ready &= run(start, frames as i64);
        if let Some((a, b)) = loop_range
            && start.saturating_add(frames as i64) >= b
        {
            ready &= run(a, frames as i64)
        }
        let required = ready;
        if allow_prefetch {
            run(start, 2 * i64::from(self.sample_rate));
            if let Some((a, _)) = loop_range {
                run(a, PAGE_FRAMES as i64);
            }
        }
        required
    }

    /// Worker only. Prime around the session cursor as well as time zero
    /// before replacing a live plan after a cut, move or effect edit.
    pub fn prime_cursor(&mut self, position: i64, cancel: &AtomicBool) -> Result<(), String> {
        if self.playback.pages.is_none() || position < 0 {
            return Ok(());
        }
        self.wait_at(position, PAGE_FRAMES, cancel)?;
        // Start fetching upcoming clips without waiting on the entire
        // lookahead. Dense arrangements need only the first block to fit.
        self.request_media(position, PAGE_FRAMES, None, true);
        Ok(())
    }

    fn wait_at(&mut self, start: i64, frames: usize, cancel: &AtomicBool) -> Result<(), String> {
        if self.playback.pages.is_none() {
            return Ok(());
        }
        let until = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let ready = self.request_media(start, frames, None, false);
            if ready {
                return Ok(());
            }
            if cancel.load(Ordering::Acquire) {
                return Err("Rendu annulé".into());
            }
            let bank = self.playback.pages.as_ref().unwrap();
            if bank.fault || bank.replies.is_abandoned() || std::time::Instant::now() >= until {
                return Err("Page audio manquante ou source modifiée. Rendu interrompu.".into());
            }
            std::thread::sleep(Duration::from_micros(150));
        }
    }
}
impl AudioEngine {
    /// RT. Never block on disk. A seek into a long recording can otherwise
    /// consume the attack of a cut before its first page has arrived. Render
    /// a paused physical block while priming, with the transport left at the
    /// requested sample. A failing reader cannot stall transport indefinitely.
    pub(super) fn buffer_seek(&mut self, frames: u32) -> bool {
        if self.seek_buffer_left == 0
            || !self.playing
            || frames == 0
            || frames as usize > studio_realtime_contracts::MAX_BLOCK_FRAMES
        {
            return false;
        }
        if self.recording.is_some()
            || self.midi_countin != 0
            || self.input_monitor.is_some()
            || self.playback.launcher_active()
            || self.plan.playback.pages.is_none()
        {
            self.seek_buffer_left = 0;
            return false;
        }
        self.pages_requested = true;
        if self
            .plan
            .request_media(self.transport.0, frames as usize, self.loop_range, true)
            || self.plan.playback.pages.as_ref().is_some_and(|p| p.fault)
        {
            self.seek_buffer_left = 0;
            return false;
        }
        self.seek_buffer_left = self.seek_buffer_left.saturating_sub(frames);
        true
    }

    /// Only for offline clients. Never called by the live audio callback.
    pub fn wait_for_media(&mut self, frames: usize, cancel: &AtomicBool) -> Result<(), String> {
        self.plan.wait_at(self.transport.0, frames, cancel)
    }
}
