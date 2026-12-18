#ifndef SOC_FAS_PROBE_H
#define SOC_FAS_PROBE_H
#include <sys/wait.h>
#include "fas_plan.h"
#include "fas_window.h"
#define FAS_FILE SF_DATADIR "/fas_excluded.txt"
#define FAS_RULES SF_DATADIR "/fas_rules.txt"
#define FAS_TEXT (384*1024)
#define FAS_LAYER 1024
#ifdef SF_TEST
#define FAS_BAT TMP_RUN "/fas-battery/"
#else
#define FAS_BAT "/sys/class/power_supply/battery/"
#endif

#ifdef SF_TEST
static int64_t fas_mock_clock;
#endif
static int64_t fas_clock(clockid_t id) {
#ifdef SF_TEST
  if (fas_mock_clock && id==CLOCK_MONOTONIC) return fas_mock_clock;
#endif
  struct timespec t;
  if (clock_gettime(id,&t)) return 0;
  return (int64_t)t.tv_sec*1000000000LL+t.tv_nsec;
}
static long fas_boot_ms(void) { return (long)(fas_clock(CLOCK_BOOTTIME)/FAS_MS); }

/* 不把应用可影响的图层名放入 shell；每次只读一个固定接口，限制整批时长和长度。 */
enum fas_source { FAS_DISPLAY, FAS_VISIBLE, FAS_LIST, FAS_LATENCY, FAS_THERMAL };
#ifdef SF_TEST
static int (*fas_fixture_dump)(enum fas_source,const char *,char *,size_t);
#endif
static int fas_dump(enum fas_source src,const char *layer,char *out,size_t cap,long until) {
  if (src==FAS_LATENCY && (!layer || !layer[0] || *layer=='-' || strlen(layer)>=FAS_LAYER ||
      strpbrk(layer,"\n\r\t"))) return 0;
  if (mono_ms()>=until || g_stop || cap<2) return 0;
#ifdef SF_TEST
  return fas_fixture_dump && fas_fixture_dump(src,layer,out,cap);
#else
  const char *svc=src==FAS_THERMAL?"thermalservice":src<=FAS_VISIBLE?"window":"SurfaceFlinger";
  const char *opt=src==FAS_DISPLAY?"displays":src==FAS_VISIBLE?"visible":
                  src==FAS_LIST?"--list":src==FAS_LATENCY?"--latency":NULL;
  int fds[2];
  if (pipe2(fds,O_CLOEXEC)) return 0;
  pid_t pid=fork();
  if (!pid) {
    close(fds[0]);
    if (dup2(fds[1],STDOUT_FILENO)<0) _exit(125);
    close(fds[1]);
    int null=open("/dev/null",O_RDWR);
    if (null<0 || dup2(null,0)<0 || dup2(null,2)<0) _exit(125);
    if (null>2) close(null);
    if (g_lock_fd>2) close(g_lock_fd);
    execl("/system/bin/dumpsys","dumpsys",svc,opt,src==FAS_LATENCY?layer:NULL,(char *)NULL);
    _exit(126);
  }
  close(fds[1]);
  if (pid<0) { close(fds[0]);return 0; }
  size_t used=0;int done=0,status=0;
  long stop=mono_ms()+180; if(stop>until) stop=until;
  while(!g_stop && used<cap-1) {
    long left=stop-mono_ms();if(left<=0) break;
    struct pollfd f={.fd=fds[0],.events=POLLIN};
    int r=poll(&f,1,(int)left);
    if (r<0 && errno==EINTR) continue;
    if (r<=0 || !(f.revents&(POLLIN|POLLHUP))) break;
    ssize_t n=read(fds[0],out+used,cap-1-used);
    if (n<0 && errno==EINTR) continue;
    if (n<=0) {done=n==0;break;}
    used+=(size_t)n;
  }
  close(fds[0]);
  /* 写端已关闭也不允许异常子进程一直拖住交权；仅回收本次创建的子进程。 */
  for (;;) {
    pid_t r=waitpid(pid,&status,WNOHANG);
    if (r==pid) break;
    if (r<0 && errno!=EINTR) return 0;
    if (!done || g_stop || mono_ms()>=stop) {
      kill(pid,SIGKILL);
      while(waitpid(pid,&status,0)<0 && errno==EINTR) {}
      return 0;
    }
    poll(NULL,0,1);
  }
  if (!done || !WIFEXITED(status) || WEXITSTATUS(status) || !used || memchr(out,0,used) ||
      mono_ms()>=until || g_stop) return 0;
  out[used]=0;
  return !strstr(out,"DUMP TIMEOUT") && !strstr(out,"Permission Denial");
#endif
}

