use serde_json::{Value, json};
use studio_domain::{
    ClipId, DeviceKind, DrumPadImport, MediaAsset, ProjectDocument, ProjectId, ProjectSnapshot,
    SampleParameters, SynthParameters,
};
use studio_realtime_contracts::{BeatTime, ProjectRevision, SourceFrame, TICKS_PER_BEAT};
use studio_ui_model::{
    PresentationContext, Presenter, SourcePeaks, projection::CanonicalPresenter,
};

fn context(commands: &Value) -> PresentationContext<'_> {
    PresentationContext {
        generation: u64::MAX,
        project_dir: "/projets/<Boucle>&",
        can_undo: false,
        can_redo: false,
        commands,
        media_generation: 0,
    }
}
fn snapshot(document: ProjectDocument) -> ProjectSnapshot {
    ProjectSnapshot {
        revision: ProjectRevision(u64::MAX - 1),
        document,
    }
}
fn beat(n: i64) -> BeatTime {
    BeatTime::from_ticks(n * TICKS_PER_BEAT)
}
fn instrument(document: &mut ProjectDocument) -> ClipId {
    let id = document
        .create_instrument_clip(
            "Mélodie <&>".into(),
            beat(2),
            beat(4),
            SynthParameters::default(),
        )
        .unwrap();
    document
        .add_note(
            id,
            60,
            91,
            BeatTime::from_ticks(123),
            BeatTime::from_ticks(7_919),
        )
        .unwrap();
    document.add_note(id, 60, 127, beat(1), beat(2)).unwrap();
    id
}
fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}
fn asset(hash: char, frames: u64) -> MediaAsset {
    let hash = hash.to_string().repeat(64);
    MediaAsset::new(
        studio_domain::AssetId::new(99),
        hash.clone(),
        format!("media/{hash}.wav"),
        8000,
        2,
        SourceFrame(frames),
    )
    .unwrap()
}

#[test]
fn cropped_phase_preserves_signed_grid_and_relocates_by_source_measures() {
    let mut document = ProjectDocument::new("Phase");
    document.set_time_signature(3, 8).unwrap();
    let left = document
        .import_audio(asset('a', 64_000), "A".into(), beat(0))
        .unwrap();
    document
        .set_audio_timing(left, 1_250_000, Some(90_000), Some(SourceFrame(800)))
        .unwrap();
    // At 125% stretch one project beat spans 3200 source frames.
    // Each 3/8 measure at 90 BPM spans 8000 source frames.
    let right = document.split_clip(left, beat(1)).unwrap();
    let mut state = snapshot(document);
    let commands = json!([]);
    let ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let project = parse(presenter.project(&state, &peaks, &ctx));
    let clips = &project["tracks"][0]["clips"];
    assert_eq!(clips[0]["cueBeat"], 0.25);
    assert_eq!(clips[0]["cueSeconds"], 0.1);
    assert_eq!(clips[1]["cueBeat"], -0.75);
    assert_eq!(clips[1]["cueSeconds"], 0.7);
    let detail = parse(presenter.selected(&state, Some(right), &peaks, &ctx));
    assert_eq!(detail["cueBeat"], clips[1]["cueBeat"]);
    assert_eq!(detail["cueSeconds"], clips[1]["cueSeconds"]);
    assert_eq!(
        state.document.clip(right).unwrap().cue(),
        Some(SourceFrame(800))
    );

    // The short fragment contains no equivalent downbeat.
    state.document.split_clip(right, beat(1)).unwrap();
    state.revision.0 += 1;
    let detail = parse(presenter.selected(&state, Some(right), &peaks, &ctx));
    assert_eq!(detail["cueBeat"], -0.75);
    assert!(detail["cueSeconds"].is_null());
}

#[test]
fn cropped_phase_checks_the_exclusive_end_and_missing_tempo() {
    for (cue, bpm, expected) in [
        (23_999, Some(120_000), Some(7999)),
        (24_000, Some(120_000), None),
        (23_999, None, None),
    ] {
        let mut document = ProjectDocument::new("Fin");
        let id = document
            .import_audio(asset('a', 32_000), "A".into(), beat(0))
            .unwrap();
        document
            .set_audio_timing(id, 1_000_000, bpm, Some(SourceFrame(cue)))
            .unwrap();
        document.trim_clip(id, beat(0), beat(6)).unwrap();
        let detail = parse(CanonicalPresenter::default().selected(
            &snapshot(document),
            Some(id),
            &SourcePeaks::new(),
            &context(&json!([])),
        ));
        assert_eq!(
            (detail["cueBeat"].as_f64().unwrap() * 4000.0).round() as u64,
            cue
        );
        assert_eq!(
            detail["cueSeconds"]
                .as_f64()
                .map(|s| (s * 8000.0).round() as u64),
            expected
        );
    }
}

