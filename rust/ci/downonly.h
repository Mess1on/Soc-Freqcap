/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* R3: events only wake the foreground-aware loop. The caller never uses
 * a trace value as either the authority or the value for a sysfs write. */
#include <stddef.h>
struct sf_goal_input {
  long hw, dynamic, raw, cat_cap, cat_raw;
  int pct, tier, app_big, app_little, app_pct, screen_off, strategy, ai_fixed;
};
_Static_assert(sizeof(struct sf_goal_input)==72 && offsetof(struct sf_goal_input,pct)==40,"goal ABI");
extern long rs_down_goal(const char *,struct sf_goal_input);
extern int rs_down_action(long,long,long,long,long);
struct sf_down_state {
  long goal, retry, stable, observed, last_write;
  unsigned mask, errors;
  const char *why;
  dev_t dev;ino_t ino;
  struct sf_fqm_vote fqm;
};
static struct sf_down_state sf_down[MAX_POLICY];
static unsigned long long sf_cpu_writes, sf_wakes, sf_checks, sf_seen_base, sf_lost_base;
static long sf_recheck_at, sf_next_cpu, sf_next_gpu, sf_calm_since, sf_open_after;
static int sf_backend, sf_error, sf_use_perf;
static const char *sf_event_name(int b){return b==1?"ebpf":b==2?"perf":b==3?"poll":"off";}
static int sf_daily_active(void){
  return g_have_lock && !g_stop && !strcmp(g_state,"normal") && !g_cap_records_bad &&
         (!g_screen_off || g_soff_keep) && !sf_walt_pending;
}
static unsigned sf_member_mask(const struct policy *p){
  char f[256],text[192];unsigned mask=0;unsigned char bits[MAX_CORES];
  snprintf(f,sizeof f,"%s/related_cpus",p->dir);
  if(!read_file(f,text,sizeof text) && cpulist_parse(text,bits,MAX_CORES))
    for(int c=0;c<MAX_CORES;c++) if(bits[c])mask|=1u<<c;
  if(p->pol_no>=0 && p->pol_no<MAX_CORES)mask|=1u<<p->pol_no;
  return mask;
}
/* Use hardware peak as the denominator, never the writable max. Smart,
 * category and application projections can tighten, not lift, the bound. */
