/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
#ifndef SF_LIMIT_EVENTS_H
#define SF_LIMIT_EVENTS_H
/* R3, single consumer. Only power:cpu_frequency_limits; a bit requests
 * readback, never a write. No task, register, address or userspace probes,
 * trace switches, pinning, privilege changes or dependency on libbpf. */
#include <errno.h>
#include <fcntl.h>
#include <linux/bpf.h>
#include <linux/perf_event.h>
#include <stdint.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

enum {sf_evt_n=16, sf_evt_gap=150000000}; /* ns; patrol covers coalescing */
struct sf_evt_layout {unsigned id, maximum, cpu;};
struct sf_evt_slot {uint32_t goal, last; uint64_t at;};
struct sf_evt_totals {uint64_t seen, lost;};
struct sf_evt_hint {uint32_t cpu, maximum;};
struct sf_evt_source {int fd; struct perf_event_mmap_page *meta;};
static struct {
  int backend, error, ep, table, ring, prog;
  unsigned active;
  size_t page;
  uint64_t *consumer;
  const uint64_t *producer;
  struct sf_evt_source src[sf_evt_n];
  struct sf_evt_layout layout;
  struct sf_evt_slot slot[sf_evt_n];
  struct sf_evt_totals count;
  uint64_t check_at;
} sf_evt_state={.ep=-1,.table=-1,.ring=-1,.prog=-1};

static int sf_evt_invalid(int err){errno=err;return -1;}
static int sf_evt_read(const char *path,char *text,size_t len){
  int fd=open(path,O_RDONLY|O_CLOEXEC|O_NOFOLLOW|O_NONBLOCK);
  if(fd<0)return -1;
  size_t n=0;int err=0;
  for(;;){
    ssize_t r=read(fd,text+n,len-n);
    if(r<0 && errno==EINTR)continue;
    if(r<=0){if(r<0)err=errno;break;}
    n+=(size_t)r;
    if(n==len){err=EOVERFLOW;break;}
  }
  close(fd);
  if(err)return sf_evt_invalid(err);
  if(!n || memchr(text,0,n))return sf_evt_invalid(EPROTO);
  text[n]=0;return 0;
}
static const char *sf_evt_ws(const char *s){return s+strspn(s," \t\r\n");}
static int sf_evt_word(const char **p,const char *word){
  const char *s=sf_evt_ws(*p);size_t len=strlen(word);
  if(strncmp(s,word,len))return 0;
  *p=s+len;return 1;
}
static int sf_evt_num(const char **p,unsigned *out){
  const char *s=sf_evt_ws(*p);unsigned v=0;
  if(*s<'0' || *s>'9')return 0;
  do {
    v=v*10u+(unsigned)(*s++-'0');
    if(v>65535u)return 0;
  }while(*s>='0' && *s<='9');
  *p=s;*out=v;return 1;
}
/* Validate both identifiers and the complete payload before constructing
 * any context load. Unknown schemas are not an excuse to guess offsets. */
