use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use studio_application::{EditCommand, ProjectController};
use studio_audio_engine::AudioEngine;
use studio_domain::{DrumPadImport, ProjectDocument, SampleParameters};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{BeatTime, EngineEpoch, TICKS_PER_BEAT};
static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    dir: PathBuf,
    controller: ProjectController,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
fn fixture(rack: bool) -> Fixture {
    let dir = std::env::temp_dir().join(format!(
        "studio-compiled-samples-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("source.wav");
    studio_media::write_wav(&source, 44100, &vec![[0.25, -0.25]; 128]).unwrap();
    let asset = DirectoryRepository::new()
        .import_wav(&dir, &source)
        .unwrap();
    let params = SampleParameters {
        attack_ms: 0.5,
        release_ms: 0.5,
        looping: true,
        ..SampleParameters::default()
    };
    let mut controller = ProjectController::new(ProjectDocument::new("Sample contracts")).unwrap();
    let length = BeatTime::from_ticks(TICKS_PER_BEAT);
    let command = if rack {
        EditCommand::CreateDrumRackClip {
            pads: vec![DrumPadImport {
                note: 60,
                name: "Pad C4".into(),
                asset,
                params,
            }],
            name: "Rack".into(),
            start: BeatTime::ZERO,
            length,
        }
    } else {
        EditCommand::CreateSamplerClip {
            asset,
            name: "Sampler".into(),
            start: BeatTime::ZERO,
            length,
            params,
        }
    };
    controller.execute(command).unwrap();
    let clip = controller.snapshot().document.clips()[0].id();
    controller
        .execute(EditCommand::AddNote {
            clip,
            key: 60,
            velocity: 127,
            start: BeatTime::from_ticks(200),
            length: BeatTime::from_ticks(TICKS_PER_BEAT / 2),
        })
        .unwrap();
    Fixture { dir, controller }
}
fn play(f: &Fixture, quantum: usize) -> Vec<[f32; 2]> {
    let plan =
        studio_graph_compiler::compile(f.controller.snapshot(), &f.dir, 48000, EngineEpoch(1))
            .unwrap();
    let end = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut left = vec![0.0; quantum];
    let mut right = left.clone();
    let mut output = Vec::with_capacity(end);
    while output.len() < end {
        let n = quantum.min(end - output.len());
        engine.process(&mut left[..n], &mut right[..n]);
        output.extend((0..n).map(|i| [left[i], right[i]]));
    }
    output
}
#[test]
fn sampler_and_rack_share_exact_note_scheduling_gain_and_block_semantics() {
    let mut sampler = fixture(false);
    let rack = fixture(true);
    let expected = play(&sampler, 137);
    assert_eq!(play(&rack, 256), expected);
    for block in [1, 256, 4096] {
        assert_eq!(play(&sampler, block), expected);
    }
    let onset = BeatTime::from_ticks(200).to_frames(48000, 120000) as usize;
    assert!(expected[..onset + 1].iter().flatten().all(|v| *v == 0.0));
    assert_eq!(expected[onset + 24], [0.25, -0.25]);
    assert!(expected[13000..].iter().flatten().all(|v| *v == 0.0));
    let clip = sampler.controller.snapshot().document.clips()[0].id();
    sampler
        .controller
        .execute(EditCommand::SetClipProperties {
            clip,
            gain: 0.37,
            reverse: false,
        })
        .unwrap();
    let quieter = play(&sampler, 137);
    for (a, b) in expected.iter().zip(&quieter) {
        for i in 0..2 {
            assert!((a[i] * 0.37 - b[i]).abs() < 1e-7);
        }
    }
    assert!(sampler.controller.undo());
    assert_eq!(play(&sampler, 4096), expected);
}
#[test]
fn sampler_program_and_pad_scope_change_actual_output_and_undo_exactly() {
    for rack in [false, true] {
        let mut f = fixture(rack);
        let original = play(&f, 137);
        let device = f.controller.snapshot().document.devices()[0].id();
        let params = SampleParameters {
            attack_ms: 0.5,
            release_ms: 0.5,
            looping: true,
            gain: 0.375,
            ..SampleParameters::default()
        };
        let command = if rack {
            let studio_domain::DeviceKind::DrumRack(pads) =
                f.controller.snapshot().document.devices()[0].kind()
            else {
                panic!("rack")
            };
            EditCommand::SetDrumPadParameters {
                device,
                pad: pads[0].id(),
                params,
            }
        } else {
            EditCommand::SetSamplerParameters { device, params }
        };
        f.controller.execute(command).unwrap();
        let changed = play(&f, 256);
        for (a, b) in original.iter().zip(changed) {
            for i in 0..2 {
                assert!((a[i] * 0.375 - b[i]).abs() < 1e-7);
            }
        }
        assert!(f.controller.undo());
        assert_eq!(play(&f, 4096), original);
    }
}
#[test]
fn unmapped_rack_notes_are_silent_and_missing_media_preserves_the_reference() {
    let mut f = fixture(true);
    let clip = f.controller.snapshot().document.clips()[0].id();
    let note = f.controller.snapshot().document.patterns()[0].notes()[0].clone();
    f.controller
        .execute(EditCommand::SetNote {
            clip,
            note: note.id(),
            key: 61,
            velocity: 127,
            start: note.start(),
            length: note.length(),
        })
        .unwrap();
    assert!(play(&f, 137).iter().flatten().all(|v| *v == 0.0));
    let before = f.controller.snapshot().clone();
    let asset = &before.document.assets()[0];
    std::fs::rename(
        f.dir.join(asset.relative_path()),
        f.dir.join("saved-source.wav"),
    )
    .unwrap();
    let error = studio_graph_compiler::compile(&before, &f.dir, 48000, EngineEpoch(1)).unwrap_err();
    assert!(error.contains("Sample manquant") && error.contains("référence conservée"));
    assert_eq!(f.controller.snapshot(), &before);
}
