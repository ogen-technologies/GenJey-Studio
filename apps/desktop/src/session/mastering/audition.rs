//! Private PipeWire audition. The UI and the ordinary PCM writer share just
//! the next location and the latest controls. No queue of stale seeks, no
//! project edits and no locks or disk access in the engine's audio callback.
use super::Input;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Range {
    frame: usize,
    end: usize,
    repeat: Option<usize>,
}

impl Range {
    pub(super) fn from_input(
        p: &Input,
        frame: usize,
        frames: usize,
        rate: u32,
    ) -> Result<Self, String> {
        if frame >= frames {
            return Err("Position hors du morceau".into());
        }
        let (repeat, end) = if p.looping.unwrap_or(false) {
            let (Some(first), Some(end)) = (p.loop_start, p.loop_end) else {
                return Err("Indiquez les bornes de la boucle".into());
            };
            if end > frames
                || end.saturating_sub(first) < rate.div_ceil(10) as usize
                || !(first..end).contains(&frame)
            {
                return Err("Boucle invalide · sélectionnez au moins 100 ms".into());
            }
            (Some(first), end)
        } else {
            (None, frames)
        };
        Ok(Self { frame, end, repeat })
    }
}

struct Cursor {
    draining: bool,
    range: Range,
    head: usize,
    gains: [f32; 2],
}

pub(crate) struct Player(Mutex<Cursor>);

struct Block {
    first: usize,
    len: usize,
    gains: [f32; 2],
}

impl Player {
    pub(super) fn new(range: Range, gains: [f32; 2]) -> Self {
        Self(Mutex::new(Cursor {
            draining: false,
            head: range.frame,
            range,
            gains,
        }))
    }

    fn cursor(&self) -> std::sync::MutexGuard<'_, Cursor> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn position(&self) -> usize {
        self.cursor().head
    }

    fn live(&self) -> Result<std::sync::MutexGuard<'_, Cursor>, String> {
        let cursor = self.cursor();
        if cursor.draining {
            return Err("Fin du morceau. Appuyez sur Espace pour reprendre.".into());
        }
        Ok(cursor)
    }

    pub(super) fn select(&self, gains: [f32; 2]) -> Result<(), String> {
        self.live()?.gains = gains;
        Ok(())
    }

    pub(super) fn seek(&self, range: Range) -> Result<(), String> {
        let mut c = self.live()?;
        c.head = range.frame;
        c.range = range;
        Ok(())
    }

    // Toggle in place at the next unwritten sample, without replaying the
    // audio queued between the last UI poll and the next writer block.
    pub(super) fn set_loop(&self, p: &Input, frames: usize, rate: u32) -> Result<(), String> {
        let mut c = self.live()?;
        let first = p.loop_start.unwrap_or(0);
        let mut range = Range::from_input(
            p,
            if p.looping == Some(true) { first } else { 0 },
            frames,
            rate,
        )?;
        let at = c.range.frame;
        if range.repeat.is_none() || (range.frame..range.end).contains(&at) {
            range.frame = at;
        }
        c.range = range;
        Ok(())
    }

    fn next(&self, capacity: usize) -> Block {
        let mut c = self.cursor();
        if c.range.frame == c.range.end
            && let Some(start) = c.range.repeat
        {
            c.range.frame = start;
        }
        let first = c.range.frame;
        let len = (c.range.end - first).min(capacity);
        if len > 0 {
            c.head = first;
            c.range.frame += len;
        } else {
            c.draining = true;
        }
        Block {
            first,
            len,
            gains: c.gains,
        }
    }
}

pub(super) struct Mixer {
    mix: [f32; 2],
    speed: f32,
    last: [f32; 2],
    next: usize,
    ramp: usize,
}

impl Mixer {
    pub(super) fn new(gains: [f32; 2], rate: u32) -> Self {
        Self {
            mix: gains,
            speed: 1. - (-1. / (rate as f32 * 0.003)).exp(),
            last: [0.; 2],
            next: 0,
            ramp: (rate / 500) as usize,
        }
    }

