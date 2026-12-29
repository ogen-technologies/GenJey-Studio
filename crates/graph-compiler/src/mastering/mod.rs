//! Offline automatic mastering for a frozen arrangement. All three passes use
//! the production graph, at the listening rate, then the same file converter.
//! No mutations of inserts or playback state, and no intermediate WAV.
mod filter;
mod meter;
mod preview;
mod sources;

use super::{
    AudioEngine, MixLevel, OFFLINE_QUANTUM, RenderOptions, RenderReceipt, RenderTail, RenderWindow,
    cancelled, compile_delivery, delivery, publish_mix, render_blocks,
};
use filter::{Chain, Settings};
use meter::{Meter, Signal, Spectrum, db, gain};
pub use meter::{input_spectrum, live::LiveMonitor};
pub use preview::Preview;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hasher};
use std::path::Path;
use std::sync::{Arc, atomic::AtomicBool};
use studio_domain::{DeviceKind, ProjectDocument, ProjectSnapshot};
use studio_realtime_contracts::EffectProgram;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Natural,
    Balanced,
    Dense,
}
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub mix_rate: u32,
    pub rate: u32,
    pub profile: Profile,
    pub target: f64,
    pub ceiling: f64,
    pub cursor: u64,
}
impl Request {
    pub fn validate(self) -> Result<(), String> {
        if !matches!(self.rate, 44100 | 48000 | 88200 | 96000 | 176400 | 192000)
            || !(8000..=192000).contains(&self.mix_rate)
            || !(-24.0..=-8.0).contains(&self.target)
            || !(-3.0..=-0.5).contains(&self.ceiling)
        {
            return Err("Cible, plafond ou fréquence de mastering hors limites".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Plan {
    revision: u64,
    request: Request,
    settings: Settings,
    window: RenderWindow,
    trim: f64,
    input: u64,
    processed: u64,
}
impl Plan {
    pub fn mix_rate(&self) -> u32 {
        self.request.mix_rate
    }
    pub fn rate(&self) -> u32 {
        self.request.rate
    }
}
pub struct Analysis {
    pub plan: Plan,
    pub report: Value,
    /// Two time-aligned stereo signals at the chosen output rate.
    pub preview: Arc<Preview>,
    /// Attenuation-only level match for the audition. Never used for export.
    pub audition: [f32; 2],
}

const CHANGED: &str = "Le signal a changé. Relancez le mastering avant d’exporter.";
fn fingerprint(h: &mut DefaultHasher, x: [f32; 2]) {
    h.write_u64((u64::from(x[0].to_bits()) << 32) | u64::from(x[1].to_bits()));
}

struct Context {
    tracks: Vec<Value>,
    active: usize,
    bypassed: usize,
    compression: f64,
    bass_sources: usize,
}
// Inspect every track, but do not let an isolated or muted source steer
// the treatment of another solo. Follow active routes backwards from master.
fn contributing_tracks(d: &ProjectDocument) -> Result<BTreeSet<u64>, String> {
    let graph = super::routing::prepare(d)?;
    let muted: BTreeSet<_> = d
        .tracks()
        .iter()
        .filter(|t| d.effective_track_mute(t.id()))
        .map(|t| t.id().get())
        .collect();
    let mut tracks = BTreeSet::new();
    let mut pending = vec![None];
    while let Some(to) = pending.pop() {
        for c in &graph.connections {
            if c.destination == to
                && c.enabled
                && c.gain != 0.
                && !muted.contains(&c.source)
                && tracks.insert(c.source)
            {
                pending.push(Some(c.source));
            }
        }
    }
    Ok(tracks)
}

fn context(
    d: &ProjectDocument,
    signals: BTreeMap<u64, Signal>,
    contributing: &BTreeSet<u64>,
    sidechains: &BTreeMap<u64, (u64, f64)>,
    reduction: &BTreeMap<u64, f64>,
) -> Context {
    let mut result = Context {
        tracks: vec![],
        active: 0,
        bypassed: 0,
        compression: 0.,
        bass_sources: 0,
    };
    let mut weight = 0.;
    let mut signals = signals;
    for t in d.tracks() {
        let Some(mut sig) = signals.remove(&t.id().get()) else {
            continue;
        };
        sig.boundary();
        let muted = d.effective_track_mute(t.id());
        let frozen = d.frozen_track(t.id()).is_some();
        let routed = contributing.contains(&t.id().get());
        let power = if !routed {
            0.
        } else {
            (sig.rms() * f64::from(t.gain())).powi(2)
        };
        let mut pressure = 0.;
        let mut effects = vec![];
        for id in t.effects() {
            if let Some(DeviceKind::Effect { program, bypassed }) =
                d.device(*id).map(|item| item.kind())
            {
                let detector = sidechains.get(&id.get());
                let external = detector.map(|&(source, peak)| {
                    let name = d
                        .tracks()
                        .iter()
                        .find(|t| t.id().get() == source)
                        .map(|t| t.name());
                    json!({"source":name,"peak":db(peak),"silent":peak<1e-8})
                });
                let min_gain = reduction.get(&id.get()).copied();
                effects.push(
                    json!({"id":id.get().to_string(),"bypassed":bypassed,"program":program,
                    "sidechain":external,"reductionDb":min_gain.map(|v| -db(v))}),
                );
                if *bypassed {
                    result.bypassed += 1;
                    continue;
                }
                if frozen {
                    continue;
                }
                result.active += 1;
                // Use the processor's actual reduction, including external
                // detection, threshold automation, attack and release.
                if let EffectProgram::Compressor { mix, .. } = *program {
                    pressure += (1. - min_gain.unwrap_or(1.)) * f64::from(mix);
                }
            }
        }
        result.compression += power * pressure.min(1.);
        weight += power;
        let bands = sig.bands();
        if power > 1e-8 && bands[0] + bands[1] > 0.48 {
            result.bass_sources += 1;
        }
        let lanes = d
            .automation()
            .iter()
            .filter(|l| l.address().track() == t.id())
            .count();
        result.tracks.push(json!({"name":t.name(),"id":t.id().get().to_string(),"signal":sig.json(0.),
            "muted":muted,"routed":routed,"frozen":frozen,"solo":t.solo(),"gain":t.gain(),"pan":t.pan(),"effects":effects,"automation":lanes}));
    }
    result.compression /= weight.max(1e-20);
    result
}

fn decide(r: Request, m: &Meter, ctx: &Context, density: f64, lufs: f64) -> Settings {
    let strength = match r.profile {
        Profile::Natural => 0.45,
        Profile::Balanced => 0.8,
        Profile::Dense => 1.,
    };
    let b = m.signal.bands();
    let bass = b[0] + b[1];
    let body = b[2] + b[3];
    let treble = b[7] + b[8];
    // Bound the influence of silences and long releases on the detector.
    let crest = (db(m.signal.peak) - db(m.signal.rms())).min(m.tp() - lufs + 3.);
    let protection = density * ((14. - crest) / 5.).clamp(0., 1.);
    // Broad dead zones leave intentional timbres alone. Do not try to
    // "restore" frequencies absent from a narrow-band or low-rate source.
    let broadband = b.iter().filter(|&&v| v > 0.015).count() >= 4;
    let low = if bass > 0.44 {
        -(bass - 0.44) * 5. - if ctx.bass_sources > 1 { 0.25 } else { 0. }
    } else if broadband && (0.008..0.055).contains(&bass) {
        (0.055 - bass) * 12.
    } else {
        0.
    };
    let mud = -((body - 0.49) * 5.).max(0.);
    let high = if treble > 0.22 {
        -(treble - 0.22) * 6.
    } else if broadband && (0.0005..0.021).contains(&treble) && r.mix_rate >= 24000 {
        (0.021 - treble) * 45.
    } else {
        0.
    };
    let eq = [low, mud, high].map(|v| (v * strength).clamp(-1.65, 0.9));
    let cut = if b[0] > 0.08 { 22. } else { 0. };
    let width = 1. - ((0.08 - m.signal.correlation()) * 0.35).clamp(0., 0.22) * strength;
    let dynamic = ((crest - 8.) / 8.).clamp(0., 1.)
        * (1. - ctx.compression * 0.85)
        * (1. - protection * 0.75);
    let ratio = 1. + 0.58 * strength * dynamic;
    let threshold = (db(m.signal.rms()).max(lufs - 4.) + 4.).clamp(-32., -4.);
    // A very peaky master may deliberately remain quieter than requested.
    let max_reduction = match r.profile {
        Profile::Natural => 1.5,
        Profile::Balanced => 3.0,
        Profile::Dense => 5.,
    };
    let drive = (r.target - lufs)
        .min(18.)
        .min(r.ceiling - db(m.signal.peak) + max_reduction * (1. - protection * 0.4));
    Settings {
        rate: r.rate,
        cut,
        eq,
        width,
        threshold,
        ratio,
        drive,
        ceiling: r.ceiling,
    }
}

pub fn analyze(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    r: Request,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<Analysis, String> {
    r.validate()?;
    cancelled(cancel)?;
    snapshot.document.validate().map_err(|e| e.to_string())?;
    let options = RenderOptions {
        sample_rate: r.rate,
        ..Default::default()
    };
    progress(0, 10000);
    let contributing = contributing_tracks(&snapshot.document)?;
    let media = sources::inspect(&snapshot.document, dir, &contributing, cancel, |n, t| {
        progress(n * 1500 / t, 10000)
    })?;
    progress(1500, 10000);
    let first = compile_delivery(snapshot, dir, r.mix_rate, &options, 1, cancel)?;
    let window = options.span(&first)?;
    let frames = window.end_frame;
    if frames < u64::from(r.rate) * 4 / 10 {
        return Err("Le mastering demande au moins 0,4 s de son dans l’arrangement.".into());
    }
    let mut before = Meter::new(r.rate);
    let spectrum = Spectrum::new(r.mix_rate);
    let mut tracks: BTreeMap<_, _> = snapshot
        .document
        .tracks()
        .iter()
        .map(|t| (t.id().get(), Signal::new(spectrum.clone())))
        .collect();
    let mut sidechains = BTreeMap::new();
    let mut reduction = BTreeMap::new();
    let mut input = DefaultHasher::new();
    let delivery = delivery::Delivery::new(r.mix_rate, r.rate, window, cancel)?;
    let mut stream = delivery.stream();
    let mut preview = preview::Builder::new(frames);
    render_blocks(
        AudioEngine::new(first),
        delivery.input,
        cancel,
        |n, t| progress(1500 + n * 4250 / t, 10000),
        |engine, skip, l, r| {
            for meter in engine.compressor_peaks() {
                let min_gain = reduction.entry(meter.device).or_insert(1_f64);
                *min_gain = min_gain.min(f64::from(meter.gain));
            }
            for (device, source, peak) in engine.sidechain_peaks(skip + l.len()) {
                let (_, highest) = sidechains.entry(device).or_insert((source, 0_f64));
                *highest = highest.max(f64::from(peak));
            }
            for (id, left, right) in engine.post_insert_block(skip + l.len()) {
                if let Some(signal) = tracks.get_mut(&id) {
                    for (&a, &b) in left[skip..].iter().zip(&right[skip..]) {
                        signal.push([a.into(), b.into()]);
                    }
                }
            }
            stream.push(l, r, |l, r| {
                for (&a, &b) in l.iter().zip(r) {
                    if !a.is_finite() || !b.is_finite() {
                        return Err("Signal non fini à l’entrée du master".into());
                    }
                    fingerprint(&mut input, [a, b]);
                    preview.push(0, before.signal.frames, [a, b]);
                    before.push([a.into(), b.into()]);
                }
                Ok(())
            })
        },
    )?;
    stream.finish()?;
    before.finish();
    let lufs = before
        .loudness(0.)
        .ok_or("Mix silencieux ou trop faible. Vérifiez les pistes, les solos et le routage.")?;
    let ctx = context(
        &snapshot.document,
        tracks,
        &contributing,
        &sidechains,
        &reduction,
    );
    let settings = decide(r, &before, &ctx, media.dense, lufs);
    let mut plan = Plan {
        revision: snapshot.revision.0,
        request: r,
        settings,
        window,
        trim: 0.,
        input: input.finish(),
        processed: 0,
    };
    let mut after = Meter::new(r.rate);
    let stats = process(
        snapshot,
        dir,
        &plan,
        cancel,
        |n, t| progress(5750 + n * 4250 / t, 10000),
        |i, frame| {
            after.push(frame.map(f64::from));
            preview.push(1, i, frame);
            Ok(())
        },
    )?;
    plan.processed = stats.digest;
    after.finish();
    let level = after
        .loudness(0.)
        .ok_or("Niveau trop faible après traitement")?;
    // Final linear trim follows the measured intersample peak AFTER all DSP
    // and rate conversion. Leave a small margin for integer dither.
    plan.trim = (r.target - level)
        .min(2.)
        .min(r.ceiling - after.tp() - 0.05);
    let trim_gain = gain(plan.trim);
    let (preview, waveform) = preview.finish(trim_gain);
    // Compare at a single level across the full song, even when the initial
    // cursor falls in silence. Seeking and looping must not change this gain.
    let rms = [before.signal.rms(), after.signal.rms() * trim_gain];
    let peaks = [before.signal.peak, after.signal.peak * trim_gain];
    let lower = rms[0].min(rms[1]);
    let matched = rms.map(|v| if lower > 0. { lower / v } else { 1. });
    let headroom = (peaks[0] * matched[0]).max(peaks[1] * matched[1]).max(1.);
    let audition = matched.map(|g| (g / headroom) as f32);
    let report = json!({
        "rate":r.rate, "mixRate":r.mix_rate, "frames":frames, "start":r.cursor.min(frames-1),
        "previewFrames":preview.len(), "previewError":preview.error(), "waveform":waveform,
        "silentPreview":peaks[0]<1e-8, "edges":meter::EDGES,"profile":format!("{:?}",r.profile),
        "target":r.target, "ceiling":r.ceiling, "before":before.json(0.),"after":after.json(plan.trim),
        "tracks":ctx.tracks,"sources":media.rows,"denseSources":media.dense,"hotSources":media.hot,"active":ctx.active,"bypassed":ctx.bypassed,
        "cut":settings.cut, "eq":settings.eq, "width":settings.width,
        "threshold":settings.threshold,"ratio":settings.ratio,"compression":stats.compression,
        "limiting":stats.limiting,"drive":settings.drive,"trim":plan.trim,
        "existingCompression":ctx.compression,"bassSources":ctx.bass_sources
    });
    cancelled(cancel)?;
    Ok(Analysis {
        plan,
        report,
        preview: Arc::new(preview),
        audition,
    })
}

struct Stats {
    digest: u64,
    compression: f64,
    limiting: f64,
}
fn process(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    plan: &Plan,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
    mut write: impl FnMut(u64, [f32; 2]) -> Result<(), String>,
) -> Result<Stats, String> {
    let options = RenderOptions {
        sample_rate: plan.rate(),
        ..Default::default()
    };
    let next = compile_delivery(snapshot, dir, plan.mix_rate(), &options, 1, cancel)?;
    if options.span(&next)? != plan.window {
        return Err(CHANGED.into());
    }
    let mut chain = Chain::new(plan.settings);
    let mut raw = DefaultHasher::new();
    let mut digest = DefaultHasher::new();
    let mut index = 0;
    let look = chain.latency();
    let mut feed = |frame: [f32; 2]| -> Result<(), String> {
        if let Some(sample) = chain.push(frame.map(f64::from)) {
            let pair = sample.map(|x| x as f32);
            if pair.iter().any(|x| !x.is_finite()) {
                return Err("Master non fini. Aucun WAV publié.".into());
            }
            fingerprint(&mut digest, pair);
            write(index, pair)?;
            index += 1;
        }
        Ok(())
    };
    delivery::render_mix(
        AudioEngine::new(next),
        plan.window,
        plan.rate(),
        cancel,
        progress,
        |l, r| {
            for (&a, &b) in l.iter().zip(r) {
                fingerprint(&mut raw, [a, b]);
                feed([a, b])?;
            }
            Ok(())
        },
    )?;
    for _ in 0..look {
        feed([0., 0.])?;
    }
    if index != plan.window.end_frame || raw.finish() != plan.input {
        return Err(CHANGED.into());
    }
    Ok(Stats {
        digest: digest.finish(),
        compression: chain.max_compression,
        limiting: chain.max_limiting,
    })
}
fn scale(v: f32, linear_gain: f64) -> f32 {
    (f64::from(v) * linear_gain) as f32
}

pub fn render(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    options: &RenderOptions,
    plan: &Plan,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<RenderReceipt, String> {
    cancelled(cancel)?;
    options.validate()?;
    if snapshot.revision.0 != plan.revision
        || options.sample_rate != plan.rate()
        || options.window.is_some()
        || options.tail != RenderTail::Natural
    {
        return Err(CHANGED.into());
    }
    if output.try_exists().map_err(|e| e.to_string())? {
        return Err("Choisissez un nouveau nom de fichier. L’original est conservé.".into());
    }
    let trim_gain = gain(plan.trim);
    publish_mix(
        snapshot.revision,
        output,
        options,
        plan.window,
        cancel,
        |writer| {
            let mut left = [0.; OFFLINE_QUANTUM];
            let mut right = left;
            let mut peak = 0.0_f32;
            let stats = process(snapshot, dir, plan, cancel, progress, |i, pair| {
                let n = i as usize % OFFLINE_QUANTUM;
                left[n] = scale(pair[0], trim_gain);
                right[n] = scale(pair[1], trim_gain);
                peak = peak.max(left[n].abs()).max(right[n].abs());
                if n + 1 == OFFLINE_QUANTUM || i + 1 == plan.window.end_frame {
                    writer.write_stereo(&left[..=n], &right[..=n])?;
                }
                Ok(())
            })?;
            if stats.digest != plan.processed || f64::from(peak) > gain(plan.request.ceiling) {
                return Err(CHANGED.into());
            }
            Ok(MixLevel { peak, gain_db: 0. })
        },
    )
}
