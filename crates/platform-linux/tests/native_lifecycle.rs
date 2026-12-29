//! Real libloading/native lifecycle with a controlled ABI, never a JACK server.
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{PreparedInstrument, ProgramKey, RenderPlan};
use studio_platform_linux::{AudioControl, AudioOutcome, AudioTag};
use studio_realtime_contracts::{
    AudioBlock, EngineEpoch, EventSlice, ProcessContext, ProcessStatus, ProjectRevision,
    RtProcessor,
};
struct Witness(PathBuf);
impl RtProcessor for Witness {
    fn process(
        &mut self,
        _: &ProcessContext,
        audio: &mut AudioBlock<'_>,
        _: EventSlice<'_>,
    ) -> ProcessStatus {
        audio.left.fill(0.);
        audio.right.fill(0.);
        ProcessStatus::Ok
    }
}
impl Drop for Witness {
    fn drop(&mut self) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.0)
            .unwrap();
        writeln!(file, "rust-context-drop").unwrap();
    }
}
fn tag(generation: u64) -> AudioTag {
    AudioTag {
        generation,
        revision: ProjectRevision(1),
        epoch: EngineEpoch(1),
        rate: 48000,
    }
}
fn plan(trace: PathBuf) -> RenderPlan {
    RenderPlan::with_instruments(
        ProjectRevision(1),
        EngineEpoch(1),
        48000,
        vec![],
        vec![PreparedInstrument {
            track_id: 1,
            device_id: 1,
            program_key: ProgramKey::new(vec![1]).unwrap(),
            gain: 1.,
            pan: 0.,
            muted: false,
            notes: vec![],
            processor: Box::new(Witness(trace)),
            end_frame: 64,
        }],
    )
    .unwrap()
}
fn wait(mut test: impl FnMut() -> bool) {
    let start = Instant::now();
    while !test() {
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(1));
    }
}
fn activate(control: &mut AudioControl, generation: u64, trace: PathBuf) {
    control.set_desired_tag(tag(generation));
    let id = control.try_activate(tag(generation), plan(trace)).unwrap();
    let mut reply = None;
    wait(|| {
        reply = control.try_recv();
        reply.is_some()
    });
    let reply = reply.unwrap();
    assert_eq!(reply.id, id);
    assert!(
        matches!(reply.outcome, AudioOutcome::Started),
        "{:?}",
        reply.outcome
    );
}
fn child(audited: bool) {
    let trace = PathBuf::from(std::env::var_os("STUDIO_JACK_FIXTURE_TRACE").unwrap());
    let mut control = AudioControl::spawn().unwrap();
    activate(&mut control, 1, trace.clone());
    control.request_close();
    wait(|| {
        control
            .cached_status()
            .is_some_and(|s| s.status.quantum == 0)
    });
    let content = fs::read_to_string(&trace).unwrap();
    let consumed = content.find("client-consumed").unwrap();
    if audited {
        let dropped = content.find("rust-context-drop").unwrap();
        let unloaded = content.find("library-unload").unwrap();
        assert!(consumed < dropped && dropped < unloaded, "{content}");
        let status = control.cached_status().unwrap();
        assert!(status.status.shutdown && status.status.fault);
        activate(&mut control, 2, trace.clone());
        drop(control);
        wait(|| {
            fs::read_to_string(&trace)
                .unwrap()
                .matches("rust-context-drop")
                .count()
                == 2
        });
        let content = fs::read_to_string(&trace).unwrap();
        assert_eq!(content.matches("client-close ").count(), 2);
        assert_eq!(content.matches("client-open ").count(), 2);
        let ids: Vec<_> = content
            .lines()
            .filter(|line| !line.starts_with("rust-"))
            .map(|line| line.split_whitespace().nth(1).unwrap())
            .collect();
        assert!(ids.iter().all(|id| id == &ids[0]));
    } else {
        assert!(!content.contains("rust-context-drop") && !content.contains("library-unload"));
        let status = control.cached_status().unwrap();
        assert!(!status.status.shutdown && status.status.fault);
        assert!(status.status.outputs[0].contains("non confirmés"));
        control.set_desired_tag(tag(2));
        control.try_activate(tag(2), plan(trace.clone())).unwrap();
        let mut reply = None;
        wait(|| {
            reply = control.try_recv();
            reply.is_some()
        });
        assert!(matches!(reply.unwrap().outcome, AudioOutcome::Failed(_)));
        // The rejected second plan is destroyed by the owner, but the first
        // callback referent and library are retained, and no native reopen occurs.
        let content = fs::read_to_string(&trace).unwrap();
        assert_eq!(content.matches("client-close ").count(), 1);
        assert_eq!(content.matches("client-open ").count(), 1);
        assert_eq!(content.matches("rust-context-drop").count(), 1);
        assert!(AudioControl::spawn().is_err());
        drop(control);
        thread::sleep(Duration::from_millis(20));
        assert!(AudioControl::spawn().is_err());
    }
}
#[test]
fn client_consumption_context_quiescence_and_library_order() {
    const CHILD: &str = "STUDIO_JACK_LIFECYCLE_CHILD";
    if let Some(value) = std::env::var_os(CHILD) {
        child(value == "audited");
        return;
    }
    let dir = std::env::temp_dir().join(format!("studio-control-native-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/jack_lifecycle.c");
    for audited in [true, false] {
        let mode = if audited { "audited" } else { "unknown" };
        let library = dir.join(format!("{mode}.so"));
        let trace = dir.join(format!("{mode}.trace"));
        let _ = fs::remove_file(&trace);
        let mut cc = Command::new("cc");
        cc.args([
            "-shared",
            "-fPIC",
            "-std=c11",
            "-D_GNU_SOURCE",
            "-Wall",
            "-Wextra",
            "-Werror",
        ]);
        if audited {
            cc.arg("-DAUDITED_PIPEWIRE");
        }
        let result = cc
            .arg(&source)
            .arg("-o")
            .arg(&library)
            .output()
            .expect("cc is required for the controlled native ABI lifecycle suite");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "client_consumption_context_quiescence_and_library_order",
                "--nocapture",
            ])
            .env(CHILD, mode)
            .env("STUDIO_JACK_LIBRARY", &library)
            .env("STUDIO_JACK_FIXTURE_TRACE", &trace)
            .spawn()
            .unwrap();
        let start = Instant::now();
        loop {
            if let Some(status) = process.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if start.elapsed() > Duration::from_secs(5) {
                process.kill().unwrap();
                let _ = process.wait();
                panic!("native fixture child did not finish");
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}
