#ifndef SF_DYNAMIC_CAP_H
#define SF_DYNAMIC_CAP_H

#include <limits.h>
#include <linux/input.h>
#include <sys/ioctl.h>

/* 日用固定封顶的临时附加档。只改变已有请求，不接管新域，不改变下限；
 * 基础值始终由 cap_with_cat 重算。磁盘归属和崩溃恢复只使用 caps.saved。 */
enum { DC_BASE, DC_MID, DC_IDLE };
struct dc_plan {
  int level;
  long quiet, deadline, cooldown;
  long window, busy_sum, peak_sum, psi_sum;
};
static struct {
  struct dc_plan plan;
  struct ta_cpu_window cpu;
  long long pressure;
  long probe_after, retry;
  int input, mean, peak, psi, watching;
  const char *why;
} dc={.input=-1,.mean=-1,.peak=-1,.psi=-1,.pressure=-1,.why="off"};

/* 差分窗口断裂即作废。只计空闲列，不能把 iowait 或缺了一颗核当作空闲。 */
static int dc_load(const struct ta_cpu_window *a,const struct ta_cpu_window *b,
                   long long prev,long long total,int *mean,int *peak,int *psi) {
  long ms=b->at-a->at;
  if (!a->online || a->online!=b->online || ms<150 || ms>1600 ||
      prev<0 || total<prev || total-prev>ms*1100LL) return 0;
  int sum=0,high=0;
  for (ta_mask bits=a->online;bits;bits&=bits-1) {
    int i=__builtin_ctzll(bits);
    if (b->total[i]<=a->total[i] || b->idle[i]<a->idle[i]) return 0;
    uint64_t ticks=b->total[i]-a->total[i],idle=b->idle[i]-a->idle[i];
    if (idle>ticks || ticks>100000) return 0;
    int busy=(int)(((ticks-idle)*100+ticks-1)/ticks);
    sum+=busy;
    if (busy>high) high=busy;
  }
  int n=__builtin_popcountll(a->online);
  *mean=(sum+n-1)/n; *peak=high;
  *psi=(int)((total-prev+ms*10-1)/(ms*10));
  return 1;
}

/* 降档慢、退出快：不因低载续期，不用全机均值掩盖忙核。返回非空即退出。 */
static const char *dc_step(struct dc_plan *p,long now,long dt,int mean,int peak,int psi,int touch_ready) {
  if (p->level && now>=p->deadline) return "timeout";
  if (dt<150 || dt>1600 || mean<0 || peak<mean || peak>100 || psi<0 || psi>100) return "sample";
  int idle=p->level==DC_IDLE;
  if (psi>=(idle?15:20)) return "pressure";
  if (mean>=(idle?23:30) || peak>=(idle?52:65)) return "load";
  if (idle) return touch_ready ? NULL : "sample";
  if (now-dt<p->cooldown || (p->level && !touch_ready)) {
    p->window=p->busy_sum=p->peak_sum=p->psi_sum=p->quiet=0;
    return NULL;
  }
  if (p->level==DC_MID) {
    /* 中档每 250ms 复核反弹，但进静置按约 1s 的持续需求判断。
     * 短窗最忙核也按时长加权，轮换忙核不能被全机均值稀释。 */
    p->window+=dt; p->busy_sum+=mean*dt; p->peak_sum+=peak*dt; p->psi_sum+=psi*dt;
    if (p->window<1000) return NULL;
    int low=p->busy_sum<=13*p->window && p->peak_sum<=35*p->window && p->psi_sum<=10*p->window;
    p->quiet=low?p->quiet+p->window:0;
    p->window=p->busy_sum=p->peak_sum=p->psi_sum=0;
    /* 末拍若已有反弹，不在临界点上加压。 */
    if (mean>=20 || peak>=50 || psi>=15) { p->quiet=0; return NULL; }
  } else {
    p->quiet=mean<=20 && peak<=50 && psi<15 ? p->quiet+dt : 0;
  }
  if (p->quiet>=(p->level?4000:3000)) {
    p->level++; p->quiet=0;
    p->deadline=now+(p->level==DC_IDLE?8000:12000);
  }
  return NULL;
}

/* 各域独立：中档贴近基础帽 85%；静置从可用区间底部留出五分之一
 * 的余量，同时至少保留基础帽的 45%。按真实频表向上取静置档，不猜 MHz。 */
