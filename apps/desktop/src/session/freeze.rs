//! Offline publication is independent of the currently audible JACK graph.
//! Only a still-current worker result may enter history.
use super::*;
use studio_realtime_contracts::TrackPlaybackAuthority;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    revision: String,
    track: String,
}
impl Session {
    fn freeze_available(&self, track: TrackId) -> Result<(), String> {
        if self.playing
            || self.capture_busy()
            || self.midi_recording_busy()
            || self.opening
            || self.closing
        {
            return Err(
                "Arrêtez le transport et terminez les prises avant de modifier le gel".into(),
            );
        }
        if self.can_cancel_playback()
            || self.audio.launcher_snapshot.is_some_and(|c| {
                c.snapshot.tracks.iter().flatten().any(|s| {
                    s.track == track.get() && s.authority != TrackPlaybackAuthority::Arrangement
                })
            })
        {
            return Err("Rendez la piste à l’arrangement avant le gel".into());
        }
        Ok(())
    }
    pub(super) fn dispatch_freeze(&mut self, command: &str, encoded: &str) -> Result<bool, String> {
        if !matches!(command, "track.freeze" | "track.unfreeze") {
            return Ok(false);
        }
        let r: Request = serde_json::from_str(encoded).map_err(|_| "Commande de gel invalide")?;
        if r.session != self.generation.to_string()
            || r.revision != self.document_revision().to_string()
        {
            return Err("Reprenez la sélection dans la révision actuelle".into());
        }
        let track = TrackId::new(r.track.parse().map_err(|_| "Piste absente")?);
        self.freeze_available(track)?;
        if self.export_active {
            return Err("Un autre rendu est en cours".into());
        }
        let a = self.reserve()?;
        if command == "track.unfreeze" {
            self.controller
                .execute(EditCommand::UnfreezeTrack { track })
                .map_err(|e| e.to_string())?;
            self.queue_update(a)?;
        } else {
            self.controller
                .snapshot()
                .document
                .validate_freeze(track)
                .map_err(|e| e.to_string())?;
            let task = Task::Freeze {
                dir: self.dir.clone(),
                snapshot: self.controller.snapshot().clone(),
                track,
                rate: self.output_rate(),
            };
            let h = self.queue(a, self.tag(), task, Intent::Freeze(track))?;
            self.export_job = Some(h);
            self.export_progress = 0.;
            self.export_active = true;
            self.status = "Gel en cours • rendu stéréo après effets, avant fader".into();
        }
        Ok(true)
    }
    pub(super) fn accept_freeze(
        &mut self,
        track: TrackId,
        asset: studio_domain::MediaAsset,
        current: bool,
    ) -> bool {
        if !current || self.freeze_available(track).is_err() {
            self.status = "Contexte modifié, piste conservée sans gel".into();
            return false;
        }
        match self.reserve().and_then(|a| {
            self.controller
                .execute(EditCommand::FreezeTrack { track, asset })
                .map_err(|e| e.to_string())?;
            self.queue_update(a)
        }) {
            Ok(()) => {
                self.export_progress = 1.;
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }
}
