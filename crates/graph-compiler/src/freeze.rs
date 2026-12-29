//! An independent plan never reads live inputs. Strip the latency of the
//! original chain once at render time. Faders, sends and buses remain live.
use super::*;
use studio_domain::{MediaAsset, TrackId};
pub fn freeze_track(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    track: TrackId,
    rate: u32,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
    publish: impl FnOnce(&Path) -> Result<MediaAsset, String>,
) -> Result<MediaAsset, String> {
    snapshot
        .document
        .validate_freeze(track)
        .map_err(|e| e.to_string())?;
    let plan = compile_with_cancel(snapshot, dir, rate, EngineEpoch(1), cancel)?;
    let latency = plan
        .track_latency_frames(track.get())
        .ok_or("Piste absente")?
        .1;
    let length = plan
        .freeze_frames(track.get())
        .ok_or("Piste sans source à geler")?;
    if length == 0 || length > 3600 * u64::from(rate) {
        return Err("Durée de gel vide ou supérieure à une heure avec la fin des effets".into());
    }
    let temp = dir.join(format!(
        ".studio-freeze-{}-{}-{}.partial",
        std::process::id(),
        snapshot.revision.0,
        EXPORT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut writer = WavStreamWriter::create_new_with_options(
        &temp,
        rate,
        studio_media::WavEncoding::Float32,
        studio_media::Dither::None,
    )?;
    let result = (|| {
        writer.check_storage(length)?;
        // The repository validates and publishes a second inode from this one.
        studio_media::check_storage(
            &std::fs::File::open(dir).map_err(|e| e.to_string())?,
            length * 16 + 8192,
        )?;
        let start_frame = u64::from(latency);
        render_blocks(
            AudioEngine::new(plan),
            RenderWindow {
                start_frame,
                end_frame: start_frame + length,
            },
            cancel,
            progress,
            |engine, first, left, _| {
                let (l, r) = engine
                    .track_before_fader(track.get(), first + left.len())
                    .ok_or("Sortie avant fader indisponible")?;
                writer.write_stereo(&l[first..], &r[first..])
            },
        )?;
        writer.finish()?;
        cancelled(cancel)?;
        let asset = publish(&temp)?;
        if asset.frames().0 != length || asset.sample_rate() != rate || asset.channels() != 2 {
            return Err("Reçu de gel incompatible".into());
        }
        Ok(asset)
    })();
    let cleanup = std::fs::remove_file(temp);
    if result.is_ok() {
        cleanup.map_err(|e| e.to_string())?;
    }
    result
}