static long dc_opp(const struct policy *p,long base,long floor,int level) {
  if ((level!=DC_IDLE && level!=DC_MID) || p->hw_min<=0 || p->hw_max<=p->hw_min ||
      p->hw_max>LONG_MAX/100 || !freq_sane(p,base) || !freq_sane(p,floor) || floor>=base) return 0;
  char path[224],text[4096];
  snprintf(path,sizeof path,"%s/scaling_available_frequencies",p->dir);
  int stats=read_file(path,text,sizeof text)!=0;
  if (stats) {
    snprintf(path,sizeof path,"%s/stats/time_in_state",p->dir);
    if (read_file(path,text,sizeof text)) return 0;
  }
  if (!*text || strlen(text)>=sizeof text-1) return 0;
  long best=0,dist=LONG_MAX,goal=base*85/100;
  long idle_min=floor+(base-floor+4)/5;
  int found=0;
  for (char *s=text;*s;) {
    s+=strspn(s," \t\n\r"); if (!*s) break;
    if (!isdigit((unsigned char)*s)) return 0;
    char *end; errno=0;
    long v=strtol(s,&end,10);
    if (errno || (*end && !isspace((unsigned char)*end)) || !freq_sane(p,v)) return 0;
    s=end;
    if (stats) {
      s+=strspn(s," \t");
      if (!isdigit((unsigned char)*s)) return 0;
      s+=strspn(s,"0123456789"); s+=strspn(s," \t\r");
      if (*s && *s!='\n') return 0;
    }
    if (v==base) found=1;
    if (v>=base || v<=floor || v-floor<floor/8 || v<cap_floor_m_for(p)) continue;
    if (level==DC_IDLE) {
      if (v>=idle_min && v*100>=base*45 && (!best || v<best)) best=v;
    } else if (v*100>=base*75 && v*100<=base*95 &&
               (labs(v-goal)<dist || (labs(v-goal)==dist && v>best))) {
      best=v; dist=labs(v-goal);
    }
  }
  return found ? best : 0;
}

/* 仅用直触屏的可读通知；从不读取 input_event、坐标、按键内容或独占设备。
 * 有触摸就关描述符，冷却期间不轮询手势。没有可靠输入源只允许中档。 */
static void dc_close_input(void) {
  if (dc.input>=0) close(dc.input);
  dc.input=-1;
}
static int dc_touch(void) {
  if (dc.input<0) return 0;
  struct pollfd fd={dc.input,POLLIN,0};
  return poll(&fd,1,0)!=0;
}
static int dc_arm_input(long now) {
  if (dc.input>=0) return dc_touch();
  if (now<dc.probe_after) return 0;
  dc.probe_after=now+60000;
#ifndef SF_TEST
  DIR *dir=opendir("/sys/class/input");
  if (!dir) return 0;
  struct dirent *e;
  while ((e=readdir(dir))) {
    if (strncmp(e->d_name,"event",5) || !isdigit((unsigned char)e->d_name[5]) ||
        strspn(e->d_name+5,"0123456789")!=strlen(e->d_name+5)) continue;
    char path[352],text[96];
    snprintf(path,sizeof path,"/sys/class/input/%s/device/properties",e->d_name);
    if (read_file(path,text,sizeof text) || !(strtoull(text,NULL,16)&(1ULL<<INPUT_PROP_DIRECT))) continue;
    snprintf(path,sizeof path,"/dev/input/%s",e->d_name);
    int fd=open(path,O_RDONLY|O_NONBLOCK|O_CLOEXEC|O_NOFOLLOW);
    if (fd<0) continue;
    uint64_t absbits=0;
    unsigned char keys[(KEY_MAX+8)/8]={0};
    uint64_t xy=(1ULL<<ABS_MT_POSITION_X)|(1ULL<<ABS_MT_POSITION_Y);
    if (ioctl(fd,EVIOCGBIT(EV_ABS,sizeof absbits),&absbits)<0 || (absbits&xy)!=xy ||
        ioctl(fd,EVIOCGBIT(EV_KEY,sizeof keys),keys)<0 || !(keys[BTN_TOUCH/8]&(1u<<(BTN_TOUCH%8)))) {
      close(fd); continue;
    }
    if (dc.input>=0) { close(fd); dc_close_input(); break; } /* 多块直触屏无法确定活动面板 */
    dc.input=fd;
    if (ioctl(fd,EVIOCGKEY(sizeof keys),keys)<0 || (keys[BTN_TOUCH/8]&(1u<<(BTN_TOUCH%8)))) {
      closedir(dir); return 1;
    }
  }
  closedir(dir);
#endif
  if (dc.input>=0) dc.probe_after=0;
  return dc_touch();
}

