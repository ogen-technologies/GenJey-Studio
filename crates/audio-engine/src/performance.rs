//! An editable performance lane masks only the normal sequencer. Input,
//! instruments, live launches, effects and the mix graph keep their one owner.
use crate::{PreparedClip, RenderPlan, launcher_sources::LauncherContent};

#[derive(Debug, Clone, Copy)]
pub struct PreparedRegion {
    pub track: u64,
    pub start: i64,
    pub end: i64,
    pub clip: Option<u64>,
    pub phase: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    pub region: PreparedRegion,
    pub source: Option<usize>,
}
impl Span {
    pub fn phase(self, at: i64) -> u64 {
        self.region.phase + (at - self.region.start) as u64
    }
}
#[derive(Default, Debug)]
pub(crate) struct Performance(Vec<Span>);
impl Performance {
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Returns active owner, next subdivision of the block, hard transition.
    pub fn at(&self, track: u64, at: i64, count: usize) -> (Option<Span>, usize, bool) {
        let n = self
            .0
            .partition_point(|s| (s.region.track, s.region.end) <= (track, at));
        let end = n > 0 && self.0[n - 1].region.track == track && self.0[n - 1].region.end == at;
        let Some(span) = self.0.get(n).filter(|s| s.region.track == track) else {
            return (None, count, end);
        };
        let a = span.region.start;
        if at < a {
            return (None, count.min(a.saturating_sub(at) as usize), end);
        }
        (
            Some(*span),
            count.min((span.region.end - at) as usize),
            end || a == at,
        )
    }
    pub fn request(&self, at: i64, n: i64, mut read: impl FnMut(usize, u64, u64) -> bool) -> bool {
        let mut ok = true;
        for span in &self.0 {
            let lo = at.max(span.region.start);
            let hi = at.saturating_add(n).min(span.region.end);
            if lo < hi
                && let Some(src) = span.source
            {
                ok &= read(src, span.phase(lo), (hi - lo) as u64)
            }
        }
        ok
    }
}
impl RenderPlan {
    /// Control thread only. A pre-fader freeze contains the selected track's
    /// arrangement, any played regions and its own insert tails. Other tracks
    /// and downstream buses must not pad this stem with unrelated silence.
    pub fn freeze_frames(&self, id: u64) -> Option<u64> {
        let track = self.tracks.as_ref()?.tracks.iter().find(|t| t.id == id)?;
        let last = self.last_source_frame(id)?.max(0) as u64;
        let tail = track
            .tail_frames
            .min(u64::from(self.sample_rate) * u64::from(track.release_limit_seconds()));
        Some(last.saturating_add(tail).min(self.end_frame.max(0) as u64))
    }

    fn last_source_frame(&self, id: u64) -> Option<i64> {
        let clips = self
            .clips
            .iter()
            .filter(|c| c.clip.track_id == id)
            .map(|c| c.end);
        let instruments = self
            .instruments
            .iter()
            .filter(|i| i.prepared.track_id == id)
            .map(|i| i.prepared.end_frame);
        let regions = self
            .playback
            .performance
            .0
            .iter()
            .filter(|s| s.region.track == id && s.region.clip.is_some())
            .map(|s| s.region.end);
        clips.chain(instruments).chain(regions).max()
    }

    pub fn with_performance(mut self, mut regions: Vec<PreparedRegion>) -> Result<Self, String> {
        if regions.len() > 4096 || !self.playback.performance.empty() {
            return Err("Nombre de régions invalide".into());
        }
        regions.sort_by_key(|r| (r.track, r.start));
        let mut previous = None;
        for r in regions {
            if r.start < 0
                || r.end <= r.start
                || r.end > 3600 * i64::from(self.sample_rate)
                || r.phase > 3600 * u64::from(self.sample_rate)
                || previous.is_some_and(|(t, end)| t == r.track && end > r.start)
                || r.track == 0
                || !self.playback.source_tracks.contains(&r.track)
            {
                return Err("Piste, phase ou position de prise invalide".into());
            }
            let source = r
                .clip
                .map(|clip| {
                    self.playback
                        .launcher
                        .iter()
                        .position(|u| u.clip == clip && u.track == r.track)
                        .ok_or("Clip de performance introuvable")
                })
                .transpose()?;
            previous = Some((r.track, r.end));
            self.playback.performance.0.push(Span { region: r, source });
        }
        // Regions are now known. A long room on an opening clip must not
        // append its entire release to an unrelated later dry track.
        if let Some(pipeline) = &self.tracks
            && pipeline.tracks.iter().any(|t| t.extended_release)
        {
            let last = pipeline
                .routing
                .last_release(&pipeline.tracks, |id| self.last_source_frame(id));
            self.end_frame = self.end_frame.min(last.max(pipeline.base_end));
        }
        Ok(self)
    }
}
impl PreparedClip {
    #[inline]
    pub(crate) fn at_phase(&self, phase: u64) -> (u64, usize) {
        let local = phase % self.length_frames;
        let frame = self.source_offset
            + if self.reverse {
                self.length_frames - 1 - local
            } else {
                local
            };
        (local, frame as usize)
    }
}

impl crate::AudioEngine {
    /// Returns the segment size and masks arrangement clips where a recorded
    /// take is active. The live runtime remains unchanged.
    pub(crate) fn mix_take(
        &mut self,
        auth: &mut [crate::playback::TrackRuntime; studio_realtime_contracts::MAX_TRACKS],
        start: i64,
        offset: usize,
        mut n: usize,
        left: &mut [f32],
        right: &mut [f32],
    ) -> usize {
        use studio_realtime_contracts::TrackPlaybackAuthority as A;
        let meta = &self.plan.playback;
        let mut intervals = [None; studio_realtime_contracts::MAX_TRACKS];
        for (i, rt) in auth.iter_mut().enumerate() {
            if rt.track == 0 || rt.authority != A::Arrangement {
                continue;
            }
            let (span, next, _) = meta.performance.at(rt.track, start, n);
            n = next;
            if let Some(span) = span {
                rt.authority = A::LauncherSilent;
                intervals[i] = span.source.map(|src| (src, span.phase(start)));
            }
        }
        let manual = self.plan.manual();
        for (src, phase) in intervals.into_iter().flatten() {
            if let LauncherContent::Audio(unit) = &meta.launcher[src].content
                && !unit.clip.muted
            {
                for i in 0..n {
                    let (local, frame) = unit.clip.at_phase(phase + i as u64);
                    let x =
                        unit.clip
                            .samples
                            .sample(meta.pages.as_deref(), frame, &mut self.metrics);
                    let level = unit.level(local, manual);
                    let fade = unit.clip.fade_at(local);
                    let pos = offset + i;
                    if let (Some(t), Some(idx)) = (&mut self.plan.tracks, unit.track_index) {
                        t.tracks[idx].left[pos] += x[0] * level[0] * fade;
                        t.tracks[idx].right[pos] += x[1] * level[1] * fade;
                    } else {
                        left[pos] += x[0] * level[0] * fade;
                        right[pos] += x[1] * level[1] * fade;
                    }
                }
            }
        }
        n
    }
}
