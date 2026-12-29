use super::*;
impl ProjectDocument {
    /// Import an independent performance onto the exact existing instrument.
    /// No device, routing or previously editable content is replaced.
    pub fn import_recorded_notes_to_track(
        &mut self,
        track: TrackId,
        device: DeviceId,
        start: BeatTime,
        pattern: NotePatternInput,
    ) -> Result<ClipId, DomainError> {
        track_editing::validate_position(start)?;
        self.edit_tracks(|next| {
            let target = next
                .track(track)
                .ok_or_else(|| DomainError("Piste MIDI absente".into()))?;
            if target.kind != TrackKind::Instrument
                || target.device != Some(device)
                || !next
                    .device(device)
                    .is_some_and(|d| !matches!(d.kind(), DeviceKind::Effect { .. }))
            {
                return Err(DomainError(
                    "La cible MIDI exige le device actuel de la piste Instrument".into(),
                ));
            }
            if next.clips.len() >= MAX_CLIPS
                || next.patterns.len() >= MAX_CLIPS
                || pattern.name.len() > 512
                || pattern.name.trim().is_empty()
                || (pattern.notes.is_empty() && pattern.controllers.is_empty())
                || pattern.notes.len() > MAX_PATTERN_NOTES
                || next
                    .note_count()
                    .checked_add(pattern.notes.len())
                    .is_none_or(|n| n > MAX_PROJECT_NOTES)
                || pattern.length.ticks() <= 0
                || start
                    .ticks()
                    .checked_add(pattern.length.ticks())
                    .is_none_or(|end| end > i64::from(next.tempo_milli_bpm) * 57_600)
            {
                return Err(DomainError(
                    "Performance MIDI vide, hors limites ou capacités du projet atteintes".into(),
                ));
            }
            for note in &pattern.notes {
                Note::validate_values(
                    note.key,
                    note.velocity,
                    note.start,
                    note.length,
                    pattern.length,
                )?;
            }
            next.admit_scheduled_notes(pattern.notes.len())?;
            Self::validate_controller_input(&pattern)?;
            next.admit_controllers(pattern.controllers.len())?;
            next.reserve_ids(2 + pattern.notes.len() + pattern.controllers.len())?;
            let pattern_id = PatternId::new(next.next());
            let clip = ClipId::new(next.next());
            let notes = pattern
                .notes
                .into_iter()
                .map(|note| Note {
                    id: NoteId::new(next.next()),
                    key: note.key,
                    velocity: note.velocity,
                    start: note.start,
                    length: note.length,
                })
                .collect();
            let controllers = next.allocate_controllers(pattern.controllers);
            next.patterns.push(NotePattern {
                channel: pattern.channel,
                controllers,
                id: pattern_id,
                name: pattern.name,
                length: pattern.length,
                notes,
            });
            next.clips.push(ClipInstance::new(
                clip,
                None,
                ClipContent::Notes {
                    pattern: pattern_id,
                    offset: BeatTime::ZERO,
                },
                pattern.length,
            ));
            next.placements
                .push(ArrangementPlacement { clip, track, start });
            Ok(clip)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoteInput;
    fn input() -> NotePatternInput {
        NotePatternInput {
            channel: 0,
            controllers: vec![],
            name: "Recorded".into(),
            length: BeatTime::from_ticks(TICKS_PER_BEAT),
            notes: vec![NoteInput {
                key: 60,
                velocity: 91,
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(1),
            }],
        }
    }
    fn populated(patterns: usize, total_notes: usize) -> (ProjectDocument, TrackId, DeviceId) {
        let mut doc = ProjectDocument::new("Capacity");
        let track = doc
            .create_instrument_track("Instrument".into(), SynthParameters::default())
            .unwrap();
        let device = doc.track(track).unwrap().device().unwrap();
        let mut remaining = total_notes;
        for index in 0..patterns {
            let pattern = PatternId::new(doc.next());
            let clip = ClipId::new(doc.next());
            let count = remaining.min(MAX_PATTERN_NOTES);
            remaining -= count;
            let notes = (0..count)
                .map(|_| Note {
                    id: NoteId::new(doc.next()),
                    key: 60,
                    velocity: 91,
                    start: BeatTime::ZERO,
                    length: BeatTime::from_ticks(1),
                })
                .collect();
            doc.patterns.push(NotePattern {
                channel: 0,
                controllers: vec![],
                id: pattern,
                name: format!("Existing {index}"),
                length: BeatTime::from_ticks(TICKS_PER_BEAT),
                notes,
            });
            doc.clips.push(ClipInstance::new(
                clip,
                None,
                ClipContent::Notes {
                    pattern,
                    offset: BeatTime::ZERO,
                },
                BeatTime::from_ticks(TICKS_PER_BEAT),
            ));
            doc.placements.push(ArrangementPlacement {
                clip,
                track,
                start: BeatTime::from_ticks(index as i64 * TICKS_PER_BEAT),
            });
        }
        assert_eq!(remaining, 0);
        doc.validate().unwrap();
        (doc, track, device)
    }
    #[test]
    fn recorded_import_at_clip_and_project_note_capacity_refuses_atomically() {
        for (patterns, notes) in [(MAX_CLIPS, 0), (25, MAX_PROJECT_NOTES)] {
            let (mut doc, track, device) = populated(patterns, notes);
            let before = doc.clone();
            assert!(
                doc.import_recorded_notes_to_track(track, device, BeatTime::ZERO, input())
                    .is_err()
            );
            assert_eq!(doc, before);
        }
    }
    #[test]
    fn recorded_import_accepts_last_note_budget_and_rejects_audio_or_foreign_device() {
        let (mut doc, track, device) = populated(25, MAX_PROJECT_NOTES - 1);
        doc.import_recorded_notes_to_track(track, device, BeatTime::ZERO, input())
            .unwrap();
        assert_eq!(doc.note_count(), MAX_PROJECT_NOTES);
        let mut doc = ProjectDocument::new("Targets");
        let audio = doc.create_audio_track("Audio".into()).unwrap();
        let one = doc
            .create_instrument_track("One".into(), SynthParameters::default())
            .unwrap();
        let two = doc
            .create_instrument_track("Two".into(), SynthParameters::default())
            .unwrap();
        let device = doc.track(two).unwrap().device().unwrap();
        let before = doc.clone();
        for track in [audio, one] {
            assert!(
                doc.import_recorded_notes_to_track(track, device, BeatTime::ZERO, input())
                    .is_err()
            );
            assert_eq!(doc, before);
        }
    }
}