#[test]
fn cropped_phase_rounds_fractional_bar_length_once() {
    let mut document = ProjectDocument::new("Montage long");
    let id = document
        .import_audio(asset('b', 8_000 * 240), "B".into(), beat(0))
        .unwrap();
    document
        .set_audio_timing(id, 1_000_000, Some(123_456), Some(SourceFrame(0)))
        .unwrap();
    document.trim_clip(id, beat(360), beat(0)).unwrap();
    let detail = parse(CanonicalPresenter::default().selected(
        &snapshot(document),
        Some(id),
        &SourcePeaks::new(),
        &context(&json!([])),
    ));
    let frame = (93_f64 * 8_000.0 * 240_000.0 / 123_456.0).round() - 1_440_000.0;
    assert_eq!(detail["cueBeat"], -360.0);
    assert_eq!(
        (detail["cueSeconds"].as_f64().unwrap() * 8000.0).round(),
        frame
    );
}

#[test]
fn musical_link_scope_is_canonical_and_ids_are_expanded_only_for_the_selected_clip() {
    let mut document = ProjectDocument::new("Liens");
    let original = instrument(&mut document);
    let linked = document.duplicate_clip_linked(original, beat(6)).unwrap();
    let ordinary = document.duplicate_clip(original, beat(10)).unwrap();
    let commands = json!([]);
    let context = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let mut state = snapshot(document);
    let project = parse(presenter.project(&state, &peaks, &context));
    for track in project["tracks"].as_array().unwrap() {
        for clip in track["clips"].as_array().unwrap() {
            assert!(
                clip.get("linkedClips").is_none(),
                "Avoid quadratic link ID lists"
            );
        }
    }
    for id in [original, linked] {
        let detail = parse(presenter.selected(&state, Some(id), &peaks, &context));
        assert_eq!(detail["linkedCount"], 2);
        assert_eq!(
            detail["linkedClips"],
            json!([original.get().to_string(), linked.get().to_string()])
        );
    }
    let detail = parse(presenter.selected(&state, Some(ordinary), &peaks, &context));
    assert_eq!(detail["linkedCount"], 1);
    state.document.make_clip_independent(linked).unwrap();
    state.revision.0 += 1;
    let detail = parse(presenter.selected(&state, Some(original), &peaks, &context));
    assert_eq!(detail["linkedCount"], 1);
    assert_eq!(detail["linkedClips"], json!([original.get().to_string()]));
}