/* 会话指纹同时核验打开的文件和路径，原子替换后旧描述符不能授权新会话。 */
static uint64_t fas_generation(const struct stat *st) {
  uint64_t time=(uint64_t)st->st_mtim.tv_sec*1000000000ULL+st->st_mtim.tv_nsec;
  return time ^ ((uint64_t)st->st_size<<32) ^ (uint64_t)st->st_ino ^ (uint64_t)st->st_dev;
}
static int fas_file_ok(const struct stat *st,int profile) {
  return S_ISREG(st->st_mode) && st->st_uid==geteuid() && st->st_nlink==1 &&
         (profile ? (st->st_mode&07777)==0600 : !(st->st_mode&0022)) &&
         st->st_size>=0 && st->st_size<=FAS_EXCLUSIONS*(FAS_PKG_BYTES+(profile?16:1));
}
static int fas_file_stamp(const char *path,uint64_t *stamp) {
  struct stat st;
  *stamp=0;
  if(lstat(path,&st)) return errno==ENOENT;
  if(!fas_file_ok(&st,!strcmp(path,FAS_RULES))) return 0;
  *stamp=fas_generation(&st);
  return *stamp!=0;
}
/* 仅在建立会话时读全量；轮询中只核对代次。名单与逐游戏策略分别校验。 */
static int fas_read_rules(const char *pkg,uint64_t *stamp,struct fas_profile *profile) {
  const char *path=profile?FAS_RULES:FAS_FILE;
  if(!fas_file_stamp(path,stamp)) return -1;
  if(!*stamp) return 0;
  int fd=open(path,O_RDONLY|O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC);
  if(fd<0) return -1;
  static char data[FAS_EXCLUSIONS*(FAS_PKG_BYTES+16)+1];
  size_t capacity=profile ? sizeof data : FAS_EXCLUSIONS*(FAS_PKG_BYTES+1)+1;
  struct stat st;
  int ok=!fstat(fd,&st) && fas_file_ok(&st,profile!=NULL) && fas_generation(&st)==*stamp;
  ssize_t n=ok?read(fd,data,capacity):-1;
  close(fd);
  uint64_t next;
  if(n<0 || n>=capacity || n!=st.st_size || memchr(data,0,(size_t)n) || !fas_file_stamp(path,&next) || next!=*stamp) return -1;
  data[n]=0;
  return profile ? (fas_profile_parse(data,pkg,profile)?0:-1) : fas_excluded(data,pkg);
}

struct fas_owner { int pid; unsigned uid; unsigned long long start; };
static int fas_identify(const char *pkg,struct fas_owner *owner) {
  long ids[FG_PIDS_MAX];int n;
#ifdef SF_TEST
  char procs[2048];
  if(read_file(TA_SET "/top-app/cgroup.procs",procs,sizeof procs)) return 0;
  if(strlen(procs)>=sizeof procs-1) return 0;
#else
  /* 不改变核心的日用快速候选来源。旧 cpuset 不存在时单独尝试统一层级。 */
  int fd=fg_top_open();
  if(fd<0 && errno==ENOENT && !access("/sys/fs/cgroup/top-app/cpuset.cpus.effective",R_OK))
    fd=open("/sys/fs/cgroup/top-app/cgroup.procs",O_RDONLY|O_CLOEXEC);
  if(fd<0) return 0;
  char procs[2048];ssize_t size=fg_read_ids(fd,procs,sizeof procs);close(fd);
  if(size<=0 || size>=(ssize_t)sizeof procs-1 || memchr(procs,0,(size_t)size)) return 0;
#endif
  /* 核心快路径允许部分列表，调频不能据此忽略后续竞争前台。 */
  n=0;
  const char *cursor=procs;
  while (*cursor) {
    cursor+=strspn(cursor," \t\r\n"); if(!*cursor) break;
    int64_t id;
    if(n>=FG_PIDS_MAX || !fas_uint(&cursor,&id) || id<=1 || id>4194304 ||
       (*cursor && !isspace((unsigned char)*cursor))) return 0;
    ids[n++]=(long)id;
  }
  if(n<=0 || n>=FG_PIDS_MAX || !fas_pkg(pkg) || !is_game(pkg) ||
     fg_launcher(pkg) || fg_blacklisted(pkg) || focus_aux(pkg) || camera_is(pkg) ||
     scan_app(pkg) || is_game_overlay(pkg) || !strncmp(pkg,"com.android.",12)) return 0;
  int pid=0;
  for(int i=0;i<n;i++) {
    char path[96],cmd[PKG_LEN+2];long id=ids[i];
    if(id<=1 || id>4194304) return 0;
    snprintf(path,sizeof path,TA_PROC "/%ld/cmdline",id);
    if(read_file(path,cmd,sizeof cmd) || !*cmd || strlen(cmd)>=PKG_LEN) return 0;
    if(!strcmp(cmd,pkg)) { if(pid) return 0;pid=(int)id;continue; }
    char base[PKG_LEN]; size_t len=strcspn(cmd,":");
    memcpy(base,cmd,len);base[len]=0;
    if(!fg_valid_pkg(base) || !strcmp(base,pkg)) continue;
    if(is_game(base) || fg_launcher(base) || !ta_aux_process(base,cmd)) return 0;
  }
  char hint[PKG_LEN];int kind=fg_from_app(hint,sizeof hint);
  unsigned uid;struct ta_stat s;
  if(!pid || (kind>=0 && (kind==0 || strcmp(hint,pkg))) ||
     ta_task_uid(pid,pid,&uid)!=1 || uid>=100000 || ta_stat_read(pid,pid,&s)!=1) return 0;
  if(owner->pid && (pid!=owner->pid || uid!=owner->uid || s.start!=owner->start)) return 0;
  *owner=(struct fas_owner){pid,uid,s.start};return 1;
}

