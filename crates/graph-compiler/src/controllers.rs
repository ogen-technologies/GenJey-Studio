//! Controller messages retain their original time. Only the internal
//! instrument release is extended by a sustain pedal.
use studio_audio_engine::PreparedController;
use studio_domain::{ClipContent, NotePattern, ProjectDocument};

pub(super) struct Sustain(Vec<(i64, i64)>);
impl Sustain {
    pub fn new(pattern: &NotePattern) -> Self {
        let mut spans = Vec::new();
        let mut start = None;
        for cc in pattern.controllers().iter().filter(|c| {
            c.channel() == pattern.channel() && matches!(c.controller(), 64 | 120 | 121 | 123)
        }) {
            if cc.controller() == 64 && cc.value() >= 64 {
                start.get_or_insert(cc.position().ticks());
            } else if let Some(from) = start.take() {
                spans.push((from, cc.position().ticks()));
            }
        }
        if let Some(from) = start {
            spans.push((from, pattern.length().ticks()));
        }
        Self(spans)
    }
    pub fn release(&self, at: i64) -> i64 {
        let next = self.0.partition_point(|(_, end)| *end <= at);
        self.0
            .get(next)
            .filter(|(from, _)| *from <= at)
            .map_or(at, |(_, end)| *end)
    }
}
pub(super) fn prepare(d: &ProjectDocument, rate: u32) -> Vec<PreparedController> {
    let mut result = Vec::new();
    for (track, id, start) in d
        .placements()
        .iter()
        .map(|p| (p.track(), p.clip(), Some(p.start())))
        .chain(
            d.launcher_slots()
                .iter()
                .filter_map(|s| Some((s.track(), s.clip()?, None))),
        )
    {
        if d.frozen_track(track).is_some() {
            continue;
        }
        let Some(clip) = d.clip(id) else {
            continue;
        };
        let ClipContent::Notes { pattern, offset } = clip.content() else {
            continue;
        };
        let Some(p) = d.pattern(*pattern) else {
            continue;
        };
        for c in p
            .controllers()
            .iter()
            .filter(|c| c.channel() == p.channel())
        {
            let pos = c.position().ticks() - offset.ticks();
            if pos < 0 || pos > clip.length().ticks() {
                continue;
            }
            let (source, time) = match start {
                None => (id.get(), pos),
                Some(at) => (
                    0,
                    studio_realtime_contracts::BeatTime::from_ticks(at.ticks() + pos)
                        .to_frames(rate, d.tempo_milli_bpm()),
                ),
            };
            result.push(PreparedController {
                track: track.get(),
                source,
                time,
                controller: c.controller(),
                value: c.value(),
            });
        }
    }
    result
}
