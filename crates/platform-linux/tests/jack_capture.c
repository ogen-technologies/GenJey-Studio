/* Original controlled JACK duplex ABI fixture; no real device/server. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
typedef int (*process_fn)(uint32_t, void *);
typedef struct port { int index; int input; float data[4096]; const char *source; } port;
typedef struct client { process_fn process; void *arg; port ports[4]; uint32_t clock; } client;
static client *current;
static int disconnected, alias_inputs, fail_right, ramp_inputs;
void *jack_client_open(const char *name,uint32_t options,uint32_t *status,...) {
    (void)name; if(options!=1) abort(); *status=0;
    current=calloc(1,sizeof(client)); current->clock=UINT32_MAX-15; return current;
}
int jack_deactivate(void*c){(void)c;return 0;}
int jack_client_close(void*c){free(c);current=NULL;return 0;}
uint32_t jack_get_sample_rate(void*c){(void)c;return 48000;}
uint32_t jack_get_buffer_size(void*c){(void)c;return 64;}
uint32_t jack_last_frame_time(void*c){return ((client*)c)->clock;}
void *jack_port_register(void*p,const char*name,const char*type,unsigned long flags,unsigned long size) {
    (void)type;(void)size;client*c=p;int input=flags==1;
    int right=strstr(name,"_R")!=NULL;port*q=&c->ports[(input?2:0)+right];q->index=right;q->input=input;return q;
}
void *jack_port_get_buffer(void*p,uint32_t frames) {
    (void)frames;port*q=p;
    if(alias_inputs&&q->input)return current->ports[q->index].data;
    return q->data;
}
int jack_set_process_callback(void*c,process_fn f,void*arg){((client*)c)->process=f;((client*)c)->arg=arg;return 0;}
int jack_set_buffer_size_callback(void*c,int(*f)(uint32_t,void*),void*arg){(void)c;(void)f;(void)arg;return 0;}
int jack_set_sample_rate_callback(void*c,int(*f)(uint32_t,void*),void*arg){(void)c;(void)f;(void)arg;return 0;}
int jack_set_xrun_callback(void*c,int(*f)(void*),void*arg){(void)c;(void)f;(void)arg;return 0;}
void jack_on_shutdown(void*c,void(*f)(void*),void*arg){(void)c;(void)f;(void)arg;}
int jack_activate(void*c){(void)c;return 0;}
const char **jack_get_ports(void*c,const char*pattern,const char*type,unsigned long flags) {
    (void)c;(void)pattern;(void)type;const char**names=calloc(5,sizeof(char*));
    names[0]=(flags==2)?"fixture:capture_L":"fixture:playback_L";
    names[1]=(flags==2)?"fixture:capture_R":"fixture:playback_R";
    if(flags==2){names[2]="Studio-01:out_L";names[3]="Studio-01:out_R";}return names;
}
const char *jack_port_name(void*p){port*q=p;return q->input?(q->index?"Studio-01:in_R":"Studio-01:in_L"):(q->index?"Studio-01:out_R":"Studio-01:out_L");}
int jack_connect(void*c,const char*from,const char*to){(void)c;
    if(fail_right&&strcmp(to,"Studio-01:in_R")==0)return -7;
    if(strcmp(to,"Studio-01:in_L")==0) current->ports[2].source=strcmp(from,"fixture:capture_R")==0?"fixture:capture_R":"fixture:capture_L";
    if(strcmp(to,"Studio-01:in_R")==0) current->ports[3].source=strcmp(from,"fixture:capture_R")==0?"fixture:capture_R":"fixture:capture_L";
    return 0;
}
int jack_disconnect(void*c,const char*from,const char*to){(void)c;(void)from;
    if(strcmp(to,"Studio-01:in_L")==0) current->ports[2].source=NULL;
    if(strcmp(to,"Studio-01:in_R")==0) current->ports[3].source=NULL;
    return 0;
}
const char **jack_port_get_all_connections(void*c,const void*p){(void)c;const port*q=p;
    const char**names=calloc(2,sizeof(char*)); names[0]=q->input?(disconnected?NULL:q->source):"fixture:playback_L";return names;
}
void jack_free(void*p){free(p);}
void fixture_fail_right(int enabled){fail_right=enabled;}
int fixture_input_connections(void){return !!current->ports[2].source+!!current->ports[3].source;}
void fixture_alias(int enabled){alias_inputs=enabled;}
void fixture_disconnect(int enabled){disconnected=enabled;}
void fixture_gap(uint32_t n){current->clock+=n;}
void fixture_ramp(int enabled){ramp_inputs=enabled;}
void fixture_clock(uint32_t value){current->clock=value;}
int fixture_run(uint32_t frames) {
    if(frames<=4096) for(uint32_t n=0;n<frames;n++) for(int ch=0;ch<2;ch++) {
        port*q=&current->ports[2+ch];float value=(q->source&&strcmp(q->source,"fixture:capture_R")==0)?-.5f:.25f;
        if(ramp_inputs)value+=(q->source&&strcmp(q->source,"fixture:capture_R")==0)?-(float)n/4096.f:(float)n/4096.f;
        q->data[n]=value;if(alias_inputs)current->ports[ch].data[n]=value;
    }
    int result=current->process(frames,current->arg);current->clock+=frames;return result;
}
float fixture_output(int channel,int offset){return current->ports[channel].data[offset];}
