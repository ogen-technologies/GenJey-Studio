//! Fixed source grid, independent of clip identity, position and selection.
//! A zoomed-out column can contain many cells. Sum their energies before
//! taking either RMS so that unequal partial cells retain their true weight.
use super::*;
use cache::Reader;

const CELLS: usize = 256;
type Tile = [Bin; CELLS];
const CACHE_BYTES: usize = 16 * 1024 * 1024;
// Include the LRU index in the bound. Leave 64 KiB for the descriptor pool
// and cache bookkeeping, and headroom for each tile's allocation header.
const MAX_TILES: usize = (CACHE_BYTES - 64 * 1024) / (size_of::<Entry>() + size_of::<Tile>() + 64);

#[derive(Clone, Copy, Default)]
struct Bin {
    min: [f32; 2],
    max: [f32; 2],
    energy: [f64; 2],
    count: u32,
}

impl Bin {
    fn add(&mut self, frame: [f32; 2]) {
        if self.count == 0 {
            self.min = frame;
            self.max = frame;
        }
        for (c, sample) in frame.into_iter().enumerate() {
            self.min[c] = self.min[c].min(sample);
            self.max[c] = self.max[c].max(sample);
            self.energy[c] += f64::from(sample) * f64::from(sample);
        }
        self.count += 1;
    }

    fn merge(&mut self, other: Self) {
        if self.count == 0 {
            *self = other;
            return;
        }
        for c in 0..2 {
            self.min[c] = self.min[c].min(other.min[c]);
            self.max[c] = self.max[c].max(other.max[c]);
            self.energy[c] += other.energy[c];
        }
        self.count += other.count;
    }

