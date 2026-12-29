//! Off the audio thread only. Save A then B in delivery order during the
//! existing analysis passes. Both streams use the WAV clock, including tails.
//! The final trim is known only after B is measured. Apply it on random reads
//! to avoid rewriting the entire cache or adding a third analysis pass.
use super::scale;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};

const BINS: usize = 2048;
const RAM_BYTES: usize = 16 * 1024 * 1024;
const STEREO_BYTES: usize = size_of::<[f32; 2]>();

enum Storage<F> {
    Memory(Vec<[f32; 2]>),
    Temporary(F),
}

/// Immutable A/B audio. The private file has no pathname and is released
/// automatically with the last reader, including on cancellation or exit.
pub struct Preview {
    data: Result<Storage<File>, String>,
    frames: usize,
    trim: f64,
}

impl Preview {
    pub fn len(&self) -> usize {
        self.frames
    }

    pub fn is_empty(&self) -> bool {
        self.frames == 0
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.data.as_ref().err().map(String::as_str)
    }

    /// Read exactly the requested range as [mix L, mix R, master L, master R].
    /// Positional reads leave other playback cursors untouched.
    pub fn read(&self, start: usize, dst: &mut [[f32; 4]]) -> Result<(), String> {
        let data = self.data.as_ref().map_err(Clone::clone)?;
        if start > self.frames || dst.len() > self.frames - start {
            return Err("Plage d’écoute hors du morceau".into());
        }
        match data {
            Storage::Memory(pairs) => {
                let (mix, master) = pairs.split_at(self.frames);
                for (i, frame) in dst.iter_mut().enumerate() {
                    let [a, b] = mix[start + i];
                    let [c, d] = master[start + i];
                    *frame = [a, b, c, d];
                }
            }
            Storage::Temporary(file) => {
                let mut bytes = [0; 4096];
                for (channel, offset) in [(0, start), (2, self.frames + start)] {
                    let mut pos = offset as u64 * STEREO_BYTES as u64;
                    for block in dst.chunks_mut(bytes.len() / STEREO_BYTES) {
                        let buf = &mut bytes[..block.len() * STEREO_BYTES];
                        file.read_exact_at(buf, pos)
                            .map_err(|e| format!("Lecture de la préécoute impossible. {e}"))?;
                        let samples = block
                            .iter_mut()
                            .flat_map(|frame| &mut frame[channel..channel + 2]);
                        for (sample, bytes) in samples.zip(buf.as_chunks::<4>().0) {
                            *sample = f32::from_le_bytes(*bytes);
                        }
                        pos += buf.len() as u64;
                    }
                }
            }
        }
        for frame in dst {
            frame[2] = scale(frame[2], self.trim);
            frame[3] = scale(frame[3], self.trim);
        }
        Ok(())
    }
}

