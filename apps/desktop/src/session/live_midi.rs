//! GUI-side commands and projections only. Native MIDI belongs to MidiControl.
use super::*;
use studio_platform_linux::{
    AudioTag, MidiCc, MidiConnector, MidiControl, MidiOutputControl, MidiOutputMessage,
    MidiOutputStatus, MidiPortId, MidiStatus,
};
use studio_realtime_contracts::LiveTarget;

#[derive(Default)]
pub(super) struct NativeMidi {
    pub control: Option<MidiControl>,
    pub audio_linked: bool,
    project_key: Option<(u64, ProjectRevision)>,
    targets: Vec<serde_json::Value>,
    cached_status: Option<MidiStatus>,
    discovery_request: u64,
    output: Option<MidiOutputControl>,
    sequence: Option<studio_audio_engine::MidiSequencePort>,
    output_request: u64,
    output_link: Option<(AudioTag, LiveTarget)>,
    output_status: Option<MidiOutputStatus>,
    last_cc: Option<MidiCc>,
}

fn port_number(value: f64) -> Result<u16, String> {
    if !value.is_finite() || value.fract() != 0.0 || !(0.0..=255.0).contains(&value) {
        return Err("L’adresse ALSA doit être un entier de 0 à 255".into());
    }
    Ok(value as u16)
}

/// Channels are one based in Qt and zero based on the MIDI wire.
fn route_channel(encoded: &str) -> Result<(&str, Option<u8>), String> {
    let Some((id, raw)) = encoded.split_once('#') else {
        return Ok((encoded, None));
    };
    let channel = raw
        .parse::<u8>()
        .ok()
        .filter(|n| (1..=16).contains(n))
        .ok_or("Choisir un canal MIDI entre 1 et 16")?;
    Ok((id, Some(channel - 1)))
}

