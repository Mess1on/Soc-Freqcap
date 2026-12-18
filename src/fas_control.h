#ifndef SOC_FAS_CONTROL_H
#define SOC_FAS_CONTROL_H
/* 基于 Smart-FAS Preview 9 的反馈模型。这里只处理呈现间隔与决策，
 * 绝不写节点；宿主只允许一次单域相邻上限试降，不能提交下限或救火请求。 */
struct fas_profile { int avg,low,dynamic,gear; };

/* 每行必须完整且唯一；未指定的游戏沿用全局设置。 */
static int fas_profile_parse(char *text,const char *pkg,struct fas_profile *out) {
  const char *seen[FAS_EXCLUSIONS]; int n=0;
  struct fas_profile match={0};
  for(char *line=text;*line;) {
    char *end=strchr(line,'\n');
    if(!end || n>=FAS_EXCLUSIONS) return 0;
    *end=0;
    char *sep=strchr(line,'=');
    if(!sep) return 0;
    *sep=0;
    if(!fas_pkg(line)) return 0;
    for(int i=0;i<n;i++) if(!strcmp(seen[i],line)) return 0;
    seen[n++]=line;
    const char *p=sep+1;
    int64_t v[4];
    for(int i=0;i<4;i++) {
      if((*p=='0' && isdigit((unsigned char)p[1])) || !fas_uint(&p,&v[i])) return 0;
      if(i<3 && *p++!=',') return 0;
    }
    if(*p || v[0]<15 || v[0]>240 || v[1]<5 || v[1]>v[0] || v[2]>1 || v[3]>v[2]) return 0;
    if(!strcmp(pkg,line)) match=(struct fas_profile){(int)v[0],(int)v[1],(int)v[2],(int)v[3]};
    line=end+1;
  }
  *out=match;return 1;
}

enum fas_pace { FAS_STEADY, FAS_LOCAL_TAIL, FAS_SCENE, FAS_REGULAR_LOW, FAS_MIXED, FAS_PERSISTENT };
/* 在临时副本上求中位数。原始时间顺序必须保留给分段、慢帧统计和归还保护。 */
static double fas_median(const int64_t *d,int n) {
  int64_t copy[FAS_WINDOW];
  memcpy(copy,d,n*sizeof *d);qsort(copy,n,sizeof *d,fas_compare_dt);
  return (copy[n/2]+copy[(n-1)/2])*.5;
}
static enum fas_pace fas_pacing(const struct fas_epoch *e,struct fas_goal goal,int64_t period,
                                struct fas_stats result) {
  if(e->n<300 || e->n>FAS_WINDOW || goal.avg<=0 || goal.low<=0) return FAS_MIXED;
  int quarters=0;double fastest=1e12,slowest=0;
  for(int q=0;q<4;q++) {
    int first=q*e->n/4,last=(q+1)*e->n/4;
    double m=fas_median(e->dt+first,last-first);
    if(m<fastest) fastest=m;
    if(m>slowest) slowest=m;
    for(int j=first;j<last;j++) if(e->dt[j]*(double)goal.low>1.003e9) {quarters++;break;}
  }
  if(slowest>1.27*fastest && slowest-fastest>=2500000) return FAS_SCENE;
  if(result.avg>=goal.avg && result.low>=goal.low) return FAS_STEADY;
  double gap=goal.avg-result.avg;
  if(period>=3*FAS_MS && period<=100*FAS_MS && gap>0 &&
     (result.avg<.90*goal.avg || gap<=.18 || gap<=.0015*goal.avg)) {
    double med=fas_median(e->dt,e->n);
    int ticks=(int)(med/period+.5);
    if(ticks>=1 && ticks<=8 && result.low*med>=.94e9) {
      int near=0;int64_t nominal=ticks*period, tolerance=nominal*35/1000;
      if(tolerance<550000) tolerance=550000;
      for(int i=0;i<e->n;i++) near+=llabs(e->dt[i]-nominal)<=tolerance;
      if(near*100>=96*e->n) return FAS_REGULAR_LOW;
    }
  }
  if(result.avg>=goal.avg && quarters==1) return FAS_LOCAL_TAIL;
  return result.avg<goal.avg || quarters>=3 ? FAS_PERSISTENT : FAS_MIXED;
}

