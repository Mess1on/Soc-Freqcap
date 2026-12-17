#ifndef SOC_FAS_PLAN_H
#define SOC_FAS_PLAN_H
/* FAS 只处理同一层的新呈现间隔；本文件没有系统调用、节点写入或隐含负载信号。 */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <ctype.h>
#include <errno.h>

#define FAS_MS INT64_C(1000000)
#define FAS_WINDOW 2048
#define FAS_BATCH 128
#define FAS_EXCLUSIONS 512
#define FAS_PKG_BYTES 160
/* 帧率余量以 60 帧为基数，非 MHz；仅观察和控制共用呈现帧统计。 */
struct fas_tuning { int margin_x10,trim_pm,correct,low_fps,observe,target_fps; };
static const struct fas_tuning fas_defaults={10,0,1,0,0,0};

/* 不把小数目标取整后再作通过判断。 */
struct fas_goal { double avg; int low; };
struct fas_stats { int count; double avg, low; };
struct fas_ring { int64_t period, anchor; };
struct fas_batch { int n; int64_t dt[FAS_BATCH]; };
struct fas_epoch {
  int n, short_n, late, misses;
  int64_t dt[FAS_WINDOW], span, short_span;
};

enum fas_sample { FAS_GAP=-2, FAS_EMPTY=-1, FAS_SEED=0, FAS_NEW=1 };
enum fas_action { FAS_COLLECT, FAS_PASS, FAS_MISS, FAS_BAIL };

/* 严格十进制：空白、符号和溢出都不能作为有效的数值前缀。 */
static int fas_uint(const char **p, int64_t *out) {
  const char *s=*p;
  if (!isdigit((unsigned char)*s)) return 0;
  int64_t x=0;
  while (isdigit((unsigned char)*s)) {
    int digit=*s++-'0';
    if (x>(INT64_MAX-digit)/10) return 0;
    x=x*10+digit;
  }
  *out=x; *p=s;
  return 1;
}
static int fas_value(const char *s,int64_t *out) {
  return fas_uint(&s,out) && !*s;
}
static int fas_pkg(const char *s) {
  if (!s || !*s || strlen(s)>FAS_PKG_BYTES) return 0;
  int dot=0, first=1;
  for (;*s;s++) {
    if (*s=='.' && !first) {dot=1;first=1;continue;}
    if (!((*s>='a'&&*s<='z') || (*s>='A'&&*s<='Z') ||
          (!first && (*s=='_'||(*s>='0'&&*s<='9'))))) return 0;
    first=0;
  }
  return dot && !first;
}
/* 只记录例外。包名整行匹配；残缺、重复等错误不能悄悄变成允许所有游戏。 */
static int fas_excluded(char *text,const char *pkg) {
  const char *names[FAS_EXCLUSIONS];int count=0,found=0;
  for (char *row=text; *row;) {
    char *end=strchr(row,'\n');
    if (!end || count>=FAS_EXCLUSIONS) return -1;
    *end=0;
    if (!fas_pkg(row)) return -1;
    for(int i=0;i<count;i++) if (!strcmp(names[i],row)) return -1;
    names[count++]=row;
    if (!strcmp(pkg,row)) found=1;
    row=end+1;
  }
  return found;
}

/* --latency 第一行仅代表显示周期。后续严格三列，只取第二列。
 * 未决的中间记录截断连续段；首批只立锚，不能把入场之前的帧当成反馈。 */
