//! Prepare independent launcher instances from the canonical document. Notes
//! retain local musical endpoints; processors still belong to their one track.
use super::{audio_sources::AudioPreparation, cancelled};
use std::sync::atomic::AtomicBool;
use studio_audio_engine::{PreparedBeatNote, PreparedLauncherContent, PreparedLauncherSource};
use studio_domain::{ClipContent, ProjectDocument};
use studio_realtime_contracts::{BeatTime, RtNoteHandle};

pub(super) fn prepare(
    document: &ProjectDocument,
    audio: &mut AudioPreparation<'_>,
    cancel: &AtomicBool,
) -> Result<Vec<PreparedLauncherSource>, String> {
    let mut sources = Vec::with_capacity(
        document
            .launcher_slots()
            .iter()
            .filter(|s| s.clip().is_some())
            .count(),
    );
    for slot in document
        .launcher_slots()
        .iter()
        .filter(|s| document.frozen_track(s.track()).is_none())
    {
        cancelled(cancel)?;
        let Some(id) = slot.clip() else {
            continue;
        }; // Stop is a control action.
        let clip = document.clip(id).ok_or("Instance du slot absente")?;
        let content = match clip.content() {
            ClipContent::Audio { .. } | ClipContent::CompAudio { .. } => {
                PreparedLauncherContent::Audio(audio.clip(clip, slot.track(), BeatTime::ZERO)?)
            }
            ClipContent::Notes { pattern, offset } => {
                let pattern = document.pattern(*pattern).ok_or("Pattern du slot absent")?;
                let mut notes = Vec::with_capacity(pattern.notes().len());
                let pedal = super::controllers::Sustain::new(pattern);
                for note in pattern.notes() {
                    let start = note
                        .start()
                        .ticks()
                        .checked_sub(offset.ticks())
                        .ok_or("Offset de notes hors limites")?;
                    let end = pedal.release(note.start().ticks() + note.length().ticks())
                        - offset.ticks();
                    if end <= 0 || start >= clip.length().ticks() {
                        continue;
                    }
                    // A note crossing the clip's start is chased on its first
                    // local sample; a note crossing its end ends with that cycle.
                    notes.push(PreparedBeatNote {
                        id: RtNoteHandle {
                            clip: id.get(),
                            note: note.id().get(),
                        },
                        key: note.key(),
                        velocity: note.velocity(),
                        gain: clip.gain(),
                        start: BeatTime::from_ticks(start.max(0)),
                        end: BeatTime::from_ticks(end.min(clip.length().ticks())),
                    });
                }
                PreparedLauncherContent::Notes {
                    track_id: slot.track().get(),
                    clip_id: id.get(),
                    length: clip.length(),
                    notes,
                }
            }
        };
        sources.push(PreparedLauncherSource {
            slot_id: slot.id().get(),
            content,
        });
    }
    Ok(sources)
}
