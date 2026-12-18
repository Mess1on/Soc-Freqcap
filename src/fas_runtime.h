#ifndef SOC_FAS_RUNTIME_H
#define SOC_FAS_RUNTIME_H
#include "fas_probe.h"

/* 唯一的策略线程拥有此状态；绝不以重启前的目标恢复会话或沿用此前的帧。 */
struct fas_session {
  char pkg[PKG_LEN], layer[FAS_LAYER];
  struct fas_owner who;
  struct fas_focus win;
  struct fas_goal goal;
  struct fas_tuning tune; /* 一个会话同一组阈值，热重载先撤回再重建。 */
  struct fas_cadence cadence;
  struct fas_correction correction;
  struct fas_profile rule;
  struct fas_dynamic control;
  int base_temp,rechecked,misses,changes;
  struct fas_ring ring;
  struct fas_epoch epoch;
  struct fas_stats last;
  struct fas_residency usage;
  struct fas_map map;
  struct stat node;
  long start_ms,thermal_ms,at,base,floor,target,stable_ms,skip_until,thread_check;
  int domain,exclusive,applied,held,verified,restore_pending;
  uint64_t conf,exclusions,rules,games,modes;
};
static struct fas_session fas;
static struct {
  char pkg[PKG_LEN];struct fas_stats stats;
  const char *reason;int applied,fps;
} fas_history;
/* path 非空表示当前 FAS 提交在统一账本内有待跟踪的请求。未确认也必须先撤。 */
static char fas_path[256];
static const char *fas_state="off",*fas_reason="off";
static long fas_retry;
static char fas_retry_pkg[PKG_LEN];
static int fas_reserved;
static int fas_owned(void) {
  if (!fas.held || !*fas_path || g_cap_records_bad || g_cap_records_n!=1 ||
      fas.domain<0 || fas.domain>=g_npol || !ta_in_game() || !fas.exclusive ||
      strcmp(g_game,fas.pkg) || cfg.fas_enabled!=1 || cfg.strategy || g_screen_off) return 0;
  const struct cap_record *r=cap_record_find(fas_path);
  return r && r->cpu && !r->preparing && !r->settle_until && r->wanted==fas.target && r->before==fas.base &&
         r->dev==fas.node.st_dev && r->ino==fas.node.st_ino && cap_identity(r)==1 &&
         read_num(fas_path)==fas.target && fas.target>0 && fas.target<fas.base;
}
static int fas_debt(void) {
  return *fas_path && cap_record_find(fas_path) && !fas_owned();
}
static void fas_stop(const char *why,long wait) {
  if (*fas.pkg) {
    if (fas.who.pid) {
      strcpy(fas_history.pkg,fas.pkg);
      fas_history.stats=fas.last.count?fas.last:fas_measure(&fas.epoch);
      fas_history.applied=fas.applied;fas_history.reason=why;fas_history.fps=fas.cadence.fps;
    }
    if(wait) {strcpy(fas_retry_pkg,fas.pkg);fas_retry=mono_ms()+wait;}
  }
  if (*fas_path) {
    /* 仅首次结束会话时尝试恢复；遮挡和延迟交给既有账本重试，不在这里反复写。 */
    if (*fas.pkg && !fas.restore_pending && cap_record_find(fas_path)) cap_restore_pending(fas_path);
    if (!cap_record_find(fas_path)) *fas_path=0;
  }
  if (*fas.pkg || fas.held) memset(&fas,0,sizeof fas);
  fas_reserved=0;
  fas_state=fas_debt()?"pending":wait?"cooldown":"blocked";
  fas_reason=why;
}
static void fas_leave(const char *why) {
  if (*fas.pkg || *fas_path) fas_stop(why,0);
  fas_reserved=0;fas_retry=0;*fas_retry_pkg=0;
  fas_state=fas_debt()?"pending":!cfg.fas_enabled?"off":cfg.strategy?"smart":"waiting";
  fas_reason=!cfg.fas_enabled?"off":cfg.strategy?"smart":why;
}
static int fas_marker_clear(const char *path) {
  struct stat s;
  return lstat(path,&s)<0 && errno==ENOENT;
}
static int fas_gate_open(void) {
  return cfg.fas_enabled==1 && !cfg.strategy && ta_in_game() && !g_screen_off && !g_stop &&
         g_have_lock && !strcmp(g_fg,g_game) && fas_pkg(g_game) && is_game(g_game) &&
         !camera_is(g_game) && !scan_app(g_game) && !suppress_on() && !limiter_active() &&
         fas_marker_clear(PAUSE_FILE) && fas_marker_clear(SF_MODDIR "/disable") &&
         fas_marker_clear(SF_MODDIR "/remove") && fas_marker_clear(SF_DATADIR "/safemode");
}
static int fas_fresh(void) {
  uint64_t stamp;
  return fas_gate_open() && !strcmp(fas.pkg,g_game) && fas.conf && fas.conf==cfg_stamp() &&
         fas.games && fas.games==file_stamp(GAME_LIST) && fas.games==g_pkg_stamp &&
         fas_file_stamp(FAS_FILE,&stamp) && stamp==fas.exclusions &&
         fas_file_stamp(FAS_RULES,&stamp) && stamp==fas.rules && fas.modes==file_stamp(MODE_FILE) &&
         fas.modes==g_mode_stamp && !game_protected(g_game) && screen_sig_read()==1;
}
static int fas_stable_map(void) {
  struct fas_map m;
  if(!fas_map_read(&m)) return 0;
  if(!fas.map.n) fas.map=m;
  return m.n==fas.map.n && m.online==fas.map.online && !memcmp(m.cpus,fas.map.cpus,sizeof m.cpus);
}

