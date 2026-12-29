//! Exercise the public dispatch path and real insert processors with an
//! in-memory stereo input. No worker, audio device or media file is required.
use super::*;
use serde_json::{Value, json};
use studio_audio_engine::{AudioEngine, RenderPlan, engine_pair};
use studio_project_worker::{JobContext, WorkerServices};
use studio_realtime_contracts::{
    AudioInput, CaptureChannels, EffectProgram, InputMonitorRoute, SourceFrame,
};

const RATE: u32 = 48_000;
const DELAY: EffectProgram = EffectProgram::Delay {
    time_ms: 100.0,
    feedback: 0.0,
    mix: 0.0,
};

fn fixture(
    program: EffectProgram,
    configure: impl FnOnce(&mut ProjectDocument, TrackId, DeviceId),
) -> (Session, Value) {
    let mut doc = ProjectDocument::new("Écoute");
    let track = doc.create_audio_track("Entrée".into()).unwrap();
    let device = doc.add_effect(track, program).unwrap();
    configure(&mut doc, track, device);
    let mut s = Session::new(".".into(), Err("Sans worker".into()));
    s.controller = ProjectController::new(doc).unwrap();
    s.audio_rate = Some(RATE);
    s.audio_ready = true;
    s.playing = true;
    let payload = json!({
        "session": s.generation.to_string(), "revision": s.document_revision().to_string(),
        "track": track.get().to_string(), "device": device.get().to_string(),
        "parameter": program.automation_parameter(), "value": 1.0,
    });
    (s, payload)
}

fn attached_plan(s: &mut Session) -> RenderPlan {
    let mut plan =
        studio_graph_compiler::compile(s.controller.snapshot(), &s.dir, RATE, s.epoch).unwrap();
    s.attach_gestures(&mut plan);
    plan
}

fn monitor(s: &Session, engine: &mut AudioEngine) {
    engine
        .set_input_monitor(Some(InputMonitorRoute {
            track: s.controller.snapshot().document.tracks()[0].id().get(),
            channels: CaptureChannels::Stereo,
        }))
        .unwrap();
    engine.play(true);
}

fn engine(s: &mut Session) -> AudioEngine {
    let mut engine = AudioEngine::new(attached_plan(s));
    monitor(s, &mut engine);
    engine
}

fn render_block(engine: &mut AudioEngine) -> ([f32; 64], [f32; 64]) {
    let (mut left, mut right) = ([0.; 64], [0.; 64]);
    engine.process_input_current(
        &mut left,
        &mut right,
        Some(AudioInput {
            left: &[0.25; 64],
            right: &[-0.5; 64],
        }),
    );
    assert_eq!(engine.metrics().invalid_blocks, 0);
    (left, right)
}

fn check_block(engine: &mut AudioEngine, dry: f32) {
    // Both effects start with a silent wet signal until the first reflection.
    let (left, right) = render_block(engine);
    assert_eq!(left, [0.25 * dry; 64]);
    assert_eq!(right, [-0.5 * dry; 64]);
}

fn preview(s: &mut Session, payload: &Value) -> Result<(), String> {
    s.dispatch("effect.preview", &payload.to_string(), 0.0, 0.0)
}

#[test]
fn mix_without_a_lane_is_audible_coalesced_and_fully_reversible() {
    for program in [
        DELAY,
        EffectProgram::Reverb {
            room_size: 0.5,
            damping: 0.5,
            mix: 0.0,
        },
    ] {
        let (mut s, mut p) = fixture(program, |_, _, _| {});
        let mut audio = engine(&mut s);
        let before = s.controller.snapshot().clone();
        assert!(before.document.automation().is_empty());
        let state = s.gesture_projection();
        check_block(&mut audio, 1.0);
        preview(&mut s, &p).unwrap();
        // More movements than the entire port capacity before one audio block.
        for i in 0..=300 {
            p["value"] = json!(i as f32 / 600.);
            preview(&mut s, &p).unwrap();
        }
        check_block(&mut audio, 0.0);
        s.poll_gestures();
        check_block(&mut audio, 0.5);
        p["value"] = Value::Null;
        preview(&mut s, &p).unwrap();
        check_block(&mut audio, 1.0);

        p["value"] = json!(1.);
        preview(&mut s, &p).unwrap();
        p["value"] = json!(0.75);
        preview(&mut s, &p).unwrap();
        p.as_object_mut().unwrap().remove("value");
        preview(&mut s, &p).unwrap();
        check_block(&mut audio, 1.0);
        s.poll_gestures();
        check_block(&mut audio, 1.0);
        assert_eq!(s.gesture_projection(), state);
        assert_eq!(s.controller.snapshot(), &before);
        assert!(!s.dirty && !s.controller.can_undo() && s.jobs.is_empty());
    }
}

