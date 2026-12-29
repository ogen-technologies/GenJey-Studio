#ifndef STUDIO_MIDI_ALSA_H
#define STUDIO_MIDI_ALSA_H
#include <stdint.h>
#include <stddef.h>
/* Project-owned C ABI. These are scalars, never an ALSA native layout. */
typedef struct {
    uint32_t kind; /* 1 On, 2 Off, 3 Controller, 4 Ignored, 5 SourceLost, 6 Malformed */
    uint16_t client, port;
    uint8_t channel, key, velocity, reserved; /* CC uses key = number and velocity = value. */
} StudioMidiEvent;
typedef struct { uint16_t client, port; char name[256]; } StudioMidiPort;
typedef struct StudioMidiAlsa StudioMidiAlsa;
int studio_midi_open(const char *library, StudioMidiAlsa **out);
int studio_midi_open_output(const char *library, StudioMidiAlsa **out);
int studio_midi_write(StudioMidiAlsa *owner, const StudioMidiEvent *event);
int studio_midi_close(StudioMidiAlsa *owner);
int studio_midi_discover(StudioMidiAlsa *owner, StudioMidiPort *ports, size_t capacity);
int studio_midi_subscribe(StudioMidiAlsa *owner, uint16_t client, uint16_t port);
int studio_midi_unsubscribe(StudioMidiAlsa *owner);
int studio_midi_discard(StudioMidiAlsa *owner);
int studio_midi_connected(StudioMidiAlsa *owner, uint16_t client, uint16_t port);
/* Returns 0 for a converted event, -EAGAIN for no input. rc0 from ALSA is valid. */
int studio_midi_read(StudioMidiAlsa *owner, StudioMidiEvent *event);
#endif
