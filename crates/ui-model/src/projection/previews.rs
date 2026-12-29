//! Aggregated display only: no editable note or sample data lives here.
use studio_domain::Note;
const WAVEFORM_BINS: usize = 128;
const DETAIL_WAVEFORM_BINS: usize = 4096;
const NOTE_BINS: usize = 64;

/// Prepared once per hash/media generation. Dyadic ranges avoid rescanning a
/// long source waveform for every trimmed instance of that same media.
pub(super) struct PeakIndex {
    levels: Vec<Vec<(f32, f32)>>,
}
impl PeakIndex {
    pub fn new(peaks: &[(f32, f32)]) -> Option<Self> {
        if peaks.is_empty()
            || peaks
                .iter()
                .any(|&(min, max)| !min.is_finite() || !max.is_finite() || min > max)
        {
            return None;
        }
        let mut levels = vec![peaks.to_vec()];
        while levels.last()?.len() > 1 {
            let next = levels
                .last()?
                .chunks(2)
                .map(|pair| {
                    if pair.len() == 1 {
                        pair[0]
                    } else {
                        (pair[0].0.min(pair[1].0), pair[0].1.max(pair[1].1))
                    }
                })
                .collect();
            levels.push(next);
        }
        Some(Self { levels })
    }
    fn range(&self, mut start: usize, end: usize) -> (f32, f32) {
        let mut peak = (f32::INFINITY, f32::NEG_INFINITY);
        while start < end {
            let level =
                (usize::BITS - 1 - (end - start).leading_zeros()).min(start.trailing_zeros());
            let (min, max) = self.levels[level as usize][start >> level];
            peak.0 = peak.0.min(min);
            peak.1 = peak.1.max(max);
            start += 1_usize << level;
        }
        peak
    }
    pub fn waveform(
        &self,
        frames: u64,
        offset: u64,
        length: u64,
        reverse: bool,
    ) -> Vec<(f32, f32)> {
        self.aggregate(frames, offset, length, reverse, WAVEFORM_BINS)
    }
    pub fn detail_waveform(
        &self,
        frames: u64,
        offset: u64,
        length: u64,
        reverse: bool,
    ) -> Vec<(f32, f32)> {
        self.aggregate(frames, offset, length, reverse, DETAIL_WAVEFORM_BINS)
    }
    fn aggregate(
        &self,
        frames: u64,
        offset: u64,
        length: u64,
        reverse: bool,
        max_bins: usize,
    ) -> Vec<(f32, f32)> {
        if frames == 0 || length == 0 || offset >= frames {
            return Vec::new();
        }
        let n = self.levels[0].len();
        // Worker bins span [floor(k*frames/n),floor((k+1)*frames/n)).
        // A partially trimmed bin retains its peak conservatively: this is
        // aggregated source data, never sample-level resolution.
        let start = ((u128::from(offset) + 1) * n as u128)
            .div_ceil(u128::from(frames))
            .saturating_sub(1)
            .min(n as u128) as usize;
        let end = (u128::from(offset.saturating_add(length).min(frames)) * n as u128)
            .div_ceil(u128::from(frames))
            .min(n as u128) as usize;
        let span = end.saturating_sub(start);
        let count = span.min(max_bins);
        (0..count)
            .map(|i| {
                let low = i * span / count;
                let high = (i + 1) * span / count;
                if reverse {
                    self.range(end - high, end - low)
                } else {
                    self.range(start + low, start + high)
                }
            })
            .collect()
    }
}
pub(super) fn note_preview(notes: &[Note], offset: i64, length: i64) -> Vec<(f64, f64, u8, u8)> {
    if length <= 0 {
        return Vec::new();
    }
    let mut occupancy: [Option<(u8, u8)>; NOTE_BINS] = [None; NOTE_BINS];
    let clip_end = i128::from(offset) + i128::from(length);
    for note in notes {
        let start = i128::from(note.start().ticks()).max(i128::from(offset));
        let end =
            (i128::from(note.start().ticks()) + i128::from(note.length().ticks())).min(clip_end);
        if start >= end {
            continue;
        }
        let first =
            ((start - i128::from(offset)) * NOTE_BINS as i128 / i128::from(length)) as usize;
        let last = (((end - i128::from(offset)) * NOTE_BINS as i128 + i128::from(length) - 1)
            / i128::from(length)) as usize;
        for bin in &mut occupancy[first..last] {
            *bin = Some(match *bin {
                Some((min, max)) => (min.min(note.key()), max.max(note.key())),
                None => (note.key(), note.key()),
            });
        }
    }
    occupancy
        .into_iter()
        .enumerate()
        .filter_map(|(i, keys)| {
            keys.map(|(min, max)| {
                (
                    i as f64 / NOTE_BINS as f64,
                    (i + 1) as f64 / NOTE_BINS as f64,
                    min,
                    max,
                )
            })
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use studio_domain::{ProjectDocument, SynthParameters};
    use studio_realtime_contracts::BeatTime;
    #[test]
    fn note_occupancy_intersects_exact_half_open_clip_window() {
        let mut document = ProjectDocument::new("Crop");
        let id = document
            .create_instrument_clip(
                "Notes".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(128),
                SynthParameters::default(),
            )
            .unwrap();
        for (key, start, length) in [
            (1, 0, 32),
            (20, 31, 2),
            (100, 32, 64),
            (80, 96, 1),
            (127, 97, 31),
        ] {
            document
                .add_note(
                    id,
                    key,
                    100,
                    BeatTime::from_ticks(start),
                    BeatTime::from_ticks(length),
                )
                .unwrap();
        }
        let pattern = document.pattern_for_clip(id).unwrap();
        let bands = note_preview(pattern.notes(), 32, 64);
        assert_eq!(bands.len(), 64);
        assert_eq!(bands[0], (0.0, 1.0 / 64.0, 20, 100));
        assert_eq!(bands[1], (1.0 / 64.0, 2.0 / 64.0, 100, 100));
        assert_eq!(bands[63], (63.0 / 64.0, 1.0, 100, 100));
        assert!(note_preview(pattern.notes(), 32, 0).is_empty());
    }
    #[test]
    fn dyadic_query_matches_linear_peaks_for_odd_and_even_lengths() {
        for len in [1, 2, 3, 17, 128, 129, 512] {
            let peaks: Vec<_> = (0..len).map(|i| (-(i as f32), i as f32 + 0.5)).collect();
            let index = PeakIndex::new(&peaks).unwrap();
            for start in 0..len {
                for end in start + 1..=len {
                    let expected = peaks[start..end]
                        .iter()
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
                            (lo.min(p.0), hi.max(p.1))
                        });
                    assert_eq!(index.range(start, end), expected);
                }
            }
        }
    }

    #[test]
    fn waveform_has_conservative_edges_preserves_impulses_and_orients_odd_ranges() {
        let index = PeakIndex::new(&[(-1.0, 0.0), (-2.0, 2.0)]).unwrap();
        assert_eq!(index.waveform(5, 0, 2, false), [(-1.0, 0.0)]);
        assert_eq!(index.waveform(5, 2, 1, false), [(-2.0, 2.0)]);
        assert_eq!(index.waveform(5, 4, 1, false), [(-2.0, 2.0)]);
        assert_eq!(index.waveform(5, 1, 2, false), [(-1.0, 0.0), (-2.0, 2.0)]);
        assert!(index.waveform(5, 5, 1, false).is_empty());
        assert!(index.waveform(5, 0, 0, false).is_empty());
        assert!(index.waveform(0, 0, 1, false).is_empty());
        assert_eq!(
            index.waveform(u64::MAX, u64::MAX - 1, u64::MAX, false),
            [(-2.0, 2.0)]
        );
        let peaks: Vec<_> = (0..257)
            .map(|i| (i as f32 / 512.0, i as f32 / 512.0))
            .collect();
        let index = PeakIndex::new(&peaks).unwrap();
        let normal = index.waveform(257, 0, 257, false);
        let reverse = index.waveform(257, 0, 257, true);
        assert_eq!(normal.len(), 128);
        assert_eq!(reverse.len(), 128);
        assert_eq!(normal[0], (0.0, 1.0 / 512.0));
        assert_eq!(normal[127], (254.0 / 512.0, 256.0 / 512.0));
        assert_eq!(reverse[0], (255.0 / 512.0, 256.0 / 512.0));
        assert_eq!(reverse[127], (0.0, 2.0 / 512.0));
        let mut impulses = vec![(0.0, 0.0); 513];
        impulses[1] = (-0.75, 0.0);
        impulses[500] = (0.0, 0.99);
        let index = PeakIndex::new(&impulses).unwrap();
        let waveform = index.waveform(513, 0, 513, false);
        assert_eq!(waveform.iter().map(|p| p.0).fold(0.0, f32::min), -0.75);
        assert_eq!(waveform.iter().map(|p| p.1).fold(0.0, f32::max), 0.99);
        assert!(PeakIndex::new(&[]).is_none());
        assert!(PeakIndex::new(&[(f32::NAN, 0.0)]).is_none());
        assert!(PeakIndex::new(&[(0.0, f32::INFINITY)]).is_none());
        assert!(PeakIndex::new(&[(1.0, 0.0)]).is_none());
    }

    #[test]
    fn note_bands_match_independent_rational_intersections_for_short_windows() {
        let mut document = ProjectDocument::new("Reference intersection");
        let id = document
            .create_instrument_clip(
                "Pattern".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(128),
                SynthParameters::default(),
            )
            .unwrap();
        for (key, start, length) in [
            (20, 1, 1),
            (127, 31, 3),
            (100, 32, 64),
            (60, 63, 2),
            (1, 127, 1),
        ] {
            document
                .add_note(
                    id,
                    key,
                    90,
                    BeatTime::from_ticks(start),
                    BeatTime::from_ticks(length),
                )
                .unwrap();
        }
        let notes = document.pattern_for_clip(id).unwrap().notes();
        for (offset, length) in [
            (0, 128),
            (31, 2),
            (32, 64),
            (63, 1),
            (64, 1),
            (127, 1),
            (128, 2),
            (-16, 32),
        ] {
            let actual = note_preview(notes, offset, length);
            let mut expected = Vec::new();
            for bin in 0..64 {
                let left = offset * 64 + bin * length;
                let right = left + length;
                let keys: Vec<_> = notes
                    .iter()
                    .filter(|n| {
                        n.start().ticks() * 64 < right
                            && (n.start().ticks() + n.length().ticks()) * 64 > left
                    })
                    .map(|n| n.key())
                    .collect();
                if let (Some(min), Some(max)) = (keys.iter().min(), keys.iter().max()) {
                    expected.push((bin as f64 / 64.0, (bin + 1) as f64 / 64.0, *min, *max));
                }
            }
            assert_eq!(actual, expected, "offset={offset} length={length}");
        }
    }
}
