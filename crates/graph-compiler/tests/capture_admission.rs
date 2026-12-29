//! Capture admission cannot turn a short recording into an unbounded virtual comp.
use studio_application::{EditCommand, ProjectController};
use studio_domain::{AssetId, MediaAsset, ProjectDocument, RecordedTakeInput};
use studio_realtime_contracts::{BeatTime, SourceFrame};
fn captured(length: u64, source: u64) -> ProjectController {
    let mut d = ProjectDocument::new("Admission capture");
    let track = d.create_audio_track("Voix".into()).unwrap();
    let mut c = ProjectController::new(d).unwrap();
    let hash = "a".repeat(64);
    c.execute(EditCommand::ImportRecordedLoop {
        track,
        asset: MediaAsset::new(
            AssetId::new(0),
            hash.clone(),
            format!("media/{hash}.wav"),
            48000,
            2,
            SourceFrame(source),
        )
        .unwrap(),
        start: BeatTime::ZERO,
        length: SourceFrame(length),
        takes: vec![RecordedTakeInput {
            name: "Passage partiel".into(),
            source_offset: SourceFrame(0),
            source_length: SourceFrame(source),
            destination_start: SourceFrame(0),
        }],
    })
    .unwrap();
    c
}
#[test]
fn virtual_ten_minute_comp_is_refused_before_any_media_or_processor_access() {
    let c = captured(48000 * 600, 32);
    let before = c.snapshot().clone();
    let error =
        studio_graph_compiler::validate_capture_memory(&before.document, 48000).unwrap_err();
    assert!(error.contains("512 Mio"), "{error}");
    assert_eq!(*c.snapshot(), before);
}
#[test]
fn short_partial_comp_with_silence_is_admitted_at_source_and_other_engine_rates() {
    let c = captured(48000, 32);
    for rate in [8000, 44100, 48000, 192000] {
        studio_graph_compiler::validate_capture_memory(&c.snapshot().document, rate).unwrap();
    }
    assert!(studio_graph_compiler::validate_capture_memory(&c.snapshot().document, 0).is_err());
}
#[test]
fn full_raw_recording_is_charged_even_when_only_a_short_complete_pass_is_selected() {
    let mut d = ProjectDocument::new("Raw source budget");
    let track = d.create_audio_track("A".into()).unwrap();
    let source = 48000 * 20;
    let hash = "b".repeat(64);
    // Sixty-four twenty-second passes share one immutable 1280-second WAV.
    let takes = (0..64)
        .map(|n| RecordedTakeInput {
            name: format!("Passage {n}"),
            source_offset: SourceFrame(source * n),
            source_length: SourceFrame(source),
            destination_start: SourceFrame(0),
        })
        .collect();
    d.import_recorded_loop(
        track,
        MediaAsset::new(
            AssetId::new(0),
            hash.clone(),
            format!("media/{hash}.wav"),
            48000,
            2,
            SourceFrame(source * 64),
        )
        .unwrap(),
        BeatTime::ZERO,
        SourceFrame(source),
        takes,
    )
    .unwrap();
    assert!(
        studio_graph_compiler::validate_capture_memory(&d, 8000)
            .unwrap_err()
            .contains("512 Mio")
    );
}
