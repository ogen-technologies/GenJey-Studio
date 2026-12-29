//! Intersect the journal with each audible pass in unrolled frame time.
//! A held note can contribute to several takes, each with positive length.
use super::{MidiRecordedControl, MidiRecordedNote, MidiRecordingReceipt};
use studio_realtime_contracts::{MAX_CAPTURE_PASSES, TransportPosition};

#[derive(Debug)]
pub struct MidiPass {
    pub number: u8,
    pub start: TransportPosition,
    pub end: TransportPosition,
    pub notes: Vec<MidiRecordedNote>,
    pub controllers: Vec<MidiRecordedControl>,
    pub partial: bool,
}
impl MidiRecordingReceipt {
    pub fn passes(&self) -> Vec<MidiPass> {
        let Some(origin) = self.start else {
            return Vec::new();
        };
        let options = self.spec.options();
        let mut result = Vec::new();
        let length = options
            .loop_range
            .map_or(self.end.0 - origin.transport.0, |r| r.end.0 - r.start.0);
        if length <= 0 {
            return result;
        }
        for index in 0..MAX_CAPTURE_PASSES {
            let offset = length * i64::from(index);
            let first = origin.transport.0 + offset;
            let from = options
                .punch
                .map_or(first, |r| (offset + r.start.0).max(first));
            let wanted = options.punch.map_or(first + length, |r| offset + r.end.0);
            let until = wanted.min(self.end.0);
            if until <= from {
                break;
            }
            let mut pass = MidiPass {
                number: index + 1,
                start: TransportPosition(from - offset),
                end: TransportPosition(until - offset),
                notes: Vec::new(),
                controllers: Vec::new(),
                partial: self.incomplete || until < wanted,
            };
            for note in &self.notes {
                let start = note.start.0.max(from);
                let end = note.end.0.min(until);
                if start < end {
                    pass.notes.push(MidiRecordedNote {
                        start: TransportPosition(start - offset),
                        end: TransportPosition(end - offset),
                        ..note.clone()
                    });
                }
            }
            // Carry depressed pedals across a punch or loop boundary, and
            // restore them on playback before this pass's first NoteOn.
            let mut pedal = [None; 16];
            for cc in &self.controllers {
                if cc.at.0 >= until {
                    break;
                }
                if cc.at.0 < from {
                    let m = cc.message;
                    if matches!(m.controller, 64 | 120 | 121 | 123) {
                        pedal[usize::from(m.channel)] =
                            (m.controller == 64 && m.value >= 64).then_some(m);
                    }
                } else {
                    pass.controllers.push(MidiRecordedControl {
                        at: TransportPosition(cc.at.0 - offset),
                        message: cc.message,
                    });
                }
            }
            if !pass.notes.is_empty() || !pass.controllers.is_empty() {
                for message in pedal.into_iter().flatten() {
                    pass.controllers.insert(
                        0,
                        MidiRecordedControl {
                            at: pass.start,
                            message,
                        },
                    );
                }
                result.push(pass);
            }
            if options.loop_range.is_none() {
                break;
            }
        }
        result
    }
}
