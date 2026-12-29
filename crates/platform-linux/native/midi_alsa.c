#define _POSIX_C_SOURCE 200809L
#include "midi_alsa.h"
#include <alsa/asoundlib.h>
#include <dlfcn.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>

/* The exact native signatures and layouts come only from the official SDK. */
#define API_FUNCTIONS(X) \
 X(snd_seq_open) X(snd_seq_close) X(snd_seq_client_id) X(snd_seq_set_client_name) \
 X(snd_seq_create_simple_port) \
 X(snd_seq_client_info_malloc) X(snd_seq_client_info_free) \
 X(snd_seq_client_info_set_client) X(snd_seq_client_info_get_client) \
 X(snd_seq_client_info_get_name) X(snd_seq_query_next_client) \
 X(snd_seq_port_info_malloc) X(snd_seq_port_info_free) \
 X(snd_seq_port_info_set_client) X(snd_seq_port_info_set_port) \
 X(snd_seq_port_info_get_client) X(snd_seq_port_info_get_port) \
 X(snd_seq_port_info_get_name) X(snd_seq_port_info_get_capability) \
 X(snd_seq_port_info_get_type) X(snd_seq_query_next_port) X(snd_seq_get_any_port_info) \
 X(snd_seq_port_subscribe_malloc) X(snd_seq_port_subscribe_free) \
 X(snd_seq_port_subscribe_set_sender) X(snd_seq_port_subscribe_set_dest) \
 X(snd_seq_get_port_subscription)
#define INPUT_FUNCTIONS(X) X(snd_seq_connect_from) X(snd_seq_disconnect_from) X(snd_seq_event_input) X(snd_seq_drop_input)
#define OUTPUT_FUNCTIONS(X) X(snd_seq_connect_to) X(snd_seq_disconnect_to) X(snd_seq_event_output_direct)

struct StudioMidiAlsa {
    void *library;
    snd_seq_t *seq;
    int local_port, subscribed, remote_client, remote_port, output;
#define DECLARE(name) __typeof__(&name) name;
    API_FUNCTIONS(DECLARE)
    INPUT_FUNCTIONS(DECLARE)
    OUTPUT_FUNCTIONS(DECLARE)
#undef DECLARE
};

int studio_midi_close(StudioMidiAlsa *owner) {
    if (!owner) return 0;
    snd_seq_t *seq = owner->seq;
    owner->seq = NULL;
    /* snd_seq_close consumes seq even on an error; never retry this pointer. */
    int result = seq ? owner->snd_seq_close(seq) : 0;
    if (owner->library) dlclose(owner->library);
    free(owner);
    return result;
}

static int open_port(const char *library, StudioMidiAlsa **out, int output) {
    if (!out) return -EINVAL;
    *out = NULL;
    StudioMidiAlsa *owner = calloc(1, sizeof(*owner));
    if (!owner) return -ENOMEM;
    owner->library = dlopen(library ? library : "libasound.so.2", RTLD_NOW | RTLD_LOCAL);
    if (!owner->library) { free(owner); return -ENOENT; }
#define LOAD(name) do { \
    owner->name = (__typeof__(owner->name))dlsym(owner->library, #name); \
    if (!owner->name) { studio_midi_close(owner); return -ENOSYS; } \
} while (0);
    API_FUNCTIONS(LOAD)
    if (output) { OUTPUT_FUNCTIONS(LOAD) }
    else { INPUT_FUNCTIONS(LOAD) }
#undef LOAD
    owner->output = output;
    int rc = owner->snd_seq_open(&owner->seq, "hw", output ? SND_SEQ_OPEN_OUTPUT : SND_SEQ_OPEN_INPUT, SND_SEQ_NONBLOCK);
    if (rc < 0) { studio_midi_close(owner); return rc; }
    rc = owner->snd_seq_set_client_name(owner->seq, output ? "Studio MIDI Out" : "Studio MIDI");
    if (rc < 0) { studio_midi_close(owner); return rc; }
    /* Only the owner subscribes these ports. Neither accepts a third party's
       subscription. The output addresses only its current kernel subscription. */
    owner->local_port = owner->snd_seq_create_simple_port(owner->seq,
        output ? "Sequencer output" : "Live input",
        output ? SND_SEQ_PORT_CAP_READ : SND_SEQ_PORT_CAP_WRITE,
        SND_SEQ_PORT_TYPE_MIDI_GENERIC | SND_SEQ_PORT_TYPE_APPLICATION);
    if (owner->local_port < 0) { rc = owner->local_port; studio_midi_close(owner); return rc; }
    *out = owner;
    return 0;
}