#[test]
fn summaries_and_selected_detail_preserve_the_canonical_content() {
    let mut document = ProjectDocument::with_id("Projet<&>", ProjectId::new(u64::MAX)).unwrap();
    let id = instrument(&mut document);
    let expected = document.pattern_for_clip(id).unwrap().clone();
    document.set_clip_properties(id, 1.2345, false).unwrap();
    let snapshot = snapshot(document);
    let commands = json!([{"id":"clip.move","label":"Déplacer"}]);
    let context = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let project = parse(presenter.project(&snapshot, &peaks, &context));
    let summary = &project["tracks"][0]["clips"][0];
    assert_eq!(project["session"], u64::MAX.to_string());
    assert_eq!(project["revision"], (u64::MAX - 1).to_string());
    assert_eq!(project["name"], "Projet<&>");
    assert_eq!(project["dir"], "/projets/<Boucle>&");
    assert_eq!(project["commands"], commands);
    assert_eq!(project["end"], 6.0);
    assert_eq!(summary["id"], id.get().to_string());
    assert_eq!(
        summary["trackId"],
        snapshot.document.tracks()[0].id().get().to_string()
    );
    assert_eq!(summary["trackIndex"], 0);
    assert_eq!(summary["pattern"], expected.id().get().to_string());
    assert_eq!(summary["noteCount"], 2);
    assert_eq!(summary["start"], 2.0);
    assert_eq!(summary["length"], 4.0);
    for forbidden in ["notes", "synth", "synthText", "sample", "pads", "state"] {
        assert!(summary.get(forbidden).is_none(), "{forbidden}");
    }
    assert!(summary["notePreview"].as_array().unwrap().len() <= 64);
    let detail = parse(presenter.selected(&snapshot, Some(id), &peaks, &context));
    assert!(detail.get("detailWaveform").is_none());
    for (field, value) in summary.as_object().unwrap() {
        assert_eq!(&detail[field], value, "{field}");
    }
    assert_eq!(
        detail["notes"].as_array().unwrap().len(),
        expected.notes().len()
    );
    for (actual, note) in detail["notes"]
        .as_array()
        .unwrap()
        .iter()
        .zip(expected.notes())
    {
        assert_eq!(
            actual,
            &json!({"id":note.id().get().to_string(),"key":note.key(),"velocity":note.velocity(),"start":note.start().ticks() as f64/TICKS_PER_BEAT as f64,"length":note.length().ticks() as f64/TICKS_PER_BEAT as f64})
        );
    }
    assert_eq!(
        detail["synth"],
        serde_json::to_value(SynthParameters::default()).unwrap()
    );
    assert_eq!(detail["synthText"]["sustain"], "0.65");
    assert_eq!(detail["synthText"]["gain"], "0.2");
    assert_eq!(detail["deviceKind"], "SubtractiveSynth");
    assert!(detail["sample"].is_null());
    assert!(detail["pads"].as_array().unwrap().is_empty());
}

#[test]
fn cache_tracks_document_media_and_only_relevant_context() {
    let mut document = ProjectDocument::new("Cache");
    let first = instrument(&mut document);
    let second = document.duplicate_clip(first, beat(8)).unwrap();
    let mut snapshot = snapshot(document);
    let commands = json!([]);
    let updated_commands = json!([{"id":"new.command"}]);
    let mut ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    presenter.project(&snapshot, &peaks, &ctx);
    presenter.selected(&snapshot, Some(first), &peaks, &ctx);
    let initial = presenter.stats();
    for _ in 0..100 {
        presenter.project(&snapshot, &peaks, &ctx);
        presenter.selected(&snapshot, Some(first), &peaks, &ctx);
    }
    assert_eq!(presenter.stats(), initial);
    presenter.selected(&snapshot, Some(second), &peaks, &ctx);
    assert_eq!(presenter.stats().project_builds, 1);
    assert_eq!(presenter.stats().selected_builds, 2);
    for step in 0..4 {
        match step {
            0 => ctx.can_undo = true,
            1 => ctx.can_redo = true,
            2 => ctx.project_dir = "/ailleurs",
            _ => {
                ctx.commands = &updated_commands;
            }
        }
        presenter.project(&snapshot, &peaks, &ctx);
        presenter.selected(&snapshot, Some(second), &peaks, &ctx);
        assert_eq!(presenter.stats().project_builds, 2 + step);
        assert_eq!(presenter.stats().selected_builds, 2);
    }
    ctx.media_generation += 1;
    presenter.project(&snapshot, &peaks, &ctx);
    presenter.selected(&snapshot, Some(second), &peaks, &ctx);
    assert_eq!(presenter.stats().selected_builds, 3);
    ctx.generation = 123;
    presenter.project(&snapshot, &peaks, &ctx);
    let detail = parse(presenter.selected(&snapshot, Some(second), &peaks, &ctx));
    assert_eq!(detail["session"], "123");
    assert_eq!(presenter.stats().selected_builds, 4);
    snapshot.document.move_clip(second, beat(12)).unwrap();
    snapshot.revision = ProjectRevision(17);
    presenter.project(&snapshot, &peaks, &ctx);
    let detail = parse(presenter.selected(&snapshot, Some(second), &peaks, &ctx));
    assert_eq!(detail["start"], 12.0);
    assert_eq!(detail["revision"], "17");
    assert_eq!(presenter.stats().selected_builds, 5);
    let other = snapshot.document.clone();
    let value = serde_json::to_value(other).unwrap();
    let mut other = value;
    other["id"] = json!(45);
    snapshot.document = serde_json::from_value(other).unwrap();
    snapshot.document.validate().unwrap();
    presenter.project(&snapshot, &peaks, &ctx);
    presenter.selected(&snapshot, Some(second), &peaks, &ctx);
    assert_eq!(presenter.stats().selected_builds, 6);
}

