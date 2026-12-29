/* Controlled ABI assertions using exactly the same official-header shim. */
#include "../native/midi_alsa.c"
#include <assert.h>
_Static_assert(sizeof(StudioMidiEvent) == 12, "project scalar ABI size");
_Static_assert(offsetof(StudioMidiEvent, client) == 4, "project scalar ABI address");
_Static_assert(offsetof(StudioMidiEvent, channel) == 8, "project scalar ABI notes");
static snd_seq_event_t input;
static int input_rc, closes, disconnects;
static int fake_input(snd_seq_t *seq, snd_seq_event_t **event) {
    (void)seq; *event = &input; return input_rc;
}
static snd_seq_event_t written;
static int write_rc;
static int fake_write(snd_seq_t *seq, snd_seq_event_t *event) {
    (void)seq; written = *event; return write_rc;
}
static int fake_close(snd_seq_t *seq) { free(seq); ++closes; return -EIO; }
static int fake_disconnect(snd_seq_t *seq, int input_port, int client, int port) {
    (void)seq; (void)input_port; (void)client; (void)port;
    ++disconnects; return disconnects == 1 ? -EIO : 0;
}
int main(void) {
    StudioMidiAlsa owner = {0};
    owner.seq = (snd_seq_t *)(uintptr_t)1;
    owner.snd_seq_event_input = fake_input;
    StudioMidiEvent output;
    input.type = SND_SEQ_EVENT_NOTEON; input.source.client = 24; input.source.port = 3;
    input.data.note.channel = 2; input.data.note.note = 60; input.data.note.velocity = 100;
    input_rc = 0;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 1);
    assert(output.client == 24 && output.port == 3 && output.channel == 2 && output.key == 60 && output.velocity == 100);
    input_rc = 12; assert(studio_midi_read(&owner, &output) == 0 && output.kind == 1);
    input_rc = -EAGAIN; assert(studio_midi_read(&owner, &output) == -EAGAIN);
    input_rc = -ENOSPC; assert(studio_midi_read(&owner, &output) == -ENOSPC);
    input_rc = 0;
    input.data.note.velocity = 0; assert(studio_midi_read(&owner, &output) == 0 && output.kind == 2);
    input.type = SND_SEQ_EVENT_NOTEOFF; input.data.note.velocity = 100;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 2);
    input.data.note.channel = 16; assert(studio_midi_read(&owner, &output) == 0 && output.kind == 6);
    input.data.note.channel = 2; input.data.note.note = 128;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 6);
    memset(&input, 0, sizeof(input));
    input.type = SND_SEQ_EVENT_SYSEX; input.flags = SND_SEQ_EVENT_LENGTH_VARIABLE;
    input.data.ext.len = UINT32_MAX; input.data.ext.ptr = (void *)(uintptr_t)1;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 4); // never dereference poisoned pointer
    input.flags = SND_SEQ_EVENT_LENGTH_VARUSR; assert(studio_midi_read(&owner, &output) == 0 && output.kind == 4);
    input.flags = SND_SEQ_EVENT_UMP; input.type = SND_SEQ_EVENT_NOTEON;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 4);
    memset(&input, 0, sizeof(input)); input.type = SND_SEQ_EVENT_CONTROLLER;
    input.data.control.channel = 15; input.data.control.param = 64; input.data.control.value = 127;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 3 &&
           output.channel == 15 && output.key == 64 && output.velocity == 127);
    input.data.control.value = -1;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 6);
    input.data.control.value = 67; input.data.control.param = 256;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 6);
    input.data.control.param = 74; input.data.control.channel = 16;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 6);
    input.type = SND_SEQ_EVENT_PORT_EXIT; input.data.addr.client = 24; input.data.addr.port = 3;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 5 && output.client == 24 && output.port == 3);
    input.type = SND_SEQ_EVENT_PORT_UNSUBSCRIBED; input.data.connect.sender.client = 25; input.data.connect.sender.port = 4;
    assert(studio_midi_read(&owner, &output) == 0 && output.kind == 5 && output.client == 25 && output.port == 4);
    convert(NULL, &output); assert(output.kind == 6);
    owner.subscribed = 1; owner.snd_seq_disconnect_from = fake_disconnect;
    assert(studio_midi_unsubscribe(&owner) == -EIO && owner.subscribed == 1);
    assert(studio_midi_unsubscribe(&owner) == 0 && owner.subscribed == 0 && disconnects == 2);
    assert(capable(1, SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_SUBS_WRITE, SND_SEQ_PORT_TYPE_MIDI_GENERIC));
    assert(!capable(1, SND_SEQ_PORT_CAP_WRITE, SND_SEQ_PORT_TYPE_MIDI_GENERIC)); /* Studio input */
    assert(!capable(0, SND_SEQ_PORT_CAP_READ, SND_SEQ_PORT_TYPE_MIDI_GENERIC)); /* Studio output */
    assert(!capable(1, SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_SUBS_READ, SND_SEQ_PORT_TYPE_MIDI_GENERIC));
    assert(!capable(1, SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_SUBS_WRITE, SND_SEQ_PORT_TYPE_MIDI_UMP));
    owner.snd_seq_event_output_direct = fake_write; owner.output = 1; owner.local_port = 4;
    StudioMidiEvent event = { .kind=1, .channel=10, .key=67, .velocity=105 };
    assert(studio_midi_write(&owner, &event) == -ENOTCONN);
    owner.subscribed = 1;
    assert(studio_midi_write(&owner, &event) == 0 && written.type == SND_SEQ_EVENT_NOTEON);
    assert(written.data.note.channel == 10 && written.data.note.note == 67 && written.data.note.velocity == 105);
    assert(written.queue == SND_SEQ_QUEUE_DIRECT && written.source.port == 4 &&
           written.dest.client == SND_SEQ_ADDRESS_SUBSCRIBERS);
    event.kind=2;
    assert(studio_midi_write(&owner, &event) == 0 && written.type == SND_SEQ_EVENT_NOTEOFF);
    event.kind=3;
    assert(studio_midi_write(&owner, &event) == 0 && written.type == SND_SEQ_EVENT_CONTROLLER);
    assert(written.data.control.channel == 10 && written.data.control.param == 67 &&
           written.data.control.value == 105);
    write_rc = -EAGAIN;
    assert(studio_midi_write(&owner, &event) == -EAGAIN);
    event.key = 128;
    assert(studio_midi_write(&owner, &event) == -EINVAL);
    event.key = 60; event.channel = 16;
    assert(studio_midi_write(&owner, &event) == -EINVAL);
    StudioMidiAlsa *closing = calloc(1, sizeof(*closing)); assert(closing);
    closing->seq = (snd_seq_t *)malloc(1); closing->snd_seq_close = fake_close;
    assert(studio_midi_close(closing) == -EIO && closes == 1);
    assert(studio_midi_close(NULL) == 0 && closes == 1);
    puts("MIDI_ABI_PASS: SDK native layouts, rc0/EAGAIN/ENOSPC, velocity0Off, bounds, poisoned VAR/UMP, CC, lost port and consuming close error; no hardware");
    return 0;
}