int studio_midi_open(const char *library, StudioMidiAlsa **out) {
    return open_port(library, out, 0);
}
int studio_midi_open_output(const char *library, StudioMidiAlsa **out) {
    return open_port(library, out, 1);
}
static int capable(int output, unsigned caps, unsigned type) {
    unsigned required = output ? SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_SUBS_WRITE :
        SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_SUBS_READ;
    return (caps & required) == required &&
        !(caps & (SND_SEQ_PORT_CAP_NO_EXPORT | SND_SEQ_PORT_CAP_INACTIVE)) &&
        !(type & SND_SEQ_PORT_TYPE_MIDI_UMP) && (type & SND_SEQ_PORT_TYPE_MIDI_GENERIC);
}
int studio_midi_discover(StudioMidiAlsa *owner, StudioMidiPort *ports, size_t capacity) {
    if (!owner || !owner->seq || (!ports && capacity)) return -EINVAL;
    snd_seq_client_info_t *client = NULL;
    snd_seq_port_info_t *port = NULL;
    int rc = owner->snd_seq_client_info_malloc(&client);
    if (rc < 0) return rc;
    rc = owner->snd_seq_port_info_malloc(&port);
    if (rc < 0) { owner->snd_seq_client_info_free(client); return rc; }
    owner->snd_seq_client_info_set_client(client, -1);
    size_t count = 0;
    int own_client = owner->snd_seq_client_id(owner->seq);
    /* ALSA addresses are bytes. Bound enumeration even for a broken driver. */
    for (int c = 0; c < 256; ++c) {
        rc = owner->snd_seq_query_next_client(owner->seq, client);
        if (rc == -ENOENT) { rc = 0; break; }
        if (rc < 0) break;
        int cid = owner->snd_seq_client_info_get_client(client);
        if (cid < 0 || cid > 255) { rc = -EPROTO; break; }
        if (cid == own_client || cid >= SND_SEQ_ADDRESS_UNKNOWN) continue;
        owner->snd_seq_port_info_set_client(port, cid);
        owner->snd_seq_port_info_set_port(port, -1);
        for (int p = 0; p < 256; ++p) {
            rc = owner->snd_seq_query_next_port(owner->seq, port);
            if (rc == -ENOENT) { rc = 0; break; }
            if (rc < 0) break;
            int pid = owner->snd_seq_port_info_get_port(port);
            if (pid < 0 || pid > 255) { rc = -EPROTO; break; }
            if (!capable(owner->output, owner->snd_seq_port_info_get_capability(port), owner->snd_seq_port_info_get_type(port))) continue;
            if (count < capacity) {
                ports[count].client = (uint16_t)cid;
                ports[count].port = (uint16_t)pid;
                const char *cn = owner->snd_seq_client_info_get_name(client);
                const char *pn = owner->snd_seq_port_info_get_name(port);
                snprintf(ports[count].name, sizeof(ports[count].name), "%.127s: %.125s", cn ? cn : "", pn ? pn : "");
            }
            ++count;
            if (count > capacity) goto done;
        }
        if (rc < 0) break;
    }
done:
    owner->snd_seq_port_info_free(port);
    owner->snd_seq_client_info_free(client);
    return rc < 0 ? rc : (int)count;
}

int studio_midi_unsubscribe(StudioMidiAlsa *owner) {
    if (!owner || !owner->seq || !owner->subscribed) return 0;
    int rc = owner->output ?
        owner->snd_seq_disconnect_to(owner->seq, owner->local_port, owner->remote_client, owner->remote_port) :
        owner->snd_seq_disconnect_from(owner->seq, owner->local_port, owner->remote_client, owner->remote_port);
    /* Removal can already have unsubscribed the port in the kernel. */
    if (rc >= 0 || rc == -ENOENT || rc == -ENODEV) owner->subscribed = 0;
    return rc == -ENOENT || rc == -ENODEV ? 0 : rc;
}
int studio_midi_discard(StudioMidiAlsa *owner) {
    return owner && owner->seq && !owner->output ? owner->snd_seq_drop_input(owner->seq) : 0;
}
int studio_midi_connected(StudioMidiAlsa *owner, uint16_t client, uint16_t port) {
    if (!owner || !owner->seq || !owner->subscribed || client > 255 || port > 255) return 0;
    snd_seq_port_info_t *info = NULL;
    int rc = owner->snd_seq_port_info_malloc(&info);
    if (rc < 0) return rc;
    rc = owner->snd_seq_get_any_port_info(owner->seq, client, port, info);
    if (rc >= 0 && !capable(owner->output, owner->snd_seq_port_info_get_capability(info), owner->snd_seq_port_info_get_type(info))) rc = -ENOENT;
    owner->snd_seq_port_info_free(info);
    if (rc == -ENOENT || rc == -ENODEV) return 0;
    if (rc < 0) return rc;
    snd_seq_port_subscribe_t *sub = NULL;
    rc = owner->snd_seq_port_subscribe_malloc(&sub);
    if (rc < 0) return rc;
    snd_seq_addr_t source = { (unsigned char)client, (unsigned char)port };
    snd_seq_addr_t destination = { (unsigned char)owner->snd_seq_client_id(owner->seq), (unsigned char)owner->local_port };
    owner->snd_seq_port_subscribe_set_sender(sub, owner->output ? &destination : &source);
    owner->snd_seq_port_subscribe_set_dest(sub, owner->output ? &source : &destination);
    rc = owner->snd_seq_get_port_subscription(owner->seq, sub);
    owner->snd_seq_port_subscribe_free(sub);
    if (rc == -ENOENT || rc == -ENODEV) return 0;
    return rc < 0 ? rc : 1;
}
int studio_midi_subscribe(StudioMidiAlsa *owner, uint16_t client, uint16_t port) {
    if (!owner || !owner->seq || client >= SND_SEQ_ADDRESS_UNKNOWN || port > 255) return -EINVAL;
    int rc = studio_midi_unsubscribe(owner);
    if (rc < 0) return rc;
    snd_seq_port_info_t *info = NULL;
    rc = owner->snd_seq_port_info_malloc(&info);
    if (rc < 0) return rc;
    rc = owner->snd_seq_get_any_port_info(owner->seq, client, port, info);
    if (rc >= 0 && !capable(owner->output, owner->snd_seq_port_info_get_capability(info), owner->snd_seq_port_info_get_type(info))) rc = -EINVAL;
    owner->snd_seq_port_info_free(info);
    if (rc < 0) return rc;
    rc = owner->output ?
        owner->snd_seq_connect_to(owner->seq, owner->local_port, client, port) :
        owner->snd_seq_connect_from(owner->seq, owner->local_port, client, port);
    if (rc < 0) return rc;
    owner->remote_client = client; owner->remote_port = port; owner->subscribed = 1;
    return 0;
}

