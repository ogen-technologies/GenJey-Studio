//! Metadata-only admission for a captured comp before committing its command.
//! No media I/O, processor construction or sample-sized allocation is performed.
use std::collections::HashSet;
use studio_domain::{ClipContent, DeviceKind, ProjectDocument, TrackKind};
use studio_realtime_contracts::{MAX_BLOCK_FRAMES, MAX_EFFECT_MEMORY_BYTES};

/// Conservative reservation before decoding any source. The measured launcher
/// layout is264bytes/note + sort/validation;384 covers temporary capacity slack.
///128KiB/instrument includes event scratch, stereo buffers and internal voices.
pub(super) fn schedule_reserve(document: &ProjectDocument) -> Result<usize, String> {
    let notes = document
        .clips()
        .iter()
        .filter_map(|c| document.pattern_for_clip(c.id()))
        .try_fold(0usize, |n, p| {
            n.checked_add(p.notes().len())
                .ok_or("Capacité de notes dépassée")
        })?;
    let controllers = document
        .clips()
        .iter()
        .filter_map(|c| document.pattern_for_clip(c.id()))
        .map(|p| p.controllers().len())
        .sum::<usize>();
    let instruments = document
        .tracks()
        .iter()
        .filter(|t| t.kind() == TrackKind::Instrument)
        .count();
    let automation_bytes = document
        .automation()
        .iter()
        .map(|l| l.points().len() * 32)
        .sum::<usize>()
        + document.tracks().len() * (MAX_BLOCK_FRAMES * 8 + 8192 * 8);
    let bytes = notes
        .checked_mul(384)
        .and_then(|n| n.checked_add(controllers * 128))
        .and_then(|n| {
            document
                .clips()
                .len()
                .checked_mul(384)
                .and_then(|m| n.checked_add(m))
        })
        .and_then(|n| {
            instruments
                .checked_mul(128 * 1024)
                .and_then(|m| n.checked_add(m))
        })
        .and_then(|n| n.checked_add(MAX_BLOCK_FRAMES * 8 + automation_bytes))
        .ok_or("Budget de calendrier dépassé")?;
    Ok(bytes)
}

/// Conservative control-side preflight. Reserves both existing 64MiB ceilings
/// for inserts and PDC, plus track scratch. May refuse a project that fits with
/// smaller actual effects; the compiler still performs its measured admission.
/// This bounds audio payloads, not the allocator's total process RSS.
pub fn validate_capture_memory(document: &ProjectDocument, rate: u32) -> Result<(), String> {
    document.validate().map_err(|e| e.to_string())?;
    if !(8000..=192000).contains(&rate) {
        return Err("Fréquence attendue : 8–192 kHz".into());
    }
    let mut bytes = 2 * MAX_EFFECT_MEMORY_BYTES
        + (document.tracks().len() + 1) * MAX_BLOCK_FRAMES * 8
        + schedule_reserve(document)?;
    let mut audio = super::audio_sources::SourceBudget::default();
    for clip in document.clips() {
        let source = match *clip.content() {
            ClipContent::Audio { asset, .. } => {
                bytes = audio.estimate(
                    bytes,
                    clip,
                    document.asset(asset).ok_or("Média absent")?,
                    rate,
                )?;
                continue;
            }
            ClipContent::CompAudio { take_set, .. } => super::comp::Source::Comp {
                set: document.take_set(take_set).ok_or("Jeu de prises absent")?,
                clip,
            },
            ClipContent::Notes { .. } => continue,
        };
        let frames = (u128::from(clip.source_length().ok_or("Clip sans source")?.0)
            * u128::from(rate)
            + u128::from(source.sample_rate() / 2))
            / u128::from(source.sample_rate());
        let prepared = usize::try_from(frames)
            .ok()
            .and_then(|n| n.checked_add(2))
            .and_then(|n| n.checked_mul(8))
            .ok_or("Dimensions audio hors limites")?;
        bytes = bytes
            .checked_add(prepared)
            .ok_or("Budget audio débordant")?;
        admit(bytes, source.transient_bytes(document, rate)?)?;
    }
    let mut sources = HashSet::new();
    let mut sample = |id| -> Result<(), String> {
        let asset = document.asset(id).ok_or("Sample absent")?;
        if sources.insert(asset.hash()) {
            let additional = usize::try_from(asset.frames().0)
                .ok()
                .and_then(|n| n.checked_mul(8))
                .ok_or("Dimensions sample hors limites")?;
            // Decoded Vec and immutable bank coexist during conversion.
            admit(
                bytes,
                additional.checked_mul(2).ok_or("Budget sample débordant")?,
            )?;
            bytes = bytes
                .checked_add(additional)
                .ok_or("Budget sample débordant")?;
        }
        Ok(())
    };
    for track in document
        .tracks()
        .iter()
        .filter(|t| t.kind() == TrackKind::Instrument)
    {
        let device = track
            .device()
            .and_then(|id| document.device(id))
            .ok_or("Instrument absent")?;
        match device.kind() {
            DeviceKind::Sampler(program) => sample(program.asset())?,
            DeviceKind::DrumRack(pads) => {
                for pad in pads {
                    sample(pad.program().asset())?;
                }
            }
            DeviceKind::SubtractiveSynth(_) => {}
            DeviceKind::Effect { .. } => return Err("Source instrument invalide".into()),
        }
    }
    admit(bytes, 0)
}
fn admit(bytes: usize, transient: usize) -> Result<(), String> {
    if bytes
        .checked_add(transient)
        .is_none_or(|n| n > super::MAX_DECODED_BYTES)
    {
        return Err("Budget de capture dépassant 512 Mio avec sources, comp, resampling et réserves effets/PDC ; réduire la boucle ou le projet".into());
    }
    Ok(())
}