static int dc_pending(void) {
  for (int i=0;i<g_npol;i++) if (g_pol[i].dc_opp) return 1;
  return 0;
}
static int dc_confirmed(const struct policy *p,const struct cap_record *r,long cur) {
  return p->dc_opp>0 && cur==p->dc_opp && r && r->cpu && !r->preparing && !r->settle_until &&
         r->wanted==cur && r->before>=p->dc_base && cap_identity(r)==1 && !g_cap_records_bad;
}
/* 常态巡检只豁免这一轮、同一基线、同一节点的已确认附加帽。 */
static int dc_keep(struct policy *p,long cur,long base,long now) {
  return dc.plan.level && dc.plan.deadline>now && dc.watching && cfg.dynamic_cap && !cfg.strategy &&
         !cfg.limiter && !g_screen_off && p->dc_base==base && p->dc_opp==cur && cpu_cap_owned(p,cur);
}
static void dc_forget(struct policy *p) {
  p->dc_base=p->dc_opp=p->cap_check_at=0;
}
/* 若聚合值被更低的厂商请求遮住，不放宽、不补压，保留凭据等原请求重新可见。
 * 完整交权则仅清内存标记，让统一账本直接恢复原值，不经临时基础帽。 */
static void dc_restore(int handback) {
  for (int i=0;i<g_npol;i++) {
    struct policy *p=&g_pol[i];
    if (!p->dc_opp) continue;
    if (handback) { dc_forget(p); continue; }
    if (strcmp(g_state,"normal")) continue;
    char path[224]; snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
    long cur=read_num(path);
    p->cap_check_at=0;
    if (cpu_cap_sync(p,path,cur)!=CAP_READY) continue;
    const struct cap_record *r=cap_record_find(path);
    if (!dc_confirmed(p,r,cur)) { dc_forget(p); continue; }
    long base=cap_with_cat(p,p->cap);
    if (!freq_sane(p,base)) continue;
    if (base>p->dc_base) base=p->dc_base;
    if (base<=cur || cpu_cap_write(p,path,cur,base)==1) dc_forget(p);
  }
}
static void dc_stop(const char *why,int handback) {
  long now=mono_ms();
  dc_close_input();
  dc.watching=0; dc.why=why;
  dc.plan=(struct dc_plan){.cooldown=now+2000};
  dc.cpu=(struct ta_cpu_window){0}; dc.pressure=-1;
  if (!strcmp(why,"touch")) dc.probe_after=now+2000;
  dc_restore(handback);
  dc.retry=now+750;
}

/* 初次只收紧自己正在持有的基础帽；再次收紧只允许来自本轮中档。
 * 不用聚合回读构造下一轮基础帽，也绝不向 PPM/MSM 复制短期请求。 */
static const char *dc_apply(int level) {
  int changed=0, external=0;
  for (int i=0;i<g_npol;i++) {
    struct policy *p=&g_pol[i];
    if (p->be!=CAP_BE_SYSFS || p->cap_explicit || p->sleep_opp || g_lim_target[i]) continue;
    char path[224]; snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
    long base=cap_with_cat(p,p->cap),cur=read_num(path);
    if (cpu_cap_sync(p,path,cur)!=CAP_READY || !cpu_cap_owned(p,cur) ||
        (p->dc_opp ? (p->dc_base!=base || p->dc_opp!=cur) : cur!=base)) {
      if (p->dc_opp) return "vendor";
      external=1; continue;
    }
    const struct cap_record *r=cap_record_find(path);
    if (!r || r->preparing || r->settle_until || !r->cpu || !r->ino || r->before<base) return "pending";
    char minpath[224]; snprintf(minpath,sizeof minpath,"%s/scaling_min_freq",p->dir);
    long floor=read_num(minpath);
    if (g_min_target[i]>floor && floor>0) floor=g_min_target[i];
    long target=dc_opp(p,base,floor,level);
    if (target<=0 || target>=cur || (level==DC_IDLE && !p->dc_opp)) continue;
    if (dc_touch()) return "touch";
    if (g_stop || mono_ms()>=dc.plan.deadline) return "timeout";
    int rc=cpu_cap_write(p,path,cur,target);
    r=cap_record_find(path);
    if (r && r->cpu && !r->preparing && r->wanted==target) {
      p->dc_base=base; p->dc_opp=target; p->cap_check_at=0;
    }
    if (rc!=1 || !dc_confirmed(p,r,p->last_got)) return "pending";
    changed++;
  }
  if (changed) return NULL;
  return external ? "vendor" : "target";
}

/* 桌面也可能长期静置，但 top-app 中常驻的桌面进程不是焦点证据。
 * 只接受主循环确认的直接焦点及其同一份有期限的前台快照。 */
