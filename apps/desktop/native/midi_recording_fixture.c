/* Controlled official-ALSA-ABI fixture for the desktop recording scenario.
 * All calls are on the MIDI control owner, never on the audio callback.
 * A test-owned text file feeds events only AFTER recording admission. */
#define _POSIX_C_SOURCE 200809L
#include <alsa/asoundlib.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
struct Owner { int subscribed; long position; snd_seq_event_t event; };
struct Info { int client,port; };
struct Sub { snd_seq_addr_t sender,dest; };
int snd_seq_open(snd_seq_t **out,const char *name,int streams,int mode) {
 (void)name;(void)streams;(void)mode;*out=(snd_seq_t*)calloc(1,sizeof(struct Owner));return *out?0:-ENOMEM;
}
int snd_seq_close(snd_seq_t *seq){free(seq);return 0;}
int snd_seq_client_id(snd_seq_t *seq){(void)seq;return 120;}
int snd_seq_set_client_name(snd_seq_t *seq,const char *name){(void)seq;(void)name;return 0;}
int snd_seq_create_simple_port(snd_seq_t *seq,const char *name,unsigned caps,unsigned type){(void)seq;(void)name;(void)caps;(void)type;return 0;}
int snd_seq_connect_from(snd_seq_t *seq,int mine,int client,int port){(void)mine;if(client!=24||port!=3)return -ENOENT;((struct Owner*)seq)->subscribed=1;return 0;}
int snd_seq_disconnect_from(snd_seq_t *seq,int mine,int client,int port){(void)mine;(void)client;(void)port;((struct Owner*)seq)->subscribed=0;return 0;}
int snd_seq_client_info_malloc(snd_seq_client_info_t **p){*p=(snd_seq_client_info_t*)calloc(1,sizeof(struct Info));return *p?0:-ENOMEM;}
void snd_seq_client_info_free(snd_seq_client_info_t *p){free(p);}
void snd_seq_client_info_set_client(snd_seq_client_info_t *p,int id){((struct Info*)p)->client=id;}
int snd_seq_client_info_get_client(const snd_seq_client_info_t *p){return ((const struct Info*)p)->client;}
const char *snd_seq_client_info_get_name(snd_seq_client_info_t *p){(void)p;return "Studio MIDI fixture";}
int snd_seq_query_next_client(snd_seq_t *s,snd_seq_client_info_t *p){(void)s;struct Info*i=(struct Info*)p;if(i->client>=24)return -ENOENT;i->client=24;return 0;}
int snd_seq_port_info_malloc(snd_seq_port_info_t **p){*p=(snd_seq_port_info_t*)calloc(1,sizeof(struct Info));return *p?0:-ENOMEM;}
void snd_seq_port_info_free(snd_seq_port_info_t *p){free(p);}
void snd_seq_port_info_set_client(snd_seq_port_info_t *p,int id){((struct Info*)p)->client=id;}
void snd_seq_port_info_set_port(snd_seq_port_info_t *p,int id){((struct Info*)p)->port=id;}
int snd_seq_port_info_get_client(const snd_seq_port_info_t *p){return ((const struct Info*)p)->client;}
int snd_seq_port_info_get_port(const snd_seq_port_info_t *p){return ((const struct Info*)p)->port;}
const char *snd_seq_port_info_get_name(const snd_seq_port_info_t *p){(void)p;return "On/Off test source";}
unsigned snd_seq_port_info_get_capability(const snd_seq_port_info_t *p){(void)p;return SND_SEQ_PORT_CAP_READ|SND_SEQ_PORT_CAP_SUBS_READ;}
unsigned snd_seq_port_info_get_type(const snd_seq_port_info_t *p){(void)p;return SND_SEQ_PORT_TYPE_MIDI_GENERIC;}
int snd_seq_query_next_port(snd_seq_t *s,snd_seq_port_info_t *p){(void)s;struct Info*i=(struct Info*)p;if(i->port>=3)return -ENOENT;i->port=3;return 0;}
int snd_seq_get_any_port_info(snd_seq_t *s,int c,int p,snd_seq_port_info_t *out){(void)s;if(c!=24||p!=3)return -ENOENT;struct Info*i=(struct Info*)out;i->client=c;i->port=p;return 0;}
int snd_seq_port_subscribe_malloc(snd_seq_port_subscribe_t **p){*p=(snd_seq_port_subscribe_t*)calloc(1,sizeof(struct Sub));return *p?0:-ENOMEM;}
void snd_seq_port_subscribe_free(snd_seq_port_subscribe_t *p){free(p);}
void snd_seq_port_subscribe_set_sender(snd_seq_port_subscribe_t *p,const snd_seq_addr_t *a){((struct Sub*)p)->sender=*a;}
void snd_seq_port_subscribe_set_dest(snd_seq_port_subscribe_t *p,const snd_seq_addr_t *a){((struct Sub*)p)->dest=*a;}
int snd_seq_get_port_subscription(snd_seq_t *seq,snd_seq_port_subscribe_t *p){(void)p;return ((struct Owner*)seq)->subscribed?0:-ENOENT;}
int snd_seq_drop_input(snd_seq_t *seq){(void)seq;return 0;}
int snd_seq_event_input(snd_seq_t *seq,snd_seq_event_t **out){
 struct Owner*o=(struct Owner*)seq;if(!o->subscribed)return -EAGAIN;
 const char *path=getenv("STUDIO_MIDI_FIXTURE_EVENTS");if(!path)return -EAGAIN;
 FILE*f=fopen(path,"r");if(!f)return -EAGAIN;
 if(fseek(f,o->position,SEEK_SET)){fclose(f);return -EIO;}
 char line[64],kind[8];int key=0,velocity=0;
 if(!fgets(line,sizeof(line),f)){fclose(f);return -EAGAIN;}
 o->position=ftell(f);fclose(f);
 if(sscanf(line,"%7s %d %d",kind,&key,&velocity)<2||key<0||key>127||velocity<0||velocity>127)return -EINVAL;
 memset(&o->event,0,sizeof(o->event));o->event.type=!strcmp(kind,"on")?SND_SEQ_EVENT_NOTEON:SND_SEQ_EVENT_NOTEOFF;
 o->event.source.client=24;o->event.source.port=3;o->event.data.note.note=(unsigned char)key;o->event.data.note.velocity=(unsigned char)velocity;
 *out=&o->event;return 0;
}
