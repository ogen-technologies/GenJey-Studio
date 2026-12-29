//! Candidate-only helpers. A single transaction validates the resulting sizes,
//! ownership, source coordinates, and IDs before committing the new document.
use super::*;

impl ProjectDocument {
    pub(in crate::model) fn has_clip_automation(&self, clip: ClipId) -> bool {
        self.automation
            .iter()
            .any(|lane| lane.address.clip() == Some(clip))
    }

    /// Keep a private copy of the complete envelope, including points beyond
    /// either new boundary. Interpolation remains identical across a cut.
    pub(in crate::model) fn copy_clip_automation(
        &mut self,
        original: ClipId,
        copy: ClipId,
        track: TrackId,
        frozen: Option<&Self>,
    ) -> Result<(), DomainError> {
        let lanes: Vec<_> = frozen
            .unwrap_or(self)
            .automation
            .iter()
            .filter(|lane| lane.address.clip() == Some(original))
            .cloned()
            .collect();
        if lanes.is_empty() {
            return Ok(());
        }
        let points = lanes.iter().map(|l| l.points.len()).sum::<usize>();
        if lanes.len() + self.automation.len() > MAX_AUTOMATION_LANES
            || points
                + self
                    .automation
                    .iter()
                    .map(|l| l.points.len())
                    .sum::<usize>()
                > MAX_AUTOMATION_POINTS
        {
            return Err(DomainError("Copie au-delà des limites d’automation".into()));
        }
        self.reserve_ids(points + lanes.len())?;
        for mut lane in lanes {
            if let ParameterAddress::ClipControl { parameter, .. } = lane.address {
                lane.address = ParameterAddress::ClipControl {
                    track,
                    clip: copy,
                    parameter,
                };
                lane.id = AutomationLaneId::new(self.next());
                for p in &mut lane.points {
                    p.id = AutomationPointId::new(self.next());
                }
                self.automation.push(lane);
            }
        }
        Ok(())
    }

    /// Track copies receive their own insert devices. Only the copy operation
    /// maps old to new slots. Thereafter the envelope follows the device ID.
    pub(in crate::model) fn copy_track_automation(
        &mut self,
        original: TrackId,
        copy: TrackId,
    ) -> Result<(), DomainError> {
        let lanes: Vec<_> = self
            .automation
            .iter()
            .filter(|lane| lane.address.track() == original && lane.address.clip().is_none())
            .cloned()
            .collect();
        for lane in lanes {
            let address = match lane.address {
                ParameterAddress::TrackControl { parameter, .. } => {
                    ParameterAddress::TrackControl {
                        track: copy,
                        parameter,
                    }
                }
                ParameterAddress::EffectControl {
                    device, parameter, ..
                } => {
                    let mapped = self
                        .track(original)
                        .and_then(|t| t.effects.iter().position(|id| *id == device))
                        .and_then(|idx| self.track(copy)?.effects.get(idx))
                        .ok_or_else(|| {
                            DomainError("Insert d’automation absent de la copie".into())
                        })?;
                    ParameterAddress::EffectControl {
                        track: copy,
                        device: *mapped,
                        parameter,
                    }
                }
                ParameterAddress::ClipControl { .. } => unreachable!(),
            };
            self.set_automation(
                address,
                lane.enabled,
                lane.interpolation,
                lane.points
                    .into_iter()
                    .map(|p| AutomationPointInput {
                        id: None,
                        position: p.position,
                        value: p.value,
                    })
                    .collect(),
            )?;
        }
        Ok(())
    }

    /// An instance can disappear, change track, or change its playback
    /// window in both the launcher and the arrangement. Use its identity,
    /// never the index of its former owner.
    pub(in crate::model) fn reconcile_clip_automation(&mut self) -> Result<(), DomainError> {
        for i in (0..self.automation.len()).rev() {
            let ParameterAddress::ClipControl {
                clip, parameter, ..
            } = self.automation[i].address
            else {
                continue;
            };
            let Some(context) = self.clip_context(clip) else {
                if self.clip(clip).is_some() {
                    return Err(DomainError("Clip d’automation sans contexte".into()));
                }
                self.automation.remove(i);
                continue;
            };
            let clock = SourceClock::for_clip(self, clip)?;
            let lane = &mut self.automation[i];
            lane.address = ParameterAddress::ClipControl {
                track: context.track(),
                clip,
                parameter,
            };
            for p in &mut lane.points {
                p.position = clock.position(
                    p.source_frame
                        .ok_or_else(|| DomainError("Ancrage audio manquant".into()))?,
                )?;
            }
            if lane.points.len() > 1 && lane.points[0].position > lane.points[1].position {
                lane.points.reverse();
            }
        }
        Ok(())
    }
}