/* 只在可信主域的上下沿连续不变时建立试降起点。实际读到的临时低帽
 * 不宜作为恢复值，因此首版只接受与设备原生峰值相同且不在 boost 表的基线。 */
static const char *fas_policy_ready(long now) {
  if(!fas_stable_map()) return "topology";
  int d=fas_primary(&fas.usage,&fas.who,&fas.map,now);
  if(d==-2) return "residency";
  if(d<0 || d>=g_npol) return "activity";
  if(fas.domain>=0 && fas.domain!=d) return "activity";
  struct policy *p=&g_pol[d];char path[256];struct stat st;
  snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
  long hi=fas_node(p,"scaling_max_freq"),lo=fas_node(p,"scaling_min_freq");
  long peak=fas_node(p,"cpuinfo_max_freq"),cur=fas_node(p,"scaling_cur_freq");
  if (stat(path,&st) || !st.st_ino || !S_ISREG(st.st_mode) || access(path,W_OK) ||
      p->offline || p->max_owned || now<p->cap_yield_until || p->be_last ||
      lo<=0 || hi<=lo || cur<=0 || cur>hi || peak<=0 || peak!=p->hw_max) return "frequency";
  if (fas.domain<0) {
    if(hi!=peak || cpu_snapshot_busy(p,hi,now)) return "external";
    long step=fas_step(p,lo,hi);
    if(!step) return "frequency";
    fas.domain=d;fas.base=hi;fas.floor=lo;fas.target=step;fas.node=st;fas.stable_ms=now;
  }
  if (hi!=(fas.held?fas.target:fas.base) || lo!=fas.floor || peak!=fas.base ||
      fas.node.st_ino!=st.st_ino || fas.node.st_dev!=st.st_dev ||
      fas_step(p,lo,fas.base)!=fas.target) return "external";
  return NULL;
}

