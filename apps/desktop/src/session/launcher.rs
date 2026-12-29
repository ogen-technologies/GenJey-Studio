//! Scene edits are durable commands; playback requests and receipts are ephemeral.
use super::*;
use serde::Deserialize;
use studio_domain::{SceneId, SlotId};
use studio_realtime_contracts::{LaunchQuantization, PlaybackAction, TrackPlaybackAuthority};

// Exclude the observation timestamp, graph clock and transport position.
// Only track-local playback state, receipts and freshness reach the launcher.
#[derive(PartialEq, Eq)]
pub(super) struct PublishedLauncher {
    scope: (u64, u64),
    revision: Option<u64>,
    fresh: bool,
    ready: bool,
    tracks: Option<
        [Option<studio_realtime_contracts::TrackPlaybackState>;
            studio_realtime_contracts::MAX_TRACKS],
    >,
    receipt: Option<studio_realtime_contracts::PlaybackAck>,
    batch_serial: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    scene: Option<String>,
    slot: Option<String>,
    track: Option<String>,
    clip: Option<String>,
    name: Option<String>,
    quantization: Option<LaunchQuantization>,
    start: Option<f64>,
}

fn identity(value: Option<&str>) -> Result<u64, String> {
    value
        .ok_or("Identité manquante")?
        .parse::<u64>()
        .ok()
        .filter(|n| *n != 0)
        .ok_or("Identité invalide".into())
}
impl Session {
    pub(super) fn dispatch_launcher(
        &mut self,
        command: &str,
        target: &str,
    ) -> Result<bool, String> {
        if !command.starts_with("scene.") && !command.starts_with("launcher.") {
            return Ok(false);
        }
        if target.len() > 8192 {
            return Err("Demande de lanceur trop grande".into());
        }
        let request: Request =
            serde_json::from_str(target).map_err(|e| format!("Demande de lanceur : {e}"))?;
        if request.session != self.generation.to_string()
            || request.revision != self.document_revision().to_string()
        {
            return Err("Projet ou révision changé : recommencer le geste dans le lanceur".into());
        }
        let track = || identity(request.track.as_deref()).map(TrackId::new);
        let scene = || identity(request.scene.as_deref()).map(SceneId::new);
        let slot = || identity(request.slot.as_deref()).map(SlotId::new);
        let clip = || identity(request.clip.as_deref()).map(ClipId::new);
        let document = &self.controller.snapshot().document;
        if command == "launcher.cancelPending" {
            self.audio_transport(studio_platform_linux::TransportOperation::CancelPlayback)?;
            return Ok(true);
        }
        if command == "scene.launch" {
            let scene_id = scene()?;
            let target = document.scene(scene_id).ok_or("Scène absente")?;
            let quantization = target.quantization();
            let actions: Vec<_> = document
                .tracks()
                .iter()
                .filter(|t| document.frozen_track(t.id()).is_none())
                .filter_map(|track| {
                    document
                        .slot_at(track.id(), scene_id)
                        .map(|slot| match slot.clip() {
                            Some(clip) => PlaybackAction::Launch {
                                track: track.id().get(),
                                slot: slot.id().get(),
                                clip: clip.get(),
                            },
                            None => PlaybackAction::StopClip {
                                track: track.id().get(),
                            },
                        })
                })
                .collect();
            if actions.is_empty() {
                self.status = "Scène vide : aucun changement de lecture".into();
            } else {
                self.audio_playback_batch(&actions, quantization, "Scene", Some(scene_id))?;
            }
            return Ok(true);
        }
        if command == "launcher.resumeAll" || command == "launcher.stopAll" {
            let resume = command == "launcher.resumeAll";
            let actions: Vec<_> = document
                .tracks()
                .iter()
                .filter(|t| document.frozen_track(t.id()).is_none())
                .filter(|t| {
                    matches!(
                        t.kind(),
                        studio_domain::TrackKind::Audio | studio_domain::TrackKind::Instrument
                    )
                })
                .map(|t| {
                    if resume {
                        PlaybackAction::ResumeArrangement {
                            track: t.id().get(),
                        }
                    } else {
                        PlaybackAction::StopClip {
                            track: t.id().get(),
                        }
                    }
                })
                .collect();
            if actions.is_empty() {
                self.status = "Aucune piste séquencée : aucun changement".into();
            } else {
                self.audio_playback_batch(
                    &actions,
                    request
                        .quantization
                        .unwrap_or(LaunchQuantization::Immediate),
                    if resume { "ResumeAll" } else { "StopAll" },
                    None,
                )?;
            }
            return Ok(true);
        }
        let playback = match command {
            "launcher.launch" => {
                let slot = document.launcher_slot(slot()?).ok_or("Slot absent")?;
                let scene = document
                    .scenes()
                    .iter()
                    .find(|s| s.id() == slot.scene())
                    .ok_or("Scène absente")?;
                let action = if let Some(clip) = slot.clip() {
                    PlaybackAction::Launch {
                        track: slot.track().get(),
                        slot: slot.id().get(),
                        clip: clip.get(),
                    }
                } else {
                    PlaybackAction::StopClip {
                        track: slot.track().get(),
                    }
                };
                Some((action, scene.quantization()))
            }
            "launcher.stop" => Some((
                PlaybackAction::StopClip {
                    track: track()?.get(),
                },
                request
                    .quantization
                    .unwrap_or(LaunchQuantization::Immediate),
            )),
            "launcher.resume" => Some((
                PlaybackAction::ResumeArrangement {
                    track: track()?.get(),
                },
                request
                    .quantization
                    .unwrap_or(LaunchQuantization::Immediate),
            )),
            _ => None,
        };
        if let Some((action, quantization)) = playback {
            if document
                .frozen_track(TrackId::new(action.track()))
                .is_some()
            {
                return Err("Réactivez la piste avant un lancement".into());
            }
            let track = document
                .track(TrackId::new(action.track()))
                .ok_or("Piste absente")?;
            if !matches!(
                track.kind(),
                studio_domain::TrackKind::Audio | studio_domain::TrackKind::Instrument
            ) {
                return Err(
                    "Seules les pistes audio et instrument possèdent une source séquencée".into(),
                );
            }
            self.audio_playback(action, quantization)?;
            return Ok(true);
        }
        if self.midi_recording_busy() {
            return Err("Finaliser la prise MIDI avant de modifier les scènes".into());
        }
        let edit = match command {
            "scene.create" => EditCommand::CreateScene {
                name: request.name.ok_or("Nom de scène manquant")?,
                quantization: request.quantization.unwrap_or(LaunchQuantization::Bar),
            },
            "scene.identity" => EditCommand::SetSceneIdentity {
                scene: scene()?,
                name: request.name.ok_or("Nom de scène manquant")?,
                quantization: request.quantization.ok_or("Quantification manquante")?,
            },
            "scene.remove" => EditCommand::RemoveScene { scene: scene()? },
            "launcher.move" => EditCommand::MoveClipToLauncher {
                clip: clip()?,
                scene: scene()?,
            },
            "launcher.copy" => EditCommand::DuplicateClipToLauncher {
                clip: clip()?,
                scene: scene()?,
                track: track()?,
            },
            "launcher.arrange" => EditCommand::MoveLauncherClipToArrangement {
                slot: slot()?,
                start: beat(request.start.ok_or("Position d'arrangement manquante")?)?,
            },
            "launcher.stopSlot" => EditCommand::SetStopSlot {
                track: track()?,
                scene: scene()?,
            },
            "launcher.clear" => EditCommand::ClearLauncherSlot { slot: slot()? },
            _ => return Err(format!("Commande de lanceur inconnue : {command}")),
        };
        let admission = self.reserve()?;
        self.controller.execute(edit).map_err(|e| e.to_string())?;
        self.queue_update(admission)?;
        Ok(true)
    }
    pub(crate) fn inspector_state(&self) -> (Option<u32>, Option<TrackPlaybackAuthority>) {
        let track = self.selected_track.parse::<u64>().ok();
        let authority = self.audio.launcher_snapshot.as_ref().and_then(|c| {
            c.snapshot
                .tracks
                .iter()
                .flatten()
                .find(|s| Some(s.track) == track)
                .map(|s| s.authority)
        });
        (self.audio_rate.filter(|_| self.audio_ready), authority)
    }