fn mix_lane(doc: &mut ProjectDocument, track: TrackId, device: DeviceId, enabled: bool) {
    doc.set_automation(
        ParameterAddress::EffectControl {
            track,
            device,
            parameter: EffectControlParameter::Mix,
        },
        enabled,
        AutomationInterpolation::Linear,
        vec![AutomationPointInput {
            id: None,
            position: BeatTime::ZERO,
            value: 0.25,
        }],
    )
    .unwrap();
}

#[test]
fn preview_checks_scope_control_limits_and_read_before_sending() {
    let (mut s, p) = fixture(DELAY, |_, _, _| {});
    let mut audio = engine(&mut s);
    for (field, invalid) in [
        ("track", json!("999")),
        ("session", json!("999")),
        ("revision", json!("999")),
        ("device", json!("999")),
        ("parameter", json!("ThresholdDb")),
        ("value", json!(1.1)),
        ("value", json!(-0.1)),
        ("pass", json!("1")),
        ("points", json!([])),
        ("unknown", json!(true)),
    ] {
        let mut request = p.clone();
        request[field] = invalid;
        assert!(preview(&mut s, &request).is_err(), "{request}");
    }
    check_block(&mut audio, 1.);

    for enabled in [true, false] {
        let (mut s, p) = fixture(DELAY, |doc, track, device| {
            mix_lane(doc, track, device, enabled)
        });
        let mut audio = engine(&mut s);
        assert_eq!(preview(&mut s, &p).is_err(), enabled);
        check_block(&mut audio, if enabled { 0.75 } else { 0.0 });
    }
    let (mut s, p) = fixture(DELAY, |doc, _, device| {
        doc.set_effect(device, DELAY, true).unwrap()
    });
    let _audio = engine(&mut s);
    assert!(preview(&mut s, &p).is_err());
}

#[test]
fn read_and_a_late_release_on_another_insert_do_not_block_cutoff_in_hz() {
    let (mut s, mut p) = fixture(
        EffectProgram::LowPass { cutoff_hz: 20_000. },
        |doc, track, _| {
            let other = doc.add_effect(track, DELAY).unwrap();
            mix_lane(doc, track, other, true);
        },
    );
    let mut audio = engine(&mut s);
    assert!(preview(&mut s, &p).is_err()); // 1 Hz is below the filter range.
    p["value"] = json!(20.);
    preview(&mut s, &p).unwrap();
    p["device"] = json!(
        s.controller.snapshot().document.tracks()[0].effects()[1]
            .get()
            .to_string()
    );
    p["parameter"] = json!("Mix");
    p["value"] = Value::Null;
    preview(&mut s, &p).unwrap();
    let (left, _) = render_block(&mut audio);
    // After 64 samples the 20 Hz one-pole is still rising. At 20 kHz the
    // output would already be at the second insert's dry level of 0.1875.
    assert!(left[0] > 0. && left[0] < left[63] && left[63] < 0.1);
}