#[test]
fn selection_can_build_first_without_building_the_general_project() {
    let mut document = ProjectDocument::new("Selected first");
    let id = instrument(&mut document);
    let snapshot = snapshot(document);
    let commands = json!([]);
    let ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    assert_eq!(
        parse(presenter.selected(&snapshot, Some(id), &peaks, &ctx))["id"],
        id.get().to_string()
    );
    assert_eq!(presenter.stats().project_builds, 0);
    assert_eq!(presenter.selected(&snapshot, None, &peaks, &ctx), "null");
    assert_eq!(
        presenter.selected(&snapshot, Some(ClipId::new(0)), &peaks, &ctx),
        "null"
    );
    assert_eq!(
        presenter.selected(&snapshot, Some(ClipId::new(u64::MAX)), &peaks, &ctx),
        "null"
    );
    presenter.project(&snapshot, &peaks, &ctx);
    assert_eq!(presenter.stats().project_builds, 1);
}

#[test]
fn clip_list_uses_track_order_position_and_numeric_identity() {
    let mut document = ProjectDocument::new("Sort");
    let original = instrument(&mut document);
    let ten = document.duplicate_clip(original, beat(0)).unwrap();
    let later = document.duplicate_clip(original, beat(0)).unwrap();
    let other = instrument(&mut document);
    // Domain-created IDs are stable: assign two fixture IDs 2/10 above 2^53,
    // preserving every reference and validating the actual canonical document.
    let mut value = serde_json::to_value(&document).unwrap();
    let a = 9_007_199_254_741_002_u64;
    let b = 9_007_199_254_741_010_u64;
    for (old, new) in [(ten.get(), b), (later.get(), a)] {
        for clip in value["clips"].as_array_mut().unwrap() {
            if clip["id"] == old {
                clip["id"] = json!(new);
            }
        }
        for place in value["placements"].as_array_mut().unwrap() {
            if place["clip"] == old {
                place["clip"] = json!(new);
            }
        }
    }
    value["next_id"] = json!(b + 1);
    let document: ProjectDocument = serde_json::from_value(value).unwrap();
    document.validate().unwrap();
    let snapshot = snapshot(document);
    let commands = json!([]);
    let ctx = context(&commands);
    let mut presenter = CanonicalPresenter::default();
    let project = parse(presenter.project(&snapshot, &SourcePeaks::new(), &ctx));
    let list = project["clipList"].as_array().unwrap();
    assert_eq!(
        list.iter()
            .map(|x| x["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            a.to_string(),
            b.to_string(),
            original.get().to_string(),
            other.get().to_string()
        ]
    );
    for item in list {
        assert_eq!(
            item["trackName"],
            project["tracks"][item["trackIndex"].as_u64().unwrap() as usize]["name"]
        );
    }
}

#[test]
fn waveform_respects_actual_source_bin_boundaries_trim_and_reverse() {
    let mut document = ProjectDocument::new("Trim");
    let id = document
        .import_audio(asset('a', 5), "WAV".into(), BeatTime::ZERO)
        .unwrap();
    // At 8kHz/120BPM each source frame is exactly240 Studio ticks.
    document
        .trim_clip(id, BeatTime::from_ticks(480), BeatTime::from_ticks(480))
        .unwrap();
    document.validate().unwrap();
    let mut snapshot = snapshot(document);
    let commands = json!([]);
    let ctx = context(&commands);
    let mut peaks = SourcePeaks::new();
    peaks.insert("a".repeat(64), vec![(-1.0, 1.0), (-2.0, 2.0)]);
    let mut presenter = CanonicalPresenter::default();
    let detail = parse(presenter.selected(&snapshot, Some(id), &peaks, &ctx));
    assert_eq!(detail["clipFrames"], 1);
    assert_eq!(detail["canCut"], true);
    assert_eq!(detail["waveform"], json!([[-2.0, 2.0]]));
    assert_eq!(detail["extendLeft"], 480. / TICKS_PER_BEAT as f64);
    assert_eq!(detail["extendRight"], 480. / TICKS_PER_BEAT as f64);
    assert_eq!(detail["detailWaveform"], detail["waveform"]);
    assert_eq!(detail["asset"], format!("media/{}.wav", "a".repeat(64)));
    assert!(detail["pattern"].is_null());
    assert_eq!(detail["displayName"], "WAV");
    assert_eq!(
        detail["sourceMetadata"],
        json!({"sampleRate":8000,"channels":2,"frames":"5","durationSeconds":5.0/8000.0})
    );
    assert_eq!(detail["noteCount"], 0);
    assert_eq!(detail["notes"], json!([]));
    let full = snapshot
        .document
        .import_audio(asset('b', 512), "Full".into(), beat(4))
        .unwrap();
    snapshot.revision = ProjectRevision(22);
    peaks.insert(
        "b".repeat(64),
        (0..512).map(|i| (-(i as f32), i as f32 + 0.25)).collect(),
    );
    let mut ctx = ctx;
    ctx.media_generation = 1;
    let detail = parse(presenter.selected(&snapshot, Some(full), &peaks, &ctx));
    let normal = detail["waveform"].as_array().unwrap();
    let fine = detail["detailWaveform"].as_array().unwrap();
    assert_eq!(fine.len(), 512);
    assert_eq!(fine[1], json!([-1.0, 1.25]));
    assert_eq!(normal.len(), 128);
    assert_eq!(normal[0], json!([-3.0, 3.25]));
    assert_eq!(normal[127], json!([-511.0, 511.25]));
    snapshot
        .document
        .set_clip_properties(full, 1.0, true)
        .unwrap();
    snapshot.revision = ProjectRevision(23);
    let detail = parse(presenter.selected(&snapshot, Some(full), &peaks, &ctx));
    let reversed = detail["waveform"].as_array().unwrap();
    assert_eq!(reversed, &normal.iter().cloned().rev().collect::<Vec<_>>());
    assert_eq!(
        detail["detailWaveform"].as_array().unwrap(),
        &fine.iter().cloned().rev().collect::<Vec<_>>()
    );
    ctx.media_generation = 2;
    peaks.clear();
    let missing = parse(presenter.selected(&snapshot, Some(full), &peaks, &ctx));
    assert_eq!(missing["waveform"], json!([]));
    assert_eq!(missing["detailWaveform"], json!([]));
    // A missing cache entry may become available later without changing the
    // canonical document. The media receipt invalidates both representations.
    peaks.insert("b".repeat(64), vec![(-0.5, 0.75); 512]);
    ctx.media_generation = 3;
    let restored = parse(presenter.selected(&snapshot, Some(full), &peaks, &ctx));
    assert_eq!(restored["waveform"].as_array().unwrap().len(), 128);
    assert_eq!(restored["waveform"][0], json!([-0.5, 0.75]));
    assert_eq!(restored["detailWaveform"][0], json!([-0.5, 0.75]));
    let project = parse(presenter.project(&snapshot, &peaks, &ctx));
    assert_eq!(
        project["tracks"][1]["clips"][0]["waveform"],
        restored["waveform"]
    );
}

#[test]
fn selected_waveform_preserves_transients_with_bounded_resolution_and_no_summary_growth() {
    let mut document = ProjectDocument::new("Montage");
    let id = document
        .import_audio(asset('a', 8192), "Audio".into(), beat(0))
        .unwrap();
    let copy = document.duplicate_clip(id, beat(4)).unwrap();
    document.trim_clip(copy, beat(1), beat(1)).unwrap();
    let state = snapshot(document);
    let mut source = vec![(0.0, 0.0); 8192];
    source[4000] = (-0.75, 0.0);
    source[4001] = (0.0, 0.5);
    let mut peaks = SourcePeaks::new();
    peaks.insert("a".repeat(64), source);
    let commands = json!([]);
    let ctx = context(&commands);
    let mut presenter = CanonicalPresenter::default();
    let project = presenter.project(&state, &peaks, &ctx).to_owned();
    assert!(!project.contains("detailWaveform"));
    let full = parse(presenter.selected(&state, Some(id), &peaks, &ctx));
    assert_eq!(full["waveform"].as_array().unwrap().len(), 128);
    assert_eq!(full["detailWaveform"].as_array().unwrap().len(), 4096);
    assert_eq!(full["detailWaveform"][2000], json!([-0.75, 0.5]));
    let mut windows = CanonicalPresenter::with_wave_windows();
    assert_eq!(windows.project(&state, &peaks, &ctx), project);
    let compact = parse(windows.selected(&state, Some(id), &peaks, &ctx));
    assert!(compact.get("detailWaveform").is_none());
    assert_eq!(compact["waveform"], full["waveform"]);
    assert_eq!(compact["clipFrames"], 8192);
    assert_eq!(compact["waveChannels"], 2);
    assert_eq!(compact["waveRate"], 8000);
    assert_eq!(compact["waveOffset"], 0);
    assert!(compact.to_string().len() * 5 < full.to_string().len());
    let trimmed = parse(presenter.selected(&state, Some(copy), &peaks, &ctx));
    assert_eq!(trimmed["detailWaveform"].as_array().unwrap().len(), 192);
    assert_eq!(trimmed["detailWaveform"][0], json!([-0.75, 0.0]));
    assert_eq!(trimmed["detailWaveform"][1], json!([0.0, 0.5]));
    let stats = presenter.stats();
    assert_eq!(
        parse(presenter.selected(&state, Some(copy), &peaks, &ctx)),
        trimmed
    );
    assert_eq!(presenter.project(&state, &peaks, &ctx), project);
    assert_eq!(presenter.stats(), stats);
}

#[test]
fn sampler_and_rack_details_are_exact_without_programs_in_summaries() {
    let mut document = ProjectDocument::new("Programs");
    let params = SampleParameters {
        attack_ms: 1.2345,
        release_ms: 22.5,
        gain: 0.65,
        pan: -0.2,
        ..SampleParameters::default()
    };
    let sampler = document
        .create_sampler_clip(asset('c', 64), "Sample".into(), beat(0), beat(4), params)
        .unwrap();
    let rack = document
        .create_drum_rack_clip(
            vec![
                DrumPadImport {
                    note: 36,
                    name: "Kick<&>".into(),
                    asset: asset('d', 64),
                    params,
                },
                DrumPadImport {
                    note: 40,
                    name: "Snare".into(),
                    asset: asset('c', 64),
                    params: SampleParameters::default(),
                },
            ],
            "Rack".into(),
            beat(4),
            beat(4),
        )
        .unwrap();
    let mut snapshot = snapshot(document);
    let commands = json!([]);
    let ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let detail = parse(presenter.selected(&snapshot, Some(sampler), &peaks, &ctx));
    assert_eq!(detail["deviceKind"], "Sampler");
    assert_eq!(
        detail["sample"]["params"],
        serde_json::to_value(params).unwrap()
    );
    assert_eq!(detail["sample"]["text"]["gain"], "0.65");
    assert_eq!(detail["sample"]["text"]["pan"], "-0.2");
    assert!(detail["synth"].is_null());
    assert!(detail["pads"].as_array().unwrap().is_empty());
    let detail = parse(presenter.selected(&snapshot, Some(rack), &peaks, &ctx));
    assert_eq!(detail["deviceKind"], "DrumRack");
    let track = snapshot.document.placement(rack).unwrap().track();
    let device = snapshot.document.track(track).unwrap().device().unwrap();
    let DeviceKind::DrumRack(pads) = snapshot.document.device(device).unwrap().kind() else {
        panic!("rack");
    };
    assert_eq!(detail["pads"].as_array().unwrap().len(), pads.len());
    for (i, pad) in pads.iter().enumerate() {
        assert_eq!(detail["pads"][i]["id"], pad.id().get().to_string());
        assert_eq!(detail["pads"][i]["note"], pad.note());
        assert_eq!(detail["pads"][i]["name"], pad.name());
        assert_eq!(
            detail["pads"][i]["sample"]["asset"],
            pad.program().asset().get().to_string()
        );
    }
    let pad = pads[0].id();
    let old = snapshot.clone();
    let changed = SampleParameters {
        gain: 0.31,
        ..params
    };
    snapshot
        .document
        .set_drum_pad_parameters(device, pad, changed)
        .unwrap();
    snapshot.revision = ProjectRevision(5);
    assert_eq!(
        parse(presenter.selected(&snapshot, Some(rack), &peaks, &ctx))["pads"][0]["sample"]["params"]
            ["gain"],
        json!(changed.gain)
    );
    snapshot.document = old.document;
    snapshot.revision = ProjectRevision(6);
    assert_eq!(
        parse(presenter.selected(&snapshot, Some(rack), &peaks, &ctx))["pads"][0]["sample"]["params"]
            ["gain"],
        json!(params.gain)
    );
    let project = parse(presenter.project(&snapshot, &peaks, &ctx));
    for track in project["tracks"].as_array().unwrap() {
        for clip in track["clips"].as_array().unwrap() {
            for key in ["sample", "pads", "synth", "synthText", "notes"] {
                assert!(clip.get(key).is_none());
            }
        }
    }
}

#[test]
fn selected_maximum_pattern_keeps_every_note_and_high_identity() {
    use studio_domain::{NoteInput, NotePatternInput};
    let mut value = serde_json::to_value(ProjectDocument::new("Maximum pattern")).unwrap();
    value["next_id"] = json!(u64::MAX - 5000);
    let mut document: ProjectDocument = serde_json::from_value(value).unwrap();
    document.validate().unwrap();
    let ids = document
        .import_note_patterns(
            vec![NotePatternInput {
                channel: 0,
                controllers: vec![],
                name: "4096 events".into(),
                length: BeatTime::from_ticks(8192),
                notes: (0..4096)
                    .map(|i| NoteInput {
                        key: (i % 128) as u8,
                        velocity: (1 + i % 127) as u8,
                        start: BeatTime::from_ticks(i * 2),
                        length: BeatTime::from_ticks(1),
                    })
                    .collect(),
            }],
            BeatTime::ZERO,
            SynthParameters::default(),
        )
        .unwrap();
    let snapshot = snapshot(document);
    let commands = json!([]);
    let ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let detail = parse(presenter.selected(&snapshot, Some(ids[0]), &peaks, &ctx));
    let notes = detail["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 4096);
    let canonical = snapshot.document.pattern_for_clip(ids[0]).unwrap();
    for (actual, expected) in notes.iter().zip(canonical.notes()) {
        assert_eq!(actual["id"], expected.id().get().to_string());
        assert!(expected.id().get() > 9_007_199_254_740_992);
        assert_eq!(actual["key"], expected.key());
        assert_eq!(actual["velocity"], expected.velocity());
    }
    assert!(detail["notePreview"].as_array().unwrap().len() <= 64);
    let project = parse(presenter.project(&snapshot, &peaks, &ctx));
    let summary = &project["tracks"][0]["clips"][0];
    assert_eq!(summary["noteCount"], 4096);
    assert!(summary.get("notes").is_none());
    assert!(summary.get("synth").is_none());
}

#[test]
fn empty_project_keeps_legacy_fields_and_valid_empty_arrays() {
    let snapshot = snapshot(ProjectDocument::new("Vide"));
    let commands = json!([]);
    let ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    assert_eq!(
        parse(presenter.project(&snapshot, &peaks, &ctx)),
        json!({"session":u64::MAX.to_string(),"revision":(u64::MAX-1).to_string(),"name":"Vide","dir":"/projets/<Boucle>&","tempo":120.0,"signature":"4/4","end":0.0,"canUndo":false,"canRedo":false,"commands":[],"scenes":[],"markers":[],"tracks":[],"trackCapacity":studio_realtime_contracts::MAX_TRACKS,"clipList":[]})
    );
    assert_eq!(presenter.selected(&snapshot, None, &peaks, &ctx), "null");
}

#[test]
fn launcher_context_is_editable_but_never_invents_a_timeline_position() {
    let mut document = ProjectDocument::new("Deux contextes");
    let arranged = instrument(&mut document);
    let launched = instrument(&mut document);
    let target = document.placement(launched).unwrap().track();
    let audio = document
        .create_audio_track("Silence explicite".into())
        .unwrap();
    let pattern = document.pattern_for_clip(launched).unwrap().clone();
    // Read a canonical persisted fixture; constructing the projection does not
    // call an editing command or maintain a second mutable note model.
    let mut stored = serde_json::to_value(document).unwrap();
    stored["placements"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["clip"] != json!(launched.get()));
    stored["scenes"] = json!([{"id":10001,"name":"<b>Variante</b>","quantization":"Bar"}]);
    stored["launcher_slots"] = json!([
        {"id":10002,"track":target.get(),"scene":10001,"content":{"kind":"Clip","clip":launched.get()}},
        {"id":10003,"track":audio.get(),"scene":10001,"content":{"kind":"Stop"}}
    ]);
    stored["next_id"] = json!(10004);
    let document: ProjectDocument = serde_json::from_value(stored).unwrap();
    document.validate().unwrap();
    let snapshot = snapshot(document);
    let commands = json!([]);
    let context = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    let project = parse(presenter.project(&snapshot, &peaks, &context));
    assert_eq!(project["scenes"][0]["name"], "<b>Variante</b>");
    assert_eq!(project["scenes"][0]["id"], "10001");
    assert_eq!(project["end"], 6.0);
    let tracks = project["tracks"].as_array().unwrap();
    let target_id = target.get().to_string();
    let audio_id = audio.get().to_string();
    let target = tracks
        .iter()
        .find(|t| t["id"].as_str() == Some(target_id.as_str()))
        .unwrap();
    assert!(target["clips"].as_array().unwrap().is_empty());
    let slot = &target["launcherSlots"][0];
    assert_eq!(slot["id"], "10002");
    assert_eq!(slot["kind"], "Clip");
    assert_eq!(slot["clip"]["id"], launched.get().to_string());
    assert_eq!(slot["clip"]["context"], "Launcher");
    assert!(slot["clip"]["start"].is_null());
    let stop = &tracks
        .iter()
        .find(|t| t["id"].as_str() == Some(audio_id.as_str()))
        .unwrap()["launcherSlots"][0];
    assert_eq!(stop["kind"], "Stop");
    assert!(stop["clip"].is_null());
    let clips = project["clipList"].as_array().unwrap();
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0]["id"], arranged.get().to_string());
    assert_eq!(clips[0]["context"], "Arrangement");
    assert_eq!(clips[1]["id"], launched.get().to_string());
    assert!(clips[1]["start"].is_null());
    let detail = parse(presenter.selected(&snapshot, Some(launched), &peaks, &context));
    assert_eq!(detail["context"], "Launcher");
    assert_eq!(detail["slotId"], "10002");
    assert_eq!(detail["sceneId"], "10001");
    assert_eq!(
        detail["notes"].as_array().unwrap().len(),
        pattern.notes().len()
    );
    for (actual, expected) in detail["notes"]
        .as_array()
        .unwrap()
        .iter()
        .zip(pattern.notes())
    {
        assert_eq!(actual["id"], expected.id().get().to_string());
        assert_eq!(actual["velocity"], expected.velocity());
        assert_eq!(
            actual["start"],
            expected.start().ticks() as f64 / TICKS_PER_BEAT as f64
        );
        assert_eq!(
            actual["length"],
            expected.length().ticks() as f64 / TICKS_PER_BEAT as f64
        );
    }
    assert_eq!(snapshot.document.pattern_for_clip(launched), Some(&pattern));
}

