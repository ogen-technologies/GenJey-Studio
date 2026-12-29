//! NRT ownership and receipt validation, complementary to real JACK ABI tests.
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use studio_audio_engine::{MidiCaptureRt, RenderPlan, midi_capture_pair};
use studio_platform_linux::{
    AudioControl, AudioGate, AudioOutcome, AudioStatus, AudioTag, ControlDriver, DriverClose,
    MidiCaptureArmAck, TransportAck, TransportOperation,
};
use studio_realtime_contracts::*;

struct Spy {
    admitted: Arc<AtomicUsize>,
    ready: Arc<AtomicBool>,
    mode: Arc<AtomicUsize>,
    acks: VecDeque<MidiCaptureArmAck>,
    endpoints: Vec<MidiCaptureRt>,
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
    fn arm_midi_capture(
        &mut self,
        id: u64,
        tag: AudioTag,
        endpoint: MidiCaptureRt,
    ) -> Result<(), (MidiCaptureRt, String)> {
        let mode = self.mode.load(Ordering::SeqCst);
        self.acks.push_back(MidiCaptureArmAck {
            id,
            tag,
            capture_id: if mode == 1 {
                MidiCaptureId(999)
            } else {
                endpoint.spec().id()
            },
            start: (mode != 2).then_some(MidiCaptureStart {
                engine_frame: EngineFrame(1234),
                transport: TransportPosition(137),
            }),
            result: Ok(()),
        });
        self.endpoints.push(endpoint);
        self.admitted.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn try_midi_arm_ack(&mut self) -> Option<MidiCaptureArmAck> {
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
fn midi_owner_rejects_bad_context_and_ack_and_preserves_admitted_origin_until_lifecycle_close() {
    let admitted = Arc::new(AtomicUsize::new(0));
    let ready = Arc::new(AtomicBool::new(false));
    let mode = Arc::new(AtomicUsize::new(0));
    let (a, r, m) = (admitted.clone(), ready.clone(), mode.clone());
    let mut owner = AudioControl::spawn_with(move || Spy {
        admitted: a,
        ready: r,
        mode: m,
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
    owner
        .try_activate(
            tag,
            RenderPlan::new(tag.revision, tag.epoch, tag.rate, vec![]).unwrap(),
        )
        .unwrap();
    wait(|| {
        matches!(
            owner.try_recv().map(|r| r.outcome),
            Some(AudioOutcome::Started)
        )
    });
    let spec = |id| {
        MidiRecordingSpec::new(
            MidiCaptureId(id),
            tag.revision,
            LiveRoute {
                session: tag.generation,
                stream: 1,
                epoch: tag.epoch,
                sample_rate: tag.rate,
                target: LiveTarget {
                    track: 5,
                    device: 6,
                },
            },
            1,
            MetronomeProgram::default(),
        )
        .unwrap()
    };
    let (rt, _reader, _control) = midi_capture_pair(spec(9), 2).unwrap();
    let mut wrong = tag;
    wrong.revision = ProjectRevision(1);
    let (rt, _) = owner.try_arm_midi_capture(wrong, rt).unwrap_err();
    assert_eq!(admitted.load(Ordering::SeqCst), 0);
    let id = owner
        .try_arm_midi_capture(tag, rt)
        .unwrap_or_else(|(_, e)| panic!("{e}"));
    wait(|| admitted.load(Ordering::SeqCst) == 1);
    assert!(
        owner.try_recv().is_none(),
        "queue admission is not audio admission"
    );
    ready.store(true, Ordering::SeqCst);
    wait(|| {
        owner.try_recv().is_some_and(|r| {
            r.id == id
                && matches!(
                    r.outcome,
                    AudioOutcome::MidiRecordingArmed {
                        id: MidiCaptureId(9),
                        start: MidiCaptureStart {
                            engine_frame: EngineFrame(1234),
                            transport: TransportPosition(137)
                        }
                    }
                )
        })
    });
    for faulty in [1, 2] {
        mode.store(faulty, Ordering::SeqCst);
        let (rt, _reader, _control) = midi_capture_pair(spec(9 + faulty as u64), 2).unwrap();
        let id = owner
            .try_arm_midi_capture(tag, rt)
            .unwrap_or_else(|(_, e)| panic!("{e}"));
        wait(|| {
            owner
                .try_recv()
                .is_some_and(|r| r.id == id && matches!(r.outcome, AudioOutcome::Failed(_)))
        });
    }
    ready.store(false, Ordering::SeqCst);
    mode.store(0, Ordering::SeqCst);
    let (rt, reader, _control) = midi_capture_pair(spec(20), 2).unwrap();
    let id = owner
        .try_arm_midi_capture(tag, rt)
        .unwrap_or_else(|(_, e)| panic!("{e}"));
    wait(|| admitted.load(Ordering::SeqCst) == 4);
    owner.set_desired_tag(AudioTag {
        generation: 2,
        ..tag
    });
    wait(|| {
        owner
            .try_recv()
            .is_some_and(|r| r.id == id && matches!(r.outcome, AudioOutcome::Superseded))
    });
    wait(|| reader.is_abandoned());
    drop(owner);
}