#[test]
fn frozen_inserts_are_never_sent_to_the_engine() {
    let (mut s, p) = fixture(DELAY, |doc, track, _| {
        let hash = "a".repeat(64);
        let asset = studio_domain::MediaAsset::new(
            studio_domain::AssetId::new(1),
            hash.clone(),
            format!("media/{hash}.wav"),
            RATE,
            2,
            SourceFrame(48_000),
        )
        .unwrap();
        doc.import_audio_to_track(track, asset.clone(), BeatTime::ZERO)
            .unwrap();
        doc.freeze_track(track, asset).unwrap();
    });
    // A frozen plan has no live insert and needs no media for this guard.
    let mut plan =
        RenderPlan::new(s.controller.snapshot().revision, s.epoch, RATE, vec![]).unwrap();
    s.attach_gestures(&mut plan);
    assert!(preview(&mut s, &p).unwrap_err().contains("gelée"));
    let mut p = motion(p, "Mix", 0.75);
    assert!(mix(&mut s, &p).unwrap_err().contains("gelée"));
    p = motion(p, "Gain", 0.75);
    mix(&mut s, &p).unwrap();
    p["phase"] = json!("commit");
    s.worker = Some(ProjectWorker::with_services(NoIo).unwrap());
    mix(&mut s, &p).unwrap();
    let document = &s.controller.snapshot().document;
    let track = &document.tracks()[0];
    assert_eq!(track.gain(), 0.75);
    assert!(document.frozen_track(track.id()).is_some());
}

#[test]
fn a_pass_owns_the_port_and_its_completed_draft_survives_preview() {
    let (mut s, mut p) = fixture(DELAY, |_, _, _| {});
    let mut audio = engine(&mut s);
    preview(&mut s, &p).unwrap();
    let mut pass = p.clone();
    pass["pass"] = json!("17");
    pass["mode"] = json!("Touch");
    pass["value"] = Value::Null;
    s.dispatch("automation.arm", &pass.to_string(), 0., 0.)
        .unwrap();
    assert!(preview(&mut s, &p).is_err());
    assert_eq!(state(&s)["previewReady"], false);
    assert!(mix(&mut s, &motion(p.clone(), "Gain", 0.5)).is_err());
    for command in ["track.gain", "track.pan", "effect.set"] {
        let message = s
            .dispatch(command, p["track"].as_str().unwrap(), 0.5, 0.)
            .unwrap_err();
        assert!(message.contains("passe d’automation"), "{message}");
    }
    pass["mode"] = Value::Null;
    pass["value"] = json!(0.5);
    s.dispatch("automation.gesture", &pass.to_string(), 0., 0.)
        .unwrap();
    p["value"] = Value::Null;
    preview(&mut s, &p).unwrap();
    check_block(&mut audio, 1.0); // Pending preview discarded.
    check_block(&mut audio, 0.5);
    pass["value"] = Value::Null;
    s.dispatch("automation.end", &pass.to_string(), 0., 0.)
        .unwrap();
    check_block(&mut audio, 1.0);
    s.poll_gestures();
    let draft = s.gesture_projection();
    let result: Value = serde_json::from_str(&draft).unwrap();
    assert_eq!(result["phase"], "done");
    assert_eq!(result["samples"][0]["value"], 0.5);
    p["value"] = json!(1.);
    preview(&mut s, &p).unwrap();
    check_block(&mut audio, 0.);
    p["value"] = Value::Null;
    preview(&mut s, &p).unwrap();
    s.poll_gestures();
    assert_eq!(s.gesture_projection(), draft);
}

#[test]
fn transport_stop_and_obsolete_audio_contexts_release_the_override() {
    for change in ["stop", "pause", "session", "revision", "epoch", "offline"] {
        let (mut s, p) = fixture(DELAY, |_, _, _| {});
        let mut audio = engine(&mut s);
        preview(&mut s, &p).unwrap();
        check_block(&mut audio, 0.);
        match change {
            "stop" => s.dispatch("transport.stop", "", 0., 0.).unwrap(),
            "pause" => s.playing = false,
            "session" => s.generation += 1,
            "revision" => {
                s.controller
                    .execute(EditCommand::CreateAudioTrack {
                        name: "Suite".into(),
                    })
                    .unwrap();
            }
            "epoch" => s.epoch.0 += 1,
            "offline" => s.audio_ready = false,
            _ => unreachable!(),
        }
        if change != "stop" {
            s.poll_gestures();
        }
        check_block(&mut audio, 1.);
        assert!(preview(&mut s, &p).is_err());
    }
}

