//! Admission and completion of external media imports. No media I/O on GUI.
use super::*;
use serde::Deserialize;
use studio_application::AudioImportItem;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    sources: Vec<String>,
    start: f64,
    track: Option<String>,
}

/// Strict local URI conversion. Qt URLs stay encoded until this boundary.
/// Raw local paths remain accepted for the existing command line/test callers.
pub(crate) fn local_audio_path(value: &str) -> Result<PathBuf, String> {
    if value.is_empty() || value.len() > 16384 || value.contains('\0') {
        return Err("Chemin audio vide ou hors limites".into());
    }
    let path = if let Some(uri) = value.strip_prefix("file://") {
        let encoded = if uri.starts_with('/') {
            uri
        } else {
            uri.strip_prefix("localhost/")
                .map(|_| &uri["localhost".len()..])
                .ok_or("Seuls les fichiers locaux sont acceptés")?
        };
        if encoded.contains(['?', '#']) {
            return Err("URI fichier mal échappée".into());
        }
        let bytes = encoded.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'%' {
                let hi = bytes.get(at + 1).and_then(|c| (*c as char).to_digit(16));
                let lo = bytes.get(at + 2).and_then(|c| (*c as char).to_digit(16));
                let (Some(hi), Some(lo)) = (hi, lo) else {
                    return Err("URI fichier mal échappée".into());
                };
                decoded.push((hi * 16 + lo) as u8);
                at += 3;
            } else {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
        String::from_utf8(decoded).map_err(|_| "Chemin fichier UTF-8 invalide")?
    } else {
        if value.contains("://") || value.starts_with("file:") {
            return Err("Seuls les fichiers locaux sont acceptés".into());
        }
        value.to_owned()
    };
    if path.len() > 4096 || path.contains('\0') || path.starts_with("//") {
        return Err("Chemin audio local hors limites".into());
    }
    let path = PathBuf::from(path);
    if studio_media::AudioImportFormat::from_path(&path).is_none() {
        return Err("Choisir un fichier WAV, MP3 ou FLAC".into());
    }
    Ok(path)
}

impl Session {
    pub(super) fn publish_estimate(&mut self, estimate: studio_project_worker::ImportEstimate) {
        let existing =
            studio_project_worker::existing_decoded_bytes(&self.controller.snapshot().document);
        let decoded = existing.saturating_add(estimate.decoded_bytes);
        let insufficient = estimate
            .available_bytes
            .is_some_and(|n| n < estimate.peak_bytes);
        self.import_estimate = serde_json::json!({
            "files":estimate.files,
            "unknown":estimate.unknown_durations,
            "permanent":estimate.permanent_bytes,
            "peak":estimate.peak_bytes,
            "decoded":decoded,
            "available":estimate.available_bytes,
            "reason": if insufficient { "Espace libre insuffisant sur le volume du projet." }
                else if !estimate.decoded_upper_bound && decoded>studio_domain::MAX_PROJECT_DECODED_BYTES { "Budget cumulé des médias du projet dépassé." }
                else { "" }
        }).to_string();
        self.status = "Estimation prête · aucune copie effectuée".into();
    }

    pub(super) fn request_audio_files(&mut self, json: &str, estimate: bool) -> Result<(), String> {
        if self.import_job.is_some() {
            return Err("Un import est déjà en cours".into());
        }
        self.import_estimate.clear();
        if json.len() > 512 * 1024 {
            return Err("Lot audio hors limites".into());
        }
        let request: Request =
            serde_json::from_str(json).map_err(|_| "Demande d’import audio invalide")?;
        if request.session != self.generation.to_string()
            || request.revision != self.controller.snapshot().revision.0.to_string()
        {
            return Err("Projet modifié pendant le dépôt ; recommencer le geste".into());
        }
        if request.sources.is_empty() || request.sources.len() > 16 {
            return Err("Choisir de un à seize fichiers WAV, MP3 ou FLAC".into());
        }
        let track = request
            .track
            .map(|id| {
                id.parse::<u64>()
                    .map(TrackId::new)
                    .map_err(|_| "Identité piste invalide")
            })
            .transpose()?;
        if let Some(track) = track
            && self
                .controller
                .snapshot()
                .document
                .track(track)
                .map(|t| t.kind())
                != Some(studio_domain::TrackKind::Audio)
        {
            return Err("Déposer sur une piste Audio ou dans une zone vide".into());
        }
        let start = beat(request.start)?;
        let sources = request
            .sources
            .iter()
            .map(|s| local_audio_path(s))
            .collect::<Result<Vec<_>, _>>()?;
        let admission = self.reserve()?;
        let dir = self.dir.clone();
        let document = &self.controller.snapshot().document;
        let task = if track.is_some() {
            Task::TrackAudioBatch {
                dir,
                sources,
                existing_decoded_bytes: studio_project_worker::existing_decoded_bytes(document),
                known_hashes: document
                    .assets()
                    .iter()
                    .map(|a| a.hash().to_owned())
                    .collect(),
                estimate,
            }
        } else if estimate {
            Task::EstimateAudioImport { dir, sources }
        } else {
            Task::ImportAudioBatch {
                dir,
                sources,
                existing_decoded_bytes: studio_project_worker::existing_decoded_bytes(document),
            }
        };
        let intent = if estimate {
            Intent::EstimateFiles
        } else {
            Intent::ImportFiles { start, track }
        };
        self.import_job = Some(self.queue(admission, self.tag(), task, intent)?);
        self.status = if estimate {
            "Estimation de l’espace nécessaire…"
        } else {
            "Import en cours, les fichiers d’origine sont préservés"
        }
        .into();
        Ok(())
    }

    pub(super) fn accept_audio_files(
        &mut self,
        files: Vec<studio_project_worker::ImportedSample>,
        start: BeatTime,
        track: Option<TrackId>,
    ) -> bool {
        let admission = match self.reserve() {
            Ok(a) => a,
            Err(e) => {
                self.status = e;
                return false;
            }
        };
        let items = files
            .iter()
            .map(|f| AudioImportItem {
                asset: f.asset.clone(),
                name: f.name.clone(),
            })
            .collect();
        if let Err(e) = self.controller.execute(EditCommand::ImportAudioBatch {
            items,
            track,
            start,
        }) {
            self.status = e.to_string();
            return false;
        }
        for file in files {
            self.waveforms
                .insert(file.asset.hash().to_owned(), file.waveform);
        }
        self.advance_media_generation();
        self.selected = self
            .controller
            .snapshot()
            .document
            .clips()
            .last()
            .map(|c| c.id().get().to_string())
            .unwrap_or_default();
        if let Err(e) = self.queue_update(admission) {
            self.status = e;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_local_urls_preserve_names_and_refuse_remote_or_malformed_inputs() {
        for source in [
            "file:///tmp/%C3%A9t%C3%A9%20%23%3F.MP3",
            "file://localhost/tmp/%C3%A9t%C3%A9%20%23%3F.MP3",
        ] {
            assert_eq!(
                local_audio_path(source).unwrap(),
                PathBuf::from("/tmp/été #?.MP3")
            );
        }
        assert_eq!(
            local_audio_path("local%name.wav").unwrap(),
            PathBuf::from("local%name.wav")
        );
        assert_eq!(
            local_audio_path("file://localhost/tmp/%C3%A9t%C3%A9%20%231.FlAc").unwrap(),
            PathBuf::from("/tmp/été #1.FlAc")
        );
        for source in [
            "file://server/tmp/a.flac",
            "https://x/a.flac",
            "file:///tmp/a.flac?x=1",
            "file:///tmp/a.flac.m3u",
            "file:///tmp/a.oga",
            "file://server/tmp/a.mp3",
            "https://x/a.mp3",
            "file:///tmp/%00.mp3",
            "file:///tmp/%ff.mp3",
            "file:///tmp/%.mp3",
            "file:///tmp/%0g.mp3",
            "file:///tmp/a.mp3?x=1",
            "file:///tmp/a.mp3#x",
            "file:relative.mp3",
            "file:////server/a.mp3",
            "/tmp/a.exe",
        ] {
            assert!(local_audio_path(source).is_err(), "{source}");
        }
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use studio_project_worker::{ImportedSample, JobContext, WorkerServices};
    struct NoIo;
    impl WorkerServices for NoIo {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("controlled worker".into())
        }
    }
    fn session() -> Session {
        Session::new(
            "import-admission-fixture".into(),
            ProjectWorker::with_services(NoIo),
        )
    }
    fn file() -> ImportedSample {
        ImportedSample {
            asset: studio_domain::MediaAsset::new(
                studio_domain::AssetId::new(0),
                "a".repeat(64),
                format!("media/{}.wav", "a".repeat(64)),
                48000,
                2,
                studio_realtime_contracts::SourceFrame(12000),
            )
            .unwrap(),
            name: "MP3".into(),
            waveform: vec![(0., 0.5)],
        }
    }
    #[test]
    fn flac_batches_and_sampler_use_the_real_worker_and_one_edit_per_success() {
        use std::{
            fs,
            process::Command,
            time::{Duration, Instant},
        };

        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fn settle(session: &mut Session) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while session.busy {
                session.poll();
                assert!(Instant::now() < deadline, "{}", session.status);
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        let root = std::env::temp_dir().join(format!("studio-session-flac-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let _scratch = Scratch(root.clone());
        let wav = root.join("a.wav");
        let flac = root.join("b.FLAC");
        let invalid = root.join("bad.flac");
        let mut impulses = [[0.0, 0.0]; 128];
        impulses[1] = [0.25, -0.5];
        studio_media::write_wav(&wav, 48_000, &impulses).unwrap();
        assert!(
            Command::new("/usr/bin/ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-nostdin",
                    "-y",
                    "-protocol_whitelist",
                    "fd",
                    "-f",
                    "wav",
                    "-i",
                    "fd:",
                    "-f",
                    "flac",
                    "fd:"
                ])
                .stdin(fs::File::open(&wav).unwrap())
                .stdout(fs::File::create(&flac).unwrap())
                .status()
                .unwrap()
                .success()
        );
        let original = fs::read(&flac).unwrap();
        fs::write(&invalid, b"#EXTM3U\nhttps://example.invalid/sound.flac\n").unwrap();

        let mut session = Session::new(root.join("project"), ProjectWorker::new());
        let batch = |s: &mut Session, second: &std::path::Path| {
            let request = serde_json::json!({
                "session": s.generation.to_string(),
                "revision": s.document_revision().to_string(),
                "sources": [flac, second],
                "start": 2.0
            });
            s.dispatch("project.importFiles", &request.to_string(), 0., 0.)
                .unwrap();
            settle(s);
        };
        batch(&mut session, &invalid);
        session
            .import_samples(true, vec![flac.clone(), invalid])
            .unwrap();
        settle(&mut session);
        assert_eq!(session.document_revision(), 0);
        assert!(!session.controller.can_undo());
        assert!(session.controller.snapshot().document.tracks().is_empty());

        batch(&mut session, &wav);
        assert_eq!(session.document_revision(), 1, "{}", session.status);
        let document = &session.controller.snapshot().document;
        assert_eq!(document.tracks().len(), 2);
        assert_eq!(document.clips()[0].name(), Some("b"));
        let published = session.dir.join(document.assets()[0].relative_path());
        assert_eq!(
            studio_media::decode_wav(&published).unwrap().frames,
            impulses
        );
        session.dispatch("edit.undo", "", 0., 0.).unwrap();
        settle(&mut session);
        assert!(session.controller.snapshot().document.tracks().is_empty());
        assert!(published.is_file());

        session.import_samples(false, vec![flac.clone()]).unwrap();
        settle(&mut session);
        assert_eq!(session.document_revision(), 3, "{}", session.status);
        let document = &session.controller.snapshot().document;
        assert!(matches!(
            document.devices()[0].kind(),
            studio_domain::DeviceKind::Sampler(_)
        ));
        assert_eq!(
            session.dir.join(document.assets()[0].relative_path()),
            published
        );
        assert_eq!(fs::read(flac).unwrap(), original);
    }

    #[test]
    fn stale_or_invalid_admission_cannot_queue_or_edit() {
        let mut s = session();
        let request = serde_json::json!({"session":s.generation.to_string(),"revision":"1","sources":["file:///tmp/a.mp3"],"start":0});
        assert!(
            s.dispatch("project.importFiles", &request.to_string(), 0., 0.)
                .is_err()
        );
        let mut request = request;
        request["revision"] = "0".into();
        request["sources"] = serde_json::json!(["file://remote/tmp/a.mp3"]);
        assert!(
            s.dispatch("project.importFiles", &request.to_string(), 0., 0.)
                .is_err()
        );
        assert_eq!(s.document_revision(), 0);
        assert!(s.jobs.is_empty());
        assert!(!s.dirty);
    }
    #[test]
    fn completion_uses_captured_track_and_allows_unrelated_later_edit() {
        let mut s = session();
        for name in ["Target", "Other"] {
            s.controller
                .execute(EditCommand::CreateAudioTrack { name: name.into() })
                .unwrap();
        }
        let target = s.controller.snapshot().document.tracks()[0].id();
        let other = s.controller.snapshot().document.tracks()[1].id();
        let request = serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"sources":["file:///tmp/a.mp3"],"start":3.5,"track":target.get().to_string()});
        s.dispatch("project.importFiles", &request.to_string(), 0., 0.)
            .unwrap();
        let id = *s.jobs.keys().next().unwrap();
        let tag = s.tag();
        s.selected_track = other.get().to_string();
        s.controller
            .execute(EditCommand::SetTempo { milli_bpm: 121000 })
            .unwrap();
        assert!(s.handle_result(JobResult {
            id,
            tag,
            output: Ok(JobOutput::AudioFilesImported {
                files: vec![file()]
            })
        }));
        let placement = &s.controller.snapshot().document.placements()[0];
        assert_eq!(placement.track(), target);
        assert_eq!(placement.start(), beat(3.5).unwrap());
        assert_eq!(s.controller.snapshot().document.tempo_milli_bpm(), 121000);
    }
    #[test]
    fn removed_target_refuses_completion_without_retargeting() {
        let mut s = session();
        s.controller
            .execute(EditCommand::CreateAudioTrack {
                name: "Target".into(),
            })
            .unwrap();
        let target = s.controller.snapshot().document.tracks()[0].id();
        let tag = s.tag();
        s.jobs.insert(
            999,
            Intent::ImportFiles {
                start: BeatTime::ZERO,
                track: Some(target),
            },
        );
        s.controller
            .execute(EditCommand::RemoveTrack { track: target })
            .unwrap();
        let revision = s.document_revision();
        assert!(!s.handle_result(JobResult {
            id: 999,
            tag,
            output: Ok(JobOutput::AudioFilesImported {
                files: vec![file()]
            })
        }));
        assert_eq!(s.document_revision(), revision);
        assert!(s.controller.snapshot().document.clips().is_empty());
    }
}
