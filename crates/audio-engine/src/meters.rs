//! Audio-owned maxima, transferred by value only. A blocked reader extends
//! the current window without delaying the callback or losing an impulse.
use rtrb::{Consumer, Producer, RingBuffer};
use studio_realtime_contracts::{EngineFrame, MeterSnapshot, PlaybackScope};

pub const METER_CAPACITY: usize = 2;
const REFRESH_HZ: u32 = 30;

pub(super) struct MeterPublisher {
    sender: Producer<MeterSnapshot>,
    window: MeterSnapshot,
    next_frame: u64,
}

impl MeterPublisher {
    pub(super) fn pair(scope: PlaybackScope) -> (Box<Self>, Consumer<MeterSnapshot>) {
        let (sender, receiver) = RingBuffer::new(METER_CAPACITY);
        (
            Box::new(Self {
                sender,
                window: MeterSnapshot::empty(scope),
                next_frame: 0,
            }),
            receiver,
        )
    }

    pub(super) fn begin(&mut self, scope: PlaybackScope) -> &mut MeterSnapshot {
        if scope != self.window.scope {
            self.window = MeterSnapshot::empty(scope);
            self.next_frame = 0;
        }
        &mut self.window
    }

    pub(super) fn finish(&mut self, frame: EngineFrame, left: &[f32], right: &[f32]) {
        let mut peak = self.window.master;
        for (&l, &r) in left.iter().zip(right) {
            peak[0] = peak[0].max(l.abs());
            peak[1] = peak[1].max(r.abs());
        }
        if peak[0].is_finite() && peak[1].is_finite() {
            self.window.master = peak;
        }
        if frame.0 < self.next_frame || self.sender.is_full() || self.sender.is_abandoned() {
            return;
        }
        self.window.engine_frame = frame;
        if self.sender.push(self.window).is_ok() {
            let period = u64::from(self.window.scope.rate.div_ceil(REFRESH_HZ));
            // Keep the cadence independent of quantum rounding. After a stall
            // resume from this block rather than sending a burst of catch-ups.
            self.next_frame = if self.next_frame == 0 || frame.0 - self.next_frame >= period {
                frame.0.saturating_add(period)
            } else {
                self.next_frame.saturating_add(period)
            };
            self.window = MeterSnapshot::empty(self.window.scope);
        }
    }
}
