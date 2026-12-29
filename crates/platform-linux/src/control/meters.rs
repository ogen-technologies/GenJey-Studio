//! Single native owner to GUI. Only the two control threads share this cache.
use super::{AudioGate, AudioTag, ControlDriver};
use std::{sync::Arc, time::Instant};
use studio_realtime_contracts::{MeterSnapshot, PlaybackScope};

#[derive(Clone, Copy, Debug)]
pub struct CachedMeters {
    pub snapshot: MeterSnapshot,
    pub observed_at: Instant,
}

#[derive(Default)]
pub(super) struct MeterCache {
    gate: Option<AudioGate>,
    last_frame: u64,
    pending: Option<CachedMeters>,
}

fn tag(scope: PlaybackScope) -> AudioTag {
    AudioTag {
        generation: scope.generation,
        revision: scope.revision,
        epoch: scope.epoch,
        rate: scope.rate,
    }
}

fn valid(snapshot: &MeterSnapshot) -> bool {
    let peak = |pair: [f32; 2]| pair.iter().all(|v| v.is_finite() && *v >= 0.0);
    let mut previous = 0;
    peak(snapshot.master)
        && snapshot
            .compressors
            .iter()
            .flatten()
            .all(|c| c.detector.is_finite() && c.detector >= 0. && (0.0..=1.0).contains(&c.gain))
        && snapshot.tracks.iter().flatten().all(|meter| {
            let ordered = meter.track > previous;
            previous = meter.track;
            ordered && peak(meter.peak)
        })
}

fn merge(peak: &mut [f32; 2], previous: [f32; 2]) {
    peak[0] = peak[0].max(previous[0]);
    peak[1] = peak[1].max(previous[1]);
}

impl MeterCache {
    pub(super) fn collect(&mut self, driver: &mut impl ControlDriver, gate: &AudioGate) {
        let Some(wanted) = gate.desired_tag().filter(|tag| gate.permits(*tag)) else {
            return;
        };
        // A reactivation can have the very same document tag, but it always
        // has a new running flag and a fresh engine clock.
        if self
            .gate
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(&old.running, &gate.running))
        {
            self.gate = Some(gate.clone());
            self.last_frame = 0;
            self.pending = None;
        }
        for _ in 0..studio_audio_engine::METER_CAPACITY {
            let Some(mut snapshot) = driver.try_meters() else {
                break;
            };
            if tag(snapshot.scope) != wanted
                || snapshot.engine_frame.0 <= self.last_frame
                || !valid(&snapshot)
            {
                continue;
            }
            if let Some(last) = &self.pending
                && last.snapshot.scope == snapshot.scope
            {
                merge(&mut snapshot.master, last.snapshot.master);
                for (next, old) in snapshot
                    .compressors
                    .iter_mut()
                    .flatten()
                    .zip(last.snapshot.compressors.iter().flatten())
                {
                    if next.device == old.device && next.device != 0 {
                        next.merge(*old);
                    }
                }
                for (next, old) in snapshot.tracks.iter_mut().zip(&last.snapshot.tracks) {
                    if let (Some(next), Some(old)) = (next, old)
                        && next.track == old.track
                    {
                        merge(&mut next.peak, old.peak);
                    }
                }
            }
            self.last_frame = snapshot.engine_frame.0;
            self.pending = Some(CachedMeters {
                snapshot,
                observed_at: Instant::now(),
            });
        }
    }

    pub(super) fn take(&mut self) -> Option<CachedMeters> {
        let gate = self.gate.as_ref()?;
        let pending = self.pending.take()?;
        let scope = tag(pending.snapshot.scope);
        (gate.permits(scope) && gate.desired_tag() == Some(scope)).then_some(pending)
    }
}
