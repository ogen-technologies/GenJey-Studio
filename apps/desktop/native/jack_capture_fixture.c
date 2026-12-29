/* Original autonomous duplex ABI fixture for Qt integration; no audio device.
 * Control owns connections; a single callback thread owns all sample buffers.
 * Atomic connection codes avoid racing control with sample generation. */
#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdatomic.h>
#include <pthread.h>
#include <time.h>
typedef int (*process_fn)(uint32_t,void*);
typedef struct port { int index,input; _Atomic int source; float data[4096]; } port;
typedef struct client { process_fn process; void*arg; port ports[4]; uint32_t clock;
    _Atomic int running; pthread_t thread; long delay_ns; } client;
static const char* names[2]={"fixture:capture_L","fixture:capture_R"};
void* jack_client_open(const char*name,uint32_t options,uint32_t*status,...) {
    (void)name;if(options!=1)abort();*status=0;
    client*c=calloc(1,sizeof(*c));
    if(c){/* Functional fixture cadence; production durability batching is exercised.
       Logical sample clocks remain exact. This is not a hardware deadline test. */
        c->delay_ns=10000000;
        c->clock=UINT32_MAX-2048;atomic_init(&c->running,0);for(int i=0;i<4;i++)atomic_init(&c->ports[i].source,0);}
    return c;
}
static void* cycle(void*p){client*c=p;/* Pace this UI-only ABI fixture for durable disk I/O and GUI gestures.
           Frame/device counters retain their sample semantics; wall time here
           is deliberately not a realtime-performance or hardware claim. */
        struct timespec delay={0,c->delay_ns};
    while(atomic_load(&c->running)){
        for(int ch=0;ch<2;ch++){int source=atomic_load(&c->ports[2+ch].source);
            for(int i=0;i<64;i++)c->ports[2+ch].data[i]=source==1?.25f:(source==2?-.5f:0.f);}
        c->process(64,c->arg);c->clock+=64;nanosleep(&delay,NULL);
    }return NULL;
}
int jack_activate(void*p){client*c=p;atomic_store(&c->running,1);
    int result=pthread_create(&c->thread,NULL,cycle,c);if(result)atomic_store(&c->running,0);return result;}
int jack_deactivate(void*p){client*c=p;if(atomic_exchange(&c->running,0))pthread_join(c->thread,NULL);return 0;}
int jack_client_close(void*p){jack_deactivate(p);free(p);return 0;}
uint32_t jack_get_sample_rate(void*p){(void)p;return 48000;}
uint32_t jack_get_buffer_size(void*p){(void)p;return 64;}
uint32_t jack_last_frame_time(void*p){return ((client*)p)->clock;}
void* jack_port_register(void*p,const char*n,const char*t,unsigned long flags,unsigned long bytes){
    (void)t;(void)bytes;client*c=p;int input=flags==1,right=strstr(n,"_R")!=NULL;
    port*q=&c->ports[(input?2:0)+right];q->input=input;q->index=right;return q;}
void* jack_port_get_buffer(void*p,uint32_t frames){(void)frames;return ((port*)p)->data;}
const char* jack_port_name(void*p){port*q=p;return q->input?(q->index?"Studio:in_R":"Studio:in_L"):(q->index?"Studio:out_R":"Studio:out_L");}
int jack_set_process_callback(void*p,process_fn f,void*arg){client*c=p;c->process=f;c->arg=arg;return 0;}
int jack_set_buffer_size_callback(void*p,int(*f)(uint32_t,void*),void*a){(void)p;(void)f;(void)a;return 0;}
int jack_set_sample_rate_callback(void*p,int(*f)(uint32_t,void*),void*a){(void)p;(void)f;(void)a;return 0;}
int jack_set_xrun_callback(void*p,int(*f)(void*),void*a){(void)p;(void)f;(void)a;return 0;}
void jack_on_shutdown(void*p,void(*f)(void*),void*a){(void)p;(void)f;(void)a;}
const char** jack_get_ports(void*p,const char*pat,const char*type,unsigned long flags){
    (void)p;(void)pat;(void)type;const char**result=calloc(3,sizeof(char*));
    result[0]=flags==2?names[0]:"fixture:playback_L";result[1]=flags==2?names[1]:"fixture:playback_R";return result;}
int jack_connect(void*p,const char*from,const char*to){client*c=p;
    int index=strcmp(to,"Studio:in_L")==0?2:(strcmp(to,"Studio:in_R")==0?3:-1);
    if(index>=0){atomic_store(&c->ports[index].source,strcmp(from,names[1])==0?2:1);}
    return 0;}
int jack_disconnect(void*p,const char*from,const char*to){(void)from;client*c=p;
    int index=strcmp(to,"Studio:in_L")==0?2:(strcmp(to,"Studio:in_R")==0?3:-1);
    if(index>=0){atomic_store(&c->ports[index].source,0);}
    return 0;}
const char** jack_port_get_all_connections(void*c,const void*p){(void)c;const port*q=p;
    const char**result=calloc(2,sizeof(char*));int source=atomic_load(&q->source);
    result[0]=q->input?(source?names[source-1]:NULL):"fixture:playback_L";return result;}
void jack_free(void*p){free(p);}
