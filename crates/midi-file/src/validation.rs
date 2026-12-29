//! Exact byte framing not guaranteed by midly's strict/lazy parser.
use crate::{ImportPolicy, MAX_SMF_BYTES};
use std::sync::atomic::{AtomicBool, Ordering};
use studio_domain::{MAX_PATTERN_CONTROLLERS, MAX_PROJECT_CONTROLLERS};
use studio_realtime_contracts::{MAX_PATTERN_NOTES, MAX_PROJECT_NOTES, TICKS_PER_BEAT};
pub(crate) const MAX_TRACKS: usize = 256;
pub(crate) const MAX_PARTS: usize = 64;
pub(crate) const MAX_EVENTS: usize = 1_000_000;
pub(crate) const MAX_DELTA: u64 = 0x0fff_ffff;
pub(crate) fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Opération MIDI annulée".into())
    } else {
        Ok(())
    }
}
pub(crate) struct Validated<'a> {
    pub ppq: u16,
    pub track_count: u16,
    pub tracks: [&'a [u8]; MAX_TRACKS],
    pub note_counts: [[u16; 16]; MAX_TRACKS],
    pub controller_counts: [[u16; 16]; MAX_TRACKS],
}
struct Cursor<'a> {
    remaining: &'a [u8],
}
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let bytes = self
            .remaining
            .get(..n)
            .ok_or("SMF tronqué : longueur/payload incomplet")?;
        self.remaining = &self.remaining[n..];
        Ok(bytes)
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn vlq(&mut self) -> Result<u32, String> {
        let mut n = 0u32;
        for _ in 0..4 {
            let byte = self.byte()?;
            n = (n << 7) | u32::from(byte & 127);
            if byte & 128 == 0 {
                return Ok(n);
            }
        }
        Err("VLQ MIDI supérieur à quatre octets".into())
    }
}
pub(crate) fn to_beats(ticks: u64, ppq: u16) -> Result<i64, String> {
    let numerator = i128::from(ticks) * i128::from(TICKS_PER_BEAT);
    let rounded = (numerator + i128::from(ppq) / 2) / i128::from(ppq);
    i64::try_from(rounded).map_err(|_| "Position musicale MIDI déborde BeatTime".into())
}
pub(crate) fn validate<'a>(
    bytes: &'a [u8],
    policy: ImportPolicy,
    cancel: &AtomicBool,
) -> Result<Validated<'a>, String> {
    check_cancel(cancel)?;
    if bytes.len() > MAX_SMF_BYTES {
        return Err("SMF supérieur à 8 MiB".into());
    }
    let mut c = Cursor { remaining: bytes };
    if c.take(4)? != b"MThd" {
        return Err("Entrée non SMF : RMID/MIDI2 et autres conteneurs non supportés".into());
    }
    if c.take(4)? != [0, 0, 0, 6] {
        return Err("Header SMF : exactement six octets requis".into());
    }
    let h = c.take(6)?;
    let format = u16::from_be_bytes([h[0], h[1]]);
    let count = u16::from_be_bytes([h[2], h[3]]);
    let ppq = u16::from_be_bytes([h[4], h[5]]);
    if format > 1 {
        return Err("Seuls SMF formats 0 et 1 sont supportés".into());
    }
    if count == 0 || usize::from(count) > MAX_TRACKS || (format == 0 && count != 1) {
        return Err("Compte de pistes SMF invalide (1..256, format0=1)".into());
    }
    if ppq == 0 || ppq > 32767 {
        return Err("PPQ requis 1..32767 ; timing SMPTE non supporté".into());
    }
    let mut validated = Validated {
        ppq,
        track_count: count,
        tracks: [&[]; MAX_TRACKS],
        note_counts: [[0; 16]; MAX_TRACKS],
        controller_counts: [[0; 16]; MAX_TRACKS],
    };
    let mut events = 0usize;
    let mut parts = 0usize;
    let mut notes = 0usize;
    let mut controllers = 0usize;
    for track in 0..usize::from(count) {
        check_cancel(cancel)?;
        if c.take(4)? != b"MTrk" {
            return Err("Chunk SMF inconnu ou piste manquante".into());
        }
        let size = c.take(4)?;
        let length = usize::try_from(u32::from_be_bytes([size[0], size[1], size[2], size[3]]))
            .map_err(|_| "Longueur chunk débordée")?;
        let track_bytes = c.take(length)?;
        validated.tracks[track] = track_bytes;
        let mut e = Cursor {
            remaining: track_bytes,
        };
        let mut running = None;
        let mut absolute = 0u64;
        let mut ended = false;
        while !e.remaining.is_empty() {
            check_cancel(cancel)?;
            events += 1;
            if events > MAX_EVENTS {
                return Err("SMF dépasse un million d’événements".into());
            }
            absolute = absolute
                .checked_add(u64::from(e.vlq()?))
                .ok_or("Compteur de ticks MIDI débordé")?;
            let first = e.byte()?;
            let status = if first & 128 != 0 {
                first
            } else {
                running.ok_or("Running status absent ou annulé après meta/SysEx")?
            };
            match status {
                0x80..=0xef => {
                    if first & 128 != 0 {
                        running = Some(status);
                    }
                    let a = if first & 128 == 0 { first } else { e.byte()? };
                    let b = if matches!(status >> 4, 0xc | 0xd) {
                        0
                    } else {
                        e.byte()?
                    };
                    if a > 127 || b > 127 {
                        return Err("Octet data MIDI supérieur à 127".into());
                    }
                    let note_on = status >> 4 == 9 && b != 0;
                    let cc = status >> 4 == 0xb && policy != ImportPolicy::NotesOnly;
                    if note_on || cc {
                        let channel = usize::from(status & 15);
                        let note_count = &mut validated.note_counts[track][channel];
                        let cc_count = &mut validated.controller_counts[track][channel];
                        if *note_count == 0 && *cc_count == 0 {
                            parts += 1;
                            if parts > MAX_PARTS {
                                return Err("SMF dépasse 64 parties utiles (piste, canal)".into());
                            }
                        }
                        if cc {
                            if usize::from(*cc_count) == MAX_PATTERN_CONTROLLERS {
                                return Err("Partie MIDI dépassant 4096 contrôleurs".into());
                            }
                            controllers += 1;
                            if controllers > MAX_PROJECT_CONTROLLERS {
                                return Err("SMF dépassant 100000 contrôleurs".into());
                            }
                            *cc_count += 1;
                        } else {
                            if usize::from(*note_count) == MAX_PATTERN_NOTES {
                                return Err("Partie MIDI dépasse 4096 notes".into());
                            }
                            notes += 1;
                            if notes > MAX_PROJECT_NOTES {
                                return Err("SMF dépasse 100000 notes".into());
                            }
                            *note_count += 1;
                        }
                    }
                }
                0xff => {
                    running = None;
                    let kind = e.byte()?;
                    let size = usize::try_from(e.vlq()?).map_err(|_| "Payload meta débordé")?;
                    let payload = e.take(size)?;
                    let valid = match kind {
                        0x2f => size == 0,
                        0x51 => size == 3,
                        0x58 => size == 4,
                        0x00 => size == 0 || size == 2,
                        0x20 | 0x21 => size == 1,
                        0x54 => size == 5,
                        0x59 => size == 2,
                        _ => true,
                    };
                    if !valid {
                        return Err(
                            "Longueur exacte de méta MIDI invalide (EOT/tempo/métrique/autre fixe)"
                                .into(),
                        );
                    }
                    if kind == 0x20 && payload[0] > 15 || kind == 0x21 && payload[0] > 127 {
                        return Err("Valeur de préfixe canal/port MIDI invalide".into());
                    }
                    if kind == 0x2f {
                        if !e.remaining.is_empty() {
                            return Err(
                                "EOT doit être final, aucun événement/octet après lui".into()
                            );
                        }
                        to_beats(absolute, ppq)?;
                        ended = true;
                    }
                }
                0xf0 | 0xf7 => {
                    running = None;
                    let size = usize::try_from(e.vlq()?).map_err(|_| "Payload SysEx débordé")?;
                    e.take(size)?;
                }
                _ => return Err("Statut système non valide dans SMF".into()),
            }
        }
        if !ended {
            return Err("EOT final manquant".into());
        }
    }
    if !c.remaining.is_empty() {
        return Err("Chunks/compte de pistes incohérents ou octets après dernière piste".into());
    }
    Ok(validated)
}