#[test]
fn committing_keeps_the_final_value_on_the_outgoing_plan_only_until_publication() {
    for cancel in [false, true] {
        let (mut s, mut p) = fixture(DELAY, |_, _, _| {});
        let mut audio = engine(&mut s);
        let old = s.tag();
        preview(&mut s, &p).unwrap();
        p["value"] = json!(0.75);
        preview(&mut s, &p).unwrap();
        let device = DeviceId::new(p["device"].as_str().unwrap().parse().unwrap());
        s.controller
            .execute(EditCommand::SetEffect {
                device,
                program: EffectProgram::Delay {
                    time_ms: 100.,
                    feedback: 0.,
                    mix: 0.75,
                },
                bypassed: false,
            })
            .unwrap();
        s.gestures.commit_preview(
            old,
            s.tag(),
            device,
            EffectProgram::Delay {
                time_ms: 100.,
                feedback: 0.,
                mix: 0.75,
            },
        );
        s.gestures.cancel_preview();
        s.audio_ready = false;
        s.poll_gestures();
        check_block(&mut audio, 0.);
        check_block(&mut audio, 0.25);
        if cancel {
            s.epoch.0 += 1;
        } else {
            let mut replacement = engine(&mut s);
            check_block(&mut replacement, 0.25);
            check_block(&mut audio, 0.25);
            s.audio_ready = true;
        }
        s.poll_gestures();
        check_block(&mut audio, 1.);
    }
}

struct NoIo;
impl WorkerServices for NoIo {
    fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
        Err("fixture".into())
    }
}

fn motion(mut p: Value, parameter: &str, value: f32) -> Value {
    if matches!(parameter, "Gain" | "Pan") {
        p.as_object_mut().unwrap().remove("device");
    }
    p["parameter"] = json!(parameter);
    p["token"] = json!("first");
    p["phase"] = json!("begin");
    p["value"] = json!(value);
    p
}
fn mix(s: &mut Session, p: &Value) -> Result<(), String> {
    s.dispatch("mix.gesture", &p.to_string(), 0., 0.)
}
fn cancel(s: &mut Session, p: &Value) {
    let mut release = p.clone();
    release["phase"] = json!("cancel");
    release.as_object_mut().unwrap().remove("value");
    release.as_object_mut().unwrap().remove("eq");
    mix(s, &release).unwrap();
}
fn state(s: &Session) -> Value {
    serde_json::from_str(&s.gesture_projection()).unwrap()
}

#[test]
fn graph_preview_hears_frequency_edits_on_all_slots_without_mutating_the_session() {
    let dry = EffectProgram::ParametricEq {
        frequency_hz: 1000.,
        q: 0.707,
        gain_db: 0.,
    };
    for slot in 0..7 {
        let (mut s, payload) = fixture(dry, |_, _, _| {});
        let before = s.controller.snapshot().clone();
        let mut audio = engine(&mut s);
        let mut p = motion(payload, "EqGainDb", 0.);
        p["eq"] = json!({"slot":slot, "band":{"frequency_hz":1000., "gain_db":0., "q":0.707,
            "shape":"HighPass", "enabled":true}});
        mix(&mut s, &p).unwrap();
        for _ in 0..10 {
            render_block(&mut audio);
        }
        s.poll_gestures();
        assert_eq!(state(&s)["previewToken"], "first");
        assert!(render_block(&mut audio).0.iter().all(|v| v.abs() < 0.0001));

        // The gain is unchanged. The coalescer must still send the new filter.
        p["phase"] = json!("update");
        p["eq"]["band"]["frequency_hz"] = json!(20.);
        mix(&mut s, &p).unwrap();
        let response = (0..5)
            .flat_map(|_| render_block(&mut audio).0)
            .map(f32::abs)
            .fold(0., f32::max);
        assert!(response > 0.02);
        s.poll_gestures();
        cancel(&mut s, &p);
        for _ in 0..8 {
            render_block(&mut audio);
        }
        check_block(&mut audio, 1.);
        assert_eq!(s.controller.snapshot(), &before);
        p["phase"] = json!("begin");
        p["eq"]["slot"] = json!(7);
        assert!(mix(&mut s, &p).is_err());
    }
}

