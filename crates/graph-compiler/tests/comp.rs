//! Full-source comp fixtures use the frozen schema, independently of command
//! implementation in the parallel domain mission. Actual WAVs, compiler, engine
//! and repository are used throughout; no local method stubs or fake audio plans.
use serde_json::{Value, json};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use studio_application::ProjectRepository;
use studio_audio_engine::{AudioEngine, RenderPlan};
use studio_domain::{AssetId, MediaAsset, ProjectDocument, ProjectSnapshot};
use studio_project_store::DirectoryRepository;
use studio_realtime_contracts::{
    BeatTime, EffectProgram, EngineEpoch, ProjectRevision, SourceFrame,
};

thread_local! { static MEASURE:Cell<bool>=const{Cell::new(false)}; static LARGEST:Cell<usize>=const{Cell::new(0)}; }
struct AllocationObserver;
fn observe(size: usize) {
    MEASURE.with(|active| {
        if active.get() {
            LARGEST.with(|n| n.set(n.get().max(size)));
        }
    });
}
unsafe impl GlobalAlloc for AllocationObserver {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        observe(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        observe(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        observe(size);
        unsafe { System.realloc(p, layout, size) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: AllocationObserver = AllocationObserver;
static ID: AtomicU64 = AtomicU64::new(0);
const SET: u64 = 10_000;
const FIRST: u64 = 10_001;
const ALTERNATE: u64 = 10_002;
const INACTIVE: u64 = 10_003;
const REGION: u64 = 11_000;
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn setup(rate: u32, frames: &[[f32; 2]]) -> (Fixture, ProjectDocument) {
    let dir = std::env::temp_dir().join(format!(
        "studio-comp-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("original.wav");
    studio_media::write_wav(&source, rate, frames).unwrap();
    let asset = DirectoryRepository::new()
        .import_wav(&dir, &source)
        .unwrap();
    let mut document = ProjectDocument::new("Comp original");
    document.set_tempo(137_125).unwrap();
    document
        .import_audio(asset, "Source".into(), BeatTime::from_ticks(17))
        .unwrap();
    (Fixture(dir), document)
}
fn signal(plan: RenderPlan, block: usize) -> Vec<[f32; 2]> {
    let end = plan.end_frame() as usize;
    let mut engine = AudioEngine::new(plan);
    engine.play(true);
    let mut left = vec![0.0; block];
    let mut right = left.clone();
    let mut output = Vec::with_capacity(end);
    while output.len() < end {
        let n = block.min(end - output.len());
        engine.process(&mut left[..n], &mut right[..n]);
        output.extend((0..n).map(|i| [left[i], right[i]]));
    }
    assert_eq!(engine.metrics().invalid_blocks, 0);
    assert_eq!(engine.metrics().effect_failures, 0);
    output
}
fn snapshot(document: ProjectDocument) -> ProjectSnapshot {
    ProjectSnapshot {
        revision: ProjectRevision(1),
        document,
    }
}
fn compile(document: &ProjectDocument, dir: &Path, rate: u32) -> RenderPlan {
    studio_graph_compiler::compile(&snapshot(document.clone()), dir, rate, EngineEpoch(1)).unwrap()
}
fn lane(id: u64, asset: &MediaAsset, offset: u64, length: u64, destination: u64) -> Value {
    json!({"id":id,"name":format!("Prise {id}"),"asset":asset.id().get(),"source_offset":offset,"source_length":length,"destination_start":destination})
}
fn region(index: u64, start: u64, length: u64, lane: Option<u64>) -> Value {
    json!({"id":REGION+index,"start":start,"length":length,"lane":lane})
}
fn fixture_value(
    document: &ProjectDocument,
    lanes: Vec<Value>,
    regions: Vec<Value>,
    fades: Vec<Value>,
) -> Value {
    let asset = &document.assets()[0];
    let clip = &document.clips()[0];
    let mut value = serde_json::to_value(document).unwrap();
    value["next_id"] = json!(20_000);
    value["take_sets"] = json!([{"id":SET,"sample_rate":asset.sample_rate(),"length":asset.frames().0,"lanes":lanes,"regions":regions}]);
    value["clips"][0]["content"] = json!({"kind":"CompAudio","take_set":SET,"source_offset":clip.source_offset().unwrap().0,"source_length":clip.source_length().unwrap().0});
    value["clips"][0]["comp_crossfades"] = json!(fades);
    value
}
fn document(value: Value) -> ProjectDocument {
    let doc: ProjectDocument = serde_json::from_value(value).unwrap();
    doc.validate().unwrap();
    doc
}
fn transparent(document: &ProjectDocument) -> ProjectDocument {
    let asset = &document.assets()[0];
    self::document(fixture_value(
        document,
        vec![lane(FIRST, asset, 0, asset.frames().0, 0)],
        vec![region(0, 0, asset.frames().0, Some(FIRST))],
        vec![],
    ))
}
fn extra_asset(dir: &Path, rate: u32, frames: &[[f32; 2]], id: u64) -> MediaAsset {
    let source = dir.join(format!("alternative-{id}.wav"));
    studio_media::write_wav(&source, rate, frames).unwrap();
    DirectoryRepository::new()
        .import_wav(dir, &source)
        .unwrap()
        .with_id(AssetId::new(id))
}
fn add_asset(value: &mut Value, asset: &MediaAsset) {
    value["assets"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::to_value(asset).unwrap());
}

#[test]
fn conversion_preserves_global_resampling_phase_for_full_and_137_frame_trimmed_audio() {
    for source_rate in [44_100, 48_000] {
        let input: Vec<_> = (0..5_000)
            .map(|i| {
                [
                    0.3 * (i as f32 * 0.17).sin(),
                    0.2 * (i as f32 * 0.031).cos(),
                ]
            })
            .collect();
        let (fixture, initial) = setup(source_rate, &input);
        for offset in [0, 137] {
            let mut original = initial.clone();
            let id = original.clips()[0].id();
            if offset > 0 {
                original
                    .trim_clip(
                        id,
                        BeatTime::from_frames(offset, source_rate, original.tempo_milli_bpm()),
                        BeatTime::from_frames(337, source_rate, original.tempo_milli_bpm()),
                    )
                    .unwrap();
            }
            original.set_clip_properties(id, 0.7, true).unwrap();
            original
                .set_fades(
                    id,
                    BeatTime::from_frames(53, source_rate, original.tempo_milli_bpm()),
                    BeatTime::from_frames(97, source_rate, original.tempo_milli_bpm()),
                )
                .unwrap();
            let comp = transparent(&original);
            assert_eq!(
                comp.clips()[0].source_offset(),
                original.clips()[0].source_offset()
            );
            for rate in [44_100, 48_000, 192_000] {
                assert_eq!(
                    signal(compile(&original, &fixture.0, rate), 137),
                    signal(compile(&comp, &fixture.0, rate), 257),
                    "source {source_rate} target {rate} offset {offset}"
                );
            }
        }
    }
}

#[test]
fn partition_and_crossfades_between_distinct_identical_lanes_are_bit_transparent() {
    let input: Vec<_> = (0..3_000)
        .map(|i| {
            [
                0.25 * (i as f32 * 0.073).sin(),
                -0.13 * (i as f32 * 0.111).cos(),
            ]
        })
        .collect();
    let (fixture, original) = setup(44_100, &input);
    let asset = &original.assets()[0];
    let value = fixture_value(
        &original,
        vec![
            lane(FIRST, asset, 0, 3_000, 0),
            lane(ALTERNATE, asset, 0, 3_000, 0),
        ],
        vec![
            region(0, 0, 137, Some(FIRST)),
            region(1, 137, 500, Some(ALTERNATE)),
            region(2, 637, 2363, Some(FIRST)),
        ],
        vec![
            json!({"right_region":REGION+1,"frames":17}),
            json!({"right_region":REGION+2,"frames":64}),
        ],
    );
    let comp = document(value);
    for rate in [44_100, 48_000, 96_000] {
        let expected = signal(compile(&original, &fixture.0, rate), 137);
        for block in [1, 7, 128, 257, 4096] {
            assert_eq!(
                signal(compile(&comp, &fixture.0, rate), block),
                expected,
                "rate {rate}, block {block}"
            );
        }
    }
}

#[test]
fn alternate_offset_destination_mapping_and_explicit_silence_are_audible() {
    let (fixture, mut original) = setup(48_000, &vec![[0.1, -0.1]; 1_000]);
    original
        .move_clip(original.clips()[0].id(), BeatTime::ZERO)
        .unwrap();
    let asset = &original.assets()[0];
    let alt = extra_asset(
        &fixture.0,
        48_000,
        &(0..700)
            .map(|i| [i as f32 / 2_000.0, -i as f32 / 3_000.0])
            .collect::<Vec<_>>(),
        9000,
    );
    let mut value = fixture_value(
        &original,
        vec![
            lane(FIRST, asset, 0, 1000, 0),
            lane(ALTERNATE, &alt, 73, 400, 150),
        ],
        vec![
            region(0, 0, 200, Some(FIRST)),
            region(1, 200, 200, Some(ALTERNATE)),
            region(2, 400, 200, None),
            region(3, 600, 400, Some(FIRST)),
        ],
        vec![],
    );
    add_asset(&mut value, &alt);
    let comp = document(value);
    let result = signal(compile(&comp, &fixture.0, 48_000), 257);
    let base = studio_media::decode_wav(&fixture.0.join(asset.relative_path())).unwrap();
    let alternative = studio_media::decode_wav(&fixture.0.join(alt.relative_path())).unwrap();
    for (x, actual) in result.iter().enumerate().take(1000) {
        let expected = match x {
            0..200 | 600..1000 => base.frames[x],
            200..400 => alternative.frames[73 + x - 150],
            _ => [0.0; 2],
        };
        assert_eq!(*actual, expected, "virtual frame {x}");
    }
}

#[test]
fn centred_crossfade_has_exact_endpoints_for_even_odd_widths_and_silence() {
    let (fixture, mut original) = setup(48_000, &vec![[0.2, -0.1]; 1000]);
    original
        .move_clip(original.clips()[0].id(), BeatTime::ZERO)
        .unwrap();
    let base = &original.assets()[0];
    let alt = extra_asset(&fixture.0, 48_000, &vec![[-0.3, 0.4]; 1000], 9000);
    let decoded_base = studio_media::decode_wav(&fixture.0.join(base.relative_path())).unwrap();
    let decoded_alt = studio_media::decode_wav(&fixture.0.join(alt.relative_path())).unwrap();
    for width in [2u64, 3, 20, 21] {
        let mut value = fixture_value(
            &original,
            vec![
                lane(FIRST, base, 0, 1000, 0),
                lane(ALTERNATE, &alt, 0, 1000, 0),
            ],
            vec![
                region(0, 0, 400, Some(FIRST)),
                region(1, 400, 300, Some(ALTERNATE)),
                region(2, 700, 300, None),
            ],
            vec![
                json!({"right_region":REGION+1,"frames":width}),
                json!({"right_region":REGION+2,"frames":width}),
            ],
        );
        add_asset(&mut value, &alt);
        let comp = document(value);
        let result = signal(compile(&comp, &fixture.0, 48_000), 257);
        for (boundary, l, r) in [
            (400, decoded_base.frames[0], decoded_alt.frames[0]),
            (700, decoded_alt.frames[0], [0.0; 2]),
        ] {
            let start = boundary - width / 2;
            for k in 0..width {
                for channel in 0..2 {
                    let left = f64::from(l[channel]);
                    let expected = (left
                        + k as f64 / (width - 1) as f64 * (f64::from(r[channel]) - left))
                        as f32;
                    assert_eq!(result[(start + k) as usize][channel], expected);
                }
            }
            assert_eq!(result[start as usize], l);
            assert_eq!(result[(start + width - 1) as usize], r);
        }
    }
}

#[test]
fn inactive_missing_or_oversized_source_is_preserved_without_loading() {
    let (fixture, original) = setup(48_000, &vec![[0.1; 2]; 1000]);
    let base = &original.assets()[0];
    let hash = "ab".repeat(32);
    let inactive = MediaAsset::new(
        AssetId::new(9000),
        hash.clone(),
        format!("media/{hash}.wav"),
        48_000,
        2,
        SourceFrame(48_000 * 3600),
    )
    .unwrap();
    let mut value = fixture_value(
        &original,
        vec![
            lane(FIRST, base, 0, 1000, 0),
            lane(INACTIVE, &inactive, 0, 1000, 0),
        ],
        vec![region(0, 0, 1000, Some(FIRST))],
        vec![],
    );
    add_asset(&mut value, &inactive);
    let comp = document(value.clone());
    assert_eq!(
        signal(compile(&comp, &fixture.0, 48_000), 137),
        signal(compile(&original, &fixture.0, 48_000), 257)
    );
    assert_eq!(comp.take_sets()[0].lanes().len(), 2);
    value["take_sets"][0]["regions"][0]["lane"] = json!(INACTIVE);
    let selected = document(value);
    let error =
        studio_graph_compiler::compile(&snapshot(selected), &fixture.0, 48_000, EngineEpoch(1))
            .unwrap_err();
    // The selected source exceeds admission before a large buffer or I/O.
    assert!(error.contains("512 MiB"), "{error}");
}

#[test]
fn selected_missing_and_modified_sources_fail_but_silence_needs_no_source_file() {
    let (fixture, original) = setup(48_000, &vec![[0.1; 2]; 1000]);
    let asset = &original.assets()[0];
    let mut value = fixture_value(
        &original,
        vec![lane(FIRST, asset, 0, 1000, 0)],
        vec![region(0, 0, 1000, Some(FIRST))],
        vec![],
    );
    let comp = document(value.clone());
    let path = fixture.0.join(asset.relative_path());
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"modified controlled fixture").unwrap();
    let error =
        studio_graph_compiler::compile(&snapshot(comp.clone()), &fixture.0, 48_000, EngineEpoch(1))
            .unwrap_err();
    assert!(error.contains("Empreinte"), "{error}");
    std::fs::write(&path, bytes).unwrap();
    std::fs::remove_file(&path).unwrap();
    let error = studio_graph_compiler::compile(&snapshot(comp), &fixture.0, 48_000, EngineEpoch(1))
        .unwrap_err();
    assert!(error.contains("manquant"), "{error}");
    value["take_sets"][0]["regions"][0]["lane"] = Value::Null;
    let silence = document(value);
    assert!(
        signal(compile(&silence, &fixture.0, 48_000), 257)
            .iter()
            .all(|x| *x == [0.0; 2])
    );
}

#[test]
fn insufficient_handles_overlapping_windows_and_stale_regions_are_rejected() {
    let (fixture, original) = setup(48_000, &vec![[0.1; 2]; 1000]);
    let base = &original.assets()[0];
    let valid = fixture_value(
        &original,
        vec![
            lane(FIRST, base, 0, 1000, 0),
            lane(ALTERNATE, base, 200, 800, 200),
        ],
        vec![
            region(0, 0, 200, Some(FIRST)),
            region(1, 200, 100, Some(ALTERNATE)),
            region(2, 300, 700, Some(FIRST)),
        ],
        vec![],
    );
    for mode in 0..3 {
        let mut value = valid.clone();
        value["clips"][0]["comp_crossfades"] = match mode {
            0 => json!([{"right_region":REGION+1,"frames":20}]),
            1 => {
                value["take_sets"][0]["lanes"][1] = lane(ALTERNATE, base, 0, 1000, 0);
                json!([{"right_region":REGION+1,"frames":180},{"right_region":REGION+2,"frames":180}])
            }
            _ => json!([{"right_region":REGION+77,"frames":20}]),
        };
        let invalid: ProjectDocument = serde_json::from_value(value).unwrap();
        assert!(
            studio_graph_compiler::compile(&snapshot(invalid), &fixture.0, 48_000, EngineEpoch(1))
                .is_err()
        );
    }
}

#[test]
fn budget_rejects_before_any_large_audio_allocation_or_missing_file_access() {
    let (fixture, original) = setup(48_000, &vec![[0.1; 2]; 1000]);
    let mut value = fixture_value(
        &original,
        vec![lane(FIRST, &original.assets()[0], 0, 1000, 0)],
        vec![region(0, 0, 1000, Some(FIRST))],
        vec![],
    );
    let total = 48_000u64 * 3600;
    value["assets"][0]["frames"] = json!(total);
    value["take_sets"][0]["length"] = json!(total);
    value["take_sets"][0]["lanes"][0]["source_length"] = json!(total);
    value["take_sets"][0]["regions"][0]["length"] = json!(total);
    // The clip itself remains short: admission must also account for the complete
    // virtual source and original decoded assets, not merely its visible trim.
    let large = document(value);
    std::fs::remove_file(fixture.0.join(large.assets()[0].relative_path())).unwrap();
    LARGEST.with(|n| n.set(0));
    MEASURE.with(|active| active.set(true));
    let result =
        studio_graph_compiler::compile(&snapshot(large), &fixture.0, 48_000, EngineEpoch(1));
    MEASURE.with(|active| active.set(false));
    let error = result.unwrap_err();
    assert!(error.contains("512 MiB"), "{error}");
    assert!(
        LARGEST.with(Cell::get) < 64 * 1024,
        "large allocation occurred before budget rejection"
    );
}

#[test]
fn preparation_allocation_observer_detects_a_real_large_buffer() {
    LARGEST.with(|n| n.set(0));
    MEASURE.with(|active| active.set(true));
    let buffer = std::hint::black_box(vec![0u8; 70_001]);
    std::hint::black_box(&buffer);
    MEASURE.with(|active| active.set(false));
    assert_eq!(LARGEST.with(Cell::get), 70_001);
    drop(buffer);
}

#[test]
fn comp_preparation_respects_cooperative_cancellation() {
    let (fixture, original) = setup(44_100, &vec![[0.1; 2]; 1000]);
    let comp = transparent(&original);
    let cancelled = AtomicBool::new(true);
    let error = studio_graph_compiler::compile_with_cancel(
        &snapshot(comp),
        &fixture.0,
        48_000,
        EngineEpoch(1),
        &cancelled,
    )
    .unwrap_err();
    assert!(error.contains("annulée"));
}

#[test]
fn comp_and_dry_branch_keep_137_sample_pdc_and_track_effects() {
    let mut input = vec![[0.0; 2]; 1000];
    input[0] = [0.25, -0.125];
    let (fixture, mut original) = setup(48_000, &input);
    let clip = original.clips()[0].id();
    original.move_clip(clip, BeatTime::ZERO).unwrap();
    let delayed = original.tracks()[0].id();
    let raw = original.create_audio_track("Branche dry".into()).unwrap();
    original
        .import_audio_to_track(raw, original.assets()[0].clone(), BeatTime::ZERO)
        .unwrap();
    original
        .add_effect(
            delayed,
            EffectProgram::Compressor {
                threshold_db: 0.0,
                ratio: 1.0,
                attack_ms: 0.1,
                release_ms: 10.0,
                makeup_db: 0.0,
                lookahead_ms: 137.0 / 48.0,
                mix: 1.0,
            },
        )
        .unwrap();
    let comp = transparent(&original);
    let plan = compile(&comp, &fixture.0, 48_000);
    assert_eq!(plan.master_latency_frames(), 137);
    let expected = signal(compile(&original, &fixture.0, 48_000), 137);
    let actual = signal(plan, 257);
    assert_eq!(actual, expected);
    assert!(actual[..137].iter().all(|x| *x == [0.0; 2]));
    assert!((actual[137][0] - 0.5).abs() < 0.000_01);
}

#[test]
fn durable_roundtrip_and_common_export_preserve_original_media_bytes() {
    let input: Vec<_> = (0..3000)
        .map(|i| {
            [
                0.2 * (i as f32 * 0.11).sin(),
                0.3 * (i as f32 * 0.073).cos(),
            ]
        })
        .collect();
    let (fixture, mut original) = setup(44_100, &input);
    let id = original.clips()[0].id();
    original
        .trim_clip(
            id,
            BeatTime::from_frames(137, 44_100, 137_125),
            BeatTime::from_frames(73, 44_100, 137_125),
        )
        .unwrap();
    let comp = snapshot(transparent(&original));
    let repo = DirectoryRepository::new();
    let source = fixture.0.join(original.assets()[0].relative_path());
    let hash = studio_media::content_hash(&source).unwrap();
    repo.save(&fixture.0, &comp).unwrap();
    let reopened = repo.load(&fixture.0).unwrap();
    assert_eq!(reopened, comp);
    let before = fixture.0.join("before.wav");
    let after = fixture.0.join("after.wav");
    studio_graph_compiler::render(&snapshot(original), &fixture.0, &before, 48_000).unwrap();
    studio_graph_compiler::render(&reopened, &fixture.0, &after, 48_000).unwrap();
    assert_eq!(
        std::fs::read(before).unwrap(),
        std::fs::read(after).unwrap()
    );
    assert_eq!(studio_media::content_hash(&source).unwrap(), hash);
}

#[test]
fn punched_import_matches_existing_comp_split_select_trim_at_resampled_rates_and_reopens() {
    use studio_domain::RecordedTakeInput;
    for source_rate in [44100, 48000] {
        let input: Vec<_> = (0..3072)
            .map(|i| {
                [
                    0.25 * (i as f32 * 0.17).sin(),
                    0.2 * (i as f32 * 0.031).cos(),
                ]
            })
            .collect();
        let (fixture, initial) = setup(source_rate, &input);
        let asset = initial.assets()[0].clone();
        let mut base = ProjectDocument::new("Punch phase");
        base.set_tempo(137125).unwrap();
        let track = base.create_audio_track("Prises".into()).unwrap();
        let takes: Vec<_> = (0..3)
            .map(|p| RecordedTakeInput {
                name: format!("Passage {p}"),
                source_offset: SourceFrame(p * 1024),
                source_length: SourceFrame(1024),
                destination_start: SourceFrame(0),
            })
            .collect();
        let start = BeatTime::from_ticks(17);
        let left = BeatTime::from_frames(137, source_rate, 137125);
        let right = BeatTime::from_frames(1024 - 743, source_rate, 137125);
        let mut reference = base.clone();
        let clip = reference
            .import_recorded_loop(
                track,
                asset.clone(),
                start,
                SourceFrame(1024),
                takes.clone(),
            )
            .unwrap();
        let set = reference.clips()[0].take_set().unwrap();
        let first = reference.take_set(set).unwrap().regions()[0].id();
        let middle = reference
            .split_comp_region(set, first, SourceFrame(137))
            .unwrap();
        let last = reference
            .split_comp_region(set, middle, SourceFrame(743))
            .unwrap();
        reference.select_comp_region(set, first, None).unwrap();
        reference.select_comp_region(set, last, None).unwrap();
        reference.trim_clip(clip, left, right).unwrap();
        let mut punched = base;
        punched
            .import_punched_loop(
                track,
                asset,
                BeatTime::from_ticks(start.ticks() + left.ticks()),
                SourceFrame(1024),
                SourceFrame(137),
                SourceFrame(743),
                takes,
            )
            .unwrap();
        assert_eq!(punched.clips()[0].source_offset(), Some(SourceFrame(137)));
        assert_eq!(punched.take_sets()[0].length(), SourceFrame(1024));
        assert_eq!(punched.take_sets()[0].lanes().len(), 3);
        for rate in [44100, 48000, 192000] {
            let expected = signal(compile(&reference, &fixture.0, rate), 137);
            let actual = signal(compile(&punched, &fixture.0, rate), 257);
            assert_eq!(actual, expected, "source{source_rate} engine{rate}");
            assert!(actual.iter().any(|f| f[0].abs() > 0.01));
        }
        let snapshot = snapshot(punched);
        let repo = DirectoryRepository::new();
        repo.save(&fixture.0, &snapshot).unwrap();
        let reopened = repo.load(&fixture.0).unwrap();
        assert_eq!(reopened.document, snapshot.document);
        assert_eq!(
            signal(compile(&reopened.document, &fixture.0, 48000), 67),
            signal(compile(&snapshot.document, &fixture.0, 48000), 256)
        );
    }
}