static enum fas_sample fas_decode(struct fas_ring *ring,char *text,int64_t now,struct fas_batch *batch) {
  int64_t t[FAS_BATCH], period=0; int n=0, rows=0, hole=0;
  batch->n=0;
  char *save=NULL;
  for (char *line=strtok_r(text,"\n",&save);line;line=strtok_r(NULL,"\n",&save)) {
    const char *s=line+strspn(line," \t\r"); if (!*s) continue;
    int64_t col[3];int fields=period?3:1;
    for (int k=0;k<fields;k++) {
      if (!fas_uint(&s,&col[k]) || (*s && !isspace((unsigned char)*s))) return FAS_GAP;
      s+=strspn(s," \t\r");
    }
    if (*s) return FAS_GAP;
    if (!period) {
      if (col[0]<FAS_MS || col[0]>100*FAS_MS) return FAS_GAP;
      period=col[0];continue;
    }
    if (++rows>FAS_BATCH) return FAS_GAP;
    int64_t present=col[1];
    if (!present || present==INT64_MAX) {hole=n>0;continue;}
    if (present>now || (n && present<t[n-1])) return FAS_GAP;
    if (hole) {n=0;hole=0;}
    if (!n || t[n-1]!=present) t[n++]=present;
  }
  if (!n || now-t[n-1]>250*FAS_MS) return FAS_EMPTY;
  if (!ring->anchor) { *ring=(struct fas_ring){period,t[n-1]}; return FAS_SEED; }
  if (period!=ring->period) return FAS_GAP;
  int start=0;
  while (start<n && t[start]!=ring->anchor) start++;
  if (start==n) return FAS_GAP;
  if (start+1==n) return FAS_EMPTY;
  for (int i=start+1;i<n;i++) {
    int64_t delta=t[i]-t[i-1];
    if (delta<FAS_MS || delta>250*FAS_MS || delta*2<period) return FAS_GAP;
    batch->dt[batch->n++]=delta;
  }
  ring->anchor=t[n-1];return FAS_NEW;
}

/* 自动识别只看游戏实际呈现节奏，刷新周期只能用来排除不可能的档位。
 * 例如 120 Hz 下，60 帧是稳定的两拍，90 帧则可能是一拍、两拍交错。
 * 只在无限制时定档；升档或明显加速先结束旧会话，不猜测新目标。 */
