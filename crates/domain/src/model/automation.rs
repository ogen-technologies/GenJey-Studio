//! One envelope per stable target. Project time for tracks/inserts, local time
//! for clips. Clip gains and pans control source instances before summation.
//! A gesture only shadows the corresponding address for its audible duration.
mod clock;
mod ownership;
#[cfg(test)]
mod tests;
use super::*;
use clock::SourceClock;
pub use studio_realtime_contracts::{
    AutomationInterpolation, EffectControlParameter, TrackControlParameter,
};

pub const MAX_AUTOMATION_LANES: usize = 128;
pub const MAX_AUTOMATION_POINTS_PER_LANE: usize = 4096;
pub const MAX_AUTOMATION_POINTS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum ParameterAddress {
    TrackControl {
        track: TrackId,
        parameter: TrackControlParameter,
    },
    ClipControl {
        track: TrackId,
        clip: ClipId,
        parameter: TrackControlParameter,
    },
    EffectControl {
        track: TrackId,
        device: DeviceId,
        parameter: EffectControlParameter,
    },
}

impl ParameterAddress {
    pub fn track(self) -> TrackId {
        match self {
            Self::TrackControl { track, .. }
            | Self::ClipControl { track, .. }
            | Self::EffectControl { track, .. } => track,
        }
    }

    pub fn clip(self) -> Option<ClipId> {
        match self {
            Self::ClipControl { clip, .. } => Some(clip),
            _ => None,
        }
    }

    pub fn parameter(self) -> Option<TrackControlParameter> {
        match self {
            Self::TrackControl { parameter, .. } | Self::ClipControl { parameter, .. } => {
                Some(parameter)
            }
            Self::EffectControl { .. } => None,
        }
    }

    pub fn range(self) -> (f32, f32) {
        match self {
            Self::TrackControl { parameter, .. } | Self::ClipControl { parameter, .. } => {
                match parameter {
                    TrackControlParameter::Gain => (0.0, 4.0),
                    TrackControlParameter::Pan => (-1.0, 1.0),
                }
            }
            Self::EffectControl { parameter, .. } => parameter.range(),
        }
    }

    pub fn valid_value(self, value: f32) -> bool {
        let (min, max) = self.range();
        value.is_finite() && (min..=max).contains(&value)
    }

    /// Reject a stale track/clip/device combination rather than controlling
    /// another insert at the former index, or a clip on the wrong track.
    fn validate(self, document: &ProjectDocument) -> Result<Option<SourceClock>, DomainError> {
        let owner = document
            .track(self.track())
            .ok_or_else(|| DomainError("Piste d’automation absente".into()))?;
        match self {
            Self::TrackControl { .. } => Ok(None),
            Self::ClipControl { clip, .. } => {
                if document.clip_context(clip).map(ClipContext::track) != Some(owner.id) {
                    return Err(DomainError(
                        "Clip d’automation absent de cette piste".into(),
                    ));
                }
                SourceClock::for_clip(document, clip).map(Some)
            }
            Self::EffectControl {
                device, parameter, ..
            } => {
                if !owner.effects.contains(&device)
                    || !matches!(document.device(device).map(DeviceInstance::kind),
                        Some(DeviceKind::Effect { program, .. }) if program.automation_parameter() == parameter)
                {
                    return Err(DomainError(
                        "Paramètre d’automation incompatible avec cet insert".into(),
                    ));
                }
                Ok(None)
            }
        }
    }