/* 同一短窗只投一次票。先在原始顺序核对显示节拍，再排序取分位数。 */
struct fas_pulse { double fps,seconds; int64_t p90,worst; int isolated,band; };
static int fas_pulse_take(struct fas_correction *w,const struct fas_batch *b,int64_t period,
                          int requested,struct fas_pulse *out) {
  if(!b || b->n<1 || b->n>FAS_BATCH || w->n<0 || w->n>320-b->n ||
     period<3*FAS_MS || period>100*FAS_MS) return -1;
  for(int i=0;i<b->n;i++) {
    int64_t d=b->dt[i];
    if(d<FAS_MS || d>250*FAS_MS) return -1;
    w->dt[w->n++]=d;w->span+=d;
  }
  if(w->span<300*FAS_MS || (w->n<8 && w->span<1100*FAS_MS)) return 0;
  int n=w->n;int64_t span=w->span;
  w->n=0;w->span=0;
  if(n<8 || span>1400*FAS_MS) return -1;
  struct fas_cadence sample={.requested=requested,.n=n,.span=span};
  memcpy(sample.dt,w->dt,n*sizeof *w->dt);
  int band=fas_band(&sample,period);
  qsort(w->dt,n,sizeof *w->dt,fas_compare_dt);
  double middle=w->dt[n/2];
  *out=(struct fas_pulse){.fps=n*1e9/span,.seconds=span/1e9,.band=band,
    .p90=w->dt[(9*n-1)/10],.worst=w->dt[n-1],
    .isolated=w->dt[n-1]>middle*1.38 && w->dt[n-2]<middle*1.14};
  return 1;
}
static int fas_correct(struct fas_correction *c,const struct fas_batch *b,struct fas_goal g,int64_t period) {
  struct fas_pulse p;
  int ready=fas_pulse_take(c,b,period,0,&p);
  return g.avg>0 && g.low>0 && (ready==0 || (ready>0 && (p.isolated ||
         (g.avg<=1.04*p.fps && p.p90*(double)g.low<=1.01e9))));
}

struct fas_pid { double area,prior,slope,output; int seeded; };
static double fas_bound(double x,double lo,double hi) { return x<lo?lo:x>hi?hi:x; }
/* 上游的归一化帧时误差、积分抗饱和与带滤波的微分。时间单位为秒。 */
static double fas_pid_step(struct fas_pid *p,double error,double seconds) {
  if(!(seconds>=.1 && seconds<=1.4) || !__builtin_isfinite(error)) {
    *p=(struct fas_pid){0};return 0;
  }
  double e=fas_bound(error,-.6,.8);
  double retained=p->area*(p->prior*e<0?.2:1.);
  if(e>-.018 && e<.018) retained*=.65;
  double rate=p->seeded?(e-p->prior)/seconds:0;
  p->slope+=.32*(rate-p->slope);
  double trial=fas_bound(retained+seconds*e,-.30,.40);
  double signal=1.45*e+.50*trial+.045*fas_bound(p->slope,-2,2);
  p->area=((signal>-1 && signal<1) || signal*e<0)?trial:retained;
  p->prior=e;p->seeded=1;
  p->output=fas_bound(signal,-1,1);
  return p->output;
}
struct fas_dynamic {
  struct fas_pid pid;
  int run,vote,streak;
  long changed,gear_at;
  double duration;
};
/* 换挡只改变本局有效目标，配置目标和低帧下界不可被学习结果覆盖。 */
static int fas_gear(struct fas_dynamic *s,struct fas_profile rule,int target,
                    struct fas_pulse p,long now,int held) {
  int next=p.band;
  if(!next && target<rule.avg && p.fps>=1.15*target) next=rule.avg;
  if(next>rule.avg) next=rule.avg;
  if(!rule.gear || next<rule.low || next==target || (held && next<target)) next=0;
  if(!next || s->vote!=next) {s->vote=next;s->streak=0;s->duration=0;}
  if(!next) return target;
  int up=next>target;
  s->streak++;s->duration+=p.seconds;
  if(s->streak<(up?2:5) || s->duration<(up?.60:2.4) ||
     (s->gear_at && now-s->gear_at<(up?800:5000))) return target;
  *s=(struct fas_dynamic){.gear_at=now,.changed=now};
  return next;
}
enum fas_move { FAS_WAIT, FAS_EASE, FAS_RELEASE };
static enum fas_move fas_decide(struct fas_dynamic *s,struct fas_pulse p,struct fas_goal g,
                                int held,int fresh,long now) {
  if(!fresh || !(p.fps>0 && p.seconds>=.1 && p.seconds<=1.4) || g.avg<=0 || g.low<=0) {
    s->pid=(struct fas_pid){0};s->run=0;
    return held?FAS_RELEASE:FAS_WAIT;
  }
  int under=p.band && p.band<g.avg;
  if(p.isolated || under) {
    s->pid=(struct fas_pid){0};s->run=0;
    return held && under && !p.isolated ? FAS_RELEASE:FAS_WAIT;
  }
  double mean=g.avg/p.fps-1,tail=p.p90*(double)g.low/1e9-1;
  int safe=p.fps>=.999*g.avg && p.worst*(double)g.low<=1.001e9;
  double pressure=fas_pid_step(&s->pid,(mean>tail?mean:tail)-(safe?.035:0),p.seconds);
  if(held && (pressure>.045 || mean>.04 || tail>.01)) return FAS_RELEASE;
  if(held || !safe || pressure>=-.025 || p.p90*g.avg>1.08e9 || s->vote) s->run=0;
  else if(s->run<4) s->run++;
  return s->run==4 && now-s->changed>=2000 ? FAS_EASE:FAS_WAIT;
}
#endif