#[test]
fn committing_a_new_point_holds_it_until_publication_and_releases_on_undo() {
    use studio_realtime_contracts::{EQ_BANDS, EqBand, EqShape};
    let (mut s, payload) = fixture(
        EffectProgram::MultiEq {
            bands: [None; EQ_BANDS],
        },
        |_, _, _| {},
    );
    let device = DeviceId::new(payload["device"].as_str().unwrap().parse().unwrap());
    let mut audio = engine(&mut s);
    let old = s.tag();
    let band = EqBand {
        shape: EqShape::HighPass,
        frequency_hz: 1000.,
        q: 0.707,
        gain_db: 0.,
        enabled: true,
    };
    let mut p = motion(payload, "EqGainDb", 0.);
    p["eq"] = json!({"slot":4,"band":band});
    mix(&mut s, &p).unwrap();
    let mut bands = [None; EQ_BANDS];
    bands[4] = Some(band);
    let program = EffectProgram::MultiEq { bands };
    s.controller
        .execute(EditCommand::SetEffect {
            device,
            program,
            bypassed: false,
        })
        .unwrap();
    s.gestures.commit_preview(old, s.tag(), device, program);
    s.gestures.cancel_preview();
    for _ in 0..10 {
        render_block(&mut audio);
    }
    assert!(render_block(&mut audio).0.iter().all(|v| v.abs() < 0.0001));
    assert!(s.controller.undo());
    s.reconcile_mix_commit();
    for _ in 0..8 {
        render_block(&mut audio);
    }
    check_block(&mut audio, 1.);
}

#[test]
fn eq_graph_measures_the_input_of_the_selected_insert_only() {
    let filter = EffectProgram::LowPass { cutoff_hz: 30. };
    let (mut s, payload) = fixture(filter, |_, _, _| {});
    let device = payload["device"].as_str().unwrap().parse().unwrap();
    let mut audio = engine(&mut s);
    assert!(s.eq_spectrum(device).is_none());
    for block in 0..64 {
        let wave: [f32; 64] = std::array::from_fn(|i| {
            (std::f32::consts::TAU * (block * 64 + i) as f32 / 48.).sin() * 0.5
        });
        let other = wave.map(|v| -v);
        let (mut left, mut right) = ([0.; 64], [0.; 64]);
        audio.process_input_current(
            &mut left,
            &mut right,
            Some(AudioInput {
                left: &wave,
                right: &other,
            }),
        );
        if block == 63 {
            assert!(left.iter().all(|v| v.abs() < 0.03));
        }
    }
    let curve: Vec<f32> = serde_json::from_str(&s.eq_spectrum(device).unwrap()).unwrap();
    assert_eq!(curve.len(), 100);
    assert!((curve[56] + 6.).abs() < 0.8);
    assert!(s.eq_spectrum(device + 1).is_none());
    assert!(s.eq_spectrum(0).is_none());
}

#[test]
fn mix_ack_is_scoped_to_the_current_token_and_escape_ramps_back_without_an_edit() {
    for (parameter, target) in [("Gain", 0.), ("Mix", 1.)] {
        let (mut s, p) = fixture(DELAY, |_, _, _| {});
        let before = s.controller.snapshot().clone();
        let mut audio = engine(&mut s);
        assert_eq!(state(&s)["previewReady"], true);
        let first = motion(p, parameter, target);
        mix(&mut s, &first).unwrap();
        let mut second = first.clone();
        second["token"] = json!("second");
        mix(&mut s, &second).unwrap();
        // The rejected motion from the previous generation arrives late.
        check_block(&mut audio, 1.);
        s.poll_gestures();
        assert_eq!(state(&s)["previewToken"], "");
        let (left, _) = render_block(&mut audio);
        assert!((left[0] - 0.25 * 143. / 144.).abs() < 1e-6);
        assert_eq!(state(&s)["previewToken"], "");
        s.poll_gestures();
        assert_eq!(state(&s)["previewToken"], "second");
        assert_eq!(state(&s)["previewReady"], true);
        cancel(&mut s, &first);
        for phase in ["update", "commit"] {
            let mut late = first.clone();
            late["phase"] = json!(phase);
            assert!(mix(&mut s, &late).is_err());
        }
        render_block(&mut audio);
        let (left, right) = render_block(&mut audio);
        assert!(left[14] > 0. && right[14] < 0.);
        assert_eq!(&left[15..], &[0.; 49]);
        assert_eq!(state(&s)["previewToken"], "second");
        cancel(&mut s, &second);
        assert_eq!(state(&s)["previewToken"], "");
        let (left, _) = render_block(&mut audio);
        assert!((left[0] - 0.25 / 144.).abs() < 1e-6);
        render_block(&mut audio);
        let (left, _) = render_block(&mut audio);
        assert!(left[14] < 0.25);
        assert_eq!(&left[15..], &[0.25; 49]);
        assert_eq!(s.controller.snapshot(), &before);
        assert!(!s.dirty && !s.controller.can_undo() && s.jobs.is_empty());
    }
}