static long sf_goal(const struct policy *p){
  int t=p->tier&3, pct=cfg.pct[t];
  if(pct<1 || pct>100 || p->hw_max<=0 || p->hw_max>10000000)return 0;
  char f[256],table[4096];snprintf(f,sizeof f,"%s/scaling_available_frequencies",p->dir);
  if(!sf_peak_read(f,table,sizeof table))return 0;
  return rs_down_goal(table,(struct sf_goal_input){
    p->hw_max,cap_with_cat(p,p->cap),p->cap_raw,p->cat_cap,p->cap_cat_raw,
    pct,t,g_app_big,g_app_little,g_app_pct,g_screen_off,cfg.strategy,cfg.ai_fixed_pct[t]});
}
static void sf_recheck(long at){if(!sf_recheck_at || at<sf_recheck_at)sf_recheck_at=at;}
static void sf_enforce(int i,long now){
  struct policy *p=&g_pol[i];struct sf_down_state *d=sf_down+i;
  char f[256];snprintf(f,sizeof f,"%s/scaling_max_freq",p->dir);
  long cur=read_num(f),want=d->goal,lo=sf_cpu_read(p,"scaling_min_freq");
  d->why="unconfirmed";p->last_got=cur;
  if(cur<=0 || !want){d->why=cur>0?"floor":"unconfirmed";d->stable=0;return;}
  int rc=cpu_cap_sync(p,f,cur);
  if(rc!=CAP_READY){d->stable=0;d->why=cur<want?"lower":"pending";return;}
  if(cur<=want){d->why=cur<want?"lower":"matched";d->errors=0;d->stable=0;return;}
  if(rs_down_action(cur,lo,want,p->hw_min,p->hw_max)!=1){d->why="floor";d->stable=0;return;}
  if(now<g_cpu_reacquire_at){d->stable=0;d->why="pending";return;}
  if(now<d->retry){d->why="pending";return;}
  struct stat st;
  if(lstat(f,&st) || !S_ISREG(st.st_mode) || !st.st_ino || !(st.st_mode&0222)){
    d->stable=0;d->why="locked";d->retry=now+3000;return;
  }
  int ours=cpu_cap_owned(p,cur);
  /* A lower platform vote can hide an independent QoS request. Do not
   * mistake a transition for the permanent restore point. */
  if(!ours && cur!=p->hw_max){
    struct sf_fqm_vote vote={0};
    int busy=sf_snapshot_busy(p,cur,now,&vote);
    if(!d->stable || d->observed!=cur || now<d->stable || now-d->stable>6500 ||
       d->dev!=st.st_dev || d->ino!=st.st_ino || d->fqm.req!=vote.req ||
       d->fqm.stamp!=vote.stamp || d->fqm.cluster!=vote.cluster || d->fqm.members!=vote.members){
      d->stable=now;d->observed=cur;d->dev=st.st_dev;d->ino=st.st_ino;
      d->fqm=vote;
    }
    if(busy || now-d->stable<200){
      d->why="pending";
      if(now-d->stable<200)sf_recheck(d->stable+210);
      else d->retry=now+500;
      return;
    }
  }
  if(!sf_daily_active() || read_num(f)!=cur || !cpu_floor_allows(f,want))return;
  d->stable=0;sf_cap_permit=f;
  rc=cap_apply_checked(f,ours?p->max_before:cur,cur,want,1,&st);
  sf_cap_permit=NULL;
  long got=read_num(f);p->last_cap=want;p->last_got=got;
  int observed=cpu_cap_sync(p,f,got);
  if(rc==CAP_READY && observed==CAP_READY && got==want && cpu_cap_owned(p,got)){
    sf_cpu_writes++;d->why="matched";d->errors=0;d->last_write=now;d->retry=now+140;
    if(cfg.log_verbose || sf_cpu_writes<=4)log("R3 %s Max %ld -> %ld kHz; Min %ld read-only",p->name,cur,want,lo);
  } else if(got>0 && got<want){d->why="lower";}
  else {
    if(d->errors<4)d->errors++;
    d->retry=now+(150L<<d->errors);d->why=rc==CAP_SETTLING?"pending":rc==CAP_REJECTED?"rejected":"unconfirmed";
  }
}

static int sf_streaming(void){return sf_backend==1 || sf_backend==2;}
static unsigned long long sf_seen(void){return sf_seen_base+(sf_streaming()?sf_events_seen():0);}
static unsigned long long sf_lost(void){return sf_lost_base+(sf_streaming()?sf_events_lost():0);}
static void sf_suspend(void){
  if(sf_streaming()){
    sf_seen_base=sf_seen();sf_lost_base=sf_lost();sf_events_stop();
  }
  sf_backend=0;sf_recheck_at=sf_next_cpu=sf_next_gpu=0;
  for(int i=0;i<MAX_POLICY;i++)sf_down[i]=(struct sf_down_state){0};
}
static void sf_watch(long now){
#ifdef SF_TEST
  (void)now;sf_backend=3;
#else
  if(g_screen_off){sf_suspend();return;}
  if(!sf_backend){
    int b=0;
    if(now>=sf_open_after){
      b=sf_events_start(sf_use_perf?3:1);sf_error=sf_events_error();
      if(!b)sf_open_after=now+60000;
    }
    sf_backend=b?b:3;
    log("R3 CPU limits backend=%s errno=%d; Cur not observed",sf_event_name(sf_backend),sf_error);
  }
#endif
}
static void sf_refresh_targets(void){
  if(!sf_streaming())return;
  for(int c=0;c<MAX_CORES;c++){
    unsigned target=0;
    for(int i=0;i<g_npol;i++) if(sf_down[i].mask&(1u<<c)){target=(unsigned)sf_down[i].goal;break;}
    sf_events_target(c,target);
  }
}
static void sf_patrol(void){
  if(!g_have_lock || g_stop)return;
  if(sf_walt_pending)sf_walt_release();
  if(!sf_daily_active()){sf_suspend();return;}
  long now=mono_ms();sf_watch(now);sf_recheck_at=0;
  for(int i=0;i<g_npol;i++){
    struct sf_down_state *d=sf_down+i;struct policy *p=g_pol+i;
    long target=sf_goal(p);if(d->goal!=target){d->retry=0;d->errors=0;}
    d->goal=target;d->mask=sf_member_mask(p);p->cap_last_target=target;
    sf_enforce(i,now);
  }
  sf_refresh_targets();
  if(sf_streaming() && sf_events_fd()<0){
    int was=sf_backend;
    sf_error=sf_events_error();if(!sf_error)sf_error=EIO;
    sf_seen_base=sf_seen();sf_lost_base=sf_lost();sf_events_stop();
    sf_use_perf=was==1;sf_backend=3;sf_open_after=now+60000;
    if(was==1 && sf_events_start(3)==2){sf_backend=2;sf_refresh_targets();}
    if(sf_backend==2 && sf_events_fd()<0){sf_backend=3;sf_events_stop();}
  }
  sf_next_cpu=now+(sf_streaming()?1600:350);
  sf_next_gpu=now+300;
}
static const char *sf_result(int i,long max){
  const struct sf_down_state *d=sf_down+i;
  if(!sf_daily_active())return "inactive";
  if(!d->goal)return "floor";
  if(max<=0)return "unconfirmed";
  if(max==d->goal)return "matched";
  if(max<d->goal)return "lower";
  if(!d->why || !strcmp(d->why,"matched") || !strcmp(d->why,"lower"))return "unconfirmed";
  return d->why;
}
static int sf_observer_fd(void){return !g_screen_off && sf_daily_active() && sf_streaming()?sf_events_fd():-1;}
/* A wake only requests a new decision. There are no sysfs writes here and no
 * replay of stale game/app targets. Bound wake frequency under a noisy vendor. */
