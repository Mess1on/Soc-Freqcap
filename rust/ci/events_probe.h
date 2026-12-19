/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Separate read-only CLI. No lock, profile, actuator, tracefs enable or pin. */
#include <sys/resource.h>
static long long sf_cost_us(struct rusage *r){
  return 1000000LL*(r->ru_utime.tv_sec+r->ru_stime.tv_sec)+r->ru_utime.tv_usec+r->ru_stime.tv_usec;
}
static int sf_event_probe(int argc,char **argv){
  if(argc!=4)return 2;
  int mode=!strcmp(argv[2],"auto")?1:!strcmp(argv[2],"ebpf")?2:!strcmp(argv[2],"perf")?3:!strcmp(argv[2],"poll")?0:-1;
  char *end;long secs=strtol(argv[3],&end,10);
  if(mode<0 || *end || secs<1 || secs>30)return 2;
  int b=mode?sf_events_start(mode):0, err=mode?sf_events_error():0;
  if(!b && mode>=2){printf("requested=%s backend=unavailable errno=%d\n",argv[2],err);sf_events_stop();return 0;}
  if(b)for(int c=0;c<MAX_CORES;c++)sf_events_target(c,1);
  if(b && sf_events_fd()<0){
    printf("requested=%s backend=unavailable errno=%d\n",argv[2],sf_events_error());
    sf_events_stop();return 0;
  }
  long start=mono_ms(),stop=start+secs*1000,next=start;
  unsigned mask=0,wakes=0,checks=0,changes=0;long last[MAX_POLICY]={0};
  struct rusage a={0},z={0};getrusage(RUSAGE_SELF,&a);
  for(;;){
    long now=mono_ms();if(now>=stop)break;
    if(now>=next){
      next=now+(b?1600:350);
      for(int i=0;i<MAX_POLICY;i++){
        char path[192];snprintf(path,sizeof path,CPUFREQ "/policy%d/scaling_max_freq",i);
        if(!last[i] && access(path,R_OK))continue;
        long val=read_num(path);checks++;
        if(last[i]>0 && val>0 && val!=last[i])changes++;
        last[i]=val;
      }
    }
    struct pollfd p={.fd=b?sf_events_fd():-1,.events=POLLIN};
    int rc=poll(&p,1,(int)((next<stop?next:stop)-now));
    if(rc<0){if(errno==EINTR)continue;err=errno;break;}
    if(rc>0){if(p.revents&(POLLNVAL|POLLHUP|POLLERR)){err=EIO;break;}
      wakes++;mask|=sf_events_drain();if(sf_events_fd()<0){err=sf_events_error();break;}
      if(wakes>10000){err=EOVERFLOW;break;}
    }
  }
  getrusage(RUSAGE_SELF,&z);
  printf("requested=%s backend=%s errno=%d ms=%ld seen=%llu lost=%llu mask=%x event_wakes=%u checks=%u poll_changes=%u task_us=%lld vcsw=%ld\n",
         argv[2],sf_event_name(b?b:3),err,mono_ms()-start,b?sf_events_seen():0ULL,b?sf_events_lost():0ULL,
         mask,wakes,checks,changes,sf_cost_us(&z)-sf_cost_us(&a),z.ru_nvcsw-a.ru_nvcsw);
  if(mode)sf_events_stop();
  return 0;
}