/* 仅在能参与控制且无恢复债务时暂停游戏线程分配，观察及退避不占用。 */
static int fas_begin(uint64_t loaded) {
  if(!cfg.fas_enabled || cfg.strategy || !fas_gate_open()) {fas_leave("not_game");return 0;}
  if(screen_sig_read()!=1) {fas_leave("screen");return 0;}
  if (game_protected(g_game)) {fas_leave("protected");return 0;}
  uint64_t stamp=0;
  int excluded=fas_read_rules(g_game,&stamp,NULL);
  if(excluded) {fas_leave(excluded>0?"excluded":"config");return 0;}
  struct fas_profile rule={0};uint64_t rules;
  if(fas_read_rules(g_game,&rules,&rule)) {fas_leave("profile_error");return 0;}
  if (*fas.pkg && (strcmp(fas.pkg,g_game) || fas.exclusions!=stamp || fas.rules!=rules || !fas_fresh())) fas_leave("config");
  /* 重载过程中如果配置被替换，内存值不能借新文件的时间戳继续调频。 */
  struct fas_tuning tune;
  if(!loaded || loaded!=cfg_stamp() || !g_pkg_stamp || g_pkg_stamp!=file_stamp(GAME_LIST) ||
     g_mode_stamp!=file_stamp(MODE_FILE) || !fas_read_config(&tune) || loaded!=cfg_stamp()) {
    fas_leave("config");return 0;
  }
  if (mono_ms()<fas_retry && !strcmp(g_game,fas_retry_pkg)) {
    if(!fas_debt()) fas_state="cooldown";
    return 0;
  }
  if(ta_bad || ta_pending()) {fas_stop("thread",0);return 0;}
  if(*fas_path && !cap_record_find(fas_path)) *fas_path=0;
  if(fas_debt() || release_pending_except_caps() || (g_cap_records_n && !fas_owned())) {
    fas_stop("handoff",0);return 0;
  }
  fas_reserved=!tune.observe;
  if(fas_reserved && (ta_count || ta.pid)) ta_release("handback");
  if(fas_reserved && (ta_bad || ta_count)) {fas_stop("thread",0);return 0;}
  if (!*fas.pkg) {
    strcpy(fas.pkg,g_game);fas.exclusive=fas_reserved;
    fas.tune=tune;fas.rule=rule;fas.rules=rules;
    if(rule.avg && !tune.observe) {
      /* 逐游戏目标是绝对下界，不再扣减全局余量，也不因游戏快于目标而拒绝。 */
      fas.goal=(struct fas_goal){rule.avg,rule.low};
      fas.control.changed=mono_ms();
    }
    fas.start_ms=mono_ms();fas.domain=-1;fas.conf=loaded;fas.games=g_pkg_stamp;fas.exclusions=stamp;
    fas.modes=g_mode_stamp;
    fas_state="warmup";fas_reason="ok";
  }
  fas.thread_check=mono_ms();
  return 1;
}
#ifdef SF_TEST
static int fas_test_pressure=0;
#define fas_pressure() fas_test_pressure
#else
#define fas_pressure() psi_cpu_pct()
#endif

/* 一条请求只从既有写前账本提交。FAS 不冒充日常 max_owned，也不解锁其它节点。 */
static const char *fas_apply(void) {
  if(fas.tune.observe || !fas.exclusive || !fas_reserved || cfg.fas_enabled!=1 || fas.held || *fas_path ||
     !fas_fresh() || ta_count || ta_bad || release_pending_except_caps() || g_cap_records_n ||
     fas.domain<0 || fas.domain>=g_npol || !fas.who.pid || !fas.goal.avg || !fas.goal.low) return "handoff";
  if(fas.rule.dynamic) {
    if(fas.control.run<4 || fas.control.vote || fas.control.pid.output>=-.025 ||
       mono_ms()-fas.control.changed<2000) return "handoff";
  } else if(fas.last.count<300 || fas.last.pace!=FAS_STEADY ||
            (!fas.rule.avg && (!fas.cadence.fps || fas.cadence.votes || fas.cadence.faster)) ||
            fas.last.avg<fas.goal.avg || fas.last.low<fas.goal.low) return "handoff";
  long now=mono_ms();int64_t ns=fas_clock(CLOCK_MONOTONIC);
  if(!fas.ring.anchor || ns<fas.ring.anchor || ns-fas.ring.anchor>250*FAS_MS ||
     !fas.thermal_ms || now<fas.thermal_ms || now-fas.thermal_ms>1500 || now-fas.stable_ms<2000)
    return "timeout";
  if(!fas_identify(fas.pkg,&fas.who)) return "identity";
  const char *why=fas_power(fas_pressure(),&fas.base_temp);
  if(why || (why=fas_policy_ready(now))) return why;
  if(!fas.usage.at || now<fas.usage.at || now-fas.usage.at>950 || fas.usage.leader!=fas.domain) return "activity";
  struct policy *p=&g_pol[fas.domain];
  long current=fas_node(p,"scaling_cur_freq");
  if (fas.target<=fas.floor || fas.target>=fas.base || cpu_snapshot_busy(p,fas.base,now) ||
      current<=0 || current>fas.target || !fas_fresh()) return "frequency";
  snprintf(fas_path,sizeof fas_path,"%s/scaling_max_freq",p->dir);
  int rc=cap_apply_checked(fas_path,fas.base,fas.base,fas.target,1,&fas.node);
  fas.held=rc==CAP_READY;
  if(!fas_owned() || !fas_fresh() || !fas_identify(fas.pkg,&fas.who)) return "readback";
  fas.applied=1;fas.skip_until=fas.rule.dynamic?0:mono_ms()+1200;
  fas.control.changed=mono_ms();fas.control.run=0;
  fas.epoch=(struct fas_epoch){0};fas.last=(struct fas_stats){0};
  fas.rechecked=fas.misses=0;
  fas_state="trial";fas_reason=fas.rule.dynamic?"dynamic":"ok";
  return NULL;
}