    fn point(self) -> [f32; 6] {
        debug_assert_ne!(self.count, 0);
        let rms = self
            .energy
            .map(|e| (e / f64::from(self.count)).sqrt() as f32);
        [
            self.min[0],
            self.max[0],
            rms[0],
            self.min[1],
            self.max[1],
            rms[1],
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    step: usize,
    number: usize,
    hash: [u8; 64],
}

struct Entry {
    key: Key,
    used: u64,
    cells: Box<Tile>,
}

#[derive(Default)]
struct Lru {
    entries: Vec<Entry>,
    clock: u64,
}

impl Lru {
    fn find(&mut self, key: Key) -> Option<usize> {
        self.clock += 1;
        let index = self.entries.iter().position(|e| e.key == key)?;
        self.entries[index].used = self.clock;
        Some(index)
    }

    fn store(&mut self, key: Key, offset: usize, cells: &[Bin]) {
        let entry = match self.find(key) {
            Some(index) => &mut self.entries[index],
            None if self.entries.len() == MAX_TILES => {
                let entry = self.entries.iter_mut().min_by_key(|e| e.used).unwrap();
                entry.key = key;
                entry.used = self.clock;
                entry.cells.fill(Bin::default());
                entry
            }
            None => {
                if self.entries.is_empty() {
                    self.entries.reserve_exact(MAX_TILES);
                }
                self.entries.push(Entry {
                    key,
                    used: self.clock,
                    cells: Box::new([Bin::default(); CELLS]),
                });
                self.entries.last_mut().unwrap()
            }
        };
        entry.cells[offset..offset + cells.len()].copy_from_slice(cells);
    }
}

#[derive(Default)]
pub(super) struct Tiles(Mutex<Lru>);

impl Tiles {
    pub(super) fn render(
        &self,
        reader: &Reader<'_>,
        source: &Source,
        local: Range<usize>,
        step: usize,
    ) -> Result<(i64, Vec<[f32; 6]>), String> {
        let window = source.window(local);
        let start = window.start / step * step;
        let end = window.end.next_multiple_of(step);
        // Keep the *grid* origin even if the first column starts before the
        // clip. Pan cannot change its value or its extent in source frames.
        let first = if source.reverse {
            source.clip.end as i64 - end as i64
        } else {
            start as i64 - source.clip.start as i64
        };
        let clipped = start.max(source.clip.start)..end.min(source.clip.end);
        let mut points: Vec<_> = self
            .bins(reader, clipped, step)?
            .into_iter()
            .map(Bin::point)
            .collect();
        if source.reverse {
            points.reverse();
        }
        Ok((first, points))
    }

    pub(super) fn samples(
        &self,
        reader: &Reader<'_>,
        window: Range<usize>,
    ) -> Result<Vec<[f32; 2]>, String> {
        Ok(self
            .bins(reader, window, 1)?
            .into_iter()
            .map(|b| b.min)
            .collect())
    }

    fn bins(
        &self,
        reader: &Reader<'_>,
        range: Range<usize>,
        step: usize,
    ) -> Result<Vec<Bin>, String> {
        let first = range.start / step;
        let mut bins = vec![Bin::default(); range.end.div_ceil(step) - first];
        // At coarse zoom keep a reusable finer level. Even a one-hour WAV
        // costs at most 65,536 cells to summarize at this level. At closer
        // zoom only the cells intersecting the requested window are read.
        let base = reader.frames.div_ceil(65_536).next_power_of_two().max(256);
        let cell = step.min(base);
        let mut start = range.start;
        // A clipped edge must never poison the corresponding full source
        // cell. Directly recalculate only its incomplete prefix or suffix.
        if !start.is_multiple_of(cell) {
            let end = start.next_multiple_of(cell).min(range.end);
            accumulate(reader, start, end, cell, &mut bins[..1])?;
            start = end;
        }
        let mut scratch = [Bin::default(); CELLS];
        while start + cell <= range.end {
            if reader.cancel.load(Ordering::Acquire) {
                return Err("Aperçu audio annulé".into());
            }
            let index = start / cell;
            let key = Key {
                step: cell,
                number: index / CELLS,
                hash: reader.hash,
            };
            let offset = index % CELLS;
            let count = (CELLS - offset).min((range.end - start) / cell);
            let cells = &mut scratch[..count];
            self.fill(reader, key, offset, start, cells)?;
            for (i, bin) in cells.iter().enumerate() {
                bins[(start + i * cell) / step - first].merge(*bin);
            }
            start += count * cell;
        }
        if start < range.end {
            let last = bins.len() - 1;
            accumulate(reader, start, range.end, cell, &mut bins[last..])?;
        }
        Ok(bins)
    }

    // Sparse tiles avoid a 256-column overread for a narrow visible range.
    // Copy under the mutex, then read only missing runs with no cache lock.
    fn fill(
        &self,
        reader: &Reader<'_>,
        key: Key,
        offset: usize,
        start: usize,
        cells: &mut [Bin],
    ) -> Result<(), String> {
        {
            let mut lru = self.0.lock().unwrap();
            if let Some(index) = lru.find(key) {
                let entry = &lru.entries[index];
                cells.copy_from_slice(&entry.cells[offset..offset + cells.len()]);
            } else {
                cells.fill(Bin::default());
            }
        }
        let mut i = 0;
        while i < cells.len() {
            if cells[i].count != 0 {
                i += 1;
                continue;
            }
            let begin = i;
            while i < cells.len() && cells[i].count == 0 {
                i += 1;
            }
            accumulate(
                reader,
                start + begin * key.step,
                start + i * key.step,
                key.step,
                &mut cells[begin..i],
            )?;
            self.0
                .lock()
                .unwrap()
                .store(key, offset + begin, &cells[begin..i]);
        }
        Ok(())
    }
}

fn accumulate(
    reader: &Reader<'_>,
    start: usize,
    end: usize,
    step: usize,
    output: &mut [Bin],
) -> Result<(), String> {
    let mut page = [[0.; 2]; MEDIA_BLOCK_FRAMES];
    let mut cursor = start;
    while cursor < end {
        let count = (end - cursor).min(MEDIA_BLOCK_FRAMES);
        reader.read_block(cursor, &mut page[..count])?;
        for (i, frame) in page[..count].iter().enumerate() {
            output[(cursor - start + i) / step].add(*frame);
        }
        cursor += count;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_lru_is_bounded_including_its_index_and_clears_sparse_cells_on_reuse() {
        let mut lru = Lru::default();
        let key = |number| Key {
            hash: [7; 64],
            step: 16,
            number,
        };
        let mut bin = Bin::default();
        bin.add([0.75, -0.5]);
        for i in 0..MAX_TILES {
            lru.store(key(i), 31, &[bin]);
        }
        assert!(lru.find(key(0)).is_some());
        lru.store(key(MAX_TILES), 2, &[bin]);
        assert!(lru.find(key(1)).is_none());
        assert!(lru.find(key(0)).is_some());
        let replaced = lru.find(key(MAX_TILES)).unwrap();
        assert_eq!(lru.entries[replaced].cells[31].count, 0);
        assert_eq!(lru.entries.len(), MAX_TILES);
        assert!(
            lru.entries.capacity() * size_of::<Entry>() + MAX_TILES * size_of::<Tile>()
                < CACHE_BYTES
        );
    }
}