static int dc_home(long now) {
  return g_home_verified_ms>0 && g_home_verified_ms==g_fg_probed_at &&
         home_cache_valid(g_fg_probe.pkg,g_fg,g_acc_kind>0?g_acc_seen:NULL,
                          now-g_home_verified_ms,!strcmp(g_state,"normal")) &&
         g_acc_kind!=0 && !g_fast_key.game && !g_fast_key.incomplete && g_fast_key.count>0 &&
         fg_same_top(&g_fast_key,&g_fg_probe.top);
}
static int dc_foreground(void) {
  if (!g_fast_ready || g_fast_key.incomplete || g_fast_key.game || g_fast_key.count<=0) return 0;
  if (fg_launcher(g_fg)) return dc_home(mono_ms());
  return !g_fast_key.ambiguous && (!strcmp(g_fast_pkg,g_fg) || g_fg_window_evidence==FG_WIN_DIRECT);
}
static const char *dc_gate(int verified) {
  if (!cfg.dynamic_cap) return "off";
  if (cfg.strategy) return "smart";
  if (cfg.limiter || lim_any_trimmed()) return "limiter";
  if (g_screen_off || screen_sig_read()!=1) return "screen";
  if (g_stop || !verified || strcmp(g_state,"normal") || !*g_fg || *g_game || *g_app ||
      is_game(g_fg) || (fg_launcher(g_fg)?!dc_home(mono_ms()):focus_aux(g_fg)) || is_game_overlay(g_fg)) return "scene";
  if (g_cam_hold || camera_is(g_fg)) return "camera";
  struct adapt a; adapt_snapshot(&a);
  if (a.chg_on) return "charging"; /* 不复活旧配置里已经停用的插电放宽 */
  long now=mono_ms();
  if (now<g_release_window_until || now<g_cpu_reacquire_at) return "interactive";
  if (g_cap_records_bad || g_kt_restore_pending || g_gov_release_pending || ta_pending() || ta_bad ||
      fas_reserved || fas_debt() || fas.restore_pending || !strcmp(g_boost_status,"restore-pending")) return "pending";
  return NULL;
}
static int dc_start(int verified) {
  const char *why=dc_gate(verified);
  if (why || (!dc.plan.level && dc_pending())) {
    if (dc.watching) dc_stop(why?why:"pending",0);
    if (!dc.plan.level && dc_pending() && mono_ms()>=dc.retry) { dc_restore(0); dc.retry=mono_ms()+750; }
    dc.why=dc_pending()?"pending":why?why:"wait";
    dc.mean=dc.peak=dc.psi=-1;
    return 0;
  }
  if (!dc.watching) {
    dc.watching=1;
    if (mono_ms()>=dc.plan.cooldown) dc.why="wait";
    else if (!strcmp(dc.why,"scene") || !strcmp(dc.why,"screen") || !strcmp(dc.why,"off")) dc.why="cooldown";
  }
  return 1;
}
static const char *dc_tick(long now) {
  int home=fg_launcher(g_fg);
  if (home && !dc_home(now)) return "scene";
  if (dc_touch()) return "touch";
  if (dc.plan.level && now>=dc.plan.deadline) return "timeout";
  long dt=now-dc.cpu.at;
  if (dc.cpu.at && dt<150) return NULL;
  if (dc.plan.level) {
    for (int i=0;i<g_npol;i++) {
      struct policy *p=&g_pol[i];
      if (!p->dc_opp) continue;
      char path[224]; snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
      long cur=read_num(path);
      if (cpu_cap_sync(p,path,cur)!=CAP_READY || !dc_confirmed(p,cap_record_find(path),cur)) return "vendor";
      if (p->dc_base!=cap_with_cat(p,p->cap) || !cpu_floor_allows(path,cur)) return "target";
    }
  }
  struct ta_cpu_window cur={.at=now,.online=ta_read_mask(TA_CPU "/online")};
  long long pressure=-1;
  if (!cur.online || ta_read_counters(&cur)!=1 || psi_cpu_sample(&pressure)<0 || pressure<0) return "sample";
  int valid=dc_load(&dc.cpu,&cur,dc.pressure,pressure,&dc.mean,&dc.peak,&dc.psi);
  dc.cpu=cur; dc.pressure=pressure;
  if (!valid) {
    dc.mean=dc.peak=dc.psi=-1; dc.plan.quiet=0;
    if (dc.plan.level) return "sample";
    dc.why="sample"; return NULL;
  }
  if (now>=dc.plan.cooldown && dc.mean<=20 && dc.peak<=50 && dc_arm_input(now)) return "touch";
  if (home && dc.input<0) {
    dc.plan.quiet=0; dc.why=now<dc.plan.cooldown?"cooldown":"unsupported";
    return dc.plan.level?"sample":NULL;
  }
  int prior=dc.plan.level;
  const char *why=dc_step(&dc.plan,now,dt,dc.mean,dc.peak,dc.psi,dc.input>=0);
  if (why) return why;
  dc.why=dc.plan.level?"low":now<dc.plan.cooldown?"cooldown":"wait";
  if (prior==dc.plan.level) return NULL;
  /* 多域提交期间发生异常时，由 dc_run 对整个轮次统一撤回。 */
  return dc_apply(dc.plan.level);
}
static const char *dc_state(void) {
  if (!dc.plan.level && dc_pending()) return "restore";
  if (!cfg.dynamic_cap) return "off";
  return dc.plan.level==DC_IDLE?"idle":dc.plan.level==DC_MID?"mid":"watch";
}
#endif
