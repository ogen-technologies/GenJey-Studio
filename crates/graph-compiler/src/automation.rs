//! Convert each boundary independently, including local source-aligned curves.
use studio_audio_engine::{PreparedAutomationLane, PreparedAutomationPoint, PreparedInsertControl};
use studio_domain::{AutomationLane, DeviceKind, ParameterAddress, ProjectDocument};
fn points(
    document: &ProjectDocument,
    lane: &AutomationLane,
    rate: u32,
) -> Vec<PreparedAutomationPoint> {
    lane.frame_points(document, rate)
        .into_iter()
        .map(|(frame, value)| PreparedAutomationPoint { frame, value })
        .collect()
}
pub(super) fn prepare(document: &ProjectDocument, rate: u32) -> Vec<PreparedAutomationLane> {
    document
        .automation()
        .iter()
        .filter(|l| l.enabled())
        .filter_map(|lane| {
            let ParameterAddress::TrackControl { track, parameter } = lane.address() else {
                return None;
            };
            Some(PreparedAutomationLane {
                track: track.get(),
                parameter,
                interpolation: lane.interpolation(),
                points: points(document, lane, rate),
            })
        })
        .collect()
}
pub(super) fn clips(document: &ProjectDocument, rate: u32) -> Vec<(u64, PreparedAutomationLane)> {
    document
        .automation()
        .iter()
        .filter(|l| l.enabled() && document.frozen_track(l.address().track()).is_none())
        .filter_map(|lane| {
            let ParameterAddress::ClipControl {
                track,
                clip,
                parameter,
            } = lane.address()
            else {
                return None;
            };
            Some((
                clip.get(),
                PreparedAutomationLane {
                    track: track.get(),
                    parameter,
                    interpolation: lane.interpolation(),
                    points: points(document, lane, rate),
                },
            ))
        })
        .collect()
}
pub(super) fn inserts(document: &ProjectDocument, rate: u32) -> Vec<PreparedInsertControl> {
    let mut controls = Vec::new();
    for track in document
        .tracks()
        .iter()
        .filter(|t| document.frozen_track(t.id()).is_none())
    {
        for &device in track.effects() {
            if let Some(DeviceKind::Effect { program, .. }) =
                document.device(device).map(|d| d.kind())
            {
                let parameter = program.automation_parameter();
                let target = ParameterAddress::EffectControl {
                    track: track.id(),
                    device,
                    parameter,
                };
                let curve = document
                    .automation()
                    .iter()
                    .find(|l| l.enabled() && l.address() == target)
                    .map(|l| (l.interpolation(), points(document, l, rate)));
                controls.push(PreparedInsertControl {
                    track: track.id().get(),
                    device: device.get(),
                    base: program.automation_value(),
                    range: parameter.range(),
                    curve,
                });
            }
        }
    }
    controls
}