/* 动态路径的压力回退只撤自己的上限。撤账和原始边界都确认后才在同局重新投票；
 * 外部遮挡、恢复未决、身份或证据变化仍走统一退出流程，不尝试写第二次。 */
static const char *fas_dynamic_restore(long now,const char *reason) {
  if(!fas_owned() || !fas_fresh()) return "external";
  int pending=cap_restore_pending(fas_path);
  fas.held=0;
  if(pending || cap_record_find(fas_path)) {
    /* 已尝试一次，交由外层恢复巡检继续跟踪。 */
    fas.restore_pending=1;
    return "readback";
  }
  *fas_path=0;
  if(fas_node(&g_pol[fas.domain],"scaling_max_freq")!=fas.base) return "external";
  fas.control=(struct fas_dynamic){.gear_at=fas.control.gear_at,.changed=now};
  fas.correction=(struct fas_correction){0};
  fas.epoch=(struct fas_epoch){0};fas.last=(struct fas_stats){0};
  fas.stable_ms=now;fas_state="baseline";fas_reason=reason;
  return NULL;
}

/* 动态与固定档验证互斥。同一批先处理失守，再决定能否试降。 */
static const char *fas_dynamic_feedback(const struct fas_batch *batch) {
  struct fas_pulse pulse;
  long now=mono_ms();
  int fresh=fas.usage.at && now>=fas.usage.at && now-fas.usage.at<=950 &&
            fas.domain>=0 && fas.domain==fas.usage.leader;
  if(!fresh) return "activity";
  int ready=fas_pulse_take(&fas.correction,batch,fas.ring.period,fas.rule.avg,&pulse);
  if(ready<0) return "sequence";
  enum fas_move move=FAS_WAIT;
  if(ready) {
    int target=(int)fas.goal.avg;
    fas.cadence.fps=pulse.band;
    int next=fas_gear(&fas.control,fas.rule,target,pulse,now,fas.held);
    if(next!=target) {
      if(fas.held) {
        const char *why=fas_dynamic_restore(now,"gear");
        if(why) return why;
      }
      fas.goal.avg=next;fas.changes++;
      fas.epoch=(struct fas_epoch){0};fas.last=(struct fas_stats){0};
      fas_state="baseline";fas_reason="gear";return NULL;
    }
    if(fas.held && fas.rule.gear && target<fas.rule.avg && pulse.fps>target*1.10)
      return fas_dynamic_restore(now,"shift");
    move=fas_decide(&fas.control,pulse,fas.goal,fas.held,fresh,now);
    if(move==FAS_RELEASE) return fas_dynamic_restore(now,"pressure_release");
  }
  fas.epoch.period=fas.ring.period;
  struct fas_stats stats={0};
  enum fas_action a=fas_evaluate(&fas.epoch,batch,fas.goal,fas.held,&stats);
  if(a==FAS_BAIL) return fas.held?"drop":"sequence";
  if(a!=FAS_COLLECT) {
    fas.last=stats;
    if(a==FAS_MISS || stats.pace==FAS_SCENE) {
      if(fas.held) return stats.pace==FAS_SCENE?"scene":"drop";
      fas.control.run=0;fas.control.pid=(struct fas_pid){0};
      move=FAS_WAIT;
    }
  }
  if(move==FAS_EASE && now-fas.stable_ms>=2000) return fas_apply();
  fas_state=fas.held?"trial":"baseline";fas_reason="dynamic";
  return NULL;
}