#[test]
fn mix_validates_payload_and_scope_and_respects_read_per_address() {
    let (mut s, p) = fixture(DELAY, |doc, track, device| {
        mix_lane(doc, track, device, true);
        doc.set_automation(
            ParameterAddress::TrackControl {
                track,
                parameter: TrackControlParameter::Gain,
            },
            true,
            AutomationInterpolation::Step,
            vec![AutomationPointInput {
                id: None,
                position: BeatTime::ZERO,
                value: 0.5,
            }],
        )
        .unwrap();
    });
    let mut audio = engine(&mut s);
    assert!(mix(&mut s, &motion(p.clone(), "Mix", 0.75)).is_err());
    assert!(mix(&mut s, &motion(p.clone(), "Gain", 0.25)).is_err());
    let p = motion(p, "Pan", -1.);
    s.playing = false;
    assert_eq!(state(&s)["previewReady"], false);
    assert!(mix(&mut s, &p).is_err());
    s.playing = true;
    for (field, invalid) in [
        ("track", json!("999")),
        ("session", json!("999")),
        ("revision", json!("999")),
        ("device", json!("1")),
        ("parameter", json!("Mix")),
        ("value", json!(1.000000001_f64)),
        ("value", json!(-1.1)),
        ("token", json!("")),
        ("token", json!(1)),
        ("phase", json!("commit")),
        ("phase", json!("update")),
        ("phase", json!("cancel")),
        ("phase", json!("other")),
        ("clip", json!(null)),
        ("points", json!([])),
    ] {
        let mut request = p.clone();
        request[field] = invalid;
        assert!(mix(&mut s, &request).is_err(), "{request}");
    }
    assert!(s.dispatch("mix.gesture", &p.to_string(), 1., 0.).is_err());
    check_block(&mut audio, 0.375);
    mix(&mut s, &p).unwrap();
    assert!(mix(&mut s, &p).is_err());
    for _ in 0..3 {
        render_block(&mut audio);
    }
    let (left, right) = render_block(&mut audio);
    assert_eq!(left, [0.25 * 0.375 * std::f32::consts::SQRT_2; 64]);
    assert_eq!(right, [0.; 64]);
    cancel(&mut s, &p);
    assert!(s.jobs.is_empty());

    let (mut s, p) = fixture(DELAY, |doc, _, device| {
        doc.set_effect(device, DELAY, true).unwrap()
    });
    let _audio = engine(&mut s);
    assert!(mix(&mut s, &motion(p, "Mix", 0.75)).is_err());
}

