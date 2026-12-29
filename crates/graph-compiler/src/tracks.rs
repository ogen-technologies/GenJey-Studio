//! Control-thread preparation of exclusive insert processors and track mix.
use std::sync::atomic::AtomicBool;
use studio_audio_engine::{PreparedEffect, PreparedTrack, ProgramKey};
use studio_domain::{DeviceKind, ProjectDocument};
use studio_realtime_contracts::{
    EffectControlParameter, EffectProgram, MAX_BLOCK_FRAMES, MAX_EFFECT_MEMORY_BYTES,
};

/// Every unfrozen insert here also gets an InsertControl from automation::inserts,
/// even without a curve. Only a Mix control can replace the processor's own mix.
/// Keep these keys distinct from full program keys used by standalone graphs.
fn state_key(mut program: EffectProgram) -> Result<ProgramKey, String> {
    let controlled_mix = program.automation_parameter() == EffectControlParameter::Mix;
    match &mut program {
        EffectProgram::Reverb2(p) if controlled_mix => p.mix = 0.0,
        EffectProgram::Drive { mix, .. }
        | EffectProgram::Delay { mix, .. }
        | EffectProgram::Reverb { mix, .. }
        | EffectProgram::Chorus { mix, .. }
        | EffectProgram::Phaser { mix, .. }
        | EffectProgram::PingPong { mix, .. }
        | EffectProgram::Space { mix, .. }
            if controlled_mix =>
        {
            *mix = 0.0
        }
        _ => return ProgramKey::new(program.key_words().to_vec()),
    }
    let tag = u32::from_be_bytes(*b"MIX ");
    ProgramKey::new(std::iter::once(tag).chain(program.key_words()).collect())
}

pub(super) fn prepare(
    document: &ProjectDocument,
    rate: u32,
    cancel: &AtomicBool,
) -> Result<(Vec<PreparedTrack>, usize), String> {
    let mut total = 0_usize;
    let mut tracks = Vec::with_capacity(document.tracks().len());
    for track in document.tracks() {
        super::cancelled(cancel)?;
        let mut effects = Vec::with_capacity(track.effects().len());
        for id in track
            .effects()
            .iter()
            .filter(|_| document.frozen_track(track.id()).is_none())
        {
            let DeviceKind::Effect { program, bypassed } =
                document.device(*id).ok_or("Insert absent")?.kind()
            else {
                return Err("Source instrument utilisée comme insert".into());
            };
            let prepared = studio_dsp::prepare_effect(rate, *program)?;
            total = total
                .checked_add(prepared.memory_bytes)
                .ok_or("Budget effets dépassé")?;
            if total > MAX_EFFECT_MEMORY_BYTES {
                return Err(
                    "Inserts dépassant 64 MiB : réduire le nombre ou la durée des delays".into(),
                );
            }
            effects.push(PreparedEffect {
                device_id: id.get(),
                program_key: state_key(*program)?,
                bypassed: *bypassed,
                accepts_sidechain: matches!(program, EffectProgram::Compressor { .. }),
                memory_bytes: prepared.memory_bytes,
                tail_frames: if document.automation().iter().any(|lane| lane.enabled() &&
 matches!(lane.address(),studio_domain::ParameterAddress::EffectControl{device,..} if device==*id)) {prepared.automated_tail_frames} else {prepared.tail_frames},
                latency_frames: prepared.latency_frames,
                processor: prepared.processor,
            });
        }
        tracks.push(PreparedTrack {
            track_id: track.id().get(),
            accepts_audio_input: track.kind() == studio_domain::TrackKind::Audio
                && document.frozen_track(track.id()).is_none(),
            gain: track.gain(),
            pan: track.pan(),
            muted: document.effective_track_mute(track.id()),
            effects,
        });
    }
    // Stereo track scratch and the shared stereo dry buffer, all prepared by
    // with_tracks. Charge these against the same 512MiB admission as media.
    let scratch = (tracks.len() + 1)
        .checked_mul(MAX_BLOCK_FRAMES * 2 * std::mem::size_of::<f32>())
        .ok_or("Budget scratch dépassé")?;
    Ok((
        tracks,
        total.checked_add(scratch).ok_or("Budget DSP dépassé")?,
    ))
}