/* 原档位遥测在游戏时会主动停采，不能拿旧温度和上次未充电的值放行。 */
static int fas_thermal(char *text) {
  int seen=0;char *save=NULL;
  for(char *s=strtok_r(text,"\n",&save);s;s=strtok_r(NULL,"\n",&save)) {
    trim(s);
    if(!strncmp(s,"Thermal Status:",15)) {
      if ((seen&1) || strcmp(s,"Thermal Status: 0")) return 0;
      seen|=1;
    } else if(!strncmp(s,"HAL Ready:",10)) {
      if ((seen&2) || strcmp(s,"HAL Ready: true")) return 0;
      seen|=2;
    } else if(!strncmp(s,"IsStatusOverride:",17)) {
      if ((seen&4) || strcmp(s,"IsStatusOverride: false")) return 0;
      seen|=4;
    }
  }
  return seen==7;
}
static const char *fas_power(int pressure,int *reference) {
  char b[48];int64_t v;
  if (pressure<0 || pressure>=15) return "pressure";
  if (read_file(FAS_BAT "status",b,sizeof b) || strcmp(b,"Discharging")) return "charging";
  if (read_file(FAS_BAT "capacity",b,sizeof b) || !fas_value(b,&v) || v<=15 || v>100) return "battery";
  if (read_file(FAS_BAT "temp",b,sizeof b) || !fas_value(b,&v) || v<100 || v>=410) return "thermal";
  if(!*reference) *reference=(int)v;
  if(labs(v-*reference)>25) return "thermal";
  return NULL;
}

/* 运行时按 cpufreq 域成员映射。相同最高频率不合并，不能用 policy 编号当成 CPU。 */
struct fas_map { ta_mask online, cpus[MAX_POLICY]; int n; };
static int fas_map_read(struct fas_map *m) {
  *m=(struct fas_map){.online=ta_read_mask(TA_CPU "/online"),.n=g_npol};
  if(!m->online || m->n<=0 || m->n>MAX_POLICY) return 0;
  ta_mask seen=0;
  for(int i=0;i<m->n;i++) {
    char path[256],list[512],*save=NULL;
    if (!ta_numbered(g_pol[i].name,"policy")) return 0;
    snprintf(path,sizeof path,TA_CPU "/cpufreq/%s",g_pol[i].name);
    if (strcmp(path,g_pol[i].dir)) return 0;
    snprintf(path,sizeof path,"%s/related_cpus",g_pol[i].dir);
    if(read_file(path,list,sizeof list)) {
      snprintf(path,sizeof path,"%s/affected_cpus",g_pol[i].dir);
      if(read_file(path,list,sizeof list)) return 0;
    }
    if(strlen(list)>=sizeof list-1) return 0;
    for(char *t=strtok_r(list," \t",&save);t;t=strtok_r(NULL," \t",&save)) {
      ta_mask part=ta_cpulist(t);
      if(!part || (seen&part)) return 0;
      seen|=part; m->cpus[i]|=part;
    }
    if(!(m->online&m->cpus[i])) return 0;
  }
  return (m->online&seen)==m->online;
}

