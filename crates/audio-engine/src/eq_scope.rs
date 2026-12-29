//! Bounded stereo taps for live plans (pre-insert or post-master). The audio thread only copies
//! small stereo packets. A slow or absent reader never stalls the callback.
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

const CHUNK: usize = 128;
const WINDOW: usize = 4096;
const CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug)]
struct Packet {
    device: u64,
    sequence: u64,
    count: usize,
    samples: [[f32; 2]; CHUNK],
}

#[derive(Debug)]
pub(crate) struct Sender {
    wanted: Arc<AtomicU64>,
    tx: Producer<Packet>,
    next: Packet,
    filled: usize,
}

pub(crate) struct Reader {
    wanted: Arc<AtomicU64>,
    rx: Consumer<Packet>,
    last: Option<u64>,
    window: Vec<[f32; 2]>,
}

pub(crate) fn pair() -> (Sender, Reader) {
    let (tx, rx) = RingBuffer::new(CAPACITY);
    let wanted = Arc::new(AtomicU64::new(0));
    (
        Sender {
            wanted: wanted.clone(),
            tx,
            filled: 0,
            next: Packet {
                device: 0,
                sequence: 0,
                count: CHUNK,
                samples: [[0.; 2]; CHUNK],
            },
        },
        Reader {
            wanted,
            rx,
            last: None,
            window: Vec::new(),
        },
    )
}

impl Sender {
    // A final incomplete packet can contain the loudest sample of the mix.
    // Send it before the backend acknowledges stop, even if it parks then.
    pub fn stop_master(&mut self) {
        if self.filled != 0 {
            self.send();
        }
        self.begin(false);
    }

    fn send(&mut self) {
        self.next.count = self.filled;
        let _ = self.tx.push(self.next);
        self.next.sequence = self.next.sequence.wrapping_add(1);
        self.filled = 0;
    }

    pub fn capture_master(&mut self, playing: bool, left: &[f32], right: &[f32]) -> bool {
        if !playing {
            self.stop_master();
            return false;
        }
        if !self.begin(true) {
            return false;
        }
        self.capture(self.next.device, left, right);
        true
    }

    pub fn begin(&mut self, playing: bool) -> bool {
        let target = if playing && !self.tx.is_abandoned() {
            self.wanted.load(Ordering::Relaxed)
        } else {
            0
        };
        if target != self.next.device {
            self.next.device = target;
            self.next.sequence = self.next.sequence.wrapping_add(1);
            self.filled = 0;
        }
        target != 0
    }

    pub fn capture(&mut self, device: u64, left: &[f32], right: &[f32]) {
        if self.next.device != device {
            return;
        }
        for (&l, &r) in left.iter().zip(right) {
            self.next.samples[self.filled] = [l, r];
            self.filled += 1;
            if self.filled == CHUNK {
                self.send();
            }
        }
    }
}

impl Reader {
    // Never chase a moving producer. A gap (including an overrun) starts a
    // fresh analysis window and the first packet of a new request is tagged.
    pub fn drain(&mut self, device: u64, mut feed: impl FnMut(bool, &[[f32; 2]])) {
        if self.wanted.swap(device, Ordering::Relaxed) != device {
            self.last = None;
            for _ in 0..self.rx.slots() {
                let _ = self.rx.pop();
            }
            return;
        }
        for _ in 0..self.rx.slots() {
            let Ok(packet) = self.rx.pop() else { break };
            if device == 0 || packet.device != device {
                continue;
            }
            let restart = self
                .last
                .is_none_or(|n| n.wrapping_add(1) != packet.sequence);
            self.last = Some(packet.sequence);
            feed(restart, &packet.samples[..packet.count]);
        }
    }

    pub fn read(&mut self, device: u64) -> Option<&[[f32; 2]]> {
        // Only the EQ needs a contiguous window. Allocate once on its
        // first request, on the reader side.
        if device != 0 && self.window.capacity() == 0 {
            self.window.reserve(WINDOW + CAPACITY * CHUNK);
        }
        let mut window = std::mem::take(&mut self.window);
        let mut fresh = false;
        self.drain(device, |restart, samples| {
            if restart {
                window.clear();
            }
            window.extend_from_slice(samples);
            fresh = true;
        });
        self.window = window;
        if !fresh {
            return None;
        }
        if self.window.len() < WINDOW {
            return None;
        }
        self.window.drain(..self.window.len() - WINDOW);
        Some(&self.window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn master_flushes_once_and_recovers_without_joining_discontinuous_audio() {
        let (mut send, mut read) = pair();
        read.drain(1, |_, _| unreachable!());
        assert!(send.capture_master(true, &[0.2; 27], &[0.6; 27]));
        send.stop_master();
        send.stop_master();
        let mut count = 0;
        read.drain(1, |restart, frames| {
            assert!(restart);
            assert_eq!(frames, &[[0.2, 0.6]; 27]);
            count += 1;
        });
        assert_eq!(count, 1);
        assert!(send.capture_master(true, &[1.; CHUNK], &[0.; CHUNK]));
        read.drain(1, |restart, _| assert!(restart));
        drop(read);
        assert!(!send.capture_master(true, &[0.; 7], &[1.; 7]));
    }

    #[test]
    fn spectrum_tap_is_scoped_and_recovers_after_overflow() {
        let (mut send, mut read) = pair();
        assert!(!send.begin(true));
        assert!(read.read(2).is_none());
        assert!(send.begin(true));
        for _ in 0..CAPACITY + 1 {
            send.capture(1, &[1.; CHUNK], &[1.; CHUNK]);
            send.capture(2, &[0.5; CHUNK], &[-0.5; CHUNK]);
        }
        assert_eq!(read.read(2).unwrap(), &[[0.5, -0.5]; WINDOW]);
        send.capture(2, &[1.; CHUNK], &[1.; CHUNK]);
        assert!(read.read(2).is_none());
        assert!(read.read(3).is_none());
        assert!(send.begin(true));
        send.capture(3, &[1.; WINDOW], &[0.; WINDOW]);
        assert_eq!(read.read(3).unwrap(), &[[1., 0.]; WINDOW]);
        assert!(!send.begin(false));
        assert!(read.read(0).is_none());
        assert!(!send.begin(true));
    }
}