impl Session {
    pub(super) fn midi_input_channel(&self) -> Option<u8> {
        self.live_midi
            .cached_status
            .as_ref()
            .and_then(|s| s.channel)
    }
    pub(super) fn attach_sequence(&mut self, plan: &mut studio_audio_engine::RenderPlan) {
        let port = plan.sequence_port();
        if let Some(output) = &self.live_midi.output {
            if let Err(e) = output.attach_stream(port) {
                self.status = e;
            }
        } else {
            self.live_midi.sequence = Some(port);
        }
    }
    pub(super) fn activate_midi_output(
        &mut self,
        encoded: &str,
        client: f64,
        port: f64,
    ) -> Result<(), String> {
        let (encoded, channel) = route_channel(encoded)?;
        let channel = channel.ok_or("Choisir explicitement le canal de sortie MIDI")?;
        let target = self.live_target(encoded)?;
        if self
            .controller
            .snapshot()
            .document
            .frozen_track(TrackId::new(target.track))
            .is_some()
        {
            return Err("Réactiver la piste avant d’envoyer ses notes".into());
        }
        let port = MidiPortId {
            client: port_number(client)?,
            port: port_number(port)?,
        };
        if !self.audio.started || !self.audio_ready || self.closing || self.opening {
            return Err(
                "Attendre la sortie audio et le projet chargé avant de connecter la sortie MIDI"
                    .into(),
            );
        }
        let tag = self.audio_tag();
        self.live_midi
            .output
            .as_mut()
            .ok_or("Rechercher les sorties MIDI disponibles")?
            .activate_track(port, channel, target.track)?;
        self.live_midi.output_link = Some((tag, target));
        self.status = "Connexion de la sortie MIDI demandée".into();
        self.poll_live_midi();
        Ok(())
    }
    pub(super) fn disable_midi_output(&mut self) {
        if let Some(output) = &self.live_midi.output {
            output.disable();
        }
        self.live_midi.output_link = None;
    }
    fn valid_midi_output(&self, tag: AudioTag, target: LiveTarget) -> bool {
        self.audio.started
            && self
                .controller
                .snapshot()
                .document
                .frozen_track(TrackId::new(target.track))
                .is_none()
            && !self.closing
            && !self.opening
            && tag.generation == self.generation
            && tag.epoch == self.epoch
            && Some(tag.rate) == self.audio_rate
            && self
                .controller
                .snapshot()
                .document
                .track(TrackId::new(target.track))
                .is_some_and(|track| {
                    track.kind() == studio_domain::TrackKind::Instrument
                        && track.device().is_some_and(|id| id.get() == target.device)
                })
    }
    /// Only sequenced messages pass this port. Never echo native live input.
    pub(super) fn send_midi_output(
        &mut self,
        track: u64,
        message: MidiOutputMessage,
    ) -> Result<(), String> {
        let Some((tag, target)) = self.live_midi.output_link else {
            return Ok(());
        };
        if track != target.track && !(track == 0 && message == MidiOutputMessage::Panic) {
            return Ok(());
        }
        if !self.valid_midi_output(tag, target) {
            self.disable_midi_output();
            return Ok(());
        }
        if let Some(output) = &mut self.live_midi.output
            && output.is_active()
        {
            output.send(message)?;
        }
        Ok(())
    }
    pub(super) fn take_midi_cc(&mut self) -> Option<MidiCc> {
        let cc = self.live_midi.control.as_mut()?.take_cc()?;
        if cc.route.session != self.generation
            || cc.route.epoch != self.epoch
            || Some(cc.route.sample_rate) != self.audio_rate
            || !self.audio.started
            || self.opening
            || self.closing
        {
            return None;
        }
        self.live_midi.last_cc = Some(cc);
        Some(cc)
    }
    pub(super) fn midi_connector(&mut self) -> Result<MidiConnector, String> {
        if self.live_midi.control.is_none() {
            self.live_midi.control = Some(MidiControl::spawn()?);
        }
        Ok(self
            .live_midi
            .control
            .as_ref()
            .expect("created MIDI service")
            .connector())
    }
    pub(super) fn live_midi_cut(&mut self, panic: bool) {
        self.live_midi.last_cc = None;
        if panic || self.opening || self.closing {
            self.disable_midi_output();
        }
        if let Some(control) = &self.live_midi.control {
            if panic {
                control.panic();
            } else {
                control.disable();
            }
        }
        self.poll_live_midi();
    }
    pub(super) fn discover_live_midi(&mut self) -> Result<(), String> {
        self.midi_connector()?;
        let sequence = self
            .live_midi
            .control
            .as_mut()
            .expect("created MIDI service")
            .refresh_ports_tagged()?;
        self.live_midi.discovery_request = sequence;
        if self.live_midi.output.is_none() {
            self.live_midi.output = Some(MidiOutputControl::spawn()?);
        }
        if let Some(output) = &mut self.live_midi.output {
            if let Some(port) = self.live_midi.sequence.take() {
                output.attach_stream(port)?;
            }
            self.live_midi.output_request = output.refresh_ports_tagged()?;
        }
        self.status = "Recherche des entrées et sorties MIDI demandée".into();
        self.poll_live_midi();
        Ok(())
    }
    fn live_target(&self, encoded: &str) -> Result<LiveTarget, String> {
        let (session, encoded) = encoded
            .split_once('@')
            .ok_or("Contexte projet MIDI requis")?;
        if session.parse::<u64>().ok() != Some(self.generation) {
            return Err("Le projet a changé ; choisir de nouveau la destination MIDI".into());
        }
        let (track, device) = encoded
            .split_once('/')
            .ok_or("Piste/device explicites requis")?;
        let track = TrackId::new(track.parse().map_err(|_| "Identité de piste invalide")?);
        let device = studio_domain::DeviceId::new(
            device.parse().map_err(|_| "Identité de device invalide")?,
        );
        let snapshot = self.controller.snapshot();
        let t = snapshot.document.track(track).ok_or("Piste MIDI retirée")?;
        if t.kind() != studio_domain::TrackKind::Instrument {
            return Err("La destination live doit être une piste instrument".into());
        }
        if t.device() != Some(device)
            || !snapshot.document.devices().iter().any(|d| d.id() == device)
        {
            return Err("Le device choisi n'appartient plus à cette piste".into());
        }
        Ok(LiveTarget {
            track: track.get(),
            device: device.get(),
        })
    }
    pub(super) fn activate_live_midi(
        &mut self,
        target: &str,
        client: f64,
        port: f64,
    ) -> Result<(), String> {
        if self.midi_recording_busy() {
            return Err(
                "Finaliser la prise MIDI avant de changer sa source ou sa destination".into(),
            );
        }
        let (target, channel) = route_channel(target)?;
        let target = self.live_target(target)?;
        let source = MidiPortId {
            client: port_number(client)?,
            port: port_number(port)?,
        };
        if !self.audio.started || !self.audio_ready || self.opening || self.closing {
            return Err(
                "Attendre une sortie audio active et la révision adoptée avant le monitoring MIDI"
                    .into(),
            );
        }
        if !self.live_midi.audio_linked {
            return Err("Le service MIDI n'était pas disponible au démarrage audio ; redémarrer l'application pour raccorder l'entrée".into());
        }
        let tag = self.tag();
        self.midi_connector()?;
        self.live_midi
            .control
            .as_mut()
            .expect("created MIDI service")
            .activate_channel(
                source,
                target,
                AudioTag {
                    generation: tag.session,
                    revision: tag.revision,
                    epoch: tag.epoch,
                    rate: tag.sample_rate,
                },
                channel,
            )?;
        self.live_midi.last_cc = None;
        self.status = "Activation MIDI demandée ; attente de confirmation audio".into();
        self.poll_live_midi();
        Ok(())
    }
    pub(super) fn poll_live_midi(&mut self) {
        if let Some((tag, target)) = self.live_midi.output_link
            && !self.valid_midi_output(tag, target)
        {
            self.disable_midi_output();
        }
        if let Some(status) = self
            .live_midi
            .output
            .as_ref()
            .and_then(MidiOutputControl::status)
        {
            self.live_midi.output_status = Some(status);
        }
        if let Some(control) = &mut self.live_midi.control {
            for _ in 0..8 {
                let Some(reply) = control.poll() else {
                    break;
                };
                self.status = match reply.result {
                    Ok(()) => format!("MIDI live confirmé, stream{}", reply.stream),
                    Err(e) => e,
                };
            }
        }
        let snapshot = self.controller.snapshot();
        let key = (self.generation, snapshot.revision);
        if self.live_midi.project_key != Some(key) {
            self.live_midi.targets = snapshot
                .document
                .tracks()
                .iter()
                .filter(|track| track.kind() == studio_domain::TrackKind::Instrument)
                .filter_map(|track| {
                    track.device().map(|device| serde_json::json!({
                            "id": format!("{}@{}/{}", self.generation, track.id().get(), device.get()), "name": track.name(),
                    "track": track.id().get().to_string(), "device": device.get().to_string(),
                }))
                })
                .collect();
            self.live_midi.project_key = Some(key);
        }
        let status = self
            .live_midi
            .control
            .as_ref()
            .and_then(MidiControl::status);
        if let Some(status) = status {
            self.live_midi.cached_status = Some(status);
        }
        if let (Some(control), Some(status)) =
            (&self.live_midi.control, &mut self.live_midi.cached_status)
        {
            let connector = control.connector();
            if status.phase == studio_platform_linux::MidiPhase::Active
                && connector.safety().active_stream() != status.stream
            {
                status.phase = studio_platform_linux::MidiPhase::Inhibited;
                status.fault = connector.safety().fault();
                status.detail = format!(
                    "Flux live inhibé ({:?}) ; réactivation explicite requise",
                    status.fault
                );
            }
        }
        let state = if let Some(s) = self.live_midi.cached_status.as_ref() {
            let target = s.target.filter(|target| {
                s.tag.is_some_and(|tag| {
                    tag.generation == self.generation
                        && tag.epoch == self.epoch
                        && Some(tag.rate) == self.audio_rate
                }) && snapshot
                    .document
                    .track(TrackId::new(target.track))
                    .is_some_and(|track| {
                        track.kind() == studio_domain::TrackKind::Instrument
                            && track
                                .device()
                                .is_some_and(|device| device.get() == target.device)
                    })
            });
            let target_name = target
                .and_then(|target| snapshot.document.track(TrackId::new(target.track)))
                .map(|t| t.name())
                .unwrap_or("");
            serde_json::json!({
                "phase": format!("{:?}", s.phase), "detail": s.detail, "stream": s.stream.to_string(),
                "targetName": target_name,
                "target": target.map(|t| format!("{}@{}/{}", self.generation, t.track, t.device)),
                "source": s.source.map(|p| format!("{}:{}", p.client, p.port)),
                "channel": s.channel.map(|ch|ch+1),
                "controllers":s.controllers,
                "lastCc":self.live_midi.last_cc.filter(|cc|cc.route.stream==s.stream && s.phase==studio_platform_linux::MidiPhase::Active)
                    .map(|cc|serde_json::json!({"controller":cc.controller,"channel":cc.channel+1,"value":cc.value})),
                "ports": s.ports.iter().map(|p| serde_json::json!({
                    "id": format!("{}:{}", p.id.client, p.id.port), "client": p.id.client,
                    "port": p.id.port, "name": p.name,
                })).collect::<Vec<_>>(),
                "fault": format!("{:?}", s.fault), "received": s.received,
                "nativeCallPending": s.call_started.is_some(),
                "discoveryComplete": self.live_midi.discovery_request != 0 && s.discovery_sequence >= self.live_midi.discovery_request,
                "ignoredControllers": s.ignored_controllers, "ignoredEvents": s.ignored_events,
            })
        } else {
            serde_json::json!({"phase":"Disabled", "ports":[], "detail":"Aucune entrée MIDI active", "targetName":""})
        };
        let mut projection = state;
        projection["output"] = if let Some(s) = &self.live_midi.output_status {
            serde_json::json!({
                "phase":format!("{:?}",s.phase),
                "detail":s.detail,
                "ports":s.ports.iter().map(|p|serde_json::json!({
                    "id":format!("{}:{}",p.id.client,p.id.port),"client":p.id.client,"port":p.id.port,"name":p.name
                })).collect::<Vec<_>>(),
                "discoveryComplete": self.live_midi.output_request!=0 && s.discovery_sequence>=self.live_midi.output_request,
                "destination":s.destination.map(|p|format!("{}:{}",p.client,p.port)),
                "target":self.live_midi.output_link.map(|(_,t)|format!("{}@{}/{}",self.generation,t.track,t.device)),
                "channel":s.channel.map(|ch|ch+1),
                "sent":s.sent,
                "canActivate":self.audio.started && self.audio_ready && !self.opening && !self.closing
            })
        } else {
            serde_json::json!({"phase":"Disabled","ports":[],"detail":"Aucune sortie MIDI active","canActivate":false})
        };
        self.live_midi_summary = format!(
            "Monitoring MIDI {} : source {} → {} · indépendant du transport et de la sélection",
            match projection["phase"].as_str().unwrap_or("Disabled") {
                "Active" => "actif",
                "AwaitingAck" => "en attente du moteur",
                "Discovering" => "en découverte",
                "Subscribing" => "en connexion",
                "Inhibited" => "inhibé",
                "Closing" => "en fermeture",
                "Closed" => "fermé",
                _ => "désactivé",
            },
            projection["source"].as_str().unwrap_or("aucune"),
            projection["targetName"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or("aucune destination")
        );
        projection["targets"] = serde_json::Value::Array(self.live_midi.targets.clone());
        projection["session"] = serde_json::Value::String(self.generation.to_string());
        projection["canActivate"] = serde_json::Value::Bool(
            self.audio.started
                && self.audio_ready
                && self.live_midi.audio_linked
                && !self.closing
                && !self.opening,
        );
        projection["activationReason"] = serde_json::Value::String(
            if self.audio.started && !self.live_midi.audio_linked {
                "Audio actif sans raccord MIDI : redémarrer l'application pour raccorder l'entrée."
            } else {
                "Le monitoring attend une sortie audio active et le projet adopté par le moteur."
            }
            .into(),
        );
        projection["recording"] = self.midi_recording_projection();
        self.live_midi_projection = projection.to_string();
    }
    pub(super) fn live_recording_spec(
        &self,
        id: studio_realtime_contracts::MidiCaptureId,
        encoded: &str,
    ) -> Result<studio_realtime_contracts::MidiRecordingSpec, String> {
        let target = self.live_target(encoded)?;
        let status = self
            .live_midi
            .cached_status
            .as_ref()
            .ok_or("Activer et confirmer d'abord le monitoring MIDI")?;
        let tag = self.audio_tag();
        let connector = self
            .live_midi
            .control
            .as_ref()
            .ok_or("Service MIDI absent")?
            .connector();
        let safety = connector.safety();
        if status.phase != studio_platform_linux::MidiPhase::Active
            || status.target != Some(target)
            || status.source.is_none()
            || safety.active_stream() != status.stream
            || status.tag.is_none_or(|old| {
                old.generation != tag.generation || old.epoch != tag.epoch || old.rate != tag.rate
            })
        {
            return Err(
                "Choisir la destination du monitoring MIDI actif et attendre sa confirmation"
                    .into(),
            );
        }
        let d = &self.controller.snapshot().document;
        let (numerator, denominator) = d.time_signature();
        studio_realtime_contracts::MidiRecordingSpec::new(
            id,
            tag.revision,
            studio_realtime_contracts::LiveRoute {
                session: tag.generation,
                stream: status.stream,
                epoch: tag.epoch,
                sample_rate: tag.rate,
                target,
            },
            safety.serial(),
            studio_realtime_contracts::MetronomeProgram::new(
                d.tempo_milli_bpm(),
                numerator,
                denominator,
            )
            .map_err(|e| format!("Horloge MIDI : {e:?}"))?,
        )
        .map_err(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static MIDI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use studio_project_worker::{JobContext, WorkerServices};
    struct NoDisk;
    impl WorkerServices for NoDisk {
        fn execute(&mut self, _: Task, _: &JobContext) -> Result<JobOutput, String> {
            Err("independent fixture".into())
        }
    }
    fn session() -> Session {
        Session::new("fixture".into(), ProjectWorker::with_services(NoDisk))
    }
    #[test]
    fn numeric_ports_are_exact_and_invalid_destination_never_starts_native_input() {
        for v in [f64::NAN, f64::INFINITY, -1.0, 1.5, 256.0] {
            assert!(port_number(v).is_err());
        }
        assert_eq!(port_number(128.0).unwrap(), 128);
        assert_eq!(route_channel("5@1/3").unwrap(), ("5@1/3", None));
        assert_eq!(route_channel("5@1/3#16").unwrap(), ("5@1/3", Some(15)));
        for invalid in ["#0", "#17", "#1#2", "#1.5"] {
            assert!(route_channel(invalid).is_err());
        }
        let mut s = session();
        assert!(s.dispatch("midi.activate", "1/2", 128.0, 0.0).is_err());
        assert!(s.live_midi.control.is_none());
    }
    #[test]
    fn blocked_midi_owner_leaves_edits_and_panic_responsive_without_gui_join() {
        let _exclusive = MIDI_TEST_LOCK.lock().unwrap();
        use std::{
            rc::Rc,
            sync::{Arc, Mutex, mpsc},
            thread,
            time::{Duration, Instant},
        };
        use studio_platform_linux::{MidiDriver, MidiEvent, MidiPort, MidiReadError};
        struct Driver {
            _not_send: Rc<()>,
            entered: mpsc::Sender<thread::ThreadId>,
            release: mpsc::Receiver<()>,
            destroyed: mpsc::Sender<thread::ThreadId>,
        }
        impl Drop for Driver {
            fn drop(&mut self) {
                let _ = self.destroyed.send(thread::current().id());
            }
        }
        impl MidiDriver for Driver {
            fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
                self.entered.send(thread::current().id()).unwrap();
                self.release.recv().map_err(|e| e.to_string())?;
                Ok(vec![])
            }
            fn subscribe(&mut self, _: MidiPortId) -> Result<(), String> {
                Ok(())
            }
            fn unsubscribe(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn discard_input(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn source_connected(&mut self, _: MidiPortId) -> Result<bool, String> {
                Ok(true)
            }
            fn read(&mut self) -> Result<Option<MidiEvent>, MidiReadError> {
                Ok(None)
            }
            fn close(&mut self) -> Result<(), String> {
                Ok(())
            }
        }
        let (entered, wait_entered) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let (destroyed, wait_destroyed) = mpsc::channel();
        let wait_release = Arc::new(Mutex::new(Some(wait_release)));
        let deadline = Instant::now() + Duration::from_secs(4);
        let control = loop {
            let entered = entered.clone();
            let destroyed = destroyed.clone();
            let wait_release = Arc::clone(&wait_release);
            match MidiControl::spawn_with(move || Driver {
                _not_send: Rc::new(()),
                entered,
                destroyed,
                release: wait_release.lock().unwrap().take().unwrap(),
            }) {
                Ok(control) => break control,
                Err(_) => {
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(1));
                }
            }
        };
        let mut s = session();
        s.live_midi.control = Some(control);
        let (sender, _receiver) = mpsc::channel();
        s.live_midi.output =
            Some(MidiOutputControl::spawn_with(move || OutputFixture(sender)).unwrap());
        s.discover_live_midi().unwrap();
        let owner = wait_entered.recv_timeout(Duration::from_secs(4)).unwrap();
        assert_ne!(owner, thread::current().id());
        s.poll_live_midi();
        let pending: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
        assert_eq!(pending["discoveryComplete"], false);
        assert_eq!(pending["nativeCallPending"], true);
        let connector = s.live_midi.control.as_ref().unwrap().connector();
        let serial = connector.safety().serial();
        let revision = s.document_revision();
        let start = Instant::now();
        s.dispatch("transport.tempo", "", 123.0, 0.0).unwrap();
        s.dispatch("midi.panic", "", 0.0, 0.0).unwrap();
        s.poll_live_midi();
        assert!(start.elapsed() < Duration::from_millis(100));
        assert_eq!(s.document_revision(), revision + 1);
        assert!(connector.safety().serial() > serial);
        assert_eq!(connector.safety().active_stream(), 0);
        let pending: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
        assert_eq!(pending["discoveryComplete"], false);
        let start = Instant::now();
        drop(s.live_midi.control.take());
        assert!(start.elapsed() < Duration::from_millis(100));
        release.send(()).unwrap();
        assert_eq!(
            wait_destroyed.recv_timeout(Duration::from_secs(4)).unwrap(),
            owner
        );
    }
    #[test]
    fn explicit_session_route_reaches_real_synth_while_paused_and_stays_out_of_offline_render() {
        let _exclusive = MIDI_TEST_LOCK.lock().unwrap();
        use std::{
            collections::VecDeque,
            rc::Rc,
            sync::{Arc, Mutex},
            thread,
            time::{Duration, Instant},
        };
        use studio_platform_linux::{MidiDriver, MidiEvent, MidiPort, MidiReadError};
        struct Driver {
            events: Arc<Mutex<VecDeque<MidiEvent>>>,
            _not_send: Rc<()>,
        }
        const SOURCE: MidiPortId = MidiPortId {
            client: 24,
            port: 3,
        };
        impl MidiDriver for Driver {
            fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
                Ok(vec![MidiPort {
                    id: SOURCE,
                    name: "Source contrôlée".into(),
                }])
            }
            fn subscribe(&mut self, port: MidiPortId) -> Result<(), String> {
                assert_eq!(port, SOURCE);
                Ok(())
            }
            fn unsubscribe(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn discard_input(&mut self) -> Result<(), String> {
                self.events.lock().unwrap().clear();
                Ok(())
            }
            fn source_connected(&mut self, _: MidiPortId) -> Result<bool, String> {
                Ok(true)
            }
            fn read(&mut self) -> Result<Option<MidiEvent>, MidiReadError> {
                Ok(self.events.lock().unwrap().pop_front())
            }
            fn close(&mut self) -> Result<(), String> {
                Ok(())
            }
        }
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let deadline = Instant::now() + Duration::from_secs(4);
        let control = loop {
            let events = Arc::clone(&events);
            match MidiControl::spawn_with(move || Driver {
                events,
                _not_send: Rc::new(()),
            }) {
                Ok(control) => break control,
                Err(_) => {
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(1));
                }
            }
        };
        let mut s = session();
        s.controller
            .execute(EditCommand::CreateInstrumentClip {
                name: "Live synth".into(),
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(TICKS_PER_BEAT),
                params: studio_domain::SynthParameters::default(),
            })
            .unwrap();
        s.live_midi.control = Some(control);
        // Controlled audio attachment; real compiler, engine, MIDI service and DSP.
        // No fixture claims to open a hardware backend or to measure latency.
        s.generation = 1;
        s.audio_rate = Some(48000);
        s.audio.started = true;
        s.audio_ready = true;
        s.live_midi.audio_linked = true;
        s.poll_live_midi();
        let state: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
        let target = state["targets"][0]["id"].as_str().unwrap().to_owned();
        let snapshot = s.controller.snapshot();
        let dir = std::path::Path::new(".");
        let mut engine = studio_audio_engine::AudioEngine::new(
            studio_graph_compiler::compile(snapshot, dir, 48000, s.epoch).unwrap(),
        );
        let mut offline = studio_audio_engine::AudioEngine::new(
            studio_graph_compiler::compile(snapshot, dir, 48000, s.epoch).unwrap(),
        );
        let connector = s.live_midi.control.as_ref().unwrap().connector();
        let (sender, input) = studio_audio_engine::live_input_pair(
            connector.safety().clone(),
            s.generation,
            s.epoch,
            48000,
        );
        assert!(engine.attach_live_input(input).is_ok());
        connector
            .replace_input(
                AudioTag {
                    generation: s.generation,
                    revision: snapshot.revision,
                    epoch: s.epoch,
                    rate: 48000,
                },
                sender,
            )
            .map_err(|(_, e)| e)
            .unwrap();
        let revision = s.document_revision();
        s.dispatch("midi.activate", &target, 24.0, 3.0).unwrap();
        let mut left = [0.0; 256];
        let mut right = [0.0; 256];
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            engine.process(&mut left, &mut right);
            s.poll_live_midi();
            let state: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
            if state["phase"] == "Active" {
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!s.playing);
        assert_eq!(left, [0.0; 256]);
        events.lock().unwrap().push_back(MidiEvent::NoteOn {
            source: SOURCE,
            channel: 0,
            key: 60,
            velocity: 100,
        });
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            engine.process(&mut left, &mut right);
            if left.iter().any(|x| x.abs() > 0.0001) {
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        events.lock().unwrap().push_back(MidiEvent::ControlChange {
            source: SOURCE,
            channel: 0,
            controller: 74,
            value: 93,
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while s.take_midi_cc().is_none() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        s.dispatch("select", "unrelated", 0.0, 0.0).unwrap();
        s.poll_live_midi();
        let state: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
        assert_eq!(state["target"], target);
        assert_eq!(
            state["lastCc"],
            serde_json::json!({"controller":74,"value":93,"channel":1})
        );
        assert_eq!(state["output"]["phase"], "Disabled");
        offline.play(true);
        offline.process(&mut left, &mut right);
        assert_eq!(left, [0.0; 256]);
        assert_eq!(right, [0.0; 256]);
        s.dispatch("midi.panic", "", 0.0, 0.0).unwrap();
        engine.process(&mut left, &mut right);
        assert_eq!(left, [0.0; 256]);
        assert_eq!(right, [0.0; 256]);
        assert_eq!(connector.safety().active_stream(), 0);
        assert_eq!(s.document_revision(), revision);
        assert_eq!(
            s.controller.snapshot().document.patterns()[0].notes().len(),
            0
        );
    }
    use studio_platform_linux::{MidiOutputDriver, MidiPort};
    const PORT: MidiPortId = MidiPortId {
        client: 46,
        port: 2,
    };
    struct OutputFixture(std::sync::mpsc::Sender<(u8, MidiOutputMessage)>);
    impl MidiOutputDriver for OutputFixture {
        fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
            Ok(vec![MidiPort {
                id: PORT,
                name: "Destination".into(),
            }])
        }
        fn subscribe(&mut self, port: MidiPortId) -> Result<(), String> {
            assert_eq!(port, PORT);
            Ok(())
        }
        fn connected(&mut self, _: MidiPortId) -> Result<bool, String> {
            Ok(true)
        }
        fn unsubscribe(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn close(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn write(&mut self, channel: u8, message: MidiOutputMessage) -> Result<(), String> {
            self.0.send((channel, message)).map_err(|e| e.to_string())
        }
    }
    #[test]
    fn output_is_bound_to_the_explicit_track_and_audio_lifecycle() {
        use std::{
            sync::mpsc,
            thread,
            time::{Duration, Instant},
        };
        let mut s = session();
        s.controller
            .execute(EditCommand::CreateInstrumentClip {
                name: "Sortie".into(),
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(TICKS_PER_BEAT),
                params: studio_domain::SynthParameters::default(),
            })
            .unwrap();
        s.generation = 3;
        s.audio_rate = Some(48000);
        s.audio.started = true;
        s.audio_ready = true;
        let (sender, receiver) = mpsc::channel();
        let mut output = MidiOutputControl::spawn_with(move || OutputFixture(sender)).unwrap();
        s.live_midi.output_request = output.refresh_ports_tagged().unwrap();
        s.live_midi.output = Some(output);
        let deadline = Instant::now() + Duration::from_secs(3);
        let wait = |s: &mut Session, field: &str, expected: serde_json::Value| loop {
            s.poll_live_midi();
            let state: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
            if state["output"][field] == expected {
                break state;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        };
        let state = wait(&mut s, "discoveryComplete", true.into());
        let target = state["targets"][0]["id"].as_str().unwrap();
        let track = s.live_target(target).unwrap().track;
        let revision = s.document_revision();
        assert!(s.activate_midi_output(target, 46.0, 2.0).is_err());
        s.activate_midi_output(&format!("{target}#8"), 46.0, 2.0)
            .unwrap();
        let state = wait(&mut s, "phase", "Active".into());
        assert_eq!(state["output"]["channel"], 8);
        assert_eq!(state["output"]["target"], target);
        let on = MidiOutputMessage::On {
            key: 60,
            velocity: 100,
        };
        s.send_midi_output(track + 1, on).unwrap();
        s.send_midi_output(track, on).unwrap();
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(2)).unwrap(),
            (7, on)
        );
        s.generation += 1;
        s.send_midi_output(track, on).unwrap();
        for controller in [64, 123, 120] {
            assert_eq!(
                receiver.recv_timeout(Duration::from_secs(2)).unwrap(),
                (
                    7,
                    MidiOutputMessage::Controller {
                        controller,
                        value: 0
                    }
                )
            );
        }
        assert!(s.live_midi.output_link.is_none());
        assert_eq!(s.document_revision(), revision);
    }
    #[test]
    fn selection_and_runtime_cut_do_not_edit_or_arm_the_project() {
        let mut s = session();
        s.controller
            .execute(EditCommand::CreateInstrumentClip {
                name: "Live".into(),
                start: BeatTime::ZERO,
                length: BeatTime::from_ticks(TICKS_PER_BEAT),
                params: studio_domain::SynthParameters::default(),
            })
            .unwrap();
        s.poll_live_midi();
        let state: serde_json::Value = serde_json::from_str(&s.live_midi_projection).unwrap();
        let target = state["targets"][0]["id"].as_str().unwrap().to_owned();
        let route = s.live_target(&target).unwrap();
        let rev = s.document_revision();
        s.dispatch("select", "unrelated", 0.0, 0.0).unwrap();
        s.dispatch("midi.panic", "", 0.0, 0.0).unwrap();
        s.dispatch("midi.disable", "", 0.0, 0.0).unwrap();
        assert_eq!(s.live_target(&target).unwrap(), route);
        assert_eq!(s.document_revision(), rev);
        assert!(s.live_midi.control.is_none());
        assert!(s.dispatch("midi.activate", &target, 128.0, 0.0).is_err());
        assert!(!s.playing);
        s.generation += 1;
        assert!(
            s.live_target(&target)
                .unwrap_err()
                .contains("projet a changé")
        );
    }
}
