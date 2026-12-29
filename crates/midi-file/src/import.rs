use crate::validation::{check_cancel, to_beats, validate};
use crate::{
    BeatTime, ControllerInput, ImportPolicy, ImportReport, NoteInput, NotePatternInput, ParsedMidi,
};
use midly::{MetaMessage, MidiMessage, TrackEventKind};
use std::{collections::VecDeque, sync::atomic::AtomicBool};
use studio_realtime_contracts::TICKS_PER_BEAT;
struct Part {
    controllers: Vec<ControllerInput>,
    notes: Vec<NoteInput>,
    open: [VecDeque<usize>; 128],
}
impl Part {
    fn new(capacity: u16, controllers: u16) -> Self {
        Self {
            notes: Vec::with_capacity(usize::from(capacity)),
            controllers: Vec::with_capacity(usize::from(controllers)),
            open: std::array::from_fn(|_| VecDeque::new()),
        }
    }
}
#[derive(Clone, Copy)]
enum Warning {
    Metadata = 0,
    Controls = 1,
    Sustain = 2,
    Program = 3,
    Pitch = 4,
    Pressure = 5,
    SysEx = 6,
    Context = 7,
    Unknown = 8,
    Release = 9,
    Name = 10,
    Resolution = 11,
    Tempo = 12,
    Signature = 13,
}
struct Reporter {
    report: ImportReport,
    seen: u16,
}
impl Reporter {
    fn warning(&mut self, kind: Warning) {
        let bit = 1u16 << (kind as u16);
        if self.seen & bit != 0 {
            return;
        }
        self.seen |= bit;
        let message = match kind {
            Warning::Metadata => {
                "Métadonnées textuelles/repères non représentés dans les patterns."
            }
            Warning::Controls => {
                "Contrôleurs CC et banques ignorés ; seules les notes sont importées."
            }
            Warning::Sustain => "Sustain ignoré : les durées suivent les note-offs physiques.",
            Warning::Program => "Programmes ignorés : aucun instrument GM n’est adopté.",
            Warning::Pitch => "Pitch bend ignoré.",
            Warning::Pressure => "Aftertouch/pression ignorés.",
            Warning::SysEx => "SysEx/escape ignorés ; aucun message n’est exécuté.",
            Warning::Context => "Préfixes canal/port et offset SMPTE ignorés.",
            Warning::Unknown => "Métadonnées inconnues/de séquenceur ignorées.",
            Warning::Release => {
                "Vélocités de relâchement non nulles ignorées ; timing des fins conservé."
            }
            Warning::Name => {
                "Noms tronqués/normalisés en UTF-8, sans dépasser 512 octets par partie."
            }
            Warning::Resolution => {
                "Positions converties par arrondi au tick interne (960000 ticks/quart)."
            }
            Warning::Tempo => {
                "Tempo du fichier compté mais non adopté ; le tempo du projet est conservé."
            }
            Warning::Signature => {
                "Métrique du fichier comptée mais non adoptée ; celle du projet est conservée."
            }
        };
        self.report.warnings.push(message.into());
    }
    fn ignored(&mut self, kind: Warning) {
        self.report.ignored_events += 1;
        self.warning(kind);
    }
    fn unsupported(&mut self, policy: ImportPolicy, kind: Warning) -> Result<(), String> {
        if policy == ImportPolicy::RejectUnsupported {
            return Err("Données MIDI de performance non supportées ; choisir explicitement NotesOnly pour les écarter".into());
        }
        self.ignored(kind);
        Ok(())
    }
    fn position(&mut self, ticks: u64) -> Result<i64, String> {
        if (i128::from(ticks) * i128::from(TICKS_PER_BEAT)) % i128::from(self.report.ppq) != 0 {
            self.warning(Warning::Resolution);
        }
        to_beats(ticks, self.report.ppq)
    }
}
fn bounded_name(bytes: &[u8], track: usize, report: &mut Reporter) -> String {
    let prefix = &bytes[..bytes.len().min(480)];
    let mut name = String::from_utf8_lossy(prefix)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    if bytes.len() > 480
        || std::str::from_utf8(prefix).is_err()
        || prefix.iter().any(|&b| b < 32 || b == 127)
    {
        report.warning(Warning::Name);
    }
    if name.len() > 480 {
        let mut end = 480;
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
    }
    if name.trim().is_empty() {
        format!("Piste MIDI {}", track + 1)
    } else {
        name.trim().into()
    }
}
/// Import the validated note and controller subset, retaining source-track/channel partitions,
/// FIFO note pairing, initial silence and each track's EOT extent. No I/O.
pub fn parse_smf(
    bytes: &[u8],
    policy: ImportPolicy,
    cancel: &AtomicBool,
) -> Result<ParsedMidi, String> {
    let valid = validate(bytes, policy, cancel)?;
    let (_, tracks) = midly::parse(bytes).map_err(|e| format!("SMF : {e}"))?;
    let mut reporter = Reporter {
        report: ImportReport {
            ppq: valid.ppq,
            source_tracks: valid.track_count,
            ignored_events: 0,
            tempo_events: 0,
            signature_events: 0,
            warnings: Vec::with_capacity(14),
        },
        seen: 0,
    };
    let mut patterns = Vec::new();
    for (track_index, track) in tracks.enumerate() {
        check_cancel(cancel)?;
        let track = track.map_err(|e| format!("Piste SMF : {e}"))?;
        let mut parts: [Option<Part>; 16] = std::array::from_fn(|_| None);
        let mut absolute = 0u64;
        let mut name_bytes = None;
        let mut length = 0;
        for event in track {
            check_cancel(cancel)?;
            let event = event.map_err(|e| format!("Événement SMF : {e}"))?;
            absolute = absolute
                .checked_add(u64::from(event.delta.as_int()))
                .ok_or("Compteur de ticks MIDI débordé")?;
            match event.kind {
                TrackEventKind::Midi { channel, message } => {
                    let channel = usize::from(channel.as_int());
                    let create = || {
                        Part::new(
                            valid.note_counts[track_index][channel],
                            valid.controller_counts[track_index][channel],
                        )
                    };
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() != 0 => {
                            let position = reporter.position(absolute)?;
                            let part = parts[channel].get_or_insert_with(create);
                            let index = part.notes.len();
                            part.notes.push(NoteInput {
                                key: key.as_int(),
                                velocity: vel.as_int(),
                                start: BeatTime::from_ticks(position),
                                length: BeatTime::ZERO,
                            });
                            part.open[usize::from(key.as_int())].push_back(index);
                        }
                        MidiMessage::NoteOff { key, vel } | MidiMessage::NoteOn { key, vel } => {
                            let position = reporter.position(absolute)?;
                            let part = parts[channel]
                                .as_mut()
                                .ok_or("Note-off orphelin (piste/canal/key)")?;
                            let index = part.open[usize::from(key.as_int())]
                                .pop_front()
                                .ok_or("Note-off orphelin (piste/canal/key)")?;
                            let note = &mut part.notes[index];
                            let duration = position
                                .checked_sub(note.start.ticks())
                                .ok_or("Durée MIDI débordée")?;
                            if duration <= 0 {
                                return Err("Note de durée nulle après conversion MIDI".into());
                            }
                            note.length = BeatTime::from_ticks(duration);
                            if vel.as_int() != 0 {
                                reporter.ignored(Warning::Release);
                            }
                        }
                        MidiMessage::Controller { controller, value } => {
                            if policy == ImportPolicy::NotesOnly {
                                reporter.ignored(if controller.as_int() == 64 {
                                    Warning::Sustain
                                } else {
                                    Warning::Controls
                                });
                            } else {
                                let position = BeatTime::from_ticks(reporter.position(absolute)?);
                                parts[channel].get_or_insert_with(create).controllers.push(
                                    ControllerInput {
                                        position,
                                        channel: channel as u8,
                                        controller: controller.as_int(),
                                        value: value.as_int(),
                                    },
                                );
                            }
                        }
                        MidiMessage::ProgramChange { .. } => {
                            reporter.unsupported(policy, Warning::Program)?
                        }
                        MidiMessage::PitchBend { .. } => {
                            reporter.unsupported(policy, Warning::Pitch)?
                        }
                        MidiMessage::Aftertouch { .. } | MidiMessage::ChannelAftertouch { .. } => {
                            reporter.unsupported(policy, Warning::Pressure)?
                        }
                    }
                }
                TrackEventKind::Meta(meta) => match meta {
                    MetaMessage::EndOfTrack => length = reporter.position(absolute)?,
                    MetaMessage::TrackName(name) if name_bytes.is_none() => name_bytes = Some(name),
                    MetaMessage::Tempo(_) => {
                        reporter.report.tempo_events += 1;
                        reporter.warning(Warning::Tempo);
                    }
                    MetaMessage::TimeSignature(..) => {
                        reporter.report.signature_events += 1;
                        reporter.warning(Warning::Signature);
                    }
                    MetaMessage::MidiChannel(_)
                    | MetaMessage::MidiPort(_)
                    | MetaMessage::SmpteOffset(_) => {
                        reporter.unsupported(policy, Warning::Context)?
                    }
                    MetaMessage::Unknown(..) | MetaMessage::SequencerSpecific(_) => {
                        reporter.unsupported(policy, Warning::Unknown)?
                    }
                    _ => reporter.ignored(Warning::Metadata),
                },
                TrackEventKind::SysEx(_) | TrackEventKind::Escape(_) => {
                    reporter.unsupported(policy, Warning::SysEx)?
                }
            }
        }
        let name = bounded_name(name_bytes.unwrap_or(&[]), track_index, &mut reporter);
        for (channel, part) in parts.into_iter().enumerate() {
            check_cancel(cancel)?;
            if let Some(part) = part {
                if part.open.iter().any(|q| !q.is_empty()) {
                    return Err("Notes MIDI non terminées à EOT".into());
                }
                if length <= 0 {
                    return Err("Partie MIDI de longueur nulle à EOT".into());
                }
                let suffix = format!(" · canal {}", channel + 1);
                patterns.push(NotePatternInput {
                    channel: channel as u8,
                    controllers: part.controllers,
                    name: if name.ends_with(&suffix) {
                        name.clone()
                    } else {
                        format!("{name}{suffix}")
                    },
                    length: BeatTime::from_ticks(length),
                    notes: part.notes,
                });
            }
        }
    }
    check_cancel(cancel)?;
    if patterns.is_empty() {
        return Err("SMF ne contient aucune partie avec notes ou contrôleurs".into());
    }
    Ok(ParsedMidi {
        patterns,
        report: reporter.report,
    })
}
