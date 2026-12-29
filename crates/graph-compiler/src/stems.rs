//! One offline graph, multiple synchronized, lossless master contributions.
use super::{
    EXPORT_ID, RenderOptions, RenderWindow, cancelled, compile_delivery, delivery::Delivery,
    render_blocks,
};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use studio_audio_engine::AudioEngine;
use studio_domain::{ConnectionId, PortId, ProjectDocument, ProjectSnapshot, Track};
use studio_media::{Dither, WavEncoding, WavStreamWriter};

const INDEX: &str = "stems.json";

fn direct_outputs(document: &ProjectDocument) -> impl Iterator<Item = &Track> {
    let active = document.audible_connections();
    document
        .routing()
        .connections()
        .iter()
        .filter_map(move |route| {
            let ConnectionId::Main(track) = route.id() else {
                return None;
            };
            if route.destination() != PortId::MasterInput
                || !active.contains(&route.id())
                || document.effective_track_mute(track)
            {
                return None;
            }
            document.track(track)
        })
}

/// Count active main routes into master. Silence within the chosen window
/// never changes this count. A shared return contributes its own single file.
pub fn stem_count(document: &ProjectDocument) -> usize {
    direct_outputs(document).count()
}

struct Stem<'a> {
    track: &'a Track,
    file: String,
}

fn outputs(document: &ProjectDocument) -> Vec<Stem<'_>> {
    let mut tracks: Vec<_> = direct_outputs(document).collect();
    // Match RoutingProgram's summation order, independent of visual order.
    tracks.sort_unstable_by_key(|track| track.id().get());
    tracks
        .into_iter()
        .enumerate()
        .map(|(index, track)| {
            let mut label = String::new();
            for ch in track.name().chars() {
                if label.len() >= 48 {
                    break;
                }
                if ch.is_ascii_alphanumeric() {
                    label.push(ch);
                } else if !label.is_empty() && !label.ends_with('-') {
                    label.push('-');
                }
            }
            let label = label.trim_end_matches('-');
            let label = if label.is_empty() { "piste" } else { label };
            let file = format!("{:02}-{}-{label}.wav", index + 1, track.id().get());
            Stem { track, file }
        })
        .collect()
}

