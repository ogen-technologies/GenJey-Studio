//! Immutable source banks and exact program keys prepared on the control worker.
use std::{collections::HashMap, path::Path, sync::atomic::AtomicBool};
use studio_audio_engine::ProgramKey;
use studio_domain::{DrumPad, MediaAsset, ProjectDocument, SampleParameters, SamplerProgram};
use studio_dsp::sampler::{DrumPadConfig, DrumRack, SampleBank, Sampler, SamplerConfig};
use studio_realtime_contracts::RtProcessor;

struct CachedBank {
    bank: SampleBank,
    channels: u16,
}
pub(super) struct Banks<'a> {
    document: &'a ProjectDocument,
    dir: &'a Path,
    cancel: &'a AtomicBool,
    cache: HashMap<&'a str, CachedBank>,
    bytes: usize,
}
impl<'a> Banks<'a> {
    pub(super) fn admitted_bytes(&self) -> usize {
        self.bytes
    }
    pub(super) fn new(
        document: &'a ProjectDocument,
        dir: &'a Path,
        cancel: &'a AtomicBool,
        audio_bytes: usize,
    ) -> Self {
        Self {
            document,
            dir,
            cancel,
            cache: HashMap::new(),
            bytes: audio_bytes,
        }
    }
    fn load(&mut self, program: &SamplerProgram) -> Result<SampleBank, String> {
        super::cancelled(self.cancel)?;
        let asset = self
            .document
            .asset(program.asset())
            .ok_or("Référence sample absente")?;
        if asset.frames().0 < 2 || asset.frames().0 > u64::from(asset.sample_rate()) * 60 {
            return Err("Sample attendu : deux frames à soixante secondes".into());
        }
        if let Some(cached) = self.cache.get(asset.hash()) {
            if cached.bank.source_rate() != asset.sample_rate()
                || cached.bank.frames().len() as u64 != asset.frames().0
                || cached.channels != asset.channels()
            {
                return Err("Métadonnées contradictoires pour une même empreinte sample".into());
            }
            return Ok(cached.bank.clone()); // Control-only Arc clone; voices hold numeric indices.
        }
        let additional = usize::try_from(asset.frames().0)
            .map_err(|_| "Sample trop grand")?
            .checked_mul(8)
            .ok_or("Dimensions sample hors limites")?;
        // Vec decoding plus immutable Arc slice coexist during conversion.
        if self
            .bytes
            .checked_add(additional.checked_mul(2).ok_or("Budget sample dépassé")?)
            .is_none_or(|n| n > super::MAX_DECODED_BYTES)
        {
            return Err(
                "Préparation audio et samples dépassant 512 MiB avec buffers transitoires".into(),
            );
        }
        let path = self.dir.join(asset.relative_path());
        for part in [self.dir.join("media"), path.clone()] {
            let meta = std::fs::symlink_metadata(&part).map_err(|e| {
                format!(
                    "Sample manquant : {} ({e}) ; référence conservée",
                    asset.relative_path()
                )
            })?;
            if meta.file_type().is_symlink() {
                return Err("Lien symbolique sample refusé".into());
            }
        }
        if studio_media::content_hash(&path)? != asset.hash() {
            return Err("Empreinte sample modifiée ; original immuable attendu".into());
        }
        let audio = studio_media::decode_wav_expected(
            &path,
            studio_media::WavExpectation {
                sample_rate: asset.sample_rate(),
                channels: asset.channels(),
                frames: asset.frames().0,
            },
        )?;
        if audio.sample_rate != asset.sample_rate()
            || audio.channels != asset.channels()
            || audio.frames.len() as u64 != asset.frames().0
        {
            return Err("Métadonnées sample modifiées".into());
        }
        super::cancelled(self.cancel)?;
        let bank = SampleBank::new(audio.sample_rate, audio.frames)?; // Also validates finite +/-16.
        self.bytes += additional;
        self.cache.insert(
            asset.hash(),
            CachedBank {
                bank: bank.clone(),
                channels: audio.channels,
            },
        );
        Ok(bank)
    }
    fn append_program(&self, words: &mut Vec<u32>, program: &SamplerProgram) -> Result<(), String> {
        let asset = self
            .document
            .asset(program.asset())
            .ok_or("Sample absent")?;
        words.extend([asset.id().get() as u32, (asset.id().get() >> 32) as u32]);
        append_asset(words, asset);
        let params = program.params();
        words.extend([
            u32::from(params.root_key),
            params.attack_ms.to_bits(),
            params.release_ms.to_bits(),
            params.gain.to_bits(),
            params.pan.to_bits(),
            u32::from(params.looping),
        ]);
        Ok(())
    }
    pub(super) fn sampler(
        &mut self,
        rate: u32,
        program: &SamplerProgram,
    ) -> Result<PreparedSample, String> {
        let bank = self.load(program)?;
        let mut words = vec![2];
        self.append_program(&mut words, program)?;
        Ok(PreparedSample {
            processor: Box::new(Sampler::prepare(rate, bank, config(program.params()))?),
            key: ProgramKey::new(words)?,
            release_ms: program.params().release_ms,
        })
    }
    pub(super) fn rack(&mut self, rate: u32, pads: &[DrumPad]) -> Result<PreparedSample, String> {
        let mut words = vec![3, pads.len() as u32];
        let mut configs = Vec::with_capacity(pads.len());
        let mut release_ms = 0.0_f32;
        for pad in pads {
            super::cancelled(self.cancel)?;
            words.extend([
                pad.id().get() as u32,
                (pad.id().get() >> 32) as u32,
                u32::from(pad.note()),
            ]);
            self.append_program(&mut words, pad.program())?;
            configs.push(DrumPadConfig {
                note: pad.note(),
                sample: self.load(pad.program())?,
                config: config(pad.program().params()),
            });
            release_ms = release_ms.max(pad.program().params().release_ms);
        }
        Ok(PreparedSample {
            processor: Box::new(DrumRack::prepare(rate, configs)?),
            key: ProgramKey::new(words)?,
            release_ms,
        })
    }
}
fn append_asset(words: &mut Vec<u32>, asset: &MediaAsset) {
    // Full 64-byte canonical content hash, not a hash of parameters/mappings.
    for bytes in asset.hash().as_bytes().as_chunks::<4>().0 {
        words.push(u32::from_le_bytes(*bytes));
    }
    words.extend([
        asset.sample_rate(),
        u32::from(asset.channels()),
        asset.frames().0 as u32,
        (asset.frames().0 >> 32) as u32,
    ]);
}
fn config(params: SampleParameters) -> SamplerConfig {
    SamplerConfig {
        root_key: params.root_key,
        attack_ms: params.attack_ms,
        release_ms: params.release_ms,
        gain: params.gain,
        pan: params.pan,
        looping: params.looping,
    }
}
pub(super) struct PreparedSample {
    pub processor: Box<dyn RtProcessor>,
    pub key: ProgramKey,
    pub release_ms: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use studio_domain::{DrumPadImport, ProjectDocument};
    use studio_realtime_contracts::BeatTime;
    static ID: AtomicU64 = AtomicU64::new(0);
    #[test]
    fn full_rack_shares_one_immutable_bank_and_last_pad_changes_exact_program_key() {
        let dir = std::env::temp_dir().join(format!(
            "studio-bank-admission-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let source = dir.join("source.wav");
        studio_media::write_wav(&source, 48000, &vec![[0.2; 2]; 128]).unwrap();
        let asset = studio_project_store::DirectoryRepository::new()
            .import_wav(&dir, &source)
            .unwrap();
        let mut document = ProjectDocument::new("Full rack");
        document
            .create_drum_rack_clip(
                (0..16)
                    .map(|i| DrumPadImport {
                        note: 60 + i,
                        name: format!("Pad {i}"),
                        asset: asset.clone(),
                        params: SampleParameters::default(),
                    })
                    .collect(),
                "Rack".into(),
                BeatTime::ZERO,
                BeatTime::from_ticks(960000),
            )
            .unwrap();
        let cancel = AtomicBool::new(false);
        let studio_domain::DeviceKind::DrumRack(pads) = document.devices()[0].kind() else {
            panic!("rack")
        };
        let mut banks = Banks::new(&document, &dir, &cancel, 0);
        let first = banks.rack(48000, pads).unwrap();
        assert_eq!(banks.cache.len(), 1);
        assert_eq!(banks.bytes, 128 * 8);
        let last = pads[15].id();
        let device = document.devices()[0].id();
        drop(banks);
        document
            .set_drum_pad_parameters(
                device,
                last,
                SampleParameters {
                    gain: 0.375,
                    ..SampleParameters::default()
                },
            )
            .unwrap();
        let studio_domain::DeviceKind::DrumRack(pads) = document.devices()[0].kind() else {
            panic!("rack")
        };
        let second = Banks::new(&document, &dir, &cancel, 0)
            .rack(48000, pads)
            .unwrap();
        assert_ne!(first.key, second.key);
        // Exact admission accounts for decoded Vec and Arc coexisting. With
        // that final byte unavailable, reject before decoding the physical WAV.
        let mut constrained = Banks::new(
            &document,
            &dir,
            &cancel,
            super::super::MAX_DECODED_BYTES - 128 * 8 * 2 + 1,
        );
        assert!(
            constrained
                .rack(48000, pads)
                .err()
                .unwrap()
                .contains("512 MiB")
        );
        assert!(constrained.cache.is_empty());
        assert!(
            Banks::new(
                &document,
                &dir,
                &cancel,
                super::super::MAX_DECODED_BYTES - 128 * 8 * 2
            )
            .rack(48000, pads)
            .is_ok()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