    fn max_position(self, document: &ProjectDocument) -> BeatTime {
        self.clip()
            .and_then(|id| document.clip(id))
            .map(ClipInstance::length)
            .unwrap_or_else(|| {
                // Preserve schemas 10 and 11. Their upper bound was defined
                // after conversion to the 192 kHz raster (half-up rounding).
                let ticks_per_second =
                    i64::from(document.tempo_milli_bpm) * (TICKS_PER_BEAT / 60_000);
                BeatTime::from_ticks(
                    ticks_per_second * 3600 + (ticks_per_second - 1) / (2 * 192_000),
                )
            })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationPoint {
    id: AutomationPointId,
    position: BeatTime,
    value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_frame: Option<SourceFrame>,
}
impl AutomationPoint {
    pub fn id(&self) -> AutomationPointId {
        self.id
    }
    /// Absolute anchor for audio and comp instances.
    pub fn source_frame(&self) -> Option<SourceFrame> {
        self.source_frame
    }
    /// Signed clip-local playback time or absolute project time.
    pub fn position(&self) -> BeatTime {
        self.position
    }
    pub fn value(&self) -> f32 {
        self.value
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationPointInput {
    /// Some must name an existing point of this exact lane. None creates a point.
    pub id: Option<AutomationPointId>,
    pub position: BeatTime,
    pub value: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationLane {
    id: AutomationLaneId,
    address: ParameterAddress,
    enabled: bool,
    interpolation: AutomationInterpolation,
    points: Vec<AutomationPoint>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    written_reverse: bool,
}
impl AutomationLane {
    pub fn id(&self) -> AutomationLaneId {
        self.id
    }
    pub fn address(&self) -> ParameterAddress {
        self.address
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn interpolation(&self) -> AutomationInterpolation {
        self.interpolation
    }
    pub fn points(&self) -> &[AutomationPoint] {
        &self.points
    }
    fn validate(&self, document: &ProjectDocument) -> Result<(), DomainError> {
        let clock = self.address.validate(document)?;
        if self.points.is_empty()
            || self.points.len() > MAX_AUTOMATION_POINTS_PER_LANE
            || self.written_reverse && clock.is_none()
        {
            return Err(DomainError(
                "Dimensions ou sens d’automation invalides".into(),
            ));
        }
        let max = self.address.max_position(document);
        let mut previous = None;
        for p in &self.points {
            let time_valid = match (clock, p.source_frame) {
                (Some(clock), Some(frame)) => clock.position(frame)? == p.position,
                (None, None) => (BeatTime::ZERO..=max).contains(&p.position),
                _ => false,
            };
            if !time_valid
                || previous.is_some_and(|v| v >= p.position)
                || !self.address.valid_value(p.value)
            {
                return Err(DomainError(
                    "Position ou valeur d’automation invalide".into(),
                ));
            }
            previous = Some(p.position);
        }
        Ok(())
    }
}
impl ProjectDocument {
    pub fn automation(&self) -> &[AutomationLane] {
        &self.automation
    }
    /// Replace the visible envelope in one edit. Hidden source anchors survive
    /// a trim, a cut, and edits to the visible range. The explicit remove command
    /// clears the entire envelope. Allocate IDs only after validating the edit.
    pub fn set_automation(
        &mut self,
        address: ParameterAddress,
        enabled: bool,
        interpolation: AutomationInterpolation,
        points: Vec<AutomationPointInput>,
    ) -> Result<(), DomainError> {
        let clock = address.validate(self)?;
        if points.len() > MAX_AUTOMATION_POINTS_PER_LANE {
            return Err(DomainError("Maximum de 4096 points par courbe".into()));
        }
        let existing = self.automation.iter().position(|l| l.address == address);
        if existing.is_none() && self.automation.len() >= MAX_AUTOMATION_LANES {
            return Err(DomainError("Maximum de 128 courbes atteint".into()));
        }
        let old = existing.map(|i| &self.automation[i]);
        let visible = BeatTime::ZERO..=address.max_position(self);
        let old_points = old.map_or(&[][..], AutomationLane::points);
        let mut movable: std::collections::HashSet<_> = old_points
            .iter()
            .filter(|p| visible.contains(&p.position))
            .map(AutomationPoint::id)
            .collect();
        let hidden = old_points.len() - movable.len();
        let total: usize = self.automation.iter().map(|l| l.points.len()).sum();
        if total - movable.len() + points.len() > MAX_AUTOMATION_POINTS
            || hidden + points.len() > MAX_AUTOMATION_POINTS_PER_LANE
        {
            return Err(DomainError("Budget d’automation dépassé".into()));
        }
        let mut next_points = Vec::with_capacity(points.len() + hidden);
        let mut previous = None;
        let mut fresh = 0;
        for p in points {
            if !visible.contains(&p.position)
                || previous.is_some_and(|v| v >= p.position)
                || !address.valid_value(p.value)
            {
                return Err(DomainError(
                    "Points d’automation hors plage ou superposés".into(),
                ));
            }
            let id = match p.id {
                Some(id) if movable.remove(&id) => id,
                Some(_) => return Err(DomainError("Point masqué, étranger ou dupliqué".into())),
                None => {
                    fresh += 1;
                    AutomationPointId::new(0)
                }
            };
            previous = Some(p.position);
            let (position, source_frame) = if let Some(clock) = clock {
                let frame = clock.anchor(p.position)?;
                (clock.position(frame)?, Some(frame))
            } else {
                (p.position, None)
            };
            next_points.push(AutomationPoint {
                id,
                position,
                value: p.value,
                source_frame,
            });
        }
        if hidden != 0 {
            next_points.extend(
                old_points
                    .iter()
                    .filter(|p| !visible.contains(&p.position))
                    .cloned(),
            );
            next_points.sort_unstable_by_key(AutomationPoint::position);
        }
        let mut lane = AutomationLane {
            id: old.map_or(AutomationLaneId::new(0), AutomationLane::id),
            address,
            enabled,
            interpolation,
            points: next_points,
            written_reverse: old
                .map_or_else(|| clock.is_some_and(|c| c.reverse), |l| l.written_reverse),
        };
        lane.validate(self)?;
        self.reserve_ids(fresh + usize::from(existing.is_none()))?;
        if existing.is_none() {
            lane.id = AutomationLaneId::new(self.next());
        }
        for p in &mut lane.points {
            if p.id.get() == 0 {
                p.id = AutomationPointId::new(self.next());
            }
        }
        if let Some(i) = existing {
            self.automation[i] = lane;
        } else {
            self.automation.push(lane);
        }
        Ok(())
    }
    pub fn remove_automation(&mut self, address: ParameterAddress) -> Result<(), DomainError> {
        let i = self
            .automation
            .iter()
            .position(|l| l.address == address)
            .ok_or_else(|| DomainError("Courbe absente".into()))?;
        self.automation.remove(i);
        Ok(())
    }
    pub(super) fn validate_automation(&self) -> Result<(), DomainError> {
        if self.automation.len() > MAX_AUTOMATION_LANES
            || self
                .automation
                .iter()
                .map(|l| l.points.len())
                .sum::<usize>()
                > MAX_AUTOMATION_POINTS
        {
            return Err(DomainError("Budget d’automation dépassé".into()));
        }
        let mut addresses = std::collections::HashSet::new();
        for lane in &self.automation {
            lane.validate(self)?;
            if !addresses.insert(lane.address) {
                return Err(DomainError("Une seule courbe par adresse".into()));
            }
        }
        Ok(())
    }
}
