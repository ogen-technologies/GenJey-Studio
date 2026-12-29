//! Analyse dry media ranges once per asset, including overlaps from repeated cuts.
use super::{
    cancelled,
    meter::{Signal, Spectrum, db},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use studio_domain::{AssetId, ClipContent, DeviceKind, ProjectDocument};
use studio_media::{VerifiedWav, WavExpectation};

#[derive(Default)]
pub(super) struct Inventory {
    pub rows: Vec<Value>,
    pub dense: f64,
    pub hot: usize,
}

struct Ranges {
    id: AssetId,
    label: String,
    tracks: BTreeSet<String>,
    windows: Vec<(u64, u64)>,
    routed: bool,
}

pub(super) fn inspect(
    d: &ProjectDocument,
    dir: &Path,
    contributing: &BTreeSet<u64>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<Inventory, String> {
    let mut media = BTreeMap::new();
    let mut add = |id: AssetId, label: &str, track: &studio_domain::Track, start: u64, end: u64| {
        if end > start {
            let item = media.entry(id.get()).or_insert_with(|| Ranges {
                id,
                label: label.to_owned(),
                tracks: BTreeSet::new(),
                windows: Vec::new(),
                routed: false,
            });
            item.tracks.insert(track.name().to_owned());
            item.routed |= contributing.contains(&track.id().get());
            item.windows.push((start, end));
        }
    };
    for frozen in d.frozen_tracks() {
        let t = d.track(frozen.track()).ok_or("Piste gelée absente")?;
        add(frozen.asset(), t.name(), t, 0, u64::MAX);
    }
    let arranged = d.placements().iter().map(|p| (p.track(), p.clip()));
    let recorded = d
        .performance_regions()
        .iter()
        .filter(|r| r.enabled())
        .filter_map(|r| Some((r.track(), r.clip()?)));
    let mut seen = BTreeSet::new();
    for (track, id) in arranged.chain(recorded) {
        cancelled(cancel)?;
        if d.frozen_track(track).is_some() || !seen.insert(id.get()) {
            continue;
        }
        let t = d.track(track).ok_or("Piste absente")?;
        let clip = d.clip(id).ok_or("Clip absent")?;
        let label = clip.name().unwrap_or(t.name());
        match *clip.content() {
            ClipContent::Audio {
                asset,
                source_offset,
                source_length,
            } => {
                add(
                    asset,
                    label,
                    t,
                    source_offset.0,
                    source_offset.0 + source_length.0,
                );
            }
            ClipContent::CompAudio {
                take_set,
                source_offset,
                source_length,
            } => {
                let set = d.take_set(take_set).ok_or("Prises absentes")?;
                for r in set.regions() {
                    let Some(lane) = r.lane().and_then(|id| set.lane(id)) else {
                        continue;
                    };
                    let start = r
                        .start()
                        .0
                        .max(source_offset.0)
                        .max(lane.destination_start().0);
                    let end = (r.start().0 + r.length().0)
                        .min(source_offset.0 + source_length.0)
                        .min(lane.destination_start().0 + lane.source_length().0);
                    if start < end {
                        let offset = lane.source_offset().0 + start - lane.destination_start().0;
                        add(lane.asset(), lane.name(), t, offset, offset + end - start);
                    }
                }
            }
            ClipContent::Notes { pattern, offset } => {
                let pattern = d.pattern(pattern).ok_or("Pattern absent")?;
                let hits: BTreeSet<_> = pattern
                    .notes()
                    .iter()
                    .filter(|n| {
                        (offset.ticks()..offset.ticks() + clip.length().ticks())
                            .contains(&n.start().ticks())
                    })
                    .map(|n| n.key())
                    .collect();
                if hits.is_empty() {
                    continue;
                }
                match t.device().and_then(|id| d.device(id)).map(|d| d.kind()) {
                    Some(DeviceKind::Sampler(p)) => add(p.asset(), label, t, 0, u64::MAX),
                    Some(DeviceKind::DrumRack(pads)) => {
                        for pad in pads.iter().filter(|pad| hits.contains(&pad.note())) {
                            add(pad.program().asset(), pad.name(), t, 0, u64::MAX);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let count = media.len() as u64;
    let mut report = Inventory::default();
    let mut total_energy = 0.;
    let mut buf = vec![[0.0; 2]; 4096];
    for (i, item) in media.values_mut().enumerate() {
        cancelled(cancel)?;
        let asset = d.asset(item.id).ok_or("Source à analyser absente")?;
        let rate = asset.sample_rate();
        let mut file = VerifiedWav::open(
            &super::super::checked_media_path(dir, asset)?,
            WavExpectation {
                sample_rate: rate,
                channels: asset.channels(),
                frames: asset.frames().0,
            },
            asset.hash(),
            cancel,
        )?;
        let mut signal = Signal::new(Spectrum::new(rate));
        item.windows.sort_unstable();
        let mut previous = 0;
        for &(from, to) in &item.windows {
            let mut cursor = previous.max(from);
            let end = to.min(asset.frames().0);
            if cursor >= end {
                continue;
            }
            if cursor > previous {
                signal.boundary();
            }
            while cursor < end {
                let n = (end - cursor).min(buf.len() as u64) as usize;
                file.read_block(rate, cursor as usize, false, &mut buf[..n], cancel)?;
                for frame in &buf[..n] {
                    signal.push(frame.map(f64::from));
                }
                cursor += n as u64;
                progress(
                    i as u64 * 1000 + cursor * 1000 / asset.frames().0,
                    count * 1000,
                );
            }
            previous = end;
        }
        signal.boundary();
        // Long, already dense recordings deserve less additional compression
        // than isolated drum hits. Short one-shots never decide this alone.
        let seconds = signal.frames as f64 / f64::from(rate);
        if item.routed && seconds >= 1. && signal.peak > 0.1 {
            let energy = signal.rms().powi(2) * seconds;
            let density = ((11. - (db(signal.peak) - db(signal.rms()))) / 5.).clamp(0., 1.);
            report.dense += density * energy;
            total_energy += energy;
        }
        if item.routed && signal.overs > 0 {
            report.hot += 1;
        }
        report.rows.push(json!({"id":item.id.get().to_string(),"name":item.label,"tracks":item.tracks,"routed":item.routed,
            "rate":rate,"channels":asset.channels(),"uses":item.windows.len(),"signal":signal.json(0.)}));
    }
    report.dense /= total_energy.max(1e-20);
    Ok(report)
}
