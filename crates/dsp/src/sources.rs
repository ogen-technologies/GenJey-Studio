//! Private voice namespaces shared by the internal instruments.
use studio_realtime_contracts::{
    LiveEvent, LiveNoteHandle, MAX_INSTRUMENT_VOICES, MAX_LIVE_EVENTS_PER_BLOCK, RtNoteHandle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VoiceIdentity {
    Sequenced(RtNoteHandle),
    Live(LiveNoteHandle),
}

/// Validate the complete fixed pool before returning an index to mutate. A
/// release tail owns its identity too; live handles occupy another namespace.
pub(crate) fn remap_voice_index(
    voices: impl IntoIterator<Item = (VoiceIdentity, bool)>,
    old: RtNoteHandle,
    new: RtNoteHandle,
) -> Option<usize> {
    if old == new || old.clip == 0 || old.note == 0 || new.clip == 0 || new.note == 0 {
        return None;
    }
    let mut found = None;
    for (index, (identity, occupied)) in voices
        .into_iter()
        .take(MAX_INSTRUMENT_VOICES + 1)
        .enumerate()
    {
        if index >= MAX_INSTRUMENT_VOICES {
            return None;
        }
        if !occupied {
            continue;
        }
        if identity == VoiceIdentity::Sequenced(new) {
            return None;
        }
        if identity == VoiceIdentity::Sequenced(old) && found.replace(index).is_some() {
            return None;
        }
    }
    found
}
impl VoiceIdentity {
    pub const EMPTY: Self = Self::Sequenced(RtNoteHandle { clip: 0, note: 0 });
    pub fn is_sequenced(self) -> bool {
        matches!(self, Self::Sequenced(_))
    }
}

// Live events are causal FIFO at equal offsets, with no off-before-on sorting.
// Reject oversized slices before inspecting their arbitrarily long payload.
pub(crate) fn valid_live(events: &[LiveEvent], frames: usize) -> bool {
    if events.len() > MAX_LIVE_EVENTS_PER_BLOCK {
        return false;
    }
    let mut previous = 0;
    for event in events {
        let (offset, id) = match *event {
            LiveEvent::NoteOn {
                offset,
                id,
                key,
                velocity,
            } => {
                if key > 127 || !(1..=127).contains(&velocity) {
                    return false;
                }
                (offset, id)
            }
            LiveEvent::NoteOff { offset, id } => (offset, id),
        };
        if offset as usize >= frames || offset < previous || id.stream == 0 || id.occurrence == 0 {
            return false;
        }
        previous = offset;
    }
    true
}

#[cfg(test)]
mod remap_tests {
    use super::*;
    use crate::{
        sampler::{DrumPadConfig, DrumRack, SampleBank, Sampler, SamplerConfig},
        synth::{SubtractiveSynth, SynthConfig},
    };
    use studio_realtime_contracts::{
        AudioBlock, EngineFrame, Event, ProcessContext, ProcessStatus, RtProcessor,
        TransportPosition,
    };
    fn processor(kind: u32) -> Box<dyn RtProcessor> {
        if kind == 0 {
            return Box::new(
                SubtractiveSynth::prepare(
                    48000,
                    SynthConfig {
                        attack_ms: 30.0,
                        release_ms: 5.0,
                        ..SynthConfig::default()
                    },
                )
                .unwrap(),
            );
        }
        let bank = SampleBank::new(
            48000,
            (0..257)
                .map(|i| {
                    let v = (i as f32 * 0.13).sin() * 0.4;
                    [v, -v]
                })
                .collect(),
        )
        .unwrap();
        let config = SamplerConfig {
            root_key: 60,
            looping: true,
            attack_ms: 30.0,
            release_ms: 5.0,
            ..SamplerConfig::default()
        };
        if kind == 1 {
            Box::new(Sampler::prepare(48000, bank, config).unwrap())
        } else {
            Box::new(
                DrumRack::prepare(
                    48000,
                    vec![DrumPadConfig {
                        note: 60,
                        sample: bank,
                        config,
                    }],
                )
                .unwrap(),
            )
        }
    }
    fn render(p: &mut dyn RtProcessor, events: &[Event], live: &[LiveEvent]) -> [[f32; 64]; 2] {
        let (mut l, mut r) = ([0.0; 64], [0.0; 64]);
        let ctx = ProcessContext {
            engine_frame: EngineFrame(0),
            transport: TransportPosition(0),
            sample_rate: 48000,
        };
        assert_eq!(
            p.process_sources(
                &ctx,
                &mut AudioBlock {
                    left: &mut l,
                    right: &mut r
                },
                events,
                live,
                true
            ),
            ProcessStatus::Ok
        );
        [l, r]
    }
    fn on(id: RtNoteHandle) -> Event {
        Event::NoteOn {
            offset: 0,
            id,
            key: 60,
            velocity: 100,
            gain: 0.37,
        }
    }
    #[test]
    fn synth_sampler_rack_retag_preserves_held_phase_release_and_live_namespace() {
        let old = RtNoteHandle { clip: 1, note: 10 };
        let new = RtNoteHandle { clip: 1, note: 20 };
        let live = LiveNoteHandle {
            stream: new.clip,
            occurrence: new.note,
        };
        for kind in 0..3 {
            let (mut changed, mut reference) = (processor(kind), processor(kind));
            let live_on = LiveEvent::NoteOn {
                offset: 0,
                id: live,
                key: 60,
                velocity: 91,
            };
            assert_eq!(
                render(&mut *changed, &[on(old)], &[live_on]),
                render(&mut *reference, &[on(old)], &[live_on])
            );
            for _ in 0..20 {
                assert_eq!(
                    render(&mut *changed, &[], &[]),
                    render(&mut *reference, &[], &[])
                );
            }
            assert!(changed.remap_sequence_note(old, new));
            assert_eq!(
                render(&mut *changed, &[], &[]),
                render(&mut *reference, &[], &[])
            );
            assert_eq!(
                render(&mut *changed, &[Event::NoteOff { offset: 0, id: new }], &[]),
                render(
                    &mut *reference,
                    &[Event::NoteOff { offset: 0, id: old }],
                    &[]
                )
            );
            assert!(
                changed.remap_sequence_note(new, RtNoteHandle { clip: 1, note: 30 }),
                "release voice identity is retained"
            );
            for _ in 0..8 {
                assert_eq!(
                    render(&mut *changed, &[], &[]),
                    render(&mut *reference, &[], &[])
                );
            }
            let audible = render(&mut *changed, &[], &[]);
            assert_eq!(audible, render(&mut *reference, &[], &[]));
            assert!(
                audible.iter().flatten().any(|s| *s != 0.0),
                "live voice survives sequenced note off"
            );
            let off = LiveEvent::NoteOff {
                offset: 0,
                id: live,
            };
            assert_eq!(
                render(&mut *changed, &[], &[off]),
                render(&mut *reference, &[], &[off])
            );
            for _ in 0..8 {
                assert_eq!(
                    render(&mut *changed, &[], &[]),
                    render(&mut *reference, &[], &[])
                );
            }
            assert_eq!(render(&mut *changed, &[], &[]), [[0.0; 64]; 2]);
        }
    }
    #[test]
    fn collisions_absent_sources_and_invalid_handles_refuse_without_mutating_sound() {
        let old = RtNoteHandle { clip: 1, note: 10 };
        let occupied = RtNoteHandle { clip: 1, note: 20 };
        let free = RtNoteHandle { clip: 1, note: 30 };
        for kind in 0..3 {
            let (mut changed, mut reference) = (processor(kind), processor(kind));
            assert_eq!(
                render(&mut *changed, &[on(old), on(occupied)], &[]),
                render(&mut *reference, &[on(old), on(occupied)], &[])
            );
            for (source, target) in [
                (old, occupied),
                (free, old),
                (old, old),
                (RtNoteHandle { clip: 0, note: 10 }, free),
                (old, RtNoteHandle { clip: 1, note: 0 }),
            ] {
                assert!(!changed.remap_sequence_note(source, target));
                assert_eq!(
                    render(&mut *changed, &[], &[]),
                    render(&mut *reference, &[], &[])
                );
            }
            let off = Event::NoteOff {
                offset: 0,
                id: occupied,
            };
            assert_eq!(
                render(&mut *changed, &[off], &[]),
                render(&mut *reference, &[off], &[])
            );
            assert!(
                !changed.remap_sequence_note(old, occupied),
                "a releasing target still owns its identity"
            );
            assert_eq!(
                render(&mut *changed, &[], &[]),
                render(&mut *reference, &[], &[])
            );
            assert!(changed.remap_sequence_note(old, free));
            assert_eq!(
                render(&mut *changed, &[], &[]),
                render(&mut *reference, &[], &[])
            );
        }
    }
    #[test]
    fn fixed_pool_validator_rejects_duplicate_sources_and_oversized_inputs_atomically() {
        let old = RtNoteHandle { clip: 1, note: 10 };
        let new = RtNoteHandle { clip: 1, note: 20 };
        let duplicate = [(VoiceIdentity::Sequenced(old), true); 2];
        assert_eq!(remap_voice_index(duplicate, old, new), None);
        assert_eq!(
            remap_voice_index(
                [(VoiceIdentity::Sequenced(old), true); MAX_INSTRUMENT_VOICES + 1],
                old,
                new
            ),
            None
        );
        assert_eq!(
            remap_voice_index([(VoiceIdentity::Sequenced(old), false)], old, new),
            None
        );
        assert_eq!(
            remap_voice_index(
                [
                    (VoiceIdentity::Sequenced(old), true),
                    (
                        VoiceIdentity::Live(LiveNoteHandle {
                            stream: 1,
                            occurrence: 20
                        }),
                        true
                    )
                ],
                old,
                new
            ),
            Some(0)
        );
    }
}
