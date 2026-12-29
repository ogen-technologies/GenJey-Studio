//! Native FLAC only, RFC 9639 §§8.1–8.2. Read fixed-size headers from the
//! private snapshot. No metadata block controls an allocation here.
use crate::{MAX_WAV_BYTES, checked_reader, error};
use std::{
    fs::File,
    io::{BufReader, Seek},
    os::unix::fs::FileExt,
};

const MAX_METADATA_BLOCKS: usize = 4096;
const WAV_HEADER_ALLOWANCE: u64 = 1024 * 1024;

pub(super) struct StreamInfo {
    rate: u32,
    channels: u16,
    frames: u64, // Zero denotes an unknown total, never an empty WAV.
}

fn u24(bytes: &[u8]) -> u64 {
    u64::from(u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]))
}

impl StreamInfo {
    pub(super) fn read(source: &File, bytes: u64) -> Result<Self, String> {
        let mut header = [0; 42];
        source
            .read_exact_at(&mut header, 0)
            .map_err(|e| error("En-tête FLAC tronqué", e))?;
        if &header[..4] != b"fLaC" || header[4] & 0x7f != 0 || header[5..8] != [0, 0, 34] {
            return Err("FLAC natif avec un bloc STREAMINFO initial attendu".into());
        }
        let min_block = u16::from_be_bytes([header[8], header[9]]);
        let max_block = u16::from_be_bytes([header[10], header[11]]);
        let min_frame = u24(&header[12..15]);
        let max_frame = u24(&header[15..18]);
        if min_block < 16 || min_block > max_block || (max_frame != 0 && min_frame > max_frame) {
            return Err("Tailles de blocs ou trames FLAC incohérentes".into());
        }
        // STREAMINFO packs 20, 3, 5 and 36 bits respectively in these 8 bytes.
        let packed = u64::from_be_bytes(
            header[18..26]
                .try_into()
                .expect("eight-byte STREAMINFO field"),
        );
        let rate = (packed >> 44) as u32;
        let channels = ((packed >> 41) & 7) as u16 + 1;
        let bits = ((packed >> 36) & 31) + 1;
        let frames = packed & ((1 << 36) - 1);
        if !(8_000..=192_000).contains(&rate) || channels > 2 || bits < 4 {
            return Err("FLAC attendu en mono ou stéréo, 8 à 192 kHz, 4 à 32 bits".into());
        }
        // Destination is a float32 WAV. Even a minimal RIFF header must fit.
        if frames > u64::from(rate) * 3600 || frames * u64::from(channels) * 4 + 44 > MAX_WAV_BYTES
        {
            return Err("Durée ou taille décodée du FLAC hors limites".into());
        }

        // Skip optional tags (including artwork) by offset. Limit the number of
        // reads even on a file consisting entirely of empty metadata blocks.
        let mut offset = header.len() as u64;
        let mut block_type = header[4];
        for _ in 1..MAX_METADATA_BLOCKS {
            if block_type & 0x80 != 0 {
                break;
            }
            let mut next = [0; 4];
            source
                .read_exact_at(&mut next, offset)
                .map_err(|e| error("Métadonnées FLAC tronquées", e))?;
            block_type = next[0];
            if matches!(block_type & 0x7f, 0 | 127) {
                return Err("Bloc STREAMINFO dupliqué ou bloc FLAC interdit".into());
            }
            offset += 4 + u24(&next[1..]);
        }
        // Encoders writing to a pipe may supply only a conservative maximum
        // frame size, even larger than the whole file. Only the minimum binds.
        if block_type & 0x80 == 0 || bytes.saturating_sub(offset) < min_frame.max(2) {
            return Err("Métadonnées FLAC excessives ou données audio tronquées".into());
        }
        let mut sync = [0; 2];
        source
            .read_exact_at(&mut sync, offset)
            .map_err(|e| error("Première trame FLAC absente", e))?;
        if sync[0] != 0xff || sync[1] & 0xfe != 0xf8 {
            return Err("Première trame FLAC invalide".into());
        }
        Ok(Self {
            rate,
            channels,
            frames,
        })
    }

    pub(super) fn dimensions(&self) -> Option<crate::WavExpectation> {
        (self.frames != 0).then_some(crate::WavExpectation {
            sample_rate: self.rate,
            channels: self.channels,
            frames: self.frames,
        })
    }

    pub(super) fn pcm_bytes(&self) -> u64 {
        self.frames * u64::from(self.channels) * 4
    }

    pub(super) fn maximum_wav_bytes(&self) -> u64 {
        let frames = if self.frames == 0 {
            u64::from(self.rate) * 3600
        } else {
            self.frames
        };
        (frames * u64::from(self.channels) * 4 + WAV_HEADER_ALLOWANCE).min(MAX_WAV_BYTES)
    }

    /// Check the output header before the store reads and validates all samples.
    pub(super) fn check_wav(&self, mut file: &File, bytes: u64) -> Result<(), String> {
        file.rewind().map_err(|e| error("Position WAV décodé", e))?;
        let reader = checked_reader(BufReader::new(file), bytes, None)?;
        let spec = reader.spec();
        if spec.sample_format != hound::SampleFormat::Float
            || spec.bits_per_sample != 32
            || spec.sample_rate != self.rate
            || spec.channels != self.channels
            || (self.frames != 0 && u64::from(reader.duration()) != self.frames)
        {
            return Err("WAV décodé incompatible avec le bloc STREAMINFO du FLAC".into());
        }
        Ok(())
    }
}