#[test]
fn coalesced_commit_is_one_undo_and_stays_audible_through_the_same_engine_pair() {
    for (parameter, target) in [("Gain", 0.25), ("Mix", 0.75)] {
        let (mut s, p) = fixture(DELAY, |_, _, _| {});
        s.worker = Some(ProjectWorker::with_services(NoIo).unwrap());
        let before = s.controller.snapshot().clone();
        let (mut publisher, mut audio) = engine_pair(attached_plan(&mut s));
        monitor(&s, &mut audio);
        let mut p = motion(p, parameter, 0.5);
        mix(&mut s, &p).unwrap();
        p["phase"] = json!("update");
        for i in 0..=512 {
            p["value"] = json!(i as f32 / 512.);
            mix(&mut s, &p).unwrap();
        }
        assert_eq!(s.controller.snapshot(), &before);
        assert!(s.jobs.is_empty());
        p["phase"] = json!("commit");
        p["value"] = json!(target);
        mix(&mut s, &p).unwrap();
        assert!(mix(&mut s, &p).is_err());
        assert_eq!(s.jobs.len(), 1);
        assert_eq!(s.document_revision(), before.revision.0 + 1);
        assert!(s.controller.snapshot().document.automation().is_empty());
        assert_eq!(state(&s)["previewReady"], false);
        for _ in 0..4 {
            render_block(&mut audio);
            s.poll_gestures();
        }
        assert_eq!(audio.revision(), before.revision);
        check_block(&mut audio, 0.25);
        publisher.publish(attached_plan(&mut s)).unwrap();
        s.poll_gestures();
        check_block(&mut audio, 0.25);
        audio.process(&mut [], &mut []);
        s.audio_ready = true;
        s.poll_gestures();
        assert_eq!(state(&s)["previewReady"], true);
        assert_eq!(audio.revision(), s.controller.snapshot().revision);
        check_block(&mut audio, 0.25);
        assert_eq!(publisher.collect_retired(), 1);
        assert!(s.controller.undo());
        assert_eq!(s.controller.snapshot().document, before.document);
        assert!(!s.controller.can_undo());
    }
}

#[test]
fn unrelated_edits_keep_outgoing_preview_until_an_undo_changes_the_target() {
    for (field, value) in [("Gain", 0.25), ("Mix", 0.75)] {
        let (mut s, p) = fixture(DELAY, |_, _, _| {});
        s.worker = Some(ProjectWorker::with_services(NoIo).unwrap());
        let mut audio = engine(&mut s);
        let mut p = motion(p, field, value);
        mix(&mut s, &p).unwrap();
        p["phase"] = json!("commit");
        mix(&mut s, &p).unwrap();
        for _ in 0..4 {
            render_block(&mut audio);
            s.poll_gestures();
        }
        let track = p["track"].as_str().unwrap();
        s.dispatch("track.pan", track, 0.5, 0.).unwrap();
        s.poll_gestures();
        check_block(&mut audio, 0.25);
        s.dispatch("edit.undo", "", 0., 0.).unwrap();
        s.poll_gestures();
        check_block(&mut audio, 0.25);
        s.dispatch("edit.undo", "", 0., 0.).unwrap();
        s.poll_gestures();
        for _ in 0..4 {
            render_block(&mut audio);
        }
        check_block(&mut audio, 1.);
    }
}

#[test]
fn a_rejected_preview_reports_the_exact_owner() {
    let (mut s, p) = fixture(DELAY, |_, _, _| {});
    let mut audio = engine(&mut s);
    let mut p = motion(p, "Gain", 0.2);
    mix(&mut s, &p).unwrap();
    audio.play(false);
    render_block(&mut audio);
    s.poll_gestures();
    assert_eq!(state(&s)["previewRejected"], "first");
    assert_eq!(state(&s)["previewToken"], "");
    p["token"] = json!("replacement");
    mix(&mut s, &p).unwrap();
    assert_eq!(state(&s)["previewRejected"], "");
    assert!(!s.dirty);
}

#[test]
fn immediate_pan_commit_still_ramps_even_when_publication_beats_the_first_ack() {
    let (mut s, p) = fixture(DELAY, |_, _, _| {});
    s.worker = Some(ProjectWorker::with_services(NoIo).unwrap());
    let (mut publisher, mut audio) = engine_pair(attached_plan(&mut s));
    monitor(&s, &mut audio);
    let mut p = motion(p, "Pan", -1.);
    mix(&mut s, &p).unwrap();
    p["phase"] = json!("commit");
    mix(&mut s, &p).unwrap();
    publisher.publish(attached_plan(&mut s)).unwrap();
    audio.process(&mut [], &mut []);
    let (left, right) = render_block(&mut audio);
    assert!(left[0] > 0.25 && left[0] < left[63]);
    assert!(right[0] < right[63] && right[63] < 0.);
    render_block(&mut audio);
    let (_, right) = render_block(&mut audio);
    assert!(right[14] < 0.);
    assert_eq!(&right[15..], &[0.; 49]);
    assert_eq!(publisher.collect_retired(), 1);
}