/* 双目标路径：短窗只允许提前归还；完整基线与试降后的复核窗绝不混算。 */
static const char *fas_review(struct fas_stats result,enum fas_action action) {
  fas.last=result;
  if(!fas.rule.avg && (fas.cadence.votes || fas.cadence.faster)) return "shift";
  if(fas.verified) {
    if(result.pace==FAS_SCENE) return "scene";
    if(action==FAS_MISS) {
      if(++fas.misses>=2 || result.avg<.82*fas.goal.avg || result.low<.67*fas.goal.low) return "drop";
      fas_reason="recheck";return NULL;
    }
    fas.misses=0;fas_reason="ok";return NULL;
  }
  if(result.pace==FAS_SCENE || action==FAS_MISS) {
    if(!fas.rechecked && (!fas.held || result.pace==FAS_LOCAL_TAIL || result.pace==FAS_SCENE)) {
      fas.rechecked=1;fas_reason="recheck";return NULL;
    }
    if(result.pace==FAS_SCENE) return "scene";
    if(result.pace==FAS_REGULAR_LOW) return "regular_low";
    return fas.held?"drop":"target";
  }
  if(!fas.held) return fas_apply();
  fas.verified=1;fas.misses=0;fas_state="hold";fas_reason="ok";
  return NULL;
}
static const char *fas_feedback(const struct fas_batch *batch) {
  /* 全局手动值要求实测匹配；专属目标是下界，只为节拍识别增加候选。 */
  fas.cadence.requested=fas.rule.avg?fas.rule.avg:fas.tune.target_fps;
  if(fas.tune.observe) {
    /* 观察只用已核验的新增呈现时间，既不依赖 CPU 驻留，也不会进入试降分支。 */
    if(fas.held || fas.exclusive || fas_reserved) return "config";
    if(fas_learn(&fas.cadence,batch,fas.ring.period,0)<0) {
      fas.cadence=(struct fas_cadence){0};fas.epoch=(struct fas_epoch){0};fas.last=(struct fas_stats){0};
    }
    struct fas_stats measured={0};
    enum fas_action a=fas_evaluate(&fas.epoch,batch,(struct fas_goal){0},0,&measured);
    if(a==FAS_BAIL) return "sequence";
    if(a==FAS_PASS) fas.last=measured;
    fas_state="observe";fas_reason="observe";
    return NULL;
  }
  if(!fas.exclusive || !fas_reserved) return "config";
  if(fas.rule.avg) {
    if(!fas.rule.gear && fas.ring.period*fas.rule.avg>1020*FAS_MS) return "refresh";
    if(fas.rule.dynamic) return fas_dynamic_feedback(batch);
    /* 专属下界允许实测更快，但已定档后切场景不能沿用此前的上限或半窗。 */
    if(fas_learn(&fas.cadence,batch,fas.ring.period,fas.held && fas.cadence.fps)<0) {
      if(fas.held) return "shift";
      fas.cadence=(struct fas_cadence){.requested=fas.rule.avg};
      fas.epoch=(struct fas_epoch){0};fas.last=(struct fas_stats){0};fas.rechecked=0;
      fas_reason="scene";return NULL;
    }
  } else {
    int had=fas.cadence.fps;
    if(fas.tune.target_fps && fas.ring.period*fas.tune.target_fps>1020*FAS_MS) return "refresh";
    int learned=fas_learn(&fas.cadence,batch,fas.ring.period,fas.held);
    if(learned<0) return "shift";
    if(!learned || !had) {
      if(!learned && mono_ms()-fas.start_ms>12000) return "unconfirmed";
      if(learned) {
        if(fas.tune.target_fps && fas.cadence.fps!=fas.tune.target_fps) return "fps_mismatch";
        fas.goal=fas_goals_for(fas.cadence.fps,fas.ring.period,&fas.tune);
        if(fas.goal.avg<=0 || fas.goal.low<=0) return "config";
        if(fas.goal.low>fas.goal.avg) return "low_target";
      }
      fas_state="warmup";fas_reason="learning";return NULL;
    }
  }
  if(!fas.held) {
    if(strcmp(fas_state,"baseline")) fas.epoch=(struct fas_epoch){0};
    fas_state="baseline";fas_reason=fas.rechecked?"recheck":"ok";
  }
  if(fas.held && fas.tune.correct && !fas_correct(&fas.correction,batch,fas.goal,fas.ring.period)) return "drop";
  fas.epoch.period=fas.ring.period;
  /* 稳定期最后一批也丢弃，避免把新旧上限的帧混算。 */
  if (fas.held && fas.skip_until) {
    /* 过渡期不授权保持；严重掉帧保护仍要连续记录，即使关闭短窗修正。 */
    struct fas_stats ignored={0};
    if(fas_evaluate(&fas.epoch,batch,fas.goal,1,&ignored)==FAS_BAIL) return "drop";
    fas.epoch.n=0;fas.epoch.span=0;
    if (mono_ms()>=fas.skip_until) fas.skip_until=0;
    return NULL;
  }
  struct fas_stats result={0};
  /* 快速严重掉帧检测和长窗双目标始终开启，绝不受实时修正开关影响。 */
  enum fas_action action=fas_evaluate(&fas.epoch,batch,fas.goal,fas.held,&result);
  if(action==FAS_BAIL) return fas.held?"drop":"sequence";
  if(action==FAS_COLLECT) return NULL;
  return fas_review(result,action);
}