static int sf_evt_format(const char *id,char *text,struct sf_evt_layout *layout){
  struct sf_evt_layout f={0};unsigned fields=0,offsets=0,number;
  if(!sf_evt_num(&id,&f.id) || !f.id || *sf_evt_ws(id))return -1;
  const char *s=text;
  if(!sf_evt_word(&s,"name:") || !sf_evt_word(&s,"cpu_frequency_limits") ||
     !sf_evt_word(&s,"ID:") || !sf_evt_num(&s,&number) || number!=f.id ||
     !sf_evt_word(&s,"format:"))return -1;
  while(sf_evt_word(&s,"field:")){
    s=sf_evt_ws(s);const char *end=strchr(s,';');
    if(!end || end==s || (size_t)(end-s)>80)return -1;
    const char *name=end;
    while(name>s && name[-1]!=' ' && name[-1]!='\t')name--;
    if(name==s)return -1;
    const char *type=s;s=end+1;
    unsigned off,size,sign;
    if(!sf_evt_word(&s,"offset:") || !sf_evt_num(&s,&off) || !sf_evt_word(&s,";") ||
       !sf_evt_word(&s,"size:") || !sf_evt_num(&s,&size) || !sf_evt_word(&s,";") ||
       !sf_evt_word(&s,"signed:") || !sf_evt_num(&s,&sign) || !sf_evt_word(&s,";"))return -1;
    if(!strncmp(name,"common_",7)){
      if(!size || off+size>8 || sign>1)return -1;
      continue; /* never load any common field */
    }
    if((!sf_evt_word(&type,"u32") && !sf_evt_word(&type,"unsigned int") &&
        !sf_evt_word(&type,"__u32")) || sf_evt_ws(type)!=name || sign || size!=4 ||
       off<8 || off>16 || (off&3) || (offsets&(1u<<off)))return -1;
    offsets|=1u<<off;
    if(!strncmp(name,"max_freq;",9)){fields|=1;f.maximum=off;}
    else if(!strncmp(name,"cpu_id;",7)){fields|=2;f.cpu=off;}
    else if(!strncmp(name,"min_freq;",9))fields|=4;
    else return -1;
  }
  if(fields!=7 || (*sf_evt_ws(s) && !sf_evt_word(&s,"print fmt:")))return -1;
  *layout=f;return 0;
}
static int sf_evt_discover(void){
#define SF_EVT_PATH "/events/power/cpu_frequency_limits/"
  static const char *const roots[][2]={
    {"/sys/kernel/tracing" SF_EVT_PATH "id","/sys/kernel/tracing" SF_EVT_PATH "format"},
    {"/sys/kernel/debug/tracing" SF_EVT_PATH "id","/sys/kernel/debug/tracing" SF_EVT_PATH "format"}
  };
#undef SF_EVT_PATH
  char id[32],text[4096];int i=0;
  if(sf_evt_read(roots[0][0],id,sizeof id)){
    if(errno!=ENOENT && errno!=ENOTDIR)return -1;
    i=1;if(sf_evt_read(roots[i][0],id,sizeof id))return -1;
  }
  if(sf_evt_read(roots[i][1],text,sizeof text))return -1;
  if(sf_evt_format(id,text,&sf_evt_state.layout))return sf_evt_invalid(EPROTO);
  return 0;
}

/* Array keys 0..15: {u32 goal, pad, u64 last_ns}; key 16: two atomic
 * counters. No GPL-only helpers. Only {cpu, maximum} leaves the program.
 * Return one even on a miss: don't veto another tracepoint subscriber. */