struct fas_cadence {
  int fps, candidate, votes, n, faster, requested;
  int64_t span, vote_span, dt[320];
};
static int fas_band(const struct fas_cadence *c,int64_t period) {
  static const int rates[]={24,25,30,40,45,48,50,60,72,75,80,90,96,100,120,144,165,180,185,200,240};
  if (c->n<8 || c->n>320 || c->span<300*FAS_MS || c->span>1400*FAS_MS ||
      period<3*FAS_MS || period>100*FAS_MS) return 0;
  double measured=c->n*1e9/c->span, best=0.012; int fps=0;
  /* 手动值只增加候选，不能覆盖更匹配的实际帧档，也不能把屏幕 Hz 当 FPS。 */
  size_t count=sizeof rates/sizeof rates[0];
  for(size_t i=0;i<=count;i++) {
    int f=i<count?rates[i]:c->requested;
    if(f<24 || f>240 || period*f>1020*FAS_MS) continue;
    double err=measured/f-1; if(err<0) err=-err;
    if (err<best) {best=err;fps=f;}
  }
  if(!fps) return 0;
  /* 分数节奏不仅要有相邻的两种显示周期，还要验证相位漂移。
   * 例如先连续一拍再连续两拍，不能仅凭平均帧率认定为稳定 90 档。 */
  const double ideal=1e9/fps, turns=ideal/period;
  int lower=(int)turns, one=0, two=0, regular=0, fractional=1;
  int nearest=(int)(turns+.5);
  int64_t nominal=nearest*period, tolerance=nominal/25;
  if(tolerance<400000) tolerance=400000;
  int uniform=nearest>=1 && nearest<=10 && 1e9>nominal*fps*.988 && 1e9<nominal*fps*1.012;
  double drift=0,lo=0,hi=0;
  for(int i=0;i<c->n;i++) {
    int64_t dt=c->dt[i];
    if (dt<FAS_MS || dt>ideal*3) return 0;
    if (dt>nominal*1.16) uniform=0;
    if (llabs(dt-nominal)<=tolerance) regular++;
    int ticks=(int)((dt+period/2)/period);
    if (ticks==lower) one++;
    if (ticks==lower+1) two++;
    if (llabs(dt-ticks*period)*100>9*period) fractional=0;
    drift+=ticks-turns;
    if (drift<lo) lo=drift;
    if (drift>hi) hi=drift;
  }
  if (uniform && regular*100>=96*c->n) return fps;
  /* 185 Hz 下的 60/90/180 FPS 会出现稀疏慢拍。保留双拍证据与相位校验，
   * 不再因小数部分接近整数而一律拒绝。 */
  if (!fractional || c->n<16 || lower<1 || one<2 || two<2 ||
      one+two!=c->n || hi-lo>1.09) return 0;
  return fps;
}
static struct fas_goal fas_goals_for(int fps,int64_t period,const struct fas_tuning *t) {
  if(!t || fps<24 || fps>240 || period<FAS_MS || period>100*FAS_MS ||
     t->trim_pm < -50 || t->trim_pm>10 || t->margin_x10<0 || t->margin_x10>30 ||
     t->low_fps<0 || t->low_fps>240 || (t->low_fps && t->low_fps<5)) return (struct fas_goal){0};
  /* 微调以原帧档为基准；60 档余量 1.0 在 120 档对应 2.0。
   * 沿用本模块原有的 95% 安全下界。手动低帧目标不随自动换挡被偷偷调低。 */
  int scale=3*(1000+t->trim_pm)-5*t->margin_x10;
  if (scale<2850) scale=2850;
  if (scale>3000) scale=3000;
  double avg=fps*scale/3000.0;
  int low=t->low_fps ? t->low_fps : (fps*4+4)/5;
  int64_t frame=1000000000LL/fps,count=(frame+period/50)/period;
  if(!t->low_fps && count>=1 && frame-count*period>period/50) {
    int paced=(int)(990000000LL/((count+1)*period));
    if(paced<low) low=paced;
  }
  return (struct fas_goal){avg,low};
}
/* 返回 0 尚未确认，1 继续，-1 需要先还原才能重新学习。 */
static int fas_learn(struct fas_cadence *c,const struct fas_batch *b,int64_t period,int held) {
  if(!b || b->n<1 || b->n>FAS_BATCH || period<3*FAS_MS || period>100*FAS_MS ||
     c->n<0 || c->n>320-b->n || (held && !c->fps)) return -1;
  for(int j=0;j<b->n;j++) {
    int64_t dt=b->dt[j];
    if(dt<FAS_MS || dt>250*FAS_MS || c->n>=320) return -1;
    c->dt[c->n++]=dt; c->span+=dt;
  }
  /* 只按完整批次投票，避免一批数据被拆成多张票。 */
  /* 高刷分数节拍需要更长的观测窗，减少首尾半拍导致的误判。已定档后
   * 仍按原短窗保护升档和掉帧；整拍的高帧游戏不额外等待。 */
  int mixed=!c->fps && period<7000000 && c->n*period*100<c->span*99;
  if(c->span>=(mixed?650:300)*FAS_MS && (c->n>=8 || c->span>=1100*FAS_MS)) {
    int band=fas_band(c,period);
    int64_t span=c->span;
    double speed=c->n*1e9/span;
    c->n=0;c->span=0;
    if(span>1400*FAS_MS) return -1;
    /* 已经试降时，短窗明显升速就先撤回。未写入时，未知高档连续两窗才重学。 */
    if(held && (band>c->fps || speed>1.10*c->fps)) return -1;
    c->faster=c->fps && !band && speed>=1.15*c->fps ? c->faster+1 : 0;
    if(c->faster>=2) return -1;
    if(!band || band==c->fps) {
      c->votes=c->candidate=0;c->vote_span=0;
    } else {
      if(c->candidate!=band) {c->candidate=band;c->votes=0;c->vote_span=0;}
      c->votes++;c->vote_span+=span;
      int up=c->fps && band>c->fps;
      if(c->votes>=(up?2:5) && c->vote_span>=(up?600:2400)*FAS_MS) {
        if(c->fps || held) return -1;
        c->fps=band;c->candidate=c->votes=0;c->vote_span=0;
      }
    }
  }
  return c->fps?1:0;
}

/* 精确保留最慢 ceil(N/100) 个间隔，不把瞬时 FPS 求平均，不剔除卡顿帧。 */
static struct fas_stats fas_measure(const struct fas_epoch *e) {
  struct fas_stats v={.count=e->n};
  if (e->n<=0 || e->n>FAS_WINDOW || e->span<=0) return (struct fas_stats){0};
  v.avg=e->n*1e9/e->span;
  if (e->n<100) return v;
  int k=(e->n+99)/100;int64_t tail[(FAS_WINDOW+99)/100]={0},sum=0;
  for (int i=0;i<e->n;i++) {
    int64_t x=e->dt[i];
    if (x<=tail[k-1]) continue;
    int j=k-1;
    while (j && tail[j-1]<x) { tail[j]=tail[j-1]; j--; }
    tail[j]=x;
  }
  for (int j=0;j<k;j++) sum+=tail[j];
  if (sum>0) v.low=k*1e9/sum;
  return v;
}
/* 短窗只做撤回，不引入第二个调频器。取 Smart-FAS 的均帧预算与 P90
 * 压力分支；不模拟没有驱动证明的升频、抬下限或固定频点补偿。 */
