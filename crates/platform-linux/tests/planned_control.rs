//! NRT owner admission and arm acknowledgements, complementary to native RT tests.
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{CaptureRt, RenderPlan, capture_pair};
use studio_platform_linux::{
    AudioControl, AudioGate, AudioOutcome, AudioStatus, AudioTag, CaptureArmAck, ControlDriver,
    DriverClose, InputSelection, TransportAck, TransportOperation,
};
use studio_realtime_contracts::*;
struct Spy {
    admitted: Arc<AtomicUsize>,
    ready: Arc<AtomicBool>,
    acks: VecDeque<CaptureArmAck>,
    endpoints: Vec<CaptureRt>,
}
impl ControlDriver for Spy {
    fn probe(&mut self) -> Result<(u32, u32), String> {
        Ok((48000, 256))
    }
    fn activate(&mut self, _: AudioTag, _: RenderPlan, _: AudioGate) -> Result<(), String> {
        Ok(())
    }
    fn publish(&mut self, p: RenderPlan) -> Result<(), RenderPlan> {
        Err(p)
    }
    fn transport(&mut self, _: u64, _: AudioTag, _: TransportOperation) -> Result<(), String> {
        Err("unused".into())
    }
    fn try_ack(&mut self) -> Option<TransportAck> {
        None
    }
    fn status(&mut self) -> Option<AudioStatus> {
        None
    }
    fn collect_retired(&mut self) {}
    fn close(&mut self) -> DriverClose {
        self.endpoints.clear();
        DriverClose::complete()
    }
    fn arm_capture(
        &mut self,
        id: u64,
        tag: AudioTag,
        endpoint: CaptureRt,
        _: InputSelection,
        _: PreparedRecording,
    ) -> Result<(), (CaptureRt, String)> {
        self.admitted.fetch_add(1, Ordering::SeqCst);
        self.acks.push_back(CaptureArmAck {
            id,
            tag,
            capture_id: endpoint.spec().id,
            result: Ok(()),
        });
        self.endpoints.push(endpoint);
        Ok(())
    }
    fn try_arm_ack(&mut self) -> Option<CaptureArmAck> {
        if self.ready.load(Ordering::SeqCst) {
            self.acks.pop_front()
        } else {
            None
        }
    }
}
fn wait(mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "owner deadline");
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn invalid_program_never_reaches_driver_and_arm_receipt_waits_for_matching_audio_ack() {
    let admitted = Arc::new(AtomicUsize::new(0));
    let ready = Arc::new(AtomicBool::new(false));
    let a = admitted.clone();
    let r = ready.clone();
    let mut owner = AudioControl::spawn_with(move || Spy {
        admitted: a,
        ready: r,
        acks: VecDeque::new(),
        endpoints: Vec::new(),
    })
    .unwrap();
    let tag = AudioTag {
        generation: 1,
        revision: ProjectRevision(2),
        epoch: EngineEpoch(3),
        rate: 48000,
    };
    owner.set_desired_tag(tag);
    let plan = RenderPlan::new(tag.revision, tag.epoch, 48000, vec![]).unwrap();
    owner.try_activate(tag, plan).unwrap();
    wait(|| {
        matches!(
            owner.try_recv().map(|r| r.outcome),
            Some(AudioOutcome::Started)
        )
    });
    let spec = CaptureSpec {
        id: CaptureId(9),
        epoch: tag.epoch,
        sample_rate: 48000,
        track: 1,
        channels: CaptureChannels::Stereo,
        loop_range: None,
    };
    let (rt, _reader, _control) = capture_pair(spec, 2).unwrap();
    let wrong = PreparedRecording::new(
        spec,
        ProjectRevision(1),
        MetronomeProgram::default(),
        TransportPosition(0),
        None,
        RecordingLeadIn::None,
    )
    .unwrap();
    let select = InputSelection {
        left: "fixture:in".into(),
        right: None,
    };
    let (rt, _) = owner
        .try_arm_capture(tag, rt, select.clone(), wrong)
        .unwrap_err();
    assert_eq!(admitted.load(Ordering::SeqCst), 0);
    let valid = PreparedRecording::new(
        spec,
        tag.revision,
        MetronomeProgram::default(),
        TransportPosition(0),
        None,
        RecordingLeadIn::CountIn { bars: 1 },
    )
    .unwrap();
    let id = owner
        .try_arm_capture(tag, rt, select, valid)
        .unwrap_or_else(|(_, e)| panic!("{e}"));
    wait(|| admitted.load(Ordering::SeqCst) == 1);
    assert!(
        owner.try_recv().is_none(),
        "queue admission must not become recording armed"
    );
    ready.store(true, Ordering::SeqCst);
    wait(|| {
        owner.try_recv().is_some_and(|r| {
            r.id == id && matches!(r.outcome, AudioOutcome::RecordingArmed(CaptureId(9)))
        })
    });
    drop(owner);
}
