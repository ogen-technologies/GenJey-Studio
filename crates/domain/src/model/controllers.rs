//! Identity, admission and non-quantizing edits for pattern-local MIDI CC.
use super::*;
use crate::{ControllerEvent, ControllerInput, MAX_PATTERN_CONTROLLERS, MAX_PROJECT_CONTROLLERS};

fn validate_sequence(
    channel: u8,
    length: BeatTime,
    events: impl ExactSizeIterator<Item = ControllerInput>,
) -> Result<(), DomainError> {
    if channel > 15 || events.len() > MAX_PATTERN_CONTROLLERS {
        return Err(DomainError(
            "Canal MIDI invalide ou plus de 4096 contrôleurs par motif".into(),
        ));
    }
    let mut previous = BeatTime::ZERO;
    for event in events {
        if !event.valid_for(length) || event.position < previous {
            return Err(DomainError(
                "Contrôleur MIDI invalide, hors motif ou hors ordre".into(),
            ));
        }
        previous = event.position;
    }
    Ok(())
}

impl ProjectDocument {
    pub(super) fn validate_controller_input(input: &NotePatternInput) -> Result<(), DomainError> {
        validate_sequence(
            input.channel,
            input.length,
            input.controllers.iter().copied(),
        )
    }

    pub(super) fn validate_controller_events(pattern: &NotePattern) -> Result<(), DomainError> {
        validate_sequence(
            pattern.channel,
            pattern.length,
            pattern.controllers().iter().map(ControllerEvent::input),
        )
    }

    /// Check both durable storage and expanded scheduling across linked clips.
    pub(super) fn admit_controllers(&self, extra: usize) -> Result<(), DomainError> {
        let over = || DomainError("Limite de 100000 événements CC du projet dépassée".into());
        if extra > MAX_PROJECT_CONTROLLERS {
            return Err(over());
        }
        let mut stored = extra;
        let mut sizes = std::collections::HashMap::new();
        for pattern in &self.patterns {
            let count = pattern.controllers.len();
            if count > 0 {
                stored = stored.saturating_add(count);
                if stored > MAX_PROJECT_CONTROLLERS {
                    return Err(over());
                }
                sizes.insert(pattern.id, count);
            }
        }
        let mut scheduled = extra;
        if !sizes.is_empty() {
            for clip in &self.clips {
                if let ClipContent::Notes { pattern, .. } = clip.content {
                    scheduled = scheduled.saturating_add(sizes.get(&pattern).copied().unwrap_or(0));
                    if scheduled > MAX_PROJECT_CONTROLLERS {
                        return Err(over());
                    }
                }
            }
        }
        Ok(())
    }

    /// Caller validates and reserves the entire batch before allocating IDs.
    pub(super) fn allocate_controllers(
        &mut self,
        values: Vec<ControllerInput>,
    ) -> Vec<ControllerEvent> {
        values
            .into_iter()
            .map(|input| ControllerEvent {
                id: ControllerId::new(self.next()),
                input,
            })
            .collect()
    }

    /// Updating an existing position never reorders simultaneous pedal changes.
    /// A new event (or one moved to a different position) follows all ties.
    pub fn set_controller(
        &mut self,
        clip: ClipId,
        id: Option<ControllerId>,
        event: ControllerInput,
    ) -> Result<ControllerId, DomainError> {
        self.edit_tracks(|next| {
            let pattern = next.notes_pattern_id(clip)?;
            let target = next
                .pattern(pattern)
                .ok_or_else(|| DomainError("Motif MIDI absent".into()))?;
            if !event.valid_for(target.length) {
                return Err(DomainError("Contrôleur MIDI invalide ou hors motif".into()));
            }
            let (id, index) = if let Some(id) = id {
                let i = target
                    .controllers
                    .iter()
                    .position(|c| c.id == id)
                    .ok_or_else(|| DomainError("Contrôleur absent de ce motif".into()))?;
                (id, Some(i))
            } else {
                if target.controllers.len() >= MAX_PATTERN_CONTROLLERS {
                    return Err(DomainError("Motif limité à 4096 événements CC".into()));
                }
                next.reserve_ids(1)?;
                (ControllerId::new(next.next()), None)
            };
            let events = &mut next
                .patterns
                .iter_mut()
                .find(|p| p.id == pattern)
                .ok_or_else(|| DomainError("Motif MIDI absent".into()))?
                .controllers;
            if let Some(i) = index {
                if events[i].position() == event.position {
                    events[i].input = event;
                    return Ok(id);
                }
                events.remove(i);
            }
            let insert = events.partition_point(|c| c.position() <= event.position);
            events.insert(insert, ControllerEvent { id, input: event });
            Ok(id)
        })
    }