static int sf_may_wake(long now,int event_ready){
  if(!sf_daily_active() || g_screen_off || !sf_backend)return 0;
  unsigned affected=0;
  if(event_ready && sf_streaming()){
    unsigned long long lost=sf_lost();affected=sf_events_drain();sf_wakes++;
    if(sf_events_fd()<0 || sf_lost()>lost){
      int was=sf_backend;sf_error=sf_events_error();if(!sf_error)sf_error=EOVERFLOW;
      sf_suspend();sf_use_perf=was==1;sf_open_after=now+(was==1?0:60000);return 1;
    }
  }
  if(now<sf_calm_since)return 0;
  int retry=sf_recheck_at && now>=sf_recheck_at;
  if(retry)sf_recheck_at=0;
  int check=now>=sf_next_cpu || retry;
  if(check)sf_next_cpu=now+(sf_streaming()?1600:350);
  int wake=0;
  if(check || affected){
    for(int i=0;i<g_npol;i++){
      struct sf_down_state *d=sf_down+i;
      if((!check && !(affected&d->mask)) || now<d->retry || !d->goal)continue;
      sf_checks++;long max=sf_cpu_read(g_pol+i,"scaling_max_freq");
      if(max>d->goal && d->goal>g_pol[i].hw_min && max<=g_pol[i].hw_max && now>=g_cpu_reacquire_at){
        long floor=sf_cpu_read(g_pol+i,"scaling_min_freq");
        if(floor>=g_pol[i].hw_min && floor<d->goal){wake=1;break;}
      }
    }
  }
  if(now>=sf_next_gpu && g_gpu.ok && g_gpu.snapped>0){
    sf_next_gpu=now+350;
    if(now>=g_gpu.yield_until && gpu_cap_readback()>g_gpu.snapped)wake=1;
  }
  if(wake){sf_calm_since=now+170;fg_invalidate();}
  return wake;
}
static int sf_slice(int ms,long now){
  if(!sf_daily_active() || g_screen_off || !sf_backend)return ms;
  long due=sf_next_cpu;
  if(g_gpu.ok && g_gpu.snapped>0 && sf_next_gpu<due)due=sf_next_gpu;
  if(sf_recheck_at && sf_recheck_at<due)due=sf_recheck_at;
  if(due<sf_calm_since)due=sf_calm_since;
  long delay=due>now?due-now:1;
  return ms<=0 || delay<ms?(int)delay:ms;
}
static void sf_event_status(char *out,size_t size){
  snprintf(out,size,"cap_events=%s\ncap_event_count=%llu\ncap_event_lost=%llu\ncap_event_wakes=%llu\ncap_event_checks=%llu\ncap_event_errno=%d\ncap_cpu_writes=%llu\ncap_gpu_writes=%llu\n",
           sf_event_name(sf_backend),sf_seen(),sf_lost(),sf_wakes,sf_checks,sf_error,sf_cpu_writes,sf_gpu_writes);
}