/* 驻留按线程代次差分，再按真实频域合计。/proc/PID/time_in_state 在一些内核
 * 只描述主线程，不能把它当成进程总量。每批有线程数、耗时和缺测比例上限。 */
#define FAS_TASKS 512
struct fas_task {
  int tid;
  unsigned long long birth;
  uint64_t ticks[MAX_POLICY];
  unsigned layout;
};
struct fas_residency {
  struct fas_task tasks[FAS_TASKS];
  int count,leader,candidate,votes,seeded;
  long at;
  double share[MAX_POLICY];
};
static int fas_res_parse(char *text,const struct fas_map *m,struct fas_task *r) {
  int part=-1,count=0;unsigned domains=0;
  char *save=NULL;int64_t cpu,freq,ticks;
  for(char *s=strtok_r(text,"\n",&save);s;s=strtok_r(NULL,"\n",&save)) {
    trim(s); if(!*s) continue;
    if(!strncmp(s,"cpu",3)) {
      if ((part>=0 && !count) || !fas_value(s+3,&cpu) || cpu>=TA_CPUS) return 0;
      part=-1;count=0;
      for(int i=0;i<m->n;i++) if (m->cpus[i]&TA_BIT(cpu)) {part=i;break;}
      if (part<0 || (domains&(1u<<part))) return 0;
      domains|=1u<<part;
      r->layout=r->layout*16777619u+fg_hash(s);continue;
    }
    const char *p=s;
    if (part<0 || !fas_uint(&p,&freq) || freq<1000 || freq>10000000 ||
        (*p!=' ' && *p!='\t') || !fas_value(p+strspn(p," \t"),&ticks) ||
        ticks>INT64_MAX/512 || ++count>256) return 0;
    r->layout=r->layout*16777619u+(unsigned)freq;
    r->ticks[part]+=(uint64_t)ticks;
  }
  return count && domains==((1u<<m->n)-1);
}
/* 主域选择只使用同一游戏的有效增量。切域先撤原域上限，不能跨域沿用基线。 */
static int fas_vote(struct fas_residency *r,const uint64_t delta[],int n) {
  uint64_t total=0;
  for(int i=0;i<n;i++) total+=delta[i];
  if(total<3) {
    r->seeded=r->votes=0; r->leader=-1; return -1;
  }
  int best=0;
  for(int i=0;i<n;i++) {
    double v=(double)delta[i]/total;
    r->share[i]=r->seeded ? (3*r->share[i]+2*v)/5 : v;
    if(r->share[i]>r->share[best]) best=i;
  }
  if(!r->seeded || r->leader>=n || (r->leader>=0 && r->share[r->leader]<.18)) r->leader=-1;
  r->seeded=1;
  double second=0;
  for(int i=0;i<n;i++) if(i!=best && r->share[i]>second) second=r->share[i];
  double threshold=r->leader<0 ? second+.08 : r->share[r->leader]+.12;
  if(best==r->leader || r->share[best]<.35 || r->share[best]<threshold) r->votes=0;
  else {
    if(r->candidate!=best) {r->candidate=best;r->votes=0;}
    if(++r->votes>=2) {r->leader=best;r->votes=0;}
  }
  return r->leader;
}

static int fas_task_order(const void *x,const void *y) {
  return ((const struct fas_task *)x)->tid-((const struct fas_task *)y)->tid;
}
static int fas_task_read(int pid,int tid,const struct fas_map *m,struct fas_task *row) {
  struct ta_stat info;
  if(ta_stat_read(pid,tid,&info)!=1) return 0;
  char path[160],text[32768];
  snprintf(path,sizeof path,TA_PROC "/%d/task/%d/time_in_state",pid,tid);
  int fd=open(path,O_RDONLY|O_CLOEXEC|O_NOFOLLOW|O_NONBLOCK);
  if(fd<0 && tid==pid && errno==ENOENT) {
    snprintf(path,sizeof path,TA_PROC "/%d/time_in_state",pid);
    fd=open(path,O_RDONLY|O_CLOEXEC|O_NOFOLLOW|O_NONBLOCK);
  }
  if(fd<0) return 0;
  ssize_t bytes=fg_read_ids(fd,text,sizeof text);close(fd);
  struct ta_stat after;
  if(bytes<=0 || (size_t)bytes>=sizeof text-1 || text[bytes-1]!='\n' || memchr(text,0,(size_t)bytes) ||
     ta_stat_read(pid,tid,&after)!=1 || !info.start || after.start!=info.start) return 0;
  *row=(struct fas_task){.tid=tid,.birth=info.start};
  return fas_res_parse(text,m,row);
}