static int sf_evt_bpf(enum bpf_cmd op,union bpf_attr *arg){
  return (int)syscall(__NR_bpf,op,arg,sizeof *arg);
}
static int sf_evt_program(void){
#define SF_EVT_I(op,d,s,b,k) {.code=(op),.dst_reg=(d),.src_reg=(s),.off=(b),.imm=(k)}
#define SF_EVT_MAP(fd) SF_EVT_I(BPF_LD|BPF_DW|BPF_IMM,1,BPF_PSEUDO_MAP_FD,0,fd),SF_EVT_I(0,0,0,0,0)
#define SF_EVT_K(r,v) SF_EVT_I(BPF_ALU64|BPF_MOV|BPF_K,r,0,0,v)
#define SF_EVT_X(r,v) SF_EVT_I(BPF_ALU64|BPF_MOV|BPF_X,r,v,0,0)
#define SF_EVT_CALL(fn) SF_EVT_I(BPF_JMP|BPF_CALL,0,0,0,BPF_FUNC_##fn)
#define SF_EVT_STACK(off) SF_EVT_X(2,10),SF_EVT_I(BPF_ALU64|BPF_ADD|BPF_K,2,0,0,off)
#define SF_EVT_LOOKUP(off) SF_EVT_MAP(sf_evt_state.table),SF_EVT_STACK(off),SF_EVT_CALL(map_lookup_elem),SF_EVT_I(BPF_JMP|BPF_JEQ|BPF_K,0,0,-1,0)
  struct bpf_insn program[]={
    SF_EVT_I(BPF_LDX|BPF_MEM|BPF_W,6,1,sf_evt_state.layout.cpu,0),
    SF_EVT_I(BPF_JMP|BPF_JGE|BPF_K,6,0,-1,sf_evt_n),
    SF_EVT_I(BPF_LDX|BPF_MEM|BPF_W,7,1,sf_evt_state.layout.maximum,0),
    SF_EVT_I(BPF_STX|BPF_MEM|BPF_W,10,6,-8,0),
    SF_EVT_I(BPF_STX|BPF_MEM|BPF_W,10,7,-4,0),
    SF_EVT_I(BPF_ST|BPF_MEM|BPF_W,10,0,-12,sf_evt_n),
    SF_EVT_LOOKUP(-8),SF_EVT_X(8,0),
    SF_EVT_I(BPF_LDX|BPF_MEM|BPF_W,3,8,0,0),
    SF_EVT_I(BPF_JMP|BPF_JEQ|BPF_K,3,0,-1,0),
    SF_EVT_I(BPF_JMP|BPF_JLE|BPF_X,7,3,-1,0),
    SF_EVT_LOOKUP(-12),SF_EVT_X(9,0),SF_EVT_K(3,1),
    SF_EVT_I(BPF_STX|BPF_XADD|BPF_DW,9,3,0,0),
    SF_EVT_CALL(ktime_get_ns),
    SF_EVT_I(BPF_LDX|BPF_MEM|BPF_DW,3,8,8,0),
    SF_EVT_I(BPF_JMP|BPF_JEQ|BPF_K,3,0,3,0),
    SF_EVT_X(4,0),SF_EVT_I(BPF_ALU64|BPF_SUB|BPF_X,4,3,0,0),
    SF_EVT_I(BPF_JMP|BPF_JLT|BPF_K,4,0,-1,sf_evt_gap),
    SF_EVT_I(BPF_STX|BPF_MEM|BPF_DW,8,0,8,0),
    SF_EVT_MAP(sf_evt_state.ring),SF_EVT_STACK(-8),
    SF_EVT_K(3,sizeof(struct sf_evt_hint)),SF_EVT_K(4,0),SF_EVT_CALL(ringbuf_output),
    SF_EVT_I(BPF_JMP|BPF_JEQ|BPF_K,0,0,-1,0),SF_EVT_K(3,1),
    SF_EVT_I(BPF_STX|BPF_XADD|BPF_DW,9,3,8,0),
    SF_EVT_K(0,1),SF_EVT_I(BPF_JMP|BPF_EXIT,0,0,0,0)
  };
#undef SF_EVT_LOOKUP
#undef SF_EVT_STACK
#undef SF_EVT_CALL
#undef SF_EVT_X
#undef SF_EVT_K
#undef SF_EVT_MAP
#undef SF_EVT_I
  const int n=(int)(sizeof program/sizeof program[0]);
  for(int i=0;i<n;i++)if(program[i].off==-1)program[i].off=(short)(n-3-i);
  union bpf_attr arg={0};
  arg.prog_type=BPF_PROG_TYPE_TRACEPOINT;arg.insn_cnt=n;
  arg.insns=(uintptr_t)program;arg.license=(uintptr_t)"PolyForm-Noncommercial-1.0.0";
  return sf_evt_bpf(BPF_PROG_LOAD,&arg);
}
static int sf_evt_maps(void){
  size_t page=sf_evt_state.page;
  union bpf_attr arg={0};
  arg.map_type=BPF_MAP_TYPE_ARRAY;arg.key_size=4;arg.value_size=sizeof(struct sf_evt_slot);
  arg.max_entries=sf_evt_n+1;
  sf_evt_state.table=sf_evt_bpf(BPF_MAP_CREATE,&arg);
  if(sf_evt_state.table<0)return -1;
  memset(&arg,0,sizeof arg);arg.map_type=BPF_MAP_TYPE_RINGBUF;arg.max_entries=(unsigned)page;
  sf_evt_state.ring=sf_evt_bpf(BPF_MAP_CREATE,&arg);
  if(sf_evt_state.ring<0)return -1;
  void *base=mmap(NULL,page,PROT_READ|PROT_WRITE,MAP_SHARED,sf_evt_state.ring,0);
  if(base==MAP_FAILED)return -1;
  sf_evt_state.consumer=base;
  base=mmap(NULL,3*page,PROT_READ,MAP_SHARED,sf_evt_state.ring,(off_t)page);
  if(base==MAP_FAILED)return -1;
  sf_evt_state.producer=base;
  sf_evt_state.prog=sf_evt_program();
  return sf_evt_state.prog<0?-1:0;
}
static int sf_evt_entry(enum bpf_cmd op,unsigned cpu,void *value){
  union bpf_attr arg={0};
  arg.map_fd=sf_evt_state.table;arg.key=(uintptr_t)&cpu;arg.value=(uintptr_t)value;
  return sf_evt_bpf(op,&arg);
}