    pub(crate) fn take_launcher_projection(&mut self, force: bool) -> Option<String> {
        let cached = self.audio.launcher_snapshot.as_ref();
        let stamp = PublishedLauncher {
            scope: (self.generation, self.document_revision()),
            revision: cached.map(|c| c.snapshot.scope.revision.0),
            fresh: cached
                .is_some_and(|c| c.observed_at.elapsed() <= std::time::Duration::from_secs(2)),
            ready: self.audio_ready,
            tracks: cached.map(|c| c.snapshot.tracks),
            receipt: self.audio.last_launcher_receipt,
            batch_serial: self
                .audio
                .last_batch_receipt
                .as_ref()
                .map(|(_, ack)| ack.serial),
        };
        // While a transition is pending, preserve cancellations, action names
        // and every receipt. Publish once more when the queue drains.
        if self.audio.batch_jobs.is_empty() && self.playback_pending().is_empty() {
            if !force && self.audio.published_launcher.as_deref() == Some(&stamp) {
                return None;
            }
            if let Some(old) = &mut self.audio.published_launcher {
                **old = stamp;
            } else {
                self.audio.published_launcher = Some(Box::new(stamp));
            }
        } else {
            self.audio.published_launcher = None;
        }
        Some(self.launcher_projection())
    }