/* Deliberately inspect flags before any union. VAR/UMP never follows pointers. */
static void convert(const snd_seq_event_t *in, StudioMidiEvent *out) {
    memset(out, 0, sizeof(*out));
    out->kind = 4;
    if (!in) { out->kind = 6; return; }
    if ((in->flags & SND_SEQ_EVENT_LENGTH_MASK) != SND_SEQ_EVENT_LENGTH_FIXED ||
        (in->flags & SND_SEQ_EVENT_UMP)) return;
    out->client = in->source.client; out->port = in->source.port;
    if (in->type == SND_SEQ_EVENT_NOTEON || in->type == SND_SEQ_EVENT_NOTEOFF) {
        out->channel = in->data.note.channel;
        out->key = in->data.note.note;
        out->velocity = in->data.note.velocity;
        if (out->channel > 15 || out->key > 127 || out->velocity > 127) { out->kind = 6; return; }
        out->kind = in->type == SND_SEQ_EVENT_NOTEON && out->velocity ? 1 : 2;
    } else if (in->type == SND_SEQ_EVENT_CONTROLLER) {
        if (in->data.control.channel > 15 || in->data.control.param > 127 ||
            in->data.control.value < 0 || in->data.control.value > 127) {
            out->kind = 6;
            return;
        }
        out->kind = 3;
        out->channel = in->data.control.channel;
        out->key = (uint8_t)in->data.control.param;
        out->velocity = (uint8_t)in->data.control.value;
    } else if (in->type == SND_SEQ_EVENT_PORT_EXIT) {
        out->kind = 5; out->client = in->data.addr.client; out->port = in->data.addr.port;
    } else if (in->type == SND_SEQ_EVENT_PORT_UNSUBSCRIBED) {
        out->kind = 5; out->client = in->data.connect.sender.client; out->port = in->data.connect.sender.port;
    }
}
int studio_midi_read(StudioMidiAlsa *owner, StudioMidiEvent *event) {
    if (!owner || !owner->seq || owner->output || !event) return -EINVAL;
    snd_seq_event_t *native = NULL;
    int rc = owner->snd_seq_event_input(owner->seq, &native);
    if (rc < 0) return rc;
    convert(native, event);
    return 0;
}

/* Never address a numeric client directly after discovery. A disconnected
   subscription cannot deliver stale packets to a recycled ALSA address. */
int studio_midi_write(StudioMidiAlsa *owner, const StudioMidiEvent *event) {
    if (!owner || !owner->seq || !owner->output || !owner->subscribed) return -ENOTCONN;
    if (!event || event->channel > 15 || event->key > 127 || event->velocity > 127)
        return -EINVAL;
    snd_seq_event_t native;
    snd_seq_ev_clear(&native);
    snd_seq_ev_set_source(&native, owner->local_port);
    snd_seq_ev_set_subs(&native);
    snd_seq_ev_set_direct(&native);
    switch (event->kind) {
        case 1:
            if (!event->velocity) return -EINVAL;
            snd_seq_ev_set_noteon(&native, event->channel, event->key, event->velocity);
            break;
        case 2:
            snd_seq_ev_set_noteoff(&native, event->channel, event->key, 0);
            break;
        case 3:
            snd_seq_ev_set_controller(&native, event->channel, event->key, event->velocity);
            break;
        default: return -EINVAL;
    }
    return owner->snd_seq_event_output_direct(owner->seq, &native);
}
