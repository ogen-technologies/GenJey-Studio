//! Punch changes the selected region and local clip trim, never the raw passes.
use super::recorded_takes::{SelectedRecording, validate_recorded_source};
use super::*;
use crate::RecordedTakeInput;
impl ProjectDocument {
    #[allow(clippy::too_many_arguments)]
    pub fn import_punched_loop(
        &mut self,
        track: TrackId,
        asset: MediaAsset,
        start: BeatTime,
        length: SourceFrame,
        punch_start: SourceFrame,
        punch_end: SourceFrame,
        takes: Vec<RecordedTakeInput>,
    ) -> Result<ClipId, DomainError> {
        validate_recorded_source(&asset, length, &takes)?;
        if punch_start.0 >= punch_end.0 || punch_end.0 > length.0 {
            return Err(DomainError(
                "Punch attendu dans la boucle, début strictement avant fin".into(),
            ));
        }
        let covers = |t: &RecordedTakeInput| {
            t.destination_start.0 <= punch_start.0
                && t.destination_start.0 + t.source_length.0 >= punch_end.0
        };
        let intersects = |t: &RecordedTakeInput| {
            t.destination_start.0 < punch_end.0
                && t.destination_start.0 + t.source_length.0 > punch_start.0
        };
        let chosen = takes
            .iter()
            .rposition(covers)
            .or_else(|| takes.iter().rposition(intersects))
            .ok_or_else(|| {
                DomainError(
                    "Aucun passage capturé ne traverse la zone de punch ; original conservé".into(),
                )
            })?;
        let selected = &takes[chosen];
        let selection = SelectedRecording {
            chosen,
            region_start: SourceFrame(selected.destination_start.0.max(punch_start.0)),
            region_end: SourceFrame(
                (selected.destination_start.0 + selected.source_length.0).min(punch_end.0),
            ),
            clip_offset: punch_start,
            clip_length: SourceFrame(punch_end.0 - punch_start.0),
        };
        self.build_recorded_take_set(track, asset, start, length, takes, selection)
    }
}
