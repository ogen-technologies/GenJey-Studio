//! Thin C ABI only. Native ALSA structures stay in the official-header shim.
use super::output::{MidiOutputDriver, MidiOutputMessage};
use super::{MIDI_MAX_PORTS, MidiDriver, MidiEvent, MidiPort, MidiPortId, MidiReadError};
use std::{
    ffi::{CString, c_char, c_int, c_void},
    marker::PhantomData,
    ptr,
    rc::Rc,
};

#[repr(C)]
#[derive(Default)]
struct ScalarEvent {
    kind: u32,
    client: u16,
    port: u16,
    channel: u8,
    key: u8,
    velocity: u8,
    reserved: u8,
}
#[repr(C)]
struct ScalarPort {
    client: u16,
    port: u16,
    name: [c_char; 256],
}
unsafe extern "C" {
    fn studio_midi_open(library: *const c_char, out: *mut *mut c_void) -> c_int;
    fn studio_midi_open_output(library: *const c_char, out: *mut *mut c_void) -> c_int;
    fn studio_midi_write(owner: *mut c_void, event: *const ScalarEvent) -> c_int;
    fn studio_midi_close(owner: *mut c_void) -> c_int;
    fn studio_midi_discover(owner: *mut c_void, ports: *mut ScalarPort, capacity: usize) -> c_int;
    fn studio_midi_subscribe(owner: *mut c_void, client: u16, port: u16) -> c_int;
    fn studio_midi_unsubscribe(owner: *mut c_void) -> c_int;
    fn studio_midi_discard(owner: *mut c_void) -> c_int;
    fn studio_midi_connected(owner: *mut c_void, client: u16, port: u16) -> c_int;
    fn studio_midi_read(owner: *mut c_void, event: *mut ScalarEvent) -> c_int;
}
pub(super) struct NativeMidiDriver {
    owner: *mut c_void,
    output: bool,
    _not_send: PhantomData<Rc<()>>,
}
impl Default for NativeMidiDriver {
    fn default() -> Self {
        Self {
            owner: ptr::null_mut(),
            output: false,
            _not_send: PhantomData,
        }
    }
}
fn checked(rc: c_int, operation: &str) -> Result<(), String> {
    if rc >= 0 {
        Ok(())
    } else {
        Err(format!(
            "ALSA MIDI {operation} : {} ({rc})",
            std::io::Error::from_raw_os_error(-rc)
        ))
    }
}
impl NativeMidiDriver {
    fn ensure_open(&mut self) -> Result<(), String> {
        if !self.owner.is_null() {
            return Ok(());
        }
        let path = std::env::var_os("STUDIO_ALSA_LIBRARY");
        let library = path
            .map(|p| {
                use std::os::unix::ffi::OsStrExt;
                CString::new(p.as_os_str().as_bytes())
            })
            .transpose()
            .map_err(|_| "Chemin ALSA contenant NUL".to_string())?;
        let open = if self.output {
            studio_midi_open_output
        } else {
            studio_midi_open
        };
        // SAFETY: shim writes one opaque owner; all calls stay on this !Send driver.
        checked(
            unsafe {
                open(
                    library.as_ref().map_or(ptr::null(), |p| p.as_ptr()),
                    &mut self.owner,
                )
            },
            "ouverture non bloquante (aucune source souscrite)",
        )
    }
}
impl MidiDriver for NativeMidiDriver {
    fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
        self.ensure_open()?;
        let mut ports: Vec<ScalarPort> = (0..MIDI_MAX_PORTS)
            .map(|_| ScalarPort {
                client: 0,
                port: 0,
                name: [0; 256],
            })
            .collect();
        // SAFETY: initialized project ABI array exactly capacity, owner exclusive.
        let rc = unsafe { studio_midi_discover(self.owner, ports.as_mut_ptr(), ports.len()) };
        checked(rc, "découverte")?;
        let count = (rc as usize).min(ports.len());
        let clipped = rc as usize > ports.len();
        let mut result: Vec<MidiPort> = ports
            .into_iter()
            .take(count)
            .map(|p| {
                let bytes: Vec<u8> = p
                    .name
                    .iter()
                    .take_while(|&&c| c != 0)
                    .map(|&c| c as u8)
                    .collect();
                MidiPort {
                    id: MidiPortId {
                        client: p.client,
                        port: p.port,
                    },
                    name: String::from_utf8_lossy(&bytes).into_owned(),
                }
            })
            .collect();
        if clipped {
            result.push(MidiPort {
                id: MidiPortId { client: 0, port: 0 },
                name: "[sources supplémentaires tronquées]".into(),
            })
        }
        Ok(result)
    }
    fn subscribe(&mut self, source: MidiPortId) -> Result<(), String> {
        self.ensure_open()?;
        // SAFETY: native validates scalars, no layout is interpreted in Rust.
        checked(
            unsafe { studio_midi_subscribe(self.owner, source.client, source.port) },
            "souscription explicite",
        )
    }
    fn unsubscribe(&mut self) -> Result<(), String> {
        // SAFETY: NULL means unopened; shim handles it without loading ALSA.
        checked(
            unsafe { studio_midi_unsubscribe(self.owner) },
            "désinscription",
        )
    }
    fn discard_input(&mut self) -> Result<(), String> {
        // SAFETY: owner exclusive, no buffer pointer escapes.
        checked(
            unsafe { studio_midi_discard(self.owner) },
            "abandon des entrées anciennes",
        )
    }
    fn source_connected(&mut self, source: MidiPortId) -> Result<bool, String> {
        // SAFETY: native checks port existence AND subscription independently of EAGAIN.
        let rc = unsafe { studio_midi_connected(self.owner, source.client, source.port) };
        checked(rc, "vérification source/souscription")?;
        Ok(rc > 0)
    }
    fn read(&mut self) -> Result<Option<MidiEvent>, MidiReadError> {
        let mut event = ScalarEvent::default();
        // SAFETY: writes only project-owned scalars, never an ALSA payload pointer.
        let rc = unsafe { studio_midi_read(self.owner, &mut event) };
        if rc == -11 {
            return Ok(None);
        } // EAGAIN on Linux; rc0 is a real event.
        if rc < 0 {
            let error = format!(
                "Lecture ALSA MIDI : {} ({rc})",
                std::io::Error::from_raw_os_error(-rc)
            );
            return Err(if matches!(rc, -28 | -19 | -6 | -2) {
                MidiReadError::InputLost(error)
            } else {
                MidiReadError::Failed(error)
            });
        }
        let source = MidiPortId {
            client: event.client,
            port: event.port,
        };
        Ok(Some(match event.kind {
            1 => MidiEvent::NoteOn {
                source,
                channel: event.channel,
                key: event.key,
                velocity: event.velocity,
            },
            2 => MidiEvent::NoteOff {
                source,
                channel: event.channel,
                key: event.key,
            },
            3 => MidiEvent::ControlChange {
                source,
                channel: event.channel,
                controller: event.key,
                value: event.velocity,
            },
            4 => MidiEvent::Ignored,
            5 => MidiEvent::SourceLost(source),
            _ => MidiEvent::Malformed,
        }))
    }
    fn close(&mut self) -> Result<(), String> {
        let owner = std::mem::replace(&mut self.owner, ptr::null_mut());
        // SAFETY: consumes exactly once even if snd_seq_close returns an error.
        checked(
            unsafe { studio_midi_close(owner) },
            "fermeture (handle consommé)",
        )
    }
}
impl Drop for NativeMidiDriver {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub(super) struct NativeOutput(NativeMidiDriver);

impl Default for NativeOutput {
    fn default() -> Self {
        Self(NativeMidiDriver {
            output: true,
            ..NativeMidiDriver::default()
        })
    }
}

impl MidiOutputDriver for NativeOutput {
    fn discover(&mut self) -> Result<Vec<MidiPort>, String> {
        self.0.discover()
    }
    fn subscribe(&mut self, port: MidiPortId) -> Result<(), String> {
        self.0.subscribe(port)
    }
    fn connected(&mut self, port: MidiPortId) -> Result<bool, String> {
        self.0.source_connected(port)
    }
    fn unsubscribe(&mut self) -> Result<(), String> {
        self.0.unsubscribe()
    }
    fn close(&mut self) -> Result<(), String> {
        self.0.close()
    }
    fn write(&mut self, channel: u8, message: MidiOutputMessage) -> Result<(), String> {
        let (kind, key, velocity) = match message {
            MidiOutputMessage::On { key, velocity } => (1, key, velocity),
            MidiOutputMessage::Off { key } => (2, key, 0),
            MidiOutputMessage::Controller { controller, value } => (3, controller, value),
            MidiOutputMessage::Panic => return Err("Panique MIDI non décomposée".into()),
        };
        let event = ScalarEvent {
            kind,
            channel,
            key,
            velocity,
            ..Default::default()
        };
        // SAFETY: the owner is private to this thread; the shim consumes only
        // scalar values and sends synchronously without retaining pointers.
        checked(
            unsafe { studio_midi_write(self.0.owner, &event) },
            "envoi direct",
        )
    }
}
