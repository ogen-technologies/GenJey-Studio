use std::path::Path;
use studio_application::ProjectController;
use studio_audio_engine::{AudioEngine, SequenceMessage as Message};
use studio_domain::{ControllerInput, NoteInput, NotePatternInput, ProjectDocument};
use studio_realtime_contracts::{BeatTime, EngineEpoch};

#[test]
fn secondary_channel_pedal_stays_in_the_pattern_without_affecting_the_primary_voice() {
    let time = |frame| BeatTime::from_frames(frame, 48_000, 120_000);
    let cc = |frame, channel, controller, value| ControllerInput {
        position: time(frame),
        channel,
        controller,
        value,
    };
    let pattern = NotePatternInput {
        name: "CC".into(),
        channel: 9,
        length: time(512),
        notes: vec![NoteInput {
            key: 42,
            velocity: 80,
            start: time(32),
            length: time(128),
        }],
        controllers: vec![
            cc(0, 0, 64, 127),
            cc(32, 9, 11, 33),
            cc(32, 2, 11, 66),
            cc(32, 9, 11, 99),
            cc(512, 0, 64, 0),
        ],
    };
    let mut document = ProjectDocument::new("Canaux");
    let clip = document
        .import_note_patterns(vec![pattern.clone()], BeatTime::ZERO, Default::default())
        .unwrap()[0];
    let track = document.placement(clip).unwrap().track();
    let controller = ProjectController::new(document).unwrap();
    let mut plan = studio_graph_compiler::compile(
        controller.snapshot(),
        Path::new("."),
        48_000,
        EngineEpoch(1),
    )
    .unwrap();
    let mut port = plan.sequence_port();
    port.select(track.get());
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    for _ in 0..4 {
        engine.process(&mut [0.; 137], &mut [0.; 137]);
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    let actual = std::iter::from_fn(|| port.take())
        .map(|p| (p.frame, p.message))
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            (
                32,
                Message::Controller {
                    controller: 11,
                    value: 33
                }
            ),
            (
                32,
                Message::Controller {
                    controller: 11,
                    value: 99
                }
            ),
            (
                32,
                Message::On {
                    key: 42,
                    velocity: 80
                }
            ),
            (160, Message::Off { key: 42 }),
        ]
    );
    assert_eq!(
        NotePatternInput::from(
            controller
                .snapshot()
                .document
                .pattern_for_clip(clip)
                .unwrap()
        ),
        pattern,
    );
}