    pub fn launcher_projection(&self) -> String {
        let document = &self.controller.snapshot().document;
        let cached = self.audio.launcher_snapshot;
        let fresh =
            cached.is_some_and(|c| c.observed_at.elapsed() <= std::time::Duration::from_secs(2));
        let ready = self.audio_ready
            && fresh
            && cached
                .is_some_and(|c| c.snapshot.scope.revision == self.controller.snapshot().revision);
        let pending = self.playback_pending();
        let mut batches: Vec<_> = self.audio.batch_jobs.values().copied().collect();
        batches.sort_unstable_by_key(|b| b.request.serial());
        let can_cancel = self.can_cancel_playback();
        let tracks: Vec<_> = document.tracks().iter().map(|track| {
            let state = cached.as_ref().and_then(|c| c.snapshot.tracks.iter().flatten().find(|s| s.track == track.id().get()));
            let (authority, slot, clip) = match state.map(|s| s.authority) {
                Some(TrackPlaybackAuthority::Arrangement) => ("Arrangement", None, None),
                Some(TrackPlaybackAuthority::Launcher { slot, clip }) => ("Launcher", Some(slot.to_string()), Some(clip.to_string())),
                Some(TrackPlaybackAuthority::LauncherSilent) => ("LauncherSilent", None, None),
                None => ("Unknown", None, None),
            };
            let batch = batches.iter().find(|b| b.request.actions().iter().any(|a| a.track() == track.id().get()));
            let pending = if let Some(b) = batch {
                let action = b.request.actions().iter().find(|a| a.track() == track.id().get()).copied();
                Some(serde_json::json!({"serial":b.request.serial().to_string(), "batch":true,
                    "action": action.map(|a| match a { PlaybackAction::Launch{..}=>"Launch", PlaybackAction::StopClip{..}=>"StopClip", PlaybackAction::ResumeArrangement{..}=>"ResumeArrangement" }),
                    "quantization":format!("{:?}",b.request.quantization()), "status":"Waiting"}))
            } else { pending.iter().find(|r| r.action().track() == track.id().get()).map(|r| serde_json::json!({
                "serial":r.serial().to_string(), "action":match r.action() { PlaybackAction::Launch {..} => "Launch", PlaybackAction::StopClip {..} => "StopClip", PlaybackAction::ResumeArrangement {..} => "ResumeArrangement" },
                "quantization":format!("{:?}",r.quantization()), "status":"Waiting"
            })) };
            serde_json::json!({"track":track.id().get().to_string(), "authority":authority, "slot":slot, "clip":clip,
                "localPhaseFrames":state.map(|s| s.local_phase_frames.to_string()), "reason":state.and_then(|s| s.reason).map(|r| format!("{r:?}")), "pending":pending})
        }).collect();
        let receipt = self.audio.last_launcher_receipt.map(|ack| {
            let applied = ack.result.ok();
            serde_json::json!({"serial":ack.serial.to_string(), "track":ack.track.to_string(), "revision":ack.revision.0.to_string(),
                "applied":applied.is_some(), "reason":ack.result.err().map(|r| format!("{r:?}")),
                "engineFrame":applied.map(|a| a.engine_frame.0.to_string()), "transportFrame":applied.map(|a| a.transport.0.to_string()), "offset":applied.map(|a| a.offset)})
        });
        let batch_pending: Vec<_> = batches.iter().map(|b| serde_json::json!({
            "serial":b.request.serial().to_string(), "kind":b.kind, "scene":b.scene.map(|s| s.get().to_string()),
            "tracks":b.request.actions().iter().map(|a| a.track().to_string()).collect::<Vec<_>>(),
            "quantization":format!("{:?}",b.request.quantization()), "status":"Waiting" })).collect();
        let batch_receipt = self.audio.last_batch_receipt.map(|(b, ack)| {
            let applied = ack.result.ok();
            serde_json::json!({"serial":ack.serial.to_string(), "kind":b.kind, "scene":b.scene.map(|s|s.get().to_string()),
                "revision":ack.revision.0.to_string(), "applied":applied.is_some(), "reason":ack.result.err().map(|e|format!("{e:?}")),
                "engineFrame":applied.map(|a|a.engine_frame.0.to_string()), "transportFrame":applied.map(|a|a.transport.0.to_string()),
                "offset":applied.map(|a|a.offset), "transitions":applied.map(|a|a.transitions.into_iter().flatten().map(|t|
                    serde_json::json!({"track":t.track.to_string(),"before":format!("{:?}",t.before),"after":format!("{:?}",t.after)})).collect::<Vec<_>>()).unwrap_or_default()})
        });
        serde_json::json!({"session":self.generation.to_string(), "revision":self.document_revision().to_string(),
            "available":ready, "canCancelPending":can_cancel, "fresh":fresh, "engineRevision":cached.map(|c| c.snapshot.scope.revision.0.to_string()),
            "tracks":tracks, "lastReceipt":receipt, "batchPending":batch_pending, "lastBatchReceipt":batch_receipt, "exportContext":"Arrangement"}).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_project_worker::{JobContext, WorkerServices};
    struct FailedIo;
    impl WorkerServices for FailedIo {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("controlled I/O failure".into())
        }
    }
    fn session() -> Session {
        Session::new(
            "scenes-fixture".into(),
            ProjectWorker::with_services(FailedIo),
        )
    }
    #[test]
    fn polling_static_launcher_only_publishes_changes() {
        let mut s = session();
        let first = s.take_launcher_projection(false).unwrap();
        assert_eq!(first, s.launcher_projection());
        assert_eq!(s.take_launcher_projection(false), None);
        s.engine_status = "New telemetry age".into();
        assert_eq!(s.take_launcher_projection(false), None);
        assert_eq!(s.take_launcher_projection(true), Some(first));
        s.generation += 1;
        assert_eq!(
            s.take_launcher_projection(false),
            Some(s.launcher_projection())
        );
    }