static const char *fas_read_batch(void) {
  static char text[FAS_TEXT];
  char name[FAS_LAYER],raw[16384];struct fas_focus focus;
  struct fas_batch batch;
  long start=mono_ms(),deadline=start+460;
  if(!fas_fresh()) return "config";
  if(!fas_identify(fas.pkg,&fas.who)) return "identity";
  if(fas.held && (!fas_owned() || ta_count || release_pending_except_caps())) return "external";
  if(fas.ring.anchor && (fas_boot_ms()<fas.at || fas_boot_ms()-fas.at>1000)) return "timeout";
  const char *guard=NULL;
  if(fas.exclusive) {
    guard=fas_power(fas_pressure(),&fas.base_temp);
    /* 不支持驻留统计的系统不启动昂贵的图层/窗口查询。不把缺测当成空闲。 */
    if (guard) return guard;
    guard=fas_policy_ready(start);
    if (guard) {
      if(fas.held || strcmp(guard,"activity") || fas.ring.anchor || start-fas.start_ms>8000) return guard;
      fas_state="warmup";fas_reason="activity";fas.at=fas_boot_ms();
      return NULL;
    }
    if (!fas.thermal_ms || start-fas.thermal_ms>=1000) {
      if(!fas_dump(FAS_THERMAL,NULL,text,sizeof text,deadline) || !fas_thermal(text)) guard="thermal";
      else fas.thermal_ms=mono_ms();
    }
    if (guard) return guard;
  }
  if(!fas.ring.anchor) {
    if(!fas_dump(FAS_DISPLAY,NULL,text,sizeof text,deadline)) return "timeout";
    if(!fas_window(text,fas.pkg,&fas.win)) return "foreground";
  }
  if(!fas_dump(FAS_LIST,NULL,text,sizeof text,deadline)) return "timeout";
  if(!fas_layer(text,&fas.win,name,sizeof name)) return "layer";
  if(*fas.layer && strcmp(fas.layer,name)) return "layer";
  strcpy(fas.layer,name);
  if(!fas_dump(FAS_LATENCY,name,raw,sizeof raw,deadline)) return "timeout";
  if(!fas_dump(FAS_DISPLAY,NULL,text,sizeof text,deadline)) return "timeout";
  if(!fas_window(text,fas.pkg,&focus) || !fas_same_focus(&fas.win,&focus)) return "foreground";
  if(!fas_dump(FAS_VISIBLE,NULL,text,sizeof text,deadline) ||
     !fas_visible(text,&focus,fas.who.pid,fas.who.uid)) return "overlay";
  if (!fas_identify(fas.pkg,&fas.who)) return "identity";
  if (!fas_fresh() || (fas.held && !fas_owned())) return "external";
  if (mono_ms()>=deadline) return "timeout";
  enum fas_sample sample=fas_decode(&fas.ring,raw,fas_clock(CLOCK_MONOTONIC),&batch);
  if(sample<0) return sample==FAS_EMPTY?"no_frames":"sequence";
  fas.at=fas_boot_ms();
  if(!sample) {fas_state=fas.tune.observe?"observe":"warmup";fas_reason=fas.tune.observe?"observe":"ok";return NULL;}
  return fas_feedback(&batch);
}
static long fas_retry_delay(const char *why) {
  if(!strcmp(why,"external") || !strcmp(why,"readback")) return 30000;
  if(!strcmp(why,"drop") || !strcmp(why,"target") || !strcmp(why,"low_target") ||
     !strcmp(why,"residency") || !strcmp(why,"topology") || !strcmp(why,"frequency") ||
     !strcmp(why,"regular_low") || !strcmp(why,"unconfirmed")) return 60000;
  return 6000;
}
static int fas_poll(void) {
  const char *why=fas_read_batch();
  if(why) {
    fas_stop(why,fas_retry_delay(why));
    return 0;
  }
  return 1;
}