static uint64_t sf_evt_now(void){
  struct timespec ts;
  if(clock_gettime(CLOCK_MONOTONIC,&ts))return 0;
  return (uint64_t)ts.tv_sec*1000000000u+(uint64_t)ts.tv_nsec;
}
static unsigned sf_evt_cpus(const char *p){
  unsigned mask=0,lo,hi;
  do {
    if(!sf_evt_num(&p,&lo))return 0;
    hi=lo;
    if(sf_evt_word(&p,"-") && (!sf_evt_num(&p,&hi) || lo>hi))return 0;
    for(unsigned i=lo;i<=hi && i<sf_evt_n;i++)mask|=1u<<i;
  }while(sf_evt_word(&p,","));
  return *sf_evt_ws(p)?0:mask;
}
static void sf_evt_detach(int cpu){
  if(!(sf_evt_state.active&(1u<<cpu)))return;
  struct sf_evt_source *s=&sf_evt_state.src[cpu];
  if(s->meta)munmap(s->meta,2*sf_evt_state.page);
  close(s->fd);s->meta=NULL;sf_evt_state.active&=~(1u<<cpu);
}
static void sf_events_stop(void){
  int err=errno;
  if(sf_evt_state.ep>=0)close(sf_evt_state.ep);
  for(int i=0;i<sf_evt_n;i++)sf_evt_detach(i);
  if(sf_evt_state.consumer)munmap(sf_evt_state.consumer,sf_evt_state.page);
  if(sf_evt_state.producer)munmap((void *)sf_evt_state.producer,3*sf_evt_state.page);
  if(sf_evt_state.prog>=0)close(sf_evt_state.prog);
  if(sf_evt_state.ring>=0)close(sf_evt_state.ring);
  if(sf_evt_state.table>=0)close(sf_evt_state.table);
  sf_evt_state.ep=sf_evt_state.prog=sf_evt_state.ring=sf_evt_state.table=-1;
  sf_evt_state.consumer=NULL;sf_evt_state.producer=NULL;
  sf_evt_state.backend=0;sf_evt_state.check_at=0;
  memset(sf_evt_state.slot,0,sizeof sf_evt_state.slot);
  errno=err;
}
static int sf_evt_attach(int cpu){
  int raw=sf_evt_state.backend==2;
  struct perf_event_attr attr={0};
  attr.type=PERF_TYPE_TRACEPOINT;attr.size=PERF_ATTR_SIZE_VER0;
  attr.config=sf_evt_state.layout.id;attr.disabled=1;
  if(raw){attr.sample_period=1;attr.sample_type=PERF_SAMPLE_RAW;attr.wakeup_events=1;}
  int fd=(int)syscall(__NR_perf_event_open,&attr,-1,cpu,-1,PERF_FLAG_FD_CLOEXEC);
  if(fd<0)return -1;
  struct sf_evt_source *s=&sf_evt_state.src[cpu];
  sf_evt_state.active|=1u<<cpu;s->fd=fd;
  if(raw){
    size_t page=sf_evt_state.page;
    void *map=mmap(NULL,2*page,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
    if(map==MAP_FAILED)return -1;
    s->meta=map;
    if(s->meta->data_offset!=page || s->meta->data_size!=page)return sf_evt_invalid(EPROTO);
    struct epoll_event watch={.events=EPOLLIN,.data.u32=(unsigned)cpu};
    if(epoll_ctl(sf_evt_state.ep,EPOLL_CTL_ADD,fd,&watch))return -1;
  }else if(ioctl(fd,PERF_EVENT_IOC_SET_BPF,sf_evt_state.prog))return -1;
  return ioctl(fd,PERF_EVENT_IOC_ENABLE,0);
}
/* A TRACEPOINT program is linked to trace_event_call's *shared* program
 * array. Attach it once system-wide (-1, one online CPU), not once per CPU
 * (EEXIST or duplicate execution). cpu_id is the reported target, not the
 * CPU running the callback. Native perf instead needs every online source. */
static int sf_evt_online(uint64_t now){
  if(now && now<sf_evt_state.check_at)return 0;
  sf_evt_state.check_at=now+2000000000ULL;
  char text[256];
  if(sf_evt_read("/sys/devices/system/cpu/online",text,sizeof text))return -1;
  unsigned online=sf_evt_cpus(text);
  if(!online)return sf_evt_invalid(ENODEV);
  for(int i=0;i<sf_evt_n;i++)if(!(online&(1u<<i)))sf_evt_detach(i);
  for(int i=0;i<sf_evt_n;i++){
    if(sf_evt_state.backend==1 && sf_evt_state.active)break;
    if((online&~sf_evt_state.active)&(1u<<i))if(sf_evt_attach(i))return -1;
  }
  return 0;
}
static int sf_evt_begin(int backend){
  sf_evt_state.backend=backend;
  if(backend==1){if(sf_evt_maps())return -1;}
  else if((sf_evt_state.ep=epoll_create1(EPOLL_CLOEXEC))<0)return -1;
  return sf_evt_online(sf_evt_now());
}
/* Input 0 off, 1 auto, 2 BPF only, 3 perf only. Return 0/1/2 = off/BPF/perf.
 * A successful auto downgrade retains the first failure's errno. */
static int sf_events_start(int mode){
  sf_events_stop();sf_evt_state.count=(struct sf_evt_totals){0};sf_evt_state.error=0;
  if(!mode)return 0;
  if(mode<0 || mode>3){errno=EINVAL;goto failed;}
  long page=sysconf(_SC_PAGESIZE);
  if(page<4096 || page>65536 || (page&(page-1))){errno=ENOTSUP;goto failed;}
  sf_evt_state.page=(size_t)page;
  if(sf_evt_discover())goto failed;
  if(mode!=3){
    if(!sf_evt_begin(1))return 1;
    if(mode==2)goto failed;
    sf_evt_state.error=errno;sf_events_stop();
  }
  if(!sf_evt_begin(2))return 2;
failed:
  sf_evt_state.error=errno;sf_events_stop();return 0;
}
static int sf_events_fd(void){return sf_evt_state.backend==1?sf_evt_state.ring:sf_evt_state.ep;}
static int sf_events_error(void){return sf_evt_state.error;}
static unsigned long long sf_events_seen(void){return sf_evt_state.count.seen;}
static unsigned long long sf_events_lost(void){return sf_evt_state.count.lost;}
static void sf_evt_fault(void){
  sf_evt_state.error=errno?errno:EIO;
  if(sf_evt_state.count.lost!=UINT64_MAX)sf_evt_state.count.lost++;
  sf_events_stop();
}
static void sf_events_target(int cpu,unsigned max_khz){
  if((unsigned)cpu>=sf_evt_n || !sf_evt_state.backend)return;
  if(!cpu && sf_evt_online(sf_evt_now())){sf_evt_fault();return;}
  struct sf_evt_slot *slot=sf_evt_state.slot+cpu;
  if(slot->goal==max_khz)return;
  *slot=(struct sf_evt_slot){.goal=max_khz};
  if(sf_evt_state.backend==1 && sf_evt_entry(BPF_MAP_UPDATE_ELEM,(unsigned)cpu,slot))sf_evt_fault();
}

static unsigned sf_evt_filter(struct sf_evt_hint hint,uint64_t now,int raw){
  if(hint.cpu>=sf_evt_n)return 0;
  struct sf_evt_slot *s=sf_evt_state.slot+hint.cpu;
  if(!s->goal || hint.maximum<=s->goal)return 0;
  if(raw)sf_evt_state.count.seen++;
  if(s->at && now-s->at<sf_evt_gap)return 0;
  s->at=now;return 1u<<hint.cpu;
}
static int sf_evt_ring(unsigned *mask,uint64_t now){
  size_t page=sf_evt_state.page;
  uint64_t rd=__atomic_load_n(sf_evt_state.consumer,__ATOMIC_RELAXED);
  uint64_t wr=__atomic_load_n(sf_evt_state.producer,__ATOMIC_ACQUIRE);
  const unsigned char *data=(const unsigned char *)sf_evt_state.producer+page;
  if(((wr|rd)&15) || wr-rd>page)return sf_evt_invalid(EPROTO);
  while(rd!=wr){
    const unsigned char *p=data+(rd&(page-1));
    uint32_t len=__atomic_load_n((const uint32_t *)p,__ATOMIC_ACQUIRE);
    if(len&(1u<<31))break;
    struct sf_evt_hint h;
    if(len!=sizeof h)return sf_evt_invalid(EPROTO);
    memcpy(&h,p+8,sizeof h);
    *mask|=sf_evt_filter(h,now,0);rd+=16;
  }
  __atomic_store_n(sf_evt_state.consumer,rd,__ATOMIC_RELEASE);
  struct sf_evt_totals stats;
  if(sf_evt_entry(BPF_MAP_LOOKUP_ELEM,sf_evt_n,&stats))return -1;
  if(stats.lost>sf_evt_state.count.lost)sf_evt_state.error=ENOBUFS;
  sf_evt_state.count=stats;return 0;
}
/* Perf records wrap. Copy only their headers, lost counts and two approved
 * payload words. In particular never extract or retain common_pid. */
static void sf_evt_copy(void *out,const unsigned char *data,uint64_t pos,size_t len){
  size_t page=sf_evt_state.page,i=(size_t)pos&(page-1);
  size_t first=len<page-i?len:page-i;
  memcpy(out,data+i,first);
  if(first<len)memcpy((unsigned char *)out+first,data,len-first);
}
static int sf_evt_perf(struct perf_event_mmap_page *m,unsigned *mask,uint64_t now){
  const unsigned char *data=(const unsigned char *)m+sf_evt_state.page;
  uint64_t rd=__atomic_load_n(&m->data_tail,__ATOMIC_RELAXED);
  uint64_t wr=__atomic_load_n(&m->data_head,__ATOMIC_ACQUIRE);
  if(wr-rd>sf_evt_state.page)return sf_evt_invalid(EOVERFLOW);
  while(rd!=wr){
    struct perf_event_header h;
    if(wr-rd<sizeof h)return sf_evt_invalid(EPROTO);
    sf_evt_copy(&h,data,rd,sizeof h);
    if(h.size<sizeof h || h.size>wr-rd || (h.size&7))return sf_evt_invalid(EPROTO);
    if(h.type==PERF_RECORD_SAMPLE){
      uint32_t n;struct sf_evt_hint hint;
      if(h.size<32)return sf_evt_invalid(EPROTO);
      sf_evt_copy(&n,data,rd+8,4);
      if(n<20 || n+12ULL>h.size)return sf_evt_invalid(EPROTO);
      sf_evt_copy(&hint.cpu,data,rd+12+sf_evt_state.layout.cpu,4);
      sf_evt_copy(&hint.maximum,data,rd+12+sf_evt_state.layout.maximum,4);
      *mask|=sf_evt_filter(hint,now,1);
    }else if(h.type==PERF_RECORD_LOST || h.type==PERF_RECORD_LOST_SAMPLES){
      unsigned off=h.type==PERF_RECORD_LOST?16:8;uint64_t lost;
      if(h.size<off+8)return sf_evt_invalid(EPROTO);
      sf_evt_copy(&lost,data,rd+off,8);
      if(!lost || UINT64_MAX-sf_evt_state.count.lost<lost)return sf_evt_invalid(EOVERFLOW);
      sf_evt_state.count.lost+=lost;sf_evt_state.error=ENOBUFS;
    }else return sf_evt_invalid(h.type==PERF_RECORD_THROTTLE?EOVERFLOW:EPROTO);
    rd+=h.size;
  }
  __atomic_store_n(&m->data_tail,rd,__ATOMIC_RELEASE);return 0;
}
/* One bounded snapshot per ring. Runtime faults close the stream; the
 * enclosing scheduler owns retry/backoff, backend reporting and patrol. */
static unsigned sf_events_drain(void){
  if(!sf_evt_state.backend)return 0;
  unsigned mask=0;uint64_t now=sf_evt_now();
  if(sf_evt_state.backend==1){
    if(sf_evt_ring(&mask,now))goto broken;
  }else{
    struct epoll_event events[sf_evt_n];
    int n=epoll_wait(sf_evt_state.ep,events,sf_evt_n,0);
    if(n<0 && errno!=EINTR)goto broken;
    for(int i=0;i<n;i++)if(events[i].events&(EPOLLERR|EPOLLHUP)){errno=EIO;goto broken;}
    for(int i=0;i<sf_evt_n;i++){
      struct perf_event_mmap_page *m=sf_evt_state.src[i].meta;
      if(m && sf_evt_perf(m,&mask,now))goto broken;
    }
  }
  if(!sf_evt_online(now))return mask;
broken:
  sf_evt_fault();return mask;
}
#endif