#[test]
fn instance_name_is_consistent_across_summary_list_detail_and_falls_back_without_mutating_content()
{
    let mut d = ProjectDocument::new("Names");
    let id = instrument(&mut d);
    let pattern = d.patterns()[0].clone();
    let notes = pattern.notes().to_vec();
    let commands = json!([]);
    let ctx = context(&commands);
    let peaks = SourcePeaks::new();
    let mut presenter = CanonicalPresenter::default();
    for (revision, name, expected) in [
        (1, Some("Été <&> copie"), "Été <&> copie"),
        (2, None, "Mélodie <&>"),
    ] {
        d.set_clip_name(id, name.map(str::to_owned)).unwrap();
        let snap = ProjectSnapshot {
            document: d.clone(),
            revision: ProjectRevision(revision),
        };
        let project = parse(presenter.project(&snap, &peaks, &ctx));
        let detail = parse(presenter.selected(&snap, Some(id), &peaks, &ctx));
        for value in [
            &project["tracks"][0]["clips"][0],
            &project["clipList"][0],
            &detail,
        ] {
            assert_eq!(value["displayName"], expected);
            assert_eq!(value["clipName"], json!(name));
        }
        assert_eq!(detail["patternName"], pattern.name());
        assert_eq!(d.patterns()[0].notes(), notes);
    }
}