/* 不在正常待机时引入周期写；未知帧率不能当 0。切回 App 后只给上一局摘要。 */
static const char *fas_rate(char buf[24],double fps) {
  if (fps<=0 || fps>1000) return "-";
  snprintf(buf,24,"%.2f",fps);return buf;
}
static size_t fas_report(char *b,size_t cap,size_t n) {
  int owned=fas_owned(), pending=fas_debt();
  const char *state=pending?"pending":!cfg.fas_enabled?"off":cfg.strategy?"smart":fas_state;
  const char *why=pending?"handoff":!cfg.fas_enabled?"off":cfg.strategy?"smart":fas_reason;
  if(cfg.fas_enabled && !cfg.strategy && !pending && !*fas.pkg && !ta_in_game()) {
    state="waiting";why=g_screen_off?"screen":"not_game";
  }
  if(cfg.fas_enabled && !cfg.strategy && !pending && !*fas.pkg && !strcmp(state,"off")) {
    state="waiting";why="not_game";
  }
  int valid=*fas.pkg && fas.domain>=0 && fas.domain<g_npol;
  long live=valid?fas_node(&g_pol[fas.domain],"scaling_max_freq"):0;
  struct fas_stats stats=fas.last.count?fas.last:fas_measure(&fas.epoch);
  char a[24],l[24],pa[24],pl[24];
  n=ps_append(b,cap,n,"fas_api=2\nfas_tune_api=4\nfas_fps=%d\nfas_last_fps=%d\n",fas.cadence.fps,fas_history.fps);
  n=ps_append(b,cap,n,"fas_profile=%d\nfas_requested=%d\nfas_goal=%d\nfas_goal_low=%d\nfas_changes=%d\n",
              fas.rule.avg?1+fas.rule.dynamic:0,fas.rule.avg?fas.rule.avg:fas.tune.target_fps,
              fas.rule.avg?(int)fas.goal.avg:0,fas.goal.low,fas.changes);
  return ps_append(b,cap,n,"fas_mode=%d\nfas_state=%s\nfas_reason=%s\nfas_at=%ld\n"
    "fas_frames=%d\nfas_avg=%s\nfas_low=%s\nfas_policy=%s\nfas_base=%ld\nfas_target=%ld\nfas_actual=%ld\n"
    "fas_effective=%d\nfas_pending=%d\nfas_exclusive=%d\nfas_last_pkg=%s\nfas_last_avg=%s\n"
    "fas_last_low=%s\nfas_last_frames=%d\nfas_last_reason=%s\nfas_last_applied=%d\n",
    cfg.fas_enabled,state,why,fas.at,stats.count,fas_rate(a,stats.avg),fas_rate(l,stats.low),
    valid?g_pol[fas.domain].name:"-",fas.base,fas.target,live>0?live:0,
    owned && live==fas.target && fas.at>0 && fas_boot_ms()>=fas.at && fas_boot_ms()-fas.at<=1000,
    pending,fas_reserved,*fas_history.pkg?fas_history.pkg:"-",fas_rate(pa,fas_history.stats.avg),
    fas_rate(pl,fas_history.stats.low),fas_history.stats.count,fas_history.reason?fas_history.reason:"off",fas_history.applied);
}
#endif
