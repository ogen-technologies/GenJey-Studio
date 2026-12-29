use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use std::pin::Pin;
#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;
        include!("smoke.h");
        include!("style.h");
        fn configureStudioStyle(version: &QString);
        fn readStudioWorkspace() -> QString;
        fn readStudioLibrary(effects: bool) -> QString;
        fn saveStudioLibrary(effects: bool, expected: &QString, next: &QString) -> bool;
        fn saveStudioWorkspace(layout: &QString);
        fn startStudioSmoke(engine: Pin<&mut QQmlApplicationEngine>, screenshot: &QString);
    }
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, projection)]
        #[qproperty(QString, selected_clip_projection)]
        #[qproperty(QString, wave_preview)]
        #[qproperty(QString, status)]
        #[qproperty(QString, engine_status)]
        #[qproperty(QString, inspector)]
        #[qproperty(QString, selected)]
        #[qproperty(QString, selected_track)]
        #[qproperty(QString, durability_status)]
        #[qproperty(QString, midi_report)]
        #[qproperty(QString, live_midi_projection)]
        #[qproperty(QString, launcher_projection)]
        #[qproperty(QString, performance_projection)]
        #[qproperty(QString, gesture_projection)]
        #[qproperty(QString, capture_projection)]
        #[qproperty(bool, busy)]
        #[qproperty(bool, export_active)]
        #[qproperty(f64, export_progress)]
        #[qproperty(bool, playing)]
        #[qproperty(bool, looping)]
        #[qproperty(bool, dirty)]
        #[qproperty(bool, can_bookmark)]
        #[qproperty(f64, position)]
        #[qproperty(f64, peak)]
        #[qproperty(QString, meter_projection)]
        #[qproperty(QString, import_estimate)]
        #[qproperty(bool, importing)]
        #[qproperty(QString, master_state)]
        #[qproperty(u32, master_stage)]
        #[qproperty(QString, transition_state)]
        #[qproperty(u32, output_rate)]
        type StudioSession = super::StudioSessionRust;
        /// GUI publication boundary: all related properties are coherent before
        /// consumers publish one presentation object. No signal on audio polls.
        #[qsignal]
        #[cxx_name = "presentationCommitted"]
        fn presentation_committed(self: Pin<&mut Self>, project_changed: bool);
        #[qsignal]
        #[cxx_name = "waveViewsReady"]
        fn wave_views_ready(self: Pin<&mut Self>, batch: &QString);
        #[qinvokable]
        fn eq_spectrum(self: Pin<&mut Self>, device: &QString) -> QString;
        #[qinvokable]
        fn monitor_master(self: Pin<&mut Self>, enabled: bool, reset: bool, mono: bool) -> QString;
        #[qinvokable]
        fn request_wave_views(self: Pin<&mut Self>, request: &QString) -> bool;
        #[qinvokable]
        fn license_text(self: &Self) -> QString;
        #[qinvokable]
        fn workspace(self: Pin<&mut Self>) -> QString;
        #[qinvokable]
        fn library(self: &Self, effects: bool) -> QString;
        #[qinvokable]
        fn save_library(self: &Self, effects: bool, expected: &QString, next: &QString) -> bool;
        #[qinvokable]
        fn keep_workspace(self: Pin<&mut Self>, layout: &QString);
        #[qinvokable]
        fn dispatch(
            self: Pin<&mut Self>,
            command: &QString,
            target: &QString,
            value: f64,
            second: f64,
        );
        #[qinvokable]
        fn dispatch_checked(
            self: Pin<&mut Self>,
            command: &QString,
            target: &QString,
            value: f64,
            second: f64,
        ) -> bool;
        #[qinvokable]
        fn dispatch_note(
            self: Pin<&mut Self>,
            command: &QString,
            target: &QString,
            note: &QString,
            values: &QString,
        );
        #[qinvokable]
        fn dispatch_synth(self: Pin<&mut Self>, device: &QString, values: &QString);
        #[qinvokable]
        fn import_samples(self: Pin<&mut Self>, rack: bool, sources: &QString);
        #[qinvokable]
        fn export_midi_scoped(
            self: Pin<&mut Self>,
            output: &QString,
            clip: &QString,
            generation: &QString,
            rounded: bool,
            channel: i32,
        );
        #[qinvokable]
        fn dispatch_sample(self: Pin<&mut Self>, device: &QString, pad: &QString, values: &QString);
        #[qinvokable]
        fn poll(self: Pin<&mut Self>);
        #[qinvokable]
        fn initialize(self: Pin<&mut Self>);
    }
}
pub struct StudioSessionRust {
    projection: QString,
    selected_clip_projection: QString,
    wave_preview: QString,
    status: QString,
    engine_status: QString,
    inspector: QString,
    selected: QString,
    selected_track: QString,
    durability_status: QString,
    midi_report: QString,
    live_midi_projection: QString,
    capture_projection: QString,
    launcher_projection: QString,
    performance_projection: QString,
    gesture_projection: QString,
    published_live_midi_summary: String,
    inspector_state: (
        Option<u32>,
        Option<studio_realtime_contracts::TrackPlaybackAuthority>,
    ),
    busy: bool,
    export_active: bool,
    export_progress: f64,
    playing: bool,
    looping: bool,
    dirty: bool,
    can_bookmark: bool,
    position: f64,
    peak: f64,
    meter_projection: QString,
    import_estimate: QString,
    importing: bool,
    master_state: QString,
    master_stage: u32,
    transition_state: QString,
    output_rate: u32,
    session: crate::session::Session,
}
impl Default for StudioSessionRust {
    fn default() -> Self {
        Self {
            projection: QString::from("{}"),
            selected_clip_projection: QString::from("null"),
            wave_preview: QString::from("null"),
            status: QString::default(),
            engine_status: QString::default(),
            inspector: QString::default(),
            selected: QString::default(),
            selected_track: QString::default(),
            durability_status: QString::default(),
            midi_report: QString::default(),
            live_midi_projection: QString::from("{}"),
            capture_projection: QString::from("{}"),
            launcher_projection: QString::from("{}"),
            performance_projection: QString::from("{}"),
            gesture_projection: QString::from("{}"),
            published_live_midi_summary: String::new(),
            inspector_state: (None, None),
            busy: false,
            export_active: false,
            export_progress: 0.0,
            playing: false,
            looping: false,
            dirty: false,
            can_bookmark: false,
            position: 0.0,
            peak: 0.0,
            meter_projection: QString::from("null"),
            import_estimate: QString::default(),
            importing: false,
            master_state: QString::from("{}"),
            master_stage: 0,
            transition_state: QString::from("{}"),
            output_rate: 48000,
            session: crate::session::Session::default(),
        }
    }
}
impl ffi::StudioSession {
    pub fn eq_spectrum(mut self: Pin<&mut Self>, device: &QString) -> QString {
        let id = device.to_string().parse::<u64>().unwrap_or_default();
        QString::from(
            self.as_mut()
                .rust_mut()
                .session
                .eq_spectrum(id)
                .unwrap_or_default(),
        )
    }
    pub fn monitor_master(
        mut self: Pin<&mut Self>,
        enabled: bool,
        reset: bool,
        mono: bool,
    ) -> QString {
        QString::from(
            self.as_mut()
                .rust_mut()
                .session
                .monitor_master(enabled, reset, mono),
        )
    }
    pub fn request_wave_views(mut self: Pin<&mut Self>, request: &QString) -> bool {
        self.as_mut()
            .rust_mut()
            .session
            .request_wave_views(&request.to_string())
            .is_ok()
    }

