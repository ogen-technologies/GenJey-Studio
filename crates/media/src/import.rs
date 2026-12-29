//! Worker-side probing and validation of bounded, already open descriptors.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{self, Seek, Take};

/// A header can itself contain large chunks. Check cancellation on every
/// buffered read, and never follow a growing source beyond the admitted size.
struct Input<'a> {
    reader: Take<&'a mut File>,
    cancelled: &'a dyn Fn() -> bool,
    digest: Option<Sha256>,
}
impl Read for Input<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            return Err(io::Error::other("Import audio annulé"));
        }
        let count = self.reader.read(buf)?;
        if let Some(digest) = &mut self.digest {
            digest.update(&buf[..count]);
        }
        Ok(count)
    }
}

fn rewind(file: &mut File) -> Result<u64, String> {
    let meta = file.metadata().map_err(|e| error("Dimensions audio", e))?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_WAV_BYTES {
        return Err("Source audio vide, non régulière ou trop grande".into());
    }
    file.rewind().map_err(|e| error("Début de la source", e))?;
    Ok(meta.len())
}

fn dimensions<R: Read>(reader: &WavReader<R>) -> WavExpectation {
    WavExpectation {
        sample_rate: reader.spec().sample_rate,
        channels: reader.spec().channels,
        frames: u64::from(reader.duration()),
    }
}

/// Probe without decoding. MP3 and FLAC with an unknown total are left
/// unpriced until actual decoding, never inferred from compressed file size.
pub fn import_dimensions(
    file: &mut File,
    format: AudioImportFormat,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<WavExpectation>, String> {
    if cancelled() {
        return Err("Import audio annulé".into());
    }
    let bytes = rewind(file)?;
    match format {
        AudioImportFormat::Compressed(CompressedFormat::Mp3) => Ok(None),
        AudioImportFormat::Compressed(CompressedFormat::Flac) => {
            compressed::flac_dimensions(file, bytes)
        }
        AudioImportFormat::Wav => {
            let input = Input {
                reader: file.take(bytes),
                cancelled,
                digest: None,
            };
            let reader = checked_reader(BufReader::new(input), bytes, None)?;
            Ok(Some(dimensions(&reader)))
        }
    }
}

#[derive(Clone, Debug)]
pub struct ImportAnalysis {
    pub dimensions: WavExpectation,
    pub hash: String,
    pub waveform: Vec<(f32, f32)>,
}

/// One sequential pass over the private WAV validates every sample, computes
/// the hash of *all* bytes (including trailing chunks), and extracts exactly
/// the bins of waveform(). Scratch is independent of the file duration.
pub fn inspect_import_wav(
    file: &mut File,
    bins: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<ImportAnalysis, String> {
    if bins > 4096 {
        return Err("Aperçu d’import limité à 4 096 crêtes".into());
    }
    let bytes = rewind(file)?;
    let mut input = Input {
        reader: file.take(bytes + 1),
        cancelled,
        digest: Some(Sha256::new()),
    };
    let mut reader = checked_reader(BufReader::new(&mut input), bytes, None)?;
    let dimensions = dimensions(&reader);
    let channels = u64::from(dimensions.channels);
    let bins = bins.min(dimensions.frames as usize);
    let mut waveform = vec![(f32::INFINITY, f32::NEG_INFINITY); bins];
    let mut bin = 0;
    let mut samples = 0;
    let mut next = dimensions.frames / bins.max(1) as u64 * channels;
    read_samples(&mut reader, |sample| {
        if !sample.is_finite() {
            return Err("WAV float contenant une valeur non finie".into());
        }
        samples += 1;
        if let Some((min, max)) = waveform.get_mut(bin) {
            *min = min.min(sample);
            *max = max.max(sample);
            if samples == next {
                bin += 1;
                next = (bin + 1) as u64 * dimensions.frames / bins as u64 * channels;
            }
        }
        Ok(())
    })?;
    if samples != dimensions.frames * channels || bin != bins {
        return Err("WAV tronqué ou canaux incomplets".into());
    }
    drop(reader);
    io::copy(&mut input, &mut io::sink()).map_err(|e| error("Fin du WAV importé", e))?;
    if input.reader.limit() != 1 {
        return Err("Taille du WAV modifiée pendant l’import".into());
    }
    let digest = input
        .digest
        .expect("hash enabled for full validation")
        .finalize();
    Ok(ImportAnalysis {
        dimensions,
        hash: format!("{digest:x}"),
        waveform,
    })
}
