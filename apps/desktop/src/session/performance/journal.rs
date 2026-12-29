//! A single replaceable checkpoint per project, always owned by a worker.
//! The durable project journal is handled independently by the controller.
use super::{BeatTime, ClipId, PerformancePort, Region, TrackId};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant};
const MAX_FILE: u64 = 1024 * 1024;
const NAME: &str = ".studio-scene-take.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Draft {
    version: u32,
    project: u64,
    pub revision: u64,
    pub passes: Vec<Vec<Region>>,
    pub warning: String,
}
impl Draft {
    fn from_port(port: &PerformancePort, context: Context, warning: String) -> Self {
        let to_time = |frame| BeatTime::from_frames(frame, context.rate, context.tempo);
        Self {
            version: 1,
            project: context.project,
            revision: context.revision,
            warning,
            passes: port
                .passes()
                .iter()
                .filter(|pass| !pass.is_empty())
                .map(|pass| {
                    pass.iter()
                        .map(|r| Region {
                            track: TrackId::new(r.track),
                            clip: r.clip.map(ClipId::new),
                            start: to_time(r.start),
                            end: to_time(r.end),
                            phase: to_time(i64::try_from(r.phase).unwrap_or(i64::MAX)),
                            enabled: true,
                        })
                        .collect()
                })
                .collect(),
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Context {
    pub project: u64,
    pub revision: u64,
    pub tempo: u32,
    pub rate: u32,
}
pub(super) struct Review {
    pub draft: Draft,
    pub saved: Option<Arc<[u8]>>,
}
pub(super) enum Operation {
    Capture(Box<PerformancePort>, Context),
    Recover(u64),
    Clear(Option<Arc<[u8]>>),
}
pub(super) struct Reply {
    pub port: Option<PerformancePort>,
    pub result: Result<Option<Review>, String>,
}
#[derive(Default)]
struct Signal {
    stop: AtomicBool,
    armed: AtomicBool,
    count: AtomicUsize,
}
pub(super) struct Worker {
    signal: Arc<Signal>,
    pub recording: bool,
    rx: mpsc::Receiver<Reply>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Worker {
    pub fn start(dir: PathBuf, operation: Operation) -> Result<Self, String> {
        let signal = Arc::new(Signal::default());
        let control = signal.clone();
        let recording = matches!(operation, Operation::Capture(..));
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("studio-scene-take".into())
            .spawn(move || {
                let path = dir.join(NAME);
                let reply = match operation {
                    Operation::Capture(mut port, context) => {
                        let result = capture(&path, &mut port, context, &control);
                        Reply {
                            port: Some(*port),
                            result,
                        }
                    }
                    Operation::Recover(project) => Reply {
                        port: None,
                        result: recover(&path, project).map(Some),
                    },
                    Operation::Clear(expected) => Reply {
                        port: None,
                        result: clear(&path, expected.as_deref()).map(|_| None),
                    },
                };
                let _ = tx.send(reply);
            })
            .map_err(|e| format!("Journal des scènes indisponible · {e}"))?;
        Ok(Self {
            signal,
            recording,
            rx,
        })
    }
    pub fn stop(&self) {
        self.signal.stop.store(true, Ordering::Release)
    }
    pub fn count(&self) -> usize {
        self.signal.count.load(Ordering::Acquire)
    }
    pub fn armed(&self) -> bool {
        self.signal.armed.load(Ordering::Acquire)
    }
    pub fn poll(&self) -> Option<Reply> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Reply {
                port: None,
                result: Err("Service de prise interrompu".into()),
            }),
        }
    }
}

fn capture(
    path: &Path,
    port: &mut PerformancePort,
    context: Context,
    signal: &Signal,
) -> Result<Option<Review>, String> {
    if path.try_exists().map_err(|e| e.to_string())? {
        return Err("Une prise existe déjà. Choisir Récupérer avant d’armer.".into());
    }
    if signal.stop.load(Ordering::Acquire) {
        return Err("Armement annulé".into());
    }
    port.arm()?;
    signal.armed.store(true, Ordering::Release);
    let mut last = None;
    let mut stop = None;
    let mut saved = None;
    let mut issue = String::new();
    loop {
        if stop.is_none() && (signal.stop.load(Ordering::Acquire) || port.fault().is_some()) {
            port.stop();
            stop = Some(Instant::now());
        }
        let finished = port.poll();
        signal.count.store(port.regions_count(), Ordering::Release);
        if finished {
            break;
        }
        if stop.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
            issue =
                "Arrêt sans confirmation du moteur. Seuls les blocs reçus sont disponibles.".into();
            break;
        }
        if port.regions_count() > 0
            && stop.is_none()
            && last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1))
        {
            let partial = Draft::from_port(
                port,
                context,
                "Prise interrompue. Vérifier la dernière passe récupérée.".into(),
            );
            match publish(path, &partial, saved.as_deref()) {
                Ok(bytes) => saved = Some(Arc::from(bytes)),
                Err(e) => {
                    issue = format!("Journal indisponible · {e}");
                    port.stop();
                    stop = Some(Instant::now());
                }
            }
            last = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(6));
    }
    if let Some(e) = port.fault() {
        issue = format!("Prise partielle · {e}. {issue}");
    }
    if port.regions_count() == 0 {
        return Err(if issue.is_empty() {
            "Aucun lancement ou Stop enregistré".into()
        } else {
            issue
        });
    }
    let mut draft = Draft::from_port(port, context, issue);
    match publish(path, &draft, saved.as_deref()) {
        Ok(bytes) => saved = Some(Arc::from(bytes)),
        Err(e) => {
            draft.warning = format!(
                "{} Dernière version en mémoire uniquement · {e}",
                draft.warning
            )
        }
    }
    Ok(Some(Review { draft, saved }))
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    // Linux O_NOFOLLOW | O_NONBLOCK. Do not follow a replacement symlink or
    // block the worker opening a FIFO in a project supplied by another user.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0o400000 | 0o4000)
        .open(path)
        .map_err(|e| format!("Prise introuvable · {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err("Format du journal de scènes invalide".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("Journal de scènes trop volumineux".into());
    }
    Ok(bytes)
}
fn recover(path: &Path, project: u64) -> Result<Review, String> {
    let bytes = read(path)?;
    let draft: Draft =
        serde_json::from_slice(&bytes).map_err(|e| format!("Journal de scènes invalide · {e}"))?;
    if draft.version != 1
        || draft.project != project
        || draft.passes.is_empty()
        || draft.passes.len() > 256
        || draft.passes.iter().any(Vec::is_empty)
        || draft.passes.iter().map(Vec::len).sum::<usize>() > studio_domain::MAX_PERFORMANCE_REGIONS
    {
        return Err("Journal invalide ou appartenant à un autre projet".into());
    }
    Ok(Review {
        draft,
        saved: Some(Arc::from(bytes)),
    })
}
fn sync_dir(path: &Path) -> Result<(), String> {
    File::open(path.parent().ok_or("Dossier de projet absent")?)
        .and_then(|d| d.sync_all())
        .map_err(|e| e.to_string())
}
fn check_owned(path: &Path, expected: &[u8]) -> Result<(), String> {
    if read(path)? != expected {
        return Err("Journal modifié par une autre session".into());
    }
    Ok(())
}
fn clear(path: &Path, expected: Option<&[u8]>) -> Result<(), String> {
    if let Some(expected) = expected {
        check_owned(path, expected)?;
        fs::remove_file(path).map_err(|e| e.to_string())?;
        sync_dir(path)?;
    }
    Ok(())
}
fn publish(path: &Path, draft: &Draft, expected: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(draft).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("Prise trop volumineuse".into());
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("{}-{nonce}.new", std::process::id()));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .map_err(|e| e.to_string())?;
        if let Some(expected) = expected {
            check_owned(path, expected)?;
            fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        } else {
            fs::hard_link(&tmp, path).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result?;
    sync_dir(path)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreign_invalid_and_modified_journals_are_never_overwritten_or_removed() {
        let root = std::env::temp_dir().join(format!("studio-take-disk-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join(NAME);
        let draft = Draft {
            version: 1,
            project: 7,
            revision: 0,
            passes: vec![vec![Region {
                track: TrackId::new(1),
                start: BeatTime::ZERO,
                end: BeatTime::from_ticks(1),
                phase: BeatTime::ZERO,
                clip: None,
                enabled: true,
            }]],
            warning: String::new(),
        };
        let owned = publish(&path, &draft, None).unwrap();
        assert!(recover(&path, 7).is_ok());
        assert!(recover(&path, 8).is_err());
        assert!(publish(&path, &draft, None).is_err());
        fs::write(&path, b"truncated").unwrap();
        assert!(recover(&path, 7).is_err());
        assert!(publish(&path, &draft, Some(&owned)).is_err());
        assert!(clear(&path, Some(&owned)).is_err());
        assert_eq!(read(&path).unwrap(), b"truncated");
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&root).unwrap();
    }
}
