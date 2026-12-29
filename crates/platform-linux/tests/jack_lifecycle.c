/* Controlled JACK ABI fixture. No server, device or third-party plugin used. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#include <sys/syscall.h>
typedef int (*process_fn)(uint32_t, void *);
typedef struct client { process_fn process; void *arg; float l[4096],r[4096]; } client;
static void trace(const char *event) {
    const char *path=getenv("STUDIO_JACK_FIXTURE_TRACE");
    if (!path) return;
    FILE *f=fopen(path,"a");
    if (f) {fprintf(f,"%s %ld\n",event,(long)syscall(SYS_gettid));fclose(f);}
}
__attribute__((constructor)) static void loaded(void) {trace("library-load");}
__attribute__((destructor)) static void unloaded(void) {trace("library-unload");}
#ifdef AUDITED_PIPEWIRE
const char *pw_get_library_version(void) {return "1.6.2";}
#endif
void *jack_client_open(const char *name,uint32_t options,uint32_t *status,...) {
#ifdef STUDIO_BLOCK_OPEN
    (void)name;(void)options;(void)status;trace("blocked-client-open");
    /* Controlled native call with no return; its test child owns this thread. */
    for (;;) pause();
#endif
    (void)name; if(options!=1) abort(); *status=0;trace("client-open");return calloc(1,sizeof(client));
}
int jack_deactivate(void *c) {(void)c;trace("client-deactivate");return -5;}
int jack_client_close(void *p) {
    client *c=p;trace("client-close");
    /* The callback referent must remain valid until close has returned. */
    if(c->process && c->process(16,c->arg)!=0) abort();
    free(c);trace("client-consumed");return -7;
}
uint32_t jack_get_sample_rate(void *c) {(void)c;return 48000;}
uint32_t jack_get_buffer_size(void *c) {(void)c;return 64;}
void *jack_port_register(void *p,const char *name,const char *type,unsigned long flags,unsigned long size) {
    (void)type;(void)flags;(void)size;client *c=p;return name[4]=='L'?c->l:c->r;
}
void *jack_port_get_buffer(void *port,uint32_t frames) {(void)frames;return port;}
int jack_set_process_callback(void *p,process_fn f,void *arg) {client*c=p;c->process=f;c->arg=arg;return 0;}
int jack_set_buffer_size_callback(void*c,int(*f)(uint32_t,void*),void*arg){(void)c;(void)f;(void)arg;return 0;}
int jack_set_sample_rate_callback(void*c,int(*f)(uint32_t,void*),void*arg){(void)c;(void)f;(void)arg;return 0;}
int jack_set_xrun_callback(void*c,int(*f)(void*),void*arg){(void)c;(void)f;(void)arg;return 0;}
void jack_on_shutdown(void*c,void(*f)(void*),void*arg){(void)c;(void)f;(void)arg;}
int jack_activate(void *p) {client*c=p;trace("client-activate");return c->process(64,c->arg);}
const char **jack_get_ports(void *c,const char *pattern,const char *type,unsigned long flags) {
    (void)c;(void)pattern;(void)type;(void)flags;const char**names=calloc(3,sizeof(char*));names[0]="fixture:left";names[1]="fixture:right";return names;
}
const char *jack_port_name(void *port) {(void)port;return "Studio:out";}
int jack_connect(void*c,const char*from,const char*to){(void)c;(void)from;(void)to;return 0;}
const char **jack_port_get_all_connections(void*c,const void*port){(void)c;(void)port;const char**names=calloc(2,sizeof(char*));names[0]="fixture:sink";return names;}
int jack_disconnect(void*c,const char*from,const char*to){(void)c;(void)from;(void)to;return 0;}
void jack_free(void *p) {free(p);}