fn index_bytes(
    snapshot: &ProjectSnapshot,
    stems: &[Stem<'_>],
    window: RenderWindow,
    rate: u32,
    mix_rate: u32,
) -> Result<Vec<u8>, String> {
    let files: Vec<_> = stems
        .iter()
        .map(|stem| {
            serde_json::json!({
                "id": stem.track.id().get().to_string(),
                "name": stem.track.name(),
                "kind": stem.track.kind(),
                "file": stem.file,
            })
        })
        .collect();
    serde_json::to_vec_pretty(&serde_json::json!({
        "version": 1,
        "project_id": snapshot.document.id().get().to_string(),
        "revision": snapshot.revision.0.to_string(),
        "sample_rate": rate,
        "mix_rate": mix_rate,
        "start_frame": window.start_frame,
        "end_frame": window.end_frame,
        "channels": 2,
        "encoding": "float32",
        "dither": false,
        "stems": files,
    }))
    .map_err(|e| e.to_string())
}

fn required_bytes(frames: u64, count: usize, index_size: usize) -> Result<u64, String> {
    // The pinned stereo extensible WAV header is 68 bytes. Publication
    // renames the entire directory on the same volume, with no second copy.
    frames
        .checked_mul(8)
        .and_then(|n| n.checked_add(68))
        .and_then(|n| n.checked_mul(count as u64))
        .and_then(|n| n.checked_add(index_size as u64))
        .ok_or_else(|| "Taille des pistes exportées hors limites".into())
}

fn destination(output: &Path) -> Result<(PathBuf, File), String> {
    if output.file_name().is_none() || output.components().any(|c| c == Component::ParentDir) {
        return Err("Nom de dossier d’export invalide".into());
    }
    let absolute = std::path::absolute(output).map_err(|e| e.to_string())?;
    let parent = absolute.parent().ok_or("Dossier parent absent")?;
    for ancestor in parent.ancestors() {
        if !fs::symlink_metadata(ancestor)
            .map_err(|e| e.to_string())?
            .is_dir()
        {
            return Err("Dossier d’export traversant un lien ou un fichier".into());
        }
    }
    match fs::symlink_metadata(&absolute) {
        Ok(_) => return Err("Destination existante, choisir un nouveau dossier".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let directory = open_directory(parent)?;
    Ok((absolute, directory))
}

fn open_directory(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| e.to_string())
}

// Keep cleanup limited to what this job created. An existing collision must
// neither be opened for writing nor be removed by a failed second exporter.
struct Stage {
    path: PathBuf,
    handle: File,
    files: Vec<PathBuf>,
    published: bool,
}

impl Stage {
    fn create(output: &Path) -> Result<Self, String> {
        let path = output.with_file_name(format!(
            ".studio-stems-{}-{}.partial",
            std::process::id(),
            EXPORT_ID.fetch_add(1, Ordering::Relaxed),
        ));
        if path == output {
            return Err("Nom temporaire réservé à l’export".into());
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| e.to_string())?;
        let handle = open_directory(&path).inspect_err(|_| {
            let _ = fs::remove_dir(&path);
        })?;
        Ok(Self {
            path,
            handle,
            files: Vec::new(),
            published: false,
        })
    }

    fn owns_directory(&self) -> bool {
        match (self.handle.metadata(), fs::symlink_metadata(&self.path)) {
            (Ok(owned), Ok(current)) => {
                owned.dev() == current.dev() && owned.ino() == current.ino()
            }
            _ => false,
        }
    }

    fn writer(&mut self, stem: &Stem<'_>, rate: u32) -> Result<WavStreamWriter, String> {
        let path = self.path.join(&stem.file);
        let writer = WavStreamWriter::create_new_with_options(
            &path,
            rate,
            WavEncoding::Float32,
            Dither::None,
        )?;
        self.files.push(path);
        Ok(writer)
    }

    fn finish(
        mut self,
        parent: &File,
        output: &Path,
        index: &[u8],
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        if !self.owns_directory() {
            return Err("Le dossier temporaire a changé pendant l’export".into());
        }
        let path = self.path.join(INDEX);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| e.to_string())?;
        self.files.push(path);
        file.write_all(index)
            .and_then(|_| file.sync_all())
            .and_then(|_| self.handle.sync_all())
            .map_err(|e| e.to_string())?;
        let basename = |path: &Path| {
            CString::new(path.file_name().ok_or("Nom d’export absent")?.as_bytes())
                .map_err(|_| "Nom d’export invalide")
        };
        let source = basename(&self.path)?;
        let target = basename(output)?;
        cancelled(cancel)?;
        // SAFETY: both single-component names and the parent descriptor
        // remain live. RENAME_NOREPLACE also protects an empty directory
        // created after the initial collision check, without a racy fallback.
        let result = unsafe {
            libc::renameat2(
                parent.as_raw_fd(),
                source.as_ptr(),
                parent.as_raw_fd(),
                target.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result != 0 {
            return Err(format!(
                "Publication du dossier impossible, {}",
                std::io::Error::last_os_error()
            ));
        }
        self.published = true;
        parent
            .sync_all()
            .map_err(|e| format!("Dossier publié, synchronisation du parent impossible, {e}"))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published && self.owns_directory() {
            for path in &self.files {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_dir(&self.path);
        }
    }
}

/// Export one float32 stereo WAV per active main into master, in a new
/// directory. Rate, range, tail and progress use the mix export clock.
/// Encoding and dither are forced to lossless float and no noise.
pub fn render_stems(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    options: &RenderOptions,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<usize, String> {
    render_stems_at_rate(
        snapshot,
        dir,
        output,
        options.sample_rate,
        options,
        cancel,
        progress,
    )
}

/// Keep every stem on the same timeline and share a single conversion table.
pub fn render_stems_at_rate(
    snapshot: &ProjectSnapshot,
    dir: &Path,
    output: &Path,
    mix_rate: u32,
    options: &RenderOptions,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<usize, String> {
    cancelled(cancel)?;
    let options = RenderOptions {
        encoding: WavEncoding::Float32,
        dither: Dither::None,
        ..*options
    };
    options.validate()?;
    let (output, parent) = destination(output)?;
    progress(0, 0);
    let stems = outputs(&snapshot.document);
    let plan = compile_delivery(snapshot, dir, mix_rate, &options, stems.len(), cancel)?;
    let window = options.span(&plan)?;
    let delivery = Delivery::new(mix_rate, options.sample_rate, window, cancel)?;
    if stems.is_empty() {
        return Err("Aucune sortie principale active vers le master".into());
    }
    let index = index_bytes(snapshot, &stems, window, options.sample_rate, mix_rate)?;
    let frames = window.end_frame - window.start_frame;
    studio_media::check_storage(&parent, required_bytes(frames, stems.len(), index.len())?)?;
    cancelled(cancel)?;
    let mut stage = Stage::create(&output)?;
    let mut writers = Vec::with_capacity(stems.len());
    for stem in &stems {
        cancelled(cancel)?;
        writers.push((stage.writer(stem, options.sample_rate)?, delivery.stream()));
    }
    render_blocks(
        AudioEngine::for_stem_render(plan),
        delivery.input,
        cancel,
        delivery.progress(progress),
        |engine, first, left, _| {
            let mut contributions = engine.master_contributions();
            for ((writer, stream), stem) in writers.iter_mut().zip(&stems) {
                let (id, l, r) = contributions.next().ok_or("Sortie manquante du master")?;
                if id != stem.track.id().get()
                    || l.len() != first + left.len()
                    || r.len() != l.len()
                {
                    return Err("Sortie du master incohérente".into());
                }
                stream.push(&l[first..], &r[first..], |l, r| writer.write_stereo(l, r))?;
            }
            if contributions.next().is_some() {
                return Err("Sortie supplémentaire du master".into());
            }
            Ok(())
        },
    )?;
    for (writer, stream) in writers {
        cancelled(cancel)?;
        stream.finish()?;
        if writer.finish()? != frames {
            return Err("Longueur de piste exportée incohérente".into());
        }
    }
    stage.finish(&parent, &output, &index, cancel)?;
    Ok(stems.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admits_the_complete_bundle_not_one_wav() {
        assert_eq!(
            required_bytes(128, 64, 250).unwrap(),
            (128 * 8 + 68) * 64 + 250
        );
        assert!(required_bytes(u64::MAX, 2, 0).is_err());
    }
}
