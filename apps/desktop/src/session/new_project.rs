//! Project creation uses the same generation and admission barriers as Open.
use super::*;
use serde::Deserialize;
use studio_application::SaveReceipt;
use studio_domain::ProjectSnapshot;
use studio_project_store::DirectoryRepository;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewProject {
    session: String,
    revision: String,
    parent: String,
    name: String,
    #[serde(default, rename = "skipSave")]
    skip_save: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmedOpen {
    session: String,
    revision: String,
    dir: String,
    #[serde(rename = "skipSave")]
    skip_save: bool,
}

impl Session {
    pub(super) fn request_open_confirmed(&mut self, target: &str) -> Result<(), String> {
        if target.len() > 16_384 || !target.trim_start().starts_with('{') {
            return Err("Objet de confirmation d’ouverture invalide".into());
        }
        let request: ConfirmedOpen = serde_json::from_str(target)
            .map_err(|_| "Options de confirmation d’ouverture invalides")?;
        if !request.skip_save
            || request.session != self.generation.to_string()
            || request.revision != self.document_revision().to_string()
        {
            return Err("Confirmation périmée ou absente. Relancez l’ouverture du projet.".into());
        }
        let dir = PathBuf::from(&request.dir);
        if !dir.is_absolute()
            || request.dir.starts_with("//")
            || request.dir.chars().any(char::is_control)
            || request.dir.len() >= 4096
            || dir
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err("Dossier projet local absolu sans traversée requis".into());
        }
        self.begin_project_change(
            Task::Open {
                dir: dir.clone(),
                allow_missing: false,
            },
            Intent::Open {
                dir,
                skip_save: true,
            },
        )
    }

    pub(super) fn request_new_project(&mut self, target: &str) -> Result<(), String> {
        if target.len() > 16_384 || !target.trim_start().starts_with('{') {
            return Err("Objet de création de projet invalide".into());
        }
        let request: NewProject = serde_json::from_str(target)
            .map_err(|e| format!("Options du nouveau projet invalides ({e})"))?;
        if request.session != self.generation.to_string()
            || request.revision != self.document_revision().to_string()
        {
            return Err("Projet modifié depuis l’ouverture du dialogue. Rouvrez-le.".into());
        }
        let parent = PathBuf::from(request.parent);
        let dir = DirectoryRepository::new_project_destination(&parent, &request.name)
            .map_err(|e| e.to_string())?;
        self.begin_project_change(
            Task::CreateProject {
                parent,
                name: request.name,
                previous_id: self.controller.snapshot().document.id(),
                identity: Box::new(LinuxProjectIdentity),
            },
            Intent::CreateProject {
                dir,
                skip_save: request.skip_save,
            },
        )
    }

    pub(super) fn accept_created_project(
        &mut self,
        dir: PathBuf,
        snapshot: ProjectSnapshot,
        receipt: SaveReceipt,
    ) -> Result<(PathBuf, Waveforms), String> {
        let document = &snapshot.document;
        if !receipt.durable
            || receipt.manifest_path != dir.join("project.json")
            || receipt.revision != snapshot.revision
            || snapshot.revision != ProjectRevision(0)
            || dir.file_name().and_then(|n| n.to_str()) != Some(document.name())
            || document.id() == self.controller.snapshot().document.id()
            || !document.tracks().is_empty()
            || !document.assets().is_empty()
        {
            return Err("Création durable non confirmée. Projet actuel conservé.".into());
        }
        self.controller = ProjectController::from_snapshot(snapshot).map_err(|e| e.to_string())?;
        self.dirty = false;
        self.loaded_revision = None;
        self.saved_revision = Some(receipt.revision);
        self.journal_revision = None;
        self.status = format!("Nouveau projet enregistré dans {}", dir.display());
        Ok((dir, Waveforms::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use studio_project_worker::{JobContext, WorkerServices};

    struct NoIo;
    impl WorkerServices for NoIo {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("I/O simulée".into())
        }
    }

    fn session() -> Session {
        Session::new("source".into(), ProjectWorker::with_services(NoIo))
    }

    fn request(s: &Session) -> serde_json::Value {
        json!({
            "session": s.generation.to_string(), "revision": s.document_revision().to_string(),
            "parent": "/projets", "name": "Première session"
        })
    }

    fn open_request(s: &Session, dir: &std::path::Path) -> serde_json::Value {
        json!({
            "session": s.generation.to_string(), "revision": s.document_revision().to_string(),
            "dir": dir, "skipSave": true,
        })
    }

    #[test]
    fn opening_without_save_requires_explicit_current_scope() {
        let mut s = session();
        s.dirty = true;
        let path = std::path::Path::new("/projets/Partie deux");
        let request = open_request(&s, path);
        for (key, value) in [
            ("session", json!("0")),
            ("revision", json!("1")),
            ("skipSave", json!(false)),
            ("skipSave", json!("true")),
            ("dir", json!("/a/../b")),
            ("dir", json!("file:///projets")),
            ("dir", json!("relatif")),
            ("unexpected", json!(true)),
        ] {
            let mut invalid = request.clone();
            invalid[key] = value;
            assert!(
                s.dispatch("project.openConfirmed", &invalid.to_string(), 0.0, 0.0)
                    .is_err()
            );
        }
        assert!(
            s.dispatch("project.open", path.to_str().unwrap(), 0.0, 0.0)
                .is_err()
        );
        assert!(s.jobs.is_empty() && s.dirty && !s.opening);
        assert_eq!(s.generation, 1);
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "studio-project-session-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn drain(s: &mut Session) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let closing = s.closing;
        s.closing = true; // Keep hardware out of the disk/session integration test.
        while s.busy {
            s.poll();
            assert!(std::time::Instant::now() < deadline, "session timeout");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        s.closing = closing;
    }

    #[test]
    fn relative_project_paths_can_be_bookmarked_only_after_a_durable_receipt() {
        let relative = PathBuf::from("Projet test");
        assert_eq!(
            Session::startup_path(relative.clone()),
            std::env::current_dir().unwrap().join(relative)
        );
        let root = Fixture::new();
        let mut session = Session::start_project(root.0.join("Nouveau"));
        drain(&mut session);
        assert!(!session.can_bookmark());
        session.dispatch("project.save", "", 0., 0.).unwrap();
        drain(&mut session);
        assert!(session.can_bookmark(), "{}", session.status);
    }

    #[test]
    fn exclusive_startup_prevents_placeholder_writes_and_allows_a_different_new_project() {
        let root = Fixture::new();
        let dir = root.0.join("Travail");
        let mut first = Session::start_project(dir.clone());
        drain(&mut first);
        assert!(first.creation_error.is_none());
        let mut other = Session::start_project(dir.clone());
        drain(&mut other);
        assert!(
            other.status.contains("Projet déjà ouvert"),
            "{}",
            other.status
        );
        let projection: serde_json::Value = serde_json::from_str(&other.projection()).unwrap();
        assert_eq!(projection["dir"], "");
        for command in ["project.save", "transport.tempo", "project.import"] {
            assert!(other.dispatch(command, "", 122.0, 0.0).is_err());
        }
        assert!(other.jobs.is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

        let mut new = request(&other);
        new["parent"] = json!(root.0);
        other
            .dispatch("project.new", &new.to_string(), 0.0, 0.0)
            .unwrap();
        drain(&mut other);
        assert!(other.creation_error.is_none(), "{}", other.status);
        assert_eq!(other.dir, root.0.join("Première session"));
        assert!(ProjectLease::acquire(&other.dir, false, None).is_err());
        other.request_open(other.dir.join("."), false).unwrap();
        drain(&mut other);
        assert_eq!(other.status, "Projet ouvert");
        assert!(ProjectLease::acquire(&other.dir, false, None).is_err());
        first.dispatch("project.save", "", 0.0, 0.0).unwrap();
        first.dispatch("project.close", "", 0.0, 0.0).unwrap();
        assert!(ProjectLease::acquire(&dir, false, None).is_err());
        drain(&mut first);
        assert!(dir.join("project.json").is_file());
        drop(first);
        let old_dir = other.dir.clone();
        other.request_open(dir.clone(), false).unwrap();
        drain(&mut other);
        assert_eq!(other.dir, dir);
        assert!(ProjectLease::acquire(&old_dir, false, None).is_ok());
        assert!(ProjectLease::acquire(&dir, false, None).is_err());
    }

    #[test]
    fn confirmed_open_keeps_dirty_project_history_and_lock_until_success() {
        let root = Fixture::new();
        let dir = root.0.join("Mix");
        let target = root.0.join("Autre");
        let mut holder = Session::start_project(target.clone());
        drain(&mut holder);
        holder.dispatch("project.save", "", 0.0, 0.0).unwrap();
        drain(&mut holder);
        let mut s = Session::start_project(dir.clone());
        drain(&mut s);
        s.dispatch("transport.tempo", "", 122.0, 0.0).unwrap();
        drain(&mut s);
        let before = s.controller.snapshot().clone();
        let old = open_request(&s, &target).to_string();
        s.dispatch("project.openConfirmed", &old, 0.0, 0.0).unwrap();
        drain(&mut s);
        assert!(s.status.contains("Projet déjà ouvert"));
        assert!(s.dirty && s.controller.can_undo());
        assert_eq!(s.controller.snapshot(), &before);
        assert_eq!(s.dir, dir);
        assert!(ProjectLease::acquire(&dir, false, None).is_err());
        assert!(s.dispatch("project.openConfirmed", &old, 0.0, 0.0).is_err());
        drop(holder);
        let fresh = open_request(&s, &target).to_string();
        s.dispatch("project.openConfirmed", &fresh, 0.0, 0.0)
            .unwrap();
        drain(&mut s);
        assert_eq!(s.dir, target);
        assert!(!s.dirty && !s.controller.can_undo());
        assert!(ProjectLease::acquire(&dir, false, None).is_ok());
        assert!(!dir.join("project.json").exists());
        assert!(dir.join("journal.bin").is_file());
    }

    #[test]
    fn corrupt_startup_and_replaced_path_do_not_admit_overwrite() {
        let root = Fixture::new();
        let path = root.0.join("Mix");
        std::fs::create_dir(&path).unwrap();
        let manifest = path.join("project.json");
        std::fs::write(&manifest, b"broken").unwrap();
        let mut s = Session::start_project(path.clone());
        drain(&mut s);
        assert!(s.creation_error.is_some());
        assert!(s.dispatch("project.save", "", 0.0, 0.0).is_err());
        assert_eq!(std::fs::read(&manifest).unwrap(), b"broken");
        assert!(ProjectLease::acquire(&path, false, None).is_ok());
        let work = root.0.join("Work");
        let mut s = Session::start_project(work.clone());
        drain(&mut s);
        let moved = root.0.join("Moved");
        std::fs::rename(&work, &moved).unwrap();
        std::fs::create_dir(&work).unwrap();
        s.dispatch("project.save", "", 0.0, 0.0).unwrap();
        drain(&mut s);
        assert!(s.status.contains("remplacé"), "{}", s.status);
        assert!(s.dirty && s.saved_revision.is_none());
        assert!(ProjectLease::acquire(&moved, false, None).is_err());
        assert_eq!(std::fs::read_dir(work).unwrap().count(), 0);
    }

    #[test]
    fn new_project_refuses_invalid_or_stale_requests_before_admission() {
        let mut s = session();
        let before = s.controller.snapshot().clone();
        for (key, value) in [
            ("session", json!("2")),
            ("revision", json!("1")),
            ("session", json!(1)),
            ("revision", json!(0)),
            ("parent", json!("relatif")),
            ("parent", json!("file:///projets")),
            ("parent", json!("//serveur/partage")),
            ("parent", json!("/a/../b")),
            ("name", json!("..")),
            ("name", json!("sous/dossier")),
            ("name", json!("   ")),
            ("name", json!("n\u{0}ul")),
            ("name", json!("é".repeat(128))),
            ("overwrite", json!(true)),
            ("skipSave", json!("true")),
            ("skipSave", json!(1)),
            ("skipSave", json!(null)),
        ] {
            let mut payload = request(&s);
            payload[key] = value;
            assert!(
                s.dispatch("project.new", &payload.to_string(), 0.0, 0.0)
                    .is_err()
            );
        }
        for payload in [
            r#"["1","0","/projets","X"]"#,
            r#"{"session":"1","revision":"0","parent":"/projets","name":"X","name":"Y"}"#,
        ] {
            assert!(s.dispatch("project.new", payload, 0.0, 0.0).is_err());
        }
        assert_eq!(s.generation, 1);
        assert!(s.jobs.is_empty() && !s.opening);
        assert_eq!(s.controller.snapshot(), &before);
    }

    #[test]
    fn new_project_obeys_open_barriers_and_failed_creation_retains_state() {
        let mut s = session();
        s.selected = "4".into();
        s.selected_track = "6".into();
        s.saved_revision = Some(ProjectRevision(0));
        s.playing = true;
        let before = s.controller.snapshot().clone();
        let payload = request(&s).to_string();
        s.dirty = true;
        assert!(s.dispatch("project.new", &payload, 0.0, 0.0).is_err());
        let mut skip = request(&s);
        skip["skipSave"] = json!(true);
        let payload = skip.to_string();
        let mut stale = skip;
        stale["revision"] = json!("2");
        assert!(
            s.dispatch("project.new", &stale.to_string(), 0.0, 0.0)
                .is_err()
        );
        assert!(s.request_open("other".into(), false).is_err());
        s.export_active = true;
        assert!(s.dispatch("project.new", &payload, 0.0, 0.0).is_err());
        s.export_active = false;
        s.jobs.insert(88, Intent::Save);
        assert!(s.dispatch("project.new", &payload, 0.0, 0.0).is_err());
        s.jobs.clear();
        assert!(s.playing && !s.opening && s.generation == 1);

        s.dispatch("project.new", &payload, 0.0, 0.0).unwrap();
        assert!(s.opening && s.dirty && !s.playing && s.generation == 2);
        assert!(s.jobs.values().all(|i| matches!(
            i,
            Intent::CreateProject {
                skip_save: true,
                ..
            }
        )));
        let loading = request(&s).to_string();
        assert!(s.dispatch("project.new", &loading, 0.0, 0.0).is_err());
        assert!(s.handle_result(JobResult {
            id: *s.jobs.keys().next().unwrap(),
            tag: s.tag(),
            output: Err("Destination existante".into()),
        }));
        assert!(!s.opening && s.dirty && s.generation == 3);
        assert!(s.dispatch("project.new", &loading, 0.0, 0.0).is_err());
        assert_eq!(s.controller.snapshot(), &before);
        assert_eq!(s.dir, PathBuf::from("source"));
        assert_eq!(s.saved_revision, Some(ProjectRevision(0)));
        assert_eq!(s.selected, "4");
        assert_eq!(s.selected_track, "6");
        assert_eq!(s.status, "Destination existante");
        assert!(!s.engine_status.contains("en cours"));
    }

    #[test]
    fn new_project_adopts_only_an_exclusive_durable_initial_receipt() {
        for (dirty, durable) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut s = session();
            s.dirty = dirty;
            let before = s.controller.snapshot().clone();
            let id = studio_domain::ProjectId::new(if before.document.id().get() == 2 {
                3
            } else {
                2
            });
            s.selected = "2".into();
            s.selected_track = "1".into();
            s.waveforms.insert("old".into(), vec![(0.0, 1.0)]);
            s.journal_revision = Some(ProjectRevision(0));
            s.last_export = "ancien.wav".into();
            let mut payload = request(&s);
            if dirty {
                payload["skipSave"] = json!(true);
            }
            s.dispatch("project.new", &payload.to_string(), 0.0, 0.0)
                .unwrap();
            let dir = PathBuf::from("/projets/Première session");
            let snapshot = ProjectSnapshot {
                document: ProjectDocument::with_id("Première session", id).unwrap(),
                revision: ProjectRevision(0),
            };
            s.closing = true; // Controller contract only. Skip hardware probes.
            assert!(s.handle_result(JobResult {
                id: *s.jobs.keys().next().unwrap(),
                tag: s.tag(),
                output: Ok(JobOutput::ProjectCreated {
                    snapshot: Box::new(snapshot.clone()),
                    receipt: SaveReceipt {
                        durable,
                        revision: ProjectRevision(0),
                        manifest_path: dir.join("project.json"),
                    },
                }),
            }));
            assert!(!s.opening && s.generation == 3);
            assert_eq!(s.dirty, dirty && !durable);
            if durable {
                assert_eq!(s.controller.snapshot(), &snapshot);
                assert!(!s.controller.can_undo() && !s.controller.can_redo());
                assert_eq!(s.dir, dir);
                assert_eq!(s.saved_revision, Some(ProjectRevision(0)));
                assert!(s.journal_revision.is_none() && s.loaded_revision.is_none());
                assert!(s.selected.is_empty() && s.selected_track.is_empty());
                assert!(s.waveforms.is_empty() && s.last_export.is_empty());
            } else {
                assert_eq!(s.controller.snapshot(), &before);
                assert_eq!(s.dir, PathBuf::from("source"));
                assert!(s.saved_revision.is_none());
                assert_eq!(s.journal_revision, Some(ProjectRevision(0)));
                assert_eq!(s.selected, "2");
            }
        }
    }
}