    fn target(s: &Session, scene: SceneId) -> String {
        serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"scene":scene.get().to_string()}).to_string()
    }
    #[test]
    fn empty_scene_is_noop_without_device_and_never_changes_document_or_history() {
        let mut s = session();
        s.controller
            .execute(EditCommand::CreateScene {
                name: "Vide".into(),
                quantization: LaunchQuantization::Bar,
            })
            .unwrap();
        let scene = s.controller.snapshot().document.scenes()[0].id();
        let before = s.controller.snapshot().clone();
        assert!(
            s.dispatch_launcher("scene.launch", &target(&s, scene))
                .unwrap()
        );
        assert_eq!(s.controller.snapshot(), &before);
        assert!(s.status.contains("aucun changement"));
        assert!(s.audio.batch_jobs.is_empty());
        assert!(s.controller.undo());
        assert!(s.controller.snapshot().document.scenes().is_empty());
        assert_eq!(s.document_revision(), before.revision.0 + 1);
    }
    #[test]
    fn scene_context_and_absent_audio_refusals_do_not_change_notes_sources_or_revision() {
        let mut s = session();
        s.controller
            .execute(EditCommand::CreateInstrumentClip {
                name: "Canonique".into(),
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(4 * TICKS_PER_BEAT),
                params: studio_domain::SynthParameters::default(),
            })
            .unwrap();
        let clip = s.controller.snapshot().document.clips()[0].id();
        let track = s
            .controller
            .snapshot()
            .document
            .placement(clip)
            .unwrap()
            .track();
        s.controller
            .execute(EditCommand::CreateScene {
                name: "Notes".into(),
                quantization: LaunchQuantization::Quarter,
            })
            .unwrap();
        let scene = s.controller.snapshot().document.scenes()[0].id();
        s.controller
            .execute(EditCommand::DuplicateClipToLauncher { clip, track, scene })
            .unwrap();
        let before = s.controller.snapshot().clone();
        for command in [
            "scene.launch",
            "launcher.stopAll",
            "launcher.resumeAll",
            "launcher.cancelPending",
        ] {
            assert!(s.dispatch_launcher(command, &target(&s, scene)).is_err());
            assert_eq!(s.controller.snapshot(), &before);
            assert!(s.audio.batch_jobs.is_empty());
        }
        let stale=serde_json::json!({"session":"0","revision":s.document_revision().to_string(),"scene":scene.get().to_string()}).to_string();
        assert!(s.dispatch_launcher("scene.launch", &stale).is_err());
        let invalid=serde_json::json!({"session":s.generation.to_string(),"revision":s.document_revision().to_string(),"scene":scene.get().to_string(),"unexpected":true}).to_string();
        assert!(s.dispatch_launcher("scene.launch", &invalid).is_err());
        assert_eq!(s.controller.snapshot(), &before);
        let projection: serde_json::Value = serde_json::from_str(&s.launcher_projection()).unwrap();
        assert_eq!(projection["batchPending"], serde_json::json!([]));
        assert!(projection["lastBatchReceipt"].is_null());
    }
}