#[test]
fn rejected_or_unchanged_commit_releases_without_persisting() {
    for value in [0.5, 1., 5.] {
        let (mut s, p) = fixture(DELAY, |_, _, _| {});
        let mut audio = engine(&mut s);
        let mut p = motion(p, "Gain", 0.);
        mix(&mut s, &p).unwrap();
        render_block(&mut audio);
        p["phase"] = json!("commit");
        p["value"] = json!(value);
        // No worker: the base value needs neither admission nor a revision.
        assert_eq!(mix(&mut s, &p).is_ok(), value == 1.);
        for _ in 0..3 {
            render_block(&mut audio);
        }
        check_block(&mut audio, 1.);
        assert_eq!(state(&s)["previewToken"], "");
        assert!(!s.dirty && !s.controller.can_undo() && s.jobs.is_empty());
    }
}

#[test]
fn master_monitor_reads_stereo_before_mono_and_never_commits() {
    let (mut s, _) = fixture(DELAY, |_, _, _| {});
    let old = s.document_revision();
    let mut audio = engine(&mut s);
    check_block(&mut audio, 1.);
    assert_eq!(s.monitor_master(true, false, true), "start");
    let (left, right) = render_block(&mut audio);
    assert!(left[0] > left[63] && right[0] < right[63]);
    let mut last = String::new();
    for _ in 0..10 {
        for _ in 0..32 {
            render_block(&mut audio);
        }
        last = s.monitor_master(true, false, true);
    }
    assert_eq!(render_block(&mut audio), ([-0.125; 64], [-0.125; 64]));
    let values: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(values["correlation"], -1.);
    assert!((values["peak"].as_f64().unwrap() + 6.0206).abs() < 0.001);
    assert_eq!(s.monitor_master(true, true, true), "start");
    assert_eq!(s.monitor_master(true, false, true), "");
    for _ in 0..4 {
        render_block(&mut audio);
    }
    let fresh: Value = serde_json::from_str(&s.monitor_master(true, false, true)).unwrap();
    assert!(fresh["momentary"].is_null() && fresh["correlation"].is_null());
    assert_eq!(s.monitor_master(false, false, true), "idle");
    for _ in 0..4 {
        render_block(&mut audio);
    }
    check_block(&mut audio, 1.);
    assert_eq!(s.document_revision(), old);
}

#[test]
fn master_stop_includes_last_short_block_and_keeps_stereo_after_reader_drop() {
    let (mut s, _) = fixture(DELAY, |_, _, _| {});
    let mut audio = engine(&mut s);
    assert_eq!(s.monitor_master(true, false, true), "start");
    for _ in 0..8 {
        render_block(&mut audio);
    }
    assert!(!s.monitor_master(true, false, true).is_empty());
    let mut left = [0.; 37];
    let mut right = [0.; 37];
    let mut pulse = [0.; 37];
    pulse[36] = 1.25;
    audio.process_input_current(
        &mut left,
        &mut right,
        Some(AudioInput {
            left: &pulse,
            right: &[0.; 37],
        }),
    );
    audio.play(false);
    s.playing = false;
    let last: Value = serde_json::from_str(&s.monitor_master(true, false, false)).unwrap();
    assert_eq!(last["frames"], 8 * 64 + 37);
    assert!(last["peak"].as_f64().unwrap() > 1.9);
    assert_eq!(s.monitor_master(true, false, false), "idle");
    audio.play(true);
    check_block(&mut audio, 1.);
    s.playing = true;
    s.monitor_master(true, false, true);
    for _ in 0..8 {
        render_block(&mut audio);
    }
    drop(s);
    for _ in 0..4 {
        render_block(&mut audio);
    }
    check_block(&mut audio, 1.);
}