/* -2 为无法可靠取样，-1 为有效但还在收集。先查主线程，缺接口不扫描全组。 */
static int fas_primary(struct fas_residency *r,const struct fas_owner *who,const struct fas_map *m,long now) {
  if(r->at && now>=r->at && now-r->at<500) return r->leader;
  static struct fas_task fresh[FAS_TASKS];
  int pid=who->pid;
  long start=mono_ms(),hz=sysconf(_SC_CLK_TCK);
  if(hz<10 || hz>10000 || !fas_task_read(pid,pid,m,fresh) || fresh[0].birth!=who->start) return -2;
  char path[128];snprintf(path,sizeof path,TA_PROC "/%d/task",pid);
  DIR *dir=opendir(path); if(!dir) return -2;
  int n=1,seen=1,ok=1;
  for(;;) {
    errno=0;struct dirent *de=readdir(dir);
    if(!de) { if(errno) ok=0; break; }
    if(de->d_name[0]=='.') continue;
    int64_t tid;
    if(!fas_value(de->d_name,&tid) || tid<=1 || tid>4194304) {ok=0;break;}
    if(tid==pid) continue;
    if(++seen>FAS_TASKS || mono_ms()-start>24) {ok=0;break;}
    if(fas_task_read(pid,(int)tid,m,&fresh[n])) n++;
  }
  closedir(dir);
  struct ta_stat end;
  if(!ok || mono_ms()-start>24 || (seen-n)*10>seen || ta_stat_read(pid,pid,&end)!=1 ||
     end.start!=who->start) return -2;
  qsort(fresh,n,sizeof fresh[0],fas_task_order);
  uint64_t delta[MAX_POLICY]={0};
  long elapsed=now-r->at;
  if(r->at && elapsed>=500 && elapsed<=1600) {
    uint64_t limit=(uint64_t)elapsed*hz/1000+5;
    for(int i=0,j=0;i<n;i++) {
      const struct fas_task *cur=&fresh[i];
      while(j<r->count && r->tasks[j].tid<cur->tid) j++;
      if(j==r->count) break;
      const struct fas_task *prev=&r->tasks[j];
      if(cur->tid!=prev->tid || cur->birth!=prev->birth) continue;
      if(cur->layout!=prev->layout) return -2;
      uint64_t used=0;int k=0;
      for(;k<m->n;k++) {
        if(cur->ticks[k]<prev->ticks[k] || cur->ticks[k]-prev->ticks[k]>limit-used) break;
        used+=cur->ticks[k]-prev->ticks[k];
      }
      /* 计数倒退或单线程增量超过经过时间时，本批不能靠剩下的线程投票。 */
      if(k!=m->n) return -2;
      for(k=0;k<m->n;k++) delta[k]+=cur->ticks[k]-prev->ticks[k];
    }
  }
  if(mono_ms()-start>24) return -2;
  memcpy(r->tasks,fresh,n*sizeof fresh[0]);r->count=n;r->at=now;
  return fas_vote(r,delta,m->n);
}

static long fas_node(const struct policy *p,const char *name) {
  char path[256],b[64];int64_t v;
  snprintf(path,sizeof path,"%s/%s",p->dir,name);
  if(read_file(path,b,sizeof b) || !fas_value(b,&v) || v<1000 || v>10000000) return -1;
  return (long)v;
}
static long fas_step(const struct policy *p,long floor,long base) {
  char path[256],normal[4096],boost[4096]={0};
  snprintf(path,sizeof path,"%s/scaling_available_frequencies",p->dir);
  if(read_file(path,normal,sizeof normal) || strlen(normal)>=sizeof normal-1) return 0;
  snprintf(path,sizeof path,"%s/scaling_boost_frequencies",p->dir);
  errno=0;
  if(read_file(path,boost,sizeof boost) && errno!=ENOENT) return 0;
  if(strlen(boost)>=sizeof boost-1) return 0;
  return fas_neighbor(normal,boost,floor,base);
}
#endif