    pub fn remove_controller(&mut self, clip: ClipId, id: ControllerId) -> Result<(), DomainError> {
        self.edit_tracks(|next| {
            let pattern = next.notes_pattern_id(clip)?;
            let events = &mut next
                .patterns
                .iter_mut()
                .find(|p| p.id == pattern)
                .ok_or_else(|| DomainError("Motif MIDI absent".into()))?
                .controllers;
            let position = events
                .iter()
                .position(|e| e.id == id)
                .ok_or_else(|| DomainError("Contrôleur absent de ce motif".into()))?;
            events.remove(position);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ticks(position: i64) -> BeatTime {
        BeatTime::from_ticks(position)
    }
    fn cc(position: i64, value: u8) -> ControllerInput {
        ControllerInput {
            position: ticks(position),
            channel: 15,
            controller: 64,
            value,
        }
    }
    fn input() -> NotePatternInput {
        NotePatternInput {
            channel: 15,
            controllers: vec![cc(0, 0), cc(17, 127), cc(17, 33), cc(500, 0)],
            name: "CC".into(),
            length: ticks(500),
            notes: vec![],
        }
    }
    fn import(doc: &mut ProjectDocument, input: NotePatternInput) -> Result<ClipId, DomainError> {
        doc.import_note_patterns(vec![input], BeatTime::ZERO, SynthParameters::default())
            .map(|ids| ids[0])
    }
    #[test]
    fn controllers_keep_order_identity_and_linked_scope_through_edits_and_copies() {
        let mut d = ProjectDocument::new("Pedal");
        let a = import(&mut d, input()).unwrap();
        let b = d.duplicate_clip_linked(a, ticks(500)).unwrap();
        let c = d.duplicate_clip(a, ticks(1000)).unwrap();
        let event = d.pattern_for_clip(a).unwrap().controllers()[1];
        assert_eq!(d.pattern_for_clip(b).unwrap().controllers()[1], event);
        assert_ne!(
            d.pattern_for_clip(c).unwrap().controllers()[1].id(),
            event.id()
        );
        let before = d.clone();
        assert!(d.set_controller(c, Some(event.id()), cc(0, 42)).is_err());
        assert!(d.remove_controller(c, event.id()).is_err());
        assert_eq!(d, before);
        let id = d.set_controller(b, Some(event.id()), cc(17, 9)).unwrap();
        assert_eq!(id, event.id());
        let new_id = d.set_controller(b, None, cc(17, 77)).unwrap();
        let updated = d.pattern_for_clip(a).unwrap();
        assert_eq!(
            updated
                .controllers()
                .iter()
                .map(ControllerEvent::value)
                .collect::<Vec<_>>(),
            [0, 9, 33, 77, 0]
        );
        assert_eq!(
            NotePatternInput::from(d.pattern_for_clip(c).unwrap()),
            input()
        );
        d.set_controller(a, Some(new_id), cc(16, 21)).unwrap();
        assert_eq!(d.pattern_for_clip(b).unwrap().controllers()[1].id(), new_id);
        d.make_clip_independent(b).unwrap();
        d.remove_controller(a, new_id).unwrap();
        assert_eq!(d.pattern_for_clip(a).unwrap().controllers().len(), 4);
        let detached = d.pattern_for_clip(b).unwrap().controllers();
        assert_eq!(detached.len(), 5);
        assert_eq!(detached[1].input(), cc(16, 21));
        assert_ne!(detached[1].id(), new_id);
        d.validate().unwrap();
    }
    #[test]
    fn controllers_reject_invalid_bounds_and_duplicate_identities_atomically() {
        let mut d = ProjectDocument::new("Validation");
        let clip = import(&mut d, input()).unwrap();
        let valid = d.clone();
        for bad in [
            cc(-1, 0),
            cc(501, 0),
            cc(0, 128),
            ControllerInput {
                channel: 16,
                ..cc(0, 0)
            },
            ControllerInput {
                controller: 128,
                ..cc(0, 0)
            },
        ] {
            assert!(d.set_controller(clip, None, bad).is_err());
            assert!(
                import(
                    &mut d,
                    NotePatternInput {
                        controllers: vec![bad],
                        ..input()
                    }
                )
                .is_err()
            );
            assert_eq!(d, valid);
        }
        assert!(
            import(
                &mut d,
                NotePatternInput {
                    controllers: vec![cc(1, 1), cc(0, 2)],
                    ..input()
                }
            )
            .is_err()
        );
        assert!(
            import(
                &mut d,
                NotePatternInput {
                    channel: 16,
                    ..input()
                }
            )
            .is_err()
        );
        assert_eq!(d, valid);
        d.patterns[0].controllers[0].id = ControllerId::new(clip.get());
        assert!(d.validate().is_err());
    }
    #[test]
    fn scheduler_counts_each_linked_instance_and_refuses_excess_without_mutating() {
        let mut d = ProjectDocument::new("Controllers");
        let clip = import(
            &mut d,
            NotePatternInput {
                controllers: vec![cc(10, 4); MAX_PATTERN_CONTROLLERS],
                ..input()
            },
        )
        .unwrap();
        assert!(d.set_controller(clip, None, cc(10, 1)).is_err());
        for i in 1..MAX_PROJECT_CONTROLLERS / MAX_PATTERN_CONTROLLERS {
            d.duplicate_clip_linked(clip, ticks(i as i64 * 500))
                .unwrap();
        }
        let before = d.clone();
        assert!(d.duplicate_clip_linked(clip, ticks(50_000)).is_err());
        assert!(d.duplicate_clip(clip, ticks(50_000)).is_err());
        assert_eq!(d, before);
    }
    #[test]
    fn recorded_controller_pass_retains_channel_and_physical_positions() {
        let mut d = ProjectDocument::new("Take");
        let track = d
            .create_instrument_track("Keys".into(), SynthParameters::default())
            .unwrap();
        let device = d.track(track).unwrap().device().unwrap();
        let clip = d
            .import_recorded_notes_to_track(track, device, ticks(100), input())
            .unwrap();
        assert_eq!(
            NotePatternInput::from(d.pattern_for_clip(clip).unwrap()),
            input()
        );
        d.validate().unwrap();
    }
}