fn open(frames: usize) -> Result<Storage<BufWriter<File>>, String> {
    // At most an hour + the natural tail, even at 192 kHz.
    let bytes = frames as u64 * 2 * STEREO_BYTES as u64;
    if bytes <= RAM_BYTES as u64 {
        let mut pairs = Vec::new();
        pairs
            .try_reserve_exact(2 * frames)
            .map_err(|_| "Mémoire insuffisante pour la préécoute")?;
        return Ok(Storage::Memory(pairs));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
        .open(std::env::temp_dir())
        .map_err(|e| format!("Stockage temporaire privé indisponible pour la préécoute. {e}"))?;
    // Leave room for a stereo float WAV on the same volume and a safety margin.
    studio_media::check_storage(&file, bytes + bytes / 2 + 256 * 1024 * 1024)
        .map_err(|e| format!("Préécoute indisponible. {e}"))?;
    Ok(Storage::Temporary(BufWriter::with_capacity(
        64 * 1024,
        file,
    )))
}

// A failed cache must never prevent measurement or publication of the WAV.
pub(super) struct Builder {
    data: Result<Storage<BufWriter<File>>, String>,
    frames: u64,
    waveform: Vec<[f32; 2]>,
}

impl Builder {
    pub fn new(frames: u64) -> Self {
        Self {
            data: open(frames as usize),
            frames,
            waveform: vec![[0.; 2]; BINS],
        }
    }

    pub fn push(&mut self, pass: usize, index: u64, frame: [f32; 2]) {
        let bin = (index * BINS as u64 / self.frames) as usize;
        let peak = &mut self.waveform[bin][pass];
        *peak = peak.max(frame[0].abs()).max(frame[1].abs());
        match &mut self.data {
            Ok(Storage::Memory(pairs)) => pairs.push(frame),
            Ok(Storage::Temporary(writer)) => {
                if let Err(e) = writer.write_all(frame.map(f32::to_le_bytes).as_flattened()) {
                    self.data = Err(format!("Écriture de la préécoute impossible. {e}"));
                }
            }
            Err(_) => {}
        }
    }

    pub fn finish(mut self, trim: f64) -> (Preview, Vec<[f32; 2]>) {
        for bin in &mut self.waveform {
            bin[1] = scale(bin[1], trim);
        }
        let data = self.data.and_then(|storage| match storage {
            Storage::Memory(pairs) => Ok(Storage::Memory(pairs)),
            Storage::Temporary(writer) => writer
                .into_inner()
                .map(Storage::Temporary)
                .map_err(|e| format!("Écriture de la préécoute impossible. {e}")),
        });
        let frames = if data.is_ok() {
            self.frames as usize
        } else {
            0
        };
        (Preview { data, frames, trim }, self.waveform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn temporary_streams_are_anonymous_aligned_and_seekable_across_page_edges() {
        let n = RAM_BYTES / (2 * STEREO_BYTES) + 1;
        let mut builder = Builder::new(n as u64);
        for pass in 0..2 {
            for i in 0..n {
                let v = (pass * n + i) as f32;
                builder.push(pass, i as u64, [v, -v]);
            }
        }
        let (preview, _) = builder.finish(0.5);
        let Ok(Storage::Temporary(file)) = &preview.data else {
            panic!("expected anonymous cache, got {:?}", preview.error());
        };
        let metadata = file.metadata().unwrap();
        assert_eq!(metadata.nlink(), 0);
        assert_eq!(metadata.len(), (n * 2 * STEREO_BYTES) as u64);
        let mut frames = [[0.; 4]; 1033];
        for start in [n - frames.len(), 0, 511, 1717, 8191] {
            preview.read(start, &mut frames).unwrap();
            for (i, &frame) in frames.iter().enumerate() {
                let a = (start + i) as f32;
                let b = (n + start + i) as f32 * 0.5;
                assert_eq!(frame, [a, -a, b, -b]);
            }
        }
        assert!(preview.read(n, &mut []).is_ok());
        assert!(preview.read(n + 1, &mut []).is_err());
        assert!(preview.read(usize::MAX, &mut frames).is_err());
        assert!(preview.read(n - 1, &mut frames).is_err());
    }

    #[test]
    fn failed_temporary_write_disables_only_audio_and_keeps_the_overview() {
        // A read-only descriptor simulates a failed I/O without filling a disk.
        let mut builder = Builder::new(BINS as u64);
        builder.data = Ok(Storage::Temporary(BufWriter::new(
            File::open(std::env::temp_dir()).unwrap(),
        )));
        for pass in 0..2 {
            for i in 0..BINS {
                builder.push(pass, i as u64, [0.1, -0.5]);
            }
        }
        let (preview, waveform) = builder.finish(0.8);
        assert!(preview.is_empty());
        assert!(preview.error().is_some_and(|s| !s.is_empty()));
        assert!(preview.read(0, &mut [[0.; 4]]).is_err());
        assert_eq!(waveform, vec![[0.5, 0.4]; BINS]);
    }
}