    pub(super) fn fill(
        &mut self,
        player: &Player,
        output: &mut [[f32; 2]],
        read: impl FnOnce(usize, &mut [[f32; 4]]) -> Result<(), String>,
    ) -> Result<usize, String> {
        let mut samples = [[0f32; 4]; 512];
        let block = player.next(output.len().min(samples.len()));
        if block.len == 0 {
            return Ok(0);
        }
        // No control lock held during reads or mixing. A jump (including
        // a wrap) is de-clicked over 2 ms without skipping any source frame.
        read(block.first, &mut samples[..block.len])?;
        let ramp = if block.first == self.next {
            0
        } else {
            self.ramp
        };
        for (i, dst) in output[..block.len].iter_mut().enumerate() {
            for (g, target) in self.mix.iter_mut().zip(block.gains) {
                *g += (target - *g) * self.speed;
            }
            let [a, b, c, d] = samples[i];
            *dst = [
                a * self.mix[0] + c * self.mix[1],
                b * self.mix[0] + d * self.mix[1],
            ];
            if i < ramp {
                let t = (i + 1) as f32 / ramp as f32;
                for (v, from) in dst.iter_mut().zip(self.last) {
                    *v = from + (*v - from) * t;
                }
            }
        }
        self.last = output[block.len - 1];
        self.next = block.first + block.len;
        Ok(block.len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn select(start: usize, end: usize) -> Input {
        serde_json::from_value(json!({
            "session":"5", "revision":"7", "looping":true, "loopStart":start, "loopEnd":end
        }))
        .unwrap()
    }

    #[test]
    fn loop_is_half_open_and_cannot_escape_the_cached_mix() {
        let p = select(10_000, 14_410);
        assert!(Range::from_input(&p, 10_000, 14_410, 44100).is_ok());
        assert!(Range::from_input(&p, 14_410, 22_050, 44100).is_err());
        assert!(Range::from_input(&p, 9_999, 22_050, 44100).is_err());
        assert!(Range::from_input(&p, 10_000, 14_409, 44100).is_err());
        assert!(Range::from_input(&p, 10_000, 22_050, 48000).is_err());
        assert!(Range::from_input(&select(9000, 0), 9000, 12000, 48000).is_err());
        assert!(Range::from_input(&select(0, usize::MAX), 0, 12000, 48000).is_err());
    }

    #[test]
    fn seeks_coalesce_wrap_exactly_and_unloop_continues_to_eof() {
        let range = Range {
            frame: 149_998,
            end: 150_000,
            repeat: Some(120_000),
        };
        let player = Player::new(range, [0., 1.]);
        assert_eq!(player.next(512).len, 2);
        assert_eq!(player.next(512).first, 120_000);
        player
            .seek(Range {
                frame: 138_000,
                ..range
            })
            .unwrap();
        player
            .seek(Range {
                frame: 149_993,
                ..range
            })
            .unwrap();
        assert_eq!(player.position(), 149_993);
        let last = player.next(512);
        assert_eq!((last.first, last.len), (149_993, 7));
        let mut toggle = select(120_000, 150_000);
        toggle.looping = Some(false);
        player.set_loop(&toggle, 150_521, 48000).unwrap();
        let following = player.next(512);
        assert_eq!((following.first, following.len), (150_000, 512));
        assert_eq!(player.next(512).len, 9);
        assert_eq!(player.next(512).len, 0);
        assert!(player.seek(range).is_err());
        assert!(player.select([1., 0.]).is_err());
    }

    #[test]
    fn enabling_a_loop_uses_the_next_unwritten_sample() {
        let player = Player::new(
            Range {
                frame: 300,
                end: 100_000,
                repeat: None,
            },
            [1., 0.],
        );
        assert_eq!(player.next(512).first, 300);
        player
            .set_loop(&select(200, 30_000), 100_000, 48000)
            .unwrap();
        assert_eq!(player.next(512).first, 812);
        player
            .set_loop(&select(40_000, 50_000), 100_000, 48000)
            .unwrap();
        assert_eq!(player.next(512).first, 40_000);
    }

    #[test]
    fn private_pcm_switches_versions_at_the_same_frame_and_ends_on_a_partial_block() {
        let gains = [1., 0.];
        let whole = Range {
            frame: 0,
            end: 48_000 * 60 * 6 + 17,
            repeat: None,
        };
        let player = Player::new(whole, gains);
        let mut mixer = Mixer::new(gains, 48000);
        let mut output = [[0f32; 2]; 512];
        let mut at = 0;
        let mut read = |first: usize, dst: &mut [[f32; 4]]| {
            assert_eq!(first, at);
            at += dst.len();
            dst.fill([1., -1., -0.5, 0.25]);
            Ok(())
        };
        assert_eq!(mixer.fill(&player, &mut output, &mut read).unwrap(), 512);
        assert_eq!(output, [[1., -1.]; 512]);
        player.select([0., 0.5]).unwrap();
        for _ in 0..5 {
            assert_eq!(mixer.fill(&player, &mut output, &mut read).unwrap(), 512);
        }
        assert!((output[511][0] + 0.25).abs() < 1e-5);
        assert!((output[511][1] - 0.125).abs() < 1e-5);
        at = whole.end - 529;
        player.seek(Range { frame: at, ..whole }).unwrap();
        for expected in [512, 17, 0] {
            let count = mixer
                .fill(&player, &mut output, |first, dst| {
                    assert_eq!(first, at);
                    at += dst.len();
                    dst.fill([0., 0., 1., 0.]);
                    Ok(())
                })
                .unwrap();
            assert_eq!(count, expected);
        }
        assert_eq!(at, whole.end);
    }
}