    pub fn export_midi_scoped(
        mut self: Pin<&mut Self>,
        output: &QString,
        clip: &QString,
        generation: &QString,
        rounded: bool,
        channel: i32,
    ) {
        let result = self.as_mut().rust_mut().session.export_midi_scoped(
            &output.to_string(),
            &clip.to_string(),
            &generation.to_string(),
            rounded,
            channel,
        );
        if let Err(e) = result {
            self.as_mut().rust_mut().session.midi_report = e.clone();
            self.as_mut().rust_mut().session.status = e;
        }
        self.refresh(false);
    }
    pub fn import_samples(mut self: Pin<&mut Self>, rack: bool, sources: &QString) {
        let sources = sources.to_string();
        let result = if sources.len() > 65536 {
            Err("Chemins samples hors limites".into())
        } else {
            serde_json::from_str::<Vec<String>>(&sources)
                .map_err(|_| "Liste de chemins WAV / MP3 / FLAC attendue".to_string())
                .and_then(|sources| {
                    self.as_mut().rust_mut().session.import_samples(
                        rack,
                        sources
                            .iter()
                            .map(|s| crate::session::audio_import::local_audio_path(s))
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                })
        };
        if let Err(e) = result {
            self.as_mut().rust_mut().session.status = e;
        }
        self.refresh(false);
    }
    pub fn dispatch_sample(
        mut self: Pin<&mut Self>,
        device: &QString,
        pad: &QString,
        values: &QString,
    ) {
        let before = self.rust().session.document_revision();
        let values = values.to_string();
        let result = if values.len() > 4096 {
            Err("Programme sample hors limites".into())
        } else {
            serde_json::from_str::<studio_domain::SampleParameters>(&values)
                .map_err(|_| "Programme sample invalide".to_string())
                .and_then(|params| {
                    self.as_mut().rust_mut().session.edit_sample(
                        &device.to_string(),
                        &pad.to_string(),
                        params,
                    )
                })
        };
        if let Err(e) = result {
            self.as_mut().rust_mut().session.status = e;
        }
        let changed = self.rust().session.document_revision() != before;
        self.refresh(changed);
    }
    fn refresh(mut self: Pin<&mut Self>, model_changed: bool) {
        let selection_changed = self.rust().selected.to_string() != self.rust().session.selected
            || self.rust().selected_track.to_string() != self.rust().session.selected_track;
        if model_changed {
            let projection = self.rust().session.projection();
            self.as_mut().set_projection(QString::from(projection));
        }
        if model_changed || selection_changed {
            let detail = self.rust().session.selected_projection();
            self.as_mut()
                .set_selected_clip_projection(QString::from(detail));
        }
        let inspector_state = self.rust().session.inspector_state();
        if model_changed
            || selection_changed
            || self.rust().inspector_state != inspector_state
            || self.rust().published_live_midi_summary != self.rust().session.live_midi_summary
        {
            let info = self.rust().session.selected_info();
            self.as_mut().rust_mut().inspector_state = inspector_state;
            self.as_mut().set_inspector(QString::from(info));
            let summary = self.rust().session.live_midi_summary.clone();
            self.as_mut().rust_mut().published_live_midi_summary = summary;
        }
        let status = self.rust().session.status.clone();
        let playing = self.rust().session.playing;
        let looping = self.rust().session.looping;
        let dirty = self.rust().session.dirty;
        let can_bookmark = self.rust().session.can_bookmark();
        let selected = self.rust().session.selected.clone();
        let selected_track = self.rust().session.selected_track.clone();
        let durability = self.rust().session.durability_status.clone();
        let midi_report = self.rust().session.midi_report.clone();
        let live_midi_projection = self.rust().session.live_midi_projection.clone();
        let capture_projection = self.rust().session.capture_projection.clone();
        let gesture_projection = self.rust().session.gesture_projection();
        self.as_mut()
            .set_gesture_projection(QString::from(gesture_projection));
        let performance_projection = self.rust().session.performance_projection();
        self.as_mut()
            .set_performance_projection(QString::from(performance_projection));
        let launcher_projection = self
            .as_mut()
            .rust_mut()
            .session
            .take_launcher_projection(model_changed);
        let busy = self.rust().session.busy;
        let export_active = self.rust().session.export_active;
        let export_progress = self.rust().session.export_progress;
        let engine_status = self.rust().session.engine_status.clone();
        let position = self.rust().session.position;
        let peak = self.rust().session.peak as f64;
        self.as_mut().set_status(QString::from(status));
        if let Some(projection) = launcher_projection {
            self.as_mut()
                .set_launcher_projection(QString::from(projection));
        }
        self.as_mut().set_playing(playing);
        self.as_mut().set_looping(looping);
        self.as_mut().set_dirty(dirty);
        self.as_mut().set_can_bookmark(can_bookmark);
        self.as_mut().set_selected(QString::from(selected));
        self.as_mut()
            .set_selected_track(QString::from(selected_track));
        self.as_mut()
            .set_durability_status(QString::from(durability));
        self.as_mut().set_midi_report(QString::from(midi_report));
        self.as_mut()
            .set_live_midi_projection(QString::from(live_midi_projection));
        self.as_mut()
            .set_capture_projection(QString::from(capture_projection));
        self.as_mut().set_busy(busy);
        self.as_mut().set_export_active(export_active);
        self.as_mut().set_export_progress(export_progress);
        self.as_mut()
            .set_engine_status(QString::from(engine_status));
        self.as_mut().set_position(position);
        self.as_mut().set_peak(peak);
        let estimate = self.rust().session.import_estimate.clone();
        let importing = self.rust().session.import_job.is_some();
        self.as_mut().set_import_estimate(QString::from(estimate));
        self.as_mut().set_importing(importing);
        let stage = self.rust().session.master_stage();
        self.as_mut().set_master_stage(stage.into());
        let master = self.as_mut().rust_mut().session.take_master_update();
        if let Some(report) = master {
            self.as_mut().set_master_state(QString::from(report));
        }
        let transition = self.rust().session.transition_state.clone();
        let rate = self.rust().session.output_rate();
        self.as_mut()
            .set_transition_state(QString::from(transition));
        self.as_mut().set_output_rate(rate);
        if model_changed || selection_changed {
            self.as_mut().presentation_committed(model_changed);
        }
    }
    pub fn initialize(self: Pin<&mut Self>) {
        self.refresh(true);
    }
    pub fn license_text(&self) -> QString {
        QString::from(crate::legal::GPL)
    }
    pub fn library(&self, effects: bool) -> QString {
        ffi::readStudioLibrary(effects)
    }
    pub fn save_library(&self, effects: bool, expected: &QString, next: &QString) -> bool {
        ffi::saveStudioLibrary(effects, expected, next)
    }
    pub fn workspace(self: Pin<&mut Self>) -> QString {
        ffi::readStudioWorkspace()
    }
    pub fn keep_workspace(self: Pin<&mut Self>, layout: &QString) {
        ffi::saveStudioWorkspace(layout);
    }
    pub fn dispatch(
        self: Pin<&mut Self>,
        command: &QString,
        target: &QString,
        value: f64,
        second: f64,
    ) {
        self.dispatch_checked(command, target, value, second);
    }
    pub fn dispatch_checked(
        mut self: Pin<&mut Self>,
        command: &QString,
        target: &QString,
        value: f64,
        second: f64,
    ) -> bool {
        let before = self.rust().session.document_revision();
        let result = self.as_mut().rust_mut().session.dispatch(
            &command.to_string(),
            &target.to_string(),
            value,
            second,
        );
        let accepted = result.is_ok();
        let changed = self.rust().session.document_revision() != before;
        if let Err(e) = result {
            self.as_mut().rust_mut().session.status = e;
        }
        // Pointer moves only enqueue a temporary value. Publish the gesture
        // receipt on the next audio poll, without rebuilding other panels.
        if changed || !accepted || command.to_string() != "mix.gesture" {
            self.refresh(changed);
        }
        accepted
    }
    pub fn poll(mut self: Pin<&mut Self>) {
        let changed = self.as_mut().rust_mut().session.poll();
        if let Some(levels) = self.as_mut().rust_mut().session.take_meter_projection() {
            self.as_mut().set_meter_projection(QString::from(levels));
        }
        if let Some(wave) = self.as_mut().rust_mut().session.take_wave_preview() {
            self.as_mut().set_wave_preview(QString::from(wave));
        }
        // Bound time on the Qt thread independently of the size of the job.
        for _ in 0..2 {
            let Some(batch) = self.as_mut().rust_mut().session.take_wave_views() else {
                break;
            };
            self.as_mut().wave_views_ready(&QString::from(batch));
        }
        self.refresh(changed);
    }
    pub fn dispatch_note(
        mut self: Pin<&mut Self>,
        command: &QString,
        target: &QString,
        note: &QString,
        values: &QString,
    ) {
        let before = self.rust().session.document_revision();
        let values = values.to_string();
        let result = if values.len() > 1024 {
            Err("Valeurs de note hors limites".into())
        } else {
            serde_json::from_str::<[f64; 4]>(&values)
                .map_err(|_| "Quatre valeurs numériques finies attendues".to_string())
                .and_then(|values| {
                    self.as_mut().rust_mut().session.note_command(
                        &command.to_string(),
                        &target.to_string(),
                        &note.to_string(),
                        values,
                    )
                })
        };
        if let Err(e) = result {
            self.as_mut().rust_mut().session.status = e;
        }
        let changed = self.rust().session.document_revision() != before;
        self.refresh(changed);
    }
    pub fn dispatch_synth(mut self: Pin<&mut Self>, device: &QString, values: &QString) {
        let before = self.rust().session.document_revision();
        let values = values.to_string();
        let result = if values.len() > 4096 {
            Err("Programme synthétiseur hors limites".into())
        } else {
            serde_json::from_str::<studio_domain::SynthParameters>(&values)
                .map_err(|_| {
                    "Programme synthétiseur invalide : forme d'onde et nombres requis".to_string()
                })
                .and_then(|params| {
                    self.as_mut()
                        .rust_mut()
                        .session
                        .edit_synth(&device.to_string(), params)
                })
        };
        if let Err(error) = result {
            self.as_mut().rust_mut().session.status = error;
        }
        let changed = self.rust().session.document_revision() != before;
        self.refresh(changed);
    }
}