struct fas_correction { int n; int64_t span, dt[320]; };
static int fas_compare_dt(const void *x,const void *y) {
  int64_t a=*(const int64_t *)x,b=*(const int64_t *)y;
  return (a>b)-(a<b);
}
static int fas_correct(struct fas_correction *c,const struct fas_batch *b,struct fas_goal g) {
  if(!b || b->n<1 || b->n>FAS_BATCH || g.avg<=0 || g.low<=0 || c->n<0 ||
     c->n>320-b->n) return 0;
  for(int i=0;i<b->n;i++) {
    int64_t d=b->dt[i];
    if(d<FAS_MS || d>250*FAS_MS) return 0;
    c->dt[c->n++]=d; c->span+=d;
  }
  if (c->span<300*FAS_MS || (c->n<8 && c->span<1100*FAS_MS)) return 1;
  int n=c->n; int64_t span=c->span;
  c->n=0; c->span=0;
  if (n<8 || span>1400*FAS_MS) return 0;
  qsort(c->dt,n,sizeof c->dt[0],fas_compare_dt);
  int64_t mid=c->dt[n/2], tail=c->dt[(n*9-1)/10];
  /* 单个尖峰仍计入长窗的 1% Low，不作为分散的持续压力。 */
  if (c->dt[n-1]>mid*1.38 && c->dt[n-2]<mid*1.14) return 1;
  return g.avg*span<=n*1.04e9 && tail*(double)g.low<=1.01e9;
}
static enum fas_action fas_evaluate(struct fas_epoch *e,const struct fas_batch *b,
                                    struct fas_goal g,int limited,struct fas_stats *result) {
  if (b->n<=0 || b->n>FAS_BATCH || e->n<0 || e->n>FAS_WINDOW-b->n) return FAS_BAIL;
  for (int i=0;i<b->n;i++) {
    int64_t d=b->dt[i];
    if (d<FAS_MS || d>250*FAS_MS) return FAS_BAIL;
    e->dt[e->n++]=d; e->span+=d;
    e->short_n++;e->short_span+=d;
    if (d*g.avg>1120*FAS_MS) e->late++;
    if (e->short_span>=500*FAS_MS && e->short_n>=12) {
      int bad=e->short_n*1e9 < e->short_span*g.avg*.80 && 2*e->late>=e->short_n;
      e->misses=bad?e->misses+1:0;
      e->short_n=e->late=0;e->short_span=0;
      if (limited && e->misses>=2) return FAS_BAIL;
    }
  }
  if (e->span<6000*FAS_MS || e->n<300) return e->span>30000*FAS_MS?FAS_BAIL:FAS_COLLECT;
  *result=fas_measure(e); *e=(struct fas_epoch){0};
  return result->avg>=g.avg && result->low>=g.low?FAS_PASS:FAS_MISS;
}

/* 只在已知普通频点之间走一步；不使用日用封顶百分比、历史高水位或 boost。 */
static int fas_table(char *buf,long *out,int limit) {
  int n=0;char *save=NULL;
  for(char *t=strtok_r(buf," \t\n\r",&save);t;t=strtok_r(NULL," \t\n\r",&save)) {
    int64_t f;
    if (n>=limit || !fas_value(t,&f) || f<1000 || f>10000000) return -1;
    out[n++]=(long)f;
  }
  return n;
}
static long fas_neighbor(char *freqs,char *boost,long floor,long base) {
  long normal[256],extra[256],next=0;int known=0;
  int n=fas_table(freqs,normal,256),m=fas_table(boost,extra,256);
  if (n<2 || m<0 || floor<=0 || base<=floor || base>10000000) return 0;
  for(int i=0;i<n;i++) {
    int skip=0;
    for(int j=0;j<m;j++) if (normal[i]==extra[j]) {skip=1;break;}
    if (skip) continue;
    if(normal[i]==base) known=1;
    if(normal[i]>floor && normal[i]<base && normal[i]>next) next=normal[i];
  }
  if(!known || next*100<base*85 || base-next>400000) return 0;
  return next;
}
#endif
