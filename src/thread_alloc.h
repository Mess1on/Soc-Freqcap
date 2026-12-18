#ifndef SF_THREAD_ALLOC_H
#define SF_THREAD_ALLOC_H
#include "thread_owner.h"
#include "thread_profiles.h"
#include "thread_budget.h"

/* 线程分配只跟随主守护巡检，不创建第二个常驻线程；候选、负载和写入分开。 */
#define TA_SCAN_MAX 128
struct ta_watch {
  int tid, yielded, denied, steady;
  struct ta_stat last;
  struct ta_runtime runtime;
  ta_mask candidate, baseline;
  long at, retry_at;
  unsigned cost;
};
static struct {
  int pid, n, maint, io, render, work, game;
  const char *why, *state, *topology;
  unsigned uid;
  unsigned long long start, timers;
  struct ta_watch watch[TA_MAX];
  struct ta_profile profile;
  struct ta_cpu_window counters;
  struct ta_plan layout;
  DIR *tasks;
  long next_scan, next_sample, not_before;
} ta;

static int ta_in_game(void) {
  return !strcmp(g_state, "game") && !strcmp(g_reason, "game");
}
static int ta_enabled(void) { return cfg.thread_alloc || cfg.thread_alloc_game; }
static int ta_active(void) { return ta.maint + ta.io + ta.render + ta.work; }
static int ta_pending(void) { return ta_count - ta_active(); }
static const char *ta_status(void) {
  if (ta_bad) return "journal";
  if (ta_pending()) return "pending";
  if (!ta_enabled()) return "off";
  if (cfg.strategy) return "smart";
  return ta.state ? ta.state : "wait";
}
static const char *ta_scene(void) { return ta_in_game() ? "game" : "daily"; }

/* 首轮尽快取差分；无候选只等下次发现，不为此新建定时器。 */
static int ta_wait_ms(long now, int requested) {
  /* 观察模式的游戏循环自行按帧源节拍等待、每三秒复核，不截短到零。 */
  if (g_screen_off || !ta.pid || requested<=0 || (ta.game && requested<=500)) return requested;
  long due=ta.next_scan;
  if (ta.n) {
    long sample=ta.next_sample+2000;
    if (ta.state && !strcmp(ta.state,"sample")) sample=ta.next_sample;
    if (ta.not_before>now && ta.not_before<sample) sample=ta.not_before;
    if (!due || sample<due) due=sample;
  }
  if (!due) return requested;
  /* 两个截止点可能错开。扫描也要等采样门槛，不能在门槛前零等待空转。 */
  if (due<ta.next_sample) due=ta.next_sample;
  long remaining=due-now;
  return remaining<=0 ? 0 : remaining<requested ? (int)remaining : requested;
}

static void ta_release(const char *why) {
  if (ta.tasks) closedir(ta.tasks);
  memset(&ta, 0, sizeof ta);
  ta.state = why;
  for (int i = ta_count - 1; i >= 0; i--) ta_restore(i);
}

/* 仅在拿到守护锁后调用。停止/卸载子命令也可能是全新的进程。 */
static void ta_recover(void) {
  if (!ta_count && !ta_load()) ta_bad = 1;
  ta_release("wait");
}

/* 部分平台没有逐核 cpufreq 链接。最后一层只接受调频域明确给出的成员和
 * 硬件峰频；不把 policy 编号当成核号，重叠或未覆盖所有在线核则整组放弃。 */
static struct ta_plan ta_policy_topology(ta_mask online) {
  DIR *dir = opendir(TA_CPU "/cpufreq");
  if (!dir) return (struct ta_plan){0};
  long scores[TA_CPUS] = {0};
  ta_mask seen = 0;
  int ok = 1, count = 0;
  struct dirent *de;
  while (ok) {
    errno = 0; de = readdir(dir);
    if (!de) { if (errno) ok = 0; break; }
    if (!ta_numbered(de->d_name, "policy")) continue;
    if (++count > TA_CPUS || strlen(de->d_name) > 16) { ok = 0; break; }
    char path[256], raw[512], val[32], *end, *save = NULL;
    snprintf(path, sizeof path, TA_CPU "/cpufreq/%.16s/related_cpus", de->d_name);
    if (read_file(path, raw, sizeof raw)) {
      snprintf(path, sizeof path, TA_CPU "/cpufreq/%.16s/affected_cpus", de->d_name);
      if (read_file(path, raw, sizeof raw)) { ok = 0; break; }
    }
    if (!*raw || strlen(raw) >= sizeof raw - 1) { ok = 0; break; }
    ta_mask group = 0;
    for (char *tok = strtok_r(raw, " \t", &save); tok; tok = strtok_r(NULL, " \t", &save)) {
      ta_mask part = ta_cpulist(tok);
      if (!part || (group & part)) { ok = 0; break; }
      group |= part;
    }
    if (!ok || !group) { ok = 0; break; }
    group &= online;
    if (!group) continue;
    snprintf(path, sizeof path, TA_CPU "/cpufreq/%.16s/cpuinfo_max_freq", de->d_name);
    if ((group & seen) || read_file(path, val, sizeof val) || !isdigit((unsigned char)*val)) { ok = 0; break; }
    long hz = strtol(val, &end, 10);
    if (*end || hz <= 0 || hz > 10000000) { ok = 0; break; }
    for (int i = 0; i < TA_CPUS; i++) if (group & TA_BIT(i)) scores[i] = hz;
    seen |= group;
  }
  closedir(dir);
  return ok && seen == online ? ta_with_source(ta_choose(online, scores), TA_TOPO_POLICY) : (struct ta_plan){0};
}

/* 优先逐核容量，缺失时整组回退到硬件峰值，绝不使用限频后的 scaling_max。 */
static struct ta_plan ta_topology(void) {
  ta_mask online = ta_read_mask(TA_CPU "/online");
  if (!online || (!access(TA_CPU "/present", F_OK) && (online & ~ta_read_mask(TA_CPU "/present"))))
    return (struct ta_plan){0};
  long score[TA_CPUS] = {0};
  char path[192];
  for (int pass = 0; pass < 2; pass++) {
    int complete = 1;
    for (int i = 0; i < TA_CPUS; i++) if (online & TA_BIT(i)) {
      snprintf(path, sizeof path, TA_CPU "/cpu%d/%s", i, pass ? "cpufreq/cpuinfo_max_freq" : "cpu_capacity");
      char text[32], *end;
      if (read_file(path, text, sizeof text) || !isdigit((unsigned char)text[0])) { complete = 0; break; }
      score[i] = strtol(text, &end, 10);
      if (*end || score[i] <= 0 || score[i] > (pass ? 10000000 : 65536)) { complete = 0; break; }
    }
    if (complete) return ta_with_source(ta_choose(online, score), pass ? TA_TOPO_FREQ : TA_TOPO_CAPACITY);
  }
  return ta_policy_topology(online);
}

/* 只在线程层解释混合快照。常驻服务不等于窗口；有界面能力的辅助包必须
 * 额外核验窗口。不能凭包名包含 ime、accessibility 等字样就忽略第二个应用。 */
static int ta_aux_process(const char *base, const char *cmd) {
  if (!strcmp(cmd, "com.tencent.wetype:hld") ||
      !strcmp(cmd, "com.oplus.ttsaccessibilityengine:tts")) return 1;
  const char *suffix = strchr(cmd, ':');
  if (suffix && (!strncmp(suffix, ":sandboxed_process", 18) ||
                 !strncmp(suffix, ":privileged_process", 19))) {
    const char *d = suffix + (suffix[1] == 's' ? 18 : 19);
    if (isdigit((unsigned char)*d)) {
      d += strspn(d, "0123456789");
      if (!*d || *d == ':') return 1;
    }
  }
  static const char *const windows[] = {
    "com.android.systemui", "com.oplus.systemui", "com.coloros.systemui",
    "com.tencent.wetype", "com.tencent.qqpinyin", "com.oplus.keyboard",
    "com.android.inputmethod.latin", "com.google.android.inputmethod.latin"
  };
  for (size_t i = 0; i < sizeof windows / sizeof *windows; i++)
    if (!strcmp(base, windows[i])) return 2;
  return 0;
}

static int ta_reject(const char *why) { ta.why = why; return 0; }
static int ta_window(void) {
  return (g_acc_kind == 1 && !strcmp(g_acc_seen, g_fg)) || g_fg_window_evidence == FG_WIN_DIRECT;
}

/* 部分 ROM 把前台服务长期留在 top-app，哪怕窗口已切到其他应用。
 * 正的 oom_score_adj 只作否决证据，绝不凭 0 判断前台，也不修改这个值。 */
static int ta_background_hint(int pid) {
  char path[128],text[32],*end;
  snprintf(path,sizeof path,TA_PROC "/%d/oom_score_adj",pid);
  if (read_file(path,text,sizeof text)) return 0;
  long v=strtol(text,&end,10);
  return end!=text && !*end && v>0;
}

/* 复用前台快照，不信任只剩包名的缓存。子进程可以共存，但不对它们下发策略。 */
static int ta_primary(const char *pkg, const struct fg_top_key *key) {
  int game = ta_in_game();
  if (!fg_valid_pkg(pkg) || fg_launcher(pkg) || fg_blacklisted(pkg) || focus_aux(pkg) ||
      is_game_overlay(pkg) || camera_is(pkg) || !strncmp(pkg, "com.android.", 12)) return ta_reject("protected");
  if (is_game(pkg) != game || key->game != game || (game && strcmp(g_game, pkg)))
    return ta_reject("scene_change");
  if (key->count <= 0 || key->count >= FG_PIDS_MAX || key->incomplete) return ta_reject("incomplete");
  if (key->ambiguous) return ta_reject("multi_app");
  int match = 0, aux = 0;
  unsigned long long timers = 0;
  unsigned names = 0;
  for (int i = 0; i < key->count; i++) {
    char cmd[PKG_LEN + 2], path[128];
    long id = key->ids[i];
    if (id <= 1 || id > 4194304) return ta_reject("incomplete");
    snprintf(path, sizeof path, TA_PROC "/%ld/cmdline", id);
    if (read_file(path, cmd, sizeof cmd) || !cmd[0] || strlen(cmd) >= PKG_LEN) return ta_reject("incomplete");
    names += fg_hash(cmd) * (2u * (unsigned)id + 1u);
    if (!strcmp(cmd, "sleep") && i < 64) timers |= 1ULL << i;
    if (!strcmp(cmd, pkg)) {
      if (match) return ta_reject("multi_main");
      match = (int)id;
      continue;
    }
    size_t len = strcspn(cmd, ":");
    char base[PKG_LEN];
    memcpy(base, cmd, len); base[len] = 0;
    if (!fg_valid_pkg(base) || !strcmp(base, pkg)) continue;
    int kind = ta_aux_process(base, cmd);
    if (!kind || fg_launcher(base) || is_game_overlay(base) || camera_is(base) || is_game(base))
      return ta_reject("multi_app");
    if (kind > aux) aux = kind;
  }
  if (!match) return ta_reject("no_main");
  /* 即便 PID 列表不变，进程名变化也使原先的前台证据失效。 */
  if (names != key->names) return ta_reject("snapshot_changed");
  if (key->mixed && !aux) return ta_reject("mixed");
  if ((game || aux == 2) && !ta_window()) return ta_reject("need_window");
  if (!ta_window() && ta_background_hint(match)) return ta_reject("need_window");
  ta.timers = timers;
  return match;
}

/* 游戏名单与满血规则可以重叠。先按交权保护判断，再由 FAS 与游戏线程二选一。 */
static int game_protected(const char *pkg) {
  int mode = 0;
  return (cfg.boot_full_s > 0 && boot_boost_active()) ||
         (mode_lookup(pkg, &mode, NULL, NULL, NULL) && mode == MODE_FULL);
}

static const char *ta_gate(int known, int lit) {
  int game = ta_in_game();
  if (game ? !cfg.thread_alloc_game : !cfg.thread_alloc) return "off";
  int first=game ? 2 : 0;
  if (cfg.threads.role[first]==2 && cfg.threads.role[first+1]==2) return "roles_off";
  if (cfg.strategy) return "smart";
  if (g_screen_off || lit != 1) return "screen";
  if (g_stop || (!game && (strcmp(g_state, "normal") || g_sup_chg_pause || g_energy_relief))) return "handback";
  if (game_protected(g_fg)) return "handback";
  if ((!game && g_cam_hold) || camera_is(g_fg)) return "camera";
  if (g_fast_ready && g_fast_key.ambiguous) return "multi_app";
  if (g_fast_ready && g_fast_key.incomplete) return "incomplete";
  if (!known || !g_fg[0] || !g_fast_ready || !g_fast_key.count) return "no_top";
  if (strcmp(g_fast_pkg, g_fg) || (g_acc_kind >= 0 && strcmp(g_acc_seen, g_fg))) return "conflict";
  if (g_acc_kind == 0) return "hint_only";
  /* 仅独立使用当前轮唯一 top 来源，后续还要逐个核验辅助项。缓存、弱可见和
   * 旧前台不能放行；既不改写 AI 证据，也不借此判断游戏退出。 */
  if (!ta_window() && (game || (g_ai_fg_evidence == AI_FG_UNKNOWN &&
      (!g_fast_key.mixed || strcmp(g_fg_src, "top"))))) return "need_window";
  return NULL;
}

/* 日常观察时，厂商调度组可能混入周期性换 PID 的 sleep。只在其余集合
 * 和主进程身份仍一致时保留观察与旧归属，调用方仍须失效快照并立即重探。
 * 此函数不能授权写入，游戏、弱窗口提示、空窗与不完整集合都按原路径撤回。 */
static int ta_keep_daily(const long *ids, int n) {
  const struct fg_top_key *old = &g_fast_key;
  if (!ta.pid || ta.game || ta_in_game() || ta_bad || ta_pending() || n <= 0 ||
      n >= FG_PIDS_MAX || old->count >= 64 || ta_gate(1, screen_sig_read()) ||
      !((g_acc_kind<0 && !strcmp(g_fg_src,"top")) || (g_acc_kind==1 && !strcmp(g_acc_seen,g_fg)))) return 0;
  int j = 0, found = 0, changed = 0;
  unsigned names = 0;
  for (int i = 0; i < n; i++) {
    long id = ids[i];
    if (id <= 1 || id > 4194304 || (i && id <= ids[i-1])) return 0;
    while (j < old->count && old->ids[j] < id) {
      if (!(ta.timers & (1ULL << j))) return 0;
      names += fg_hash("sleep") * (2u * (unsigned)old->ids[j++] + 1u);
      changed = 1;
    }
    char cmd[PKG_LEN + 2], path[128];
    snprintf(path, sizeof path, TA_PROC "/%ld/cmdline", id);
    if (read_file(path, cmd, sizeof cmd) || !cmd[0] || strlen(cmd) >= PKG_LEN) return 0;
    if (j == old->count || old->ids[j] != id) {
      if (strcmp(cmd, "sleep")) return 0;
      changed = 1; continue;
    }
    if (id == ta.pid && !strcmp(cmd, g_fg)) found = 1;
    if (!strcmp(cmd, "sleep") != !!(ta.timers & (1ULL << j))) return 0;
    names += fg_hash(cmd) * (2u * (unsigned)id + 1u);
    j++;
  }
  while (j < old->count) {
    if (!(ta.timers & (1ULL << j))) return 0;
    names += fg_hash("sleep") * (2u * (unsigned)old->ids[j++] + 1u);
    changed = 1;
  }
  struct ta_stat leader;
  unsigned uid;
  return changed && found && names == old->names &&
         (ta_window() || !ta_background_hint(ta.pid)) &&
         ta_task_uid(ta.pid, ta.pid, &uid) == 1 && uid == ta.uid &&
         ta_stat_read(ta.pid, ta.pid, &leader) == 1 && leader.start == ta.start &&
         ta_allowed(ta.pid, ta.pid, 1) != 0;
}

/* 写前重读进程集合，空窗与切换都不允许拿旧快照继续写。 */
static int ta_current(void) {
  uint64_t gen;
  if (!ta_rule_generation(&gen) || ta.profile.generation!=gen || strcmp(ta.profile.pkg,g_fg))
    return ta_reject("rules_changed");
  if (game_protected(g_fg) || g_mode_stamp!=file_stamp(MODE_FILE) ||
      g_pkg_stamp!=file_stamp(GAME_LIST) || g_fast_key.games_stamp!=g_pkg_stamp) return 0;
#ifdef SF_TEST
  int fd=open(TA_SET "/top-app/cgroup.procs",O_RDONLY|O_CLOEXEC);
#else
  if (!cfg_loaded_stamp || cfg_loaded_stamp != cfg_stamp()) return 0;
  if (g_stop || screen_sig_read() != 1 || !access(PAUSE_FILE, F_OK) ||
      !access(SF_DATADIR "/safemode", F_OK) || !access(SF_MODDIR "/disable", F_OK) ||
      !access(SF_MODDIR "/remove", F_OK)) return 0;
  char hint[PKG_LEN];
  int kind = fg_from_app(hint, sizeof hint);
  if (kind == 0 || (kind == 1 && strcmp(hint, g_fg)) || (g_acc_kind == 1 && kind != 1))
    return ta_reject("conflict");
  int fd=fg_top_open();
#endif
  if(fd<0) return ta_reject("incomplete");
  char ids[2048]; long fresh[FG_PIDS_MAX];
  ssize_t bytes=fg_read_ids(fd,ids,sizeof ids); close(fd);
  if (bytes<=0 || bytes>=(ssize_t)sizeof ids-1 || memchr(ids,0,bytes) ||
      strspn(ids,"0123456789 \t\n\r")!=(size_t)bytes) return ta_reject("incomplete");
  int n=0;
  for (char *p=ids; *p;) {
    p+=strspn(p," \t\n\r"); if (!*p) break;
    long id=strtol(p,&p,10);
    if (id<=1 || id>4194304 || n>=FG_PIDS_MAX-1) return ta_reject("incomplete");
    int j=n++;
    while (j && fresh[j-1]>id) { fresh[j]=fresh[j-1]; j--; }
    if (j && fresh[j-1]==id) return ta_reject("incomplete");
    fresh[j]=id;
  }
  if (n <= 0 || !same_pids(fresh, n, g_fast_key.ids, g_fast_key.count) || ta.game != ta_in_game())
    return ta_reject("snapshot_changed");
  return ta.pid > 1 && ta_primary(g_fg, &g_fast_key) == ta.pid;
}

/* 返回 1 仅代表同一线程已回读为目标；0 让位；-1 系统不允许；-2 无法确认。 */
static int ta_commit(struct ta_owner r, const struct ta_stat *sample, struct ta_plan plan) {
  if (ta_bad || ta_count >= TA_MAX || !ta_record_valid(&r) || ta_find(r.tid) >= 0) return 0;
  struct ta_stat cur;
  ta_owned[ta_count++] = r;
  if (!ta_save()) { ta_count--; ta_bad = 1; return -2; }
  if (!ta_current() || ta_read_mask(TA_CPU "/online") != plan.online ||
      (ta_allowed(r.pid, r.tid, 1) & plan.online) != r.before ||
      ta_identity(&r, &cur) != 1 || strcmp(cur.name, sample->name) ||
      !ta_role_for(cur.name, 0, cur.nice, cur.policy, ta_in_game()) || ta_get(r.tid) != r.before) {
    ta_drop(ta_count - 1);
    return 0;
  }
  if (!ta_set(r.tid, r.applied)) { ta_drop(ta_count - 1); return -1; }
  ta_mask got = ta_get(r.tid);
  if (got && got != r.applied) {
    /* 刚写完就热插拔时，内核可能只展示在线交集；交给恢复逻辑区分外部改写。 */
    ta_mask online=ta_read_mask(TA_CPU "/online");
    if (!online || got==(r.applied & online)) return -2;
    ta_drop(ta_count-1);
    return 0;
  }
  if (!got || ta_identity(&r, &cur) != 1 || strcmp(cur.name, sample->name) ||
      !ta_role_for(cur.name, 0, cur.nice, cur.policy, ta_in_game()) || !ta_current() ||
      ta_read_mask(TA_CPU "/online")!=plan.online || (ta_allowed(r.pid,r.tid,1)&plan.online)!=r.before) {
    ta_restore(ta_count - 1);
    return -2;
  }
  return 1;
}

/* 游戏可能先创建大量 Job.Worker，后创建图形提交线程。给图形候选预留位置，
 * 不挤掉已生效或已让位的线程，也不为扫描扩充账本。 */
static int ta_discover(long now) {
  int game=ta_in_game();
  if (now < ta.next_scan) return 1;
  ta.next_scan=now+(cfg.threads.scan_s>=2 ? cfg.threads.scan_s : 8)*1000L;
  if (ta.n==TA_MAX) return 1;
  if (!ta.tasks) {
    char path[128];
    snprintf(path, sizeof path, TA_PROC "/%d/task", ta.pid);
    ta.tasks = opendir(path);
    if (!ta.tasks) return 0;
  }
  int workers=0;
  if (game) for (int j=0;j<ta.n;j++) {
    const struct ta_stat *v=&ta.watch[j].last;
    workers+=ta_game_role_of(v->name,0,v->nice,v->policy)==TA_GAME_WORK;
  }
  for (int k = 0; k < TA_SCAN_MAX && ta.n < TA_MAX; k++) {
    errno = 0;
    struct dirent *de = readdir(ta.tasks);
    if (!de) {
      int ok = !errno;
      closedir(ta.tasks);
      ta.tasks = NULL;
      return ok;
    }
    int tid = atoi(de->d_name);
    if (tid <= 1 || tid == ta.pid) continue;
    int i = 0;
    while (i < ta.n && ta.watch[i].tid != tid) i++;
    if (i < ta.n) continue;
    struct ta_stat s;
    if (ta_stat_read(ta.pid,tid,&s)!=1) continue;
    enum ta_role role=ta_role_for(s.name,0,s.nice,s.policy,game);
    if (!role || ta.profile.options.role[role-1]==2) continue;
    if (role==TA_GAME_WORK) {
      if (workers>=TA_MAX-2 && ta.profile.options.role[TA_GAME_RENDER-1]!=2) continue;
      workers++;
    }
    ta.watch[ta.n++] = (struct ta_watch){ .tid=tid,.last=s,.at=now,
                                         .runtime=ta_runtime_read(ta.pid,tid) };
  }
  return 1;
}

/* 先复核所有已持有请求，再按优先顺序使用本轮剩余容量。候选只存 tid，
 * 因为删除观察项会移动数组尾部；任何待恢复的旧请求都能阻止本轮新写。 */
struct ta_request {
  int tid;
  enum ta_role role;
  int width;
  unsigned cost;
};
static int ta_order(const void *a,const void *b) {
  const struct ta_request *x=a,*y=b;
  if ((x->role==TA_GAME_RENDER)!=(y->role==TA_GAME_RENDER)) return x->role==TA_GAME_RENDER?-1:1;
  if (x->width!=y->width) return x->width-y->width;
  if (x->cost!=y->cost) return x->cost<y->cost?-1:1;
  return x->tid-y->tid;
}
static void ta_confirm(enum ta_role role) {
  switch (role) {
    case TA_MAINT: ta.maint++;break;
    case TA_IO: ta.io++;break;
    case TA_GAME_RENDER: ta.render++;break;
    case TA_GAME_WORK: ta.work++;break;
    default: break;
  }
}
static int ta_same_layout(struct ta_plan a,struct ta_plan b) {
  return a.online==b.online && a.source==b.source && a.low==b.low && a.mid==b.mid && a.peak==b.peak;
}
static void ta_sample(long now,int pid,unsigned uid,unsigned long long start,int pressure) {
  int game=ta_in_game();
  uint64_t generation;
  if (!ta_rule_generation(&generation)) { ta_release("unavailable");ta.why="rules_invalid";return; }
  if (ta_bad || ta_pending() || (ta.pid && (ta.pid!=pid || ta.uid!=uid || ta.start!=start ||
      ta.game!=game || strcmp(ta.profile.pkg,g_fg) || generation!=ta.profile.generation))) ta_release("wait");
  if (ta_bad || ta_pending()) return;
  if (pid<=1) { ta_release("wait");return; }
  if (now<ta.next_sample) return;
  if (!ta.pid) {
    if (!ta_profile_load(&ta.profile,g_fg,uid,generation)) {
      ta_release("unavailable");ta.why="rules_invalid";return;
    }
    ta.not_before=now+ta.profile.options.delay_s*1000L;
    ta.pid=pid;ta.uid=uid;ta.start=start;ta.game=game;
  }
  ta.why=NULL;
  const struct ta_options *options=&ta.profile.options;
  int first=game?2:0;
  if (options->role[first]==2 && options->role[first+1]==2) {
    ta.state="yield";ta.why="app_system";ta.next_scan=ta.next_sample=now+8000;return;
  }
  ta.next_sample=now+1000;
  if (!ta_discover(now)) { ta_release("unavailable");return; }
  if (!ta.n) { ta.state="idle";return; }
  struct ta_plan plan=ta_topology();
  int changed=ta.layout.online && !ta_same_layout(ta.layout,plan);
  ta.layout=plan;ta.topology=ta_source_name(plan.source);
  if (changed) ta.counters.online=0;
  struct ta_budget budget=ta_spare(&ta.counters,plan.online,now);
  long hz=sysconf(_SC_CLK_TCK);
  int skip=0,denied=0,warm=0,busy=0,missing=0,no_topology=0;
  int blocked=pressure>=15 || (game && pressure<0);
  if (blocked) ta.why=pressure<0?"no_pressure":"pressure";
  else if (changed) ta.why="layout_changed";
  else if (plan.online && budget.measured<0 && ta.counters.supported) ta.why="cpu_sample";
  struct ta_request queue[TA_MAX];int n=0;
  ta.maint=ta.io=ta.render=ta.work=0;
  for (int i=ta.n-1;i>=0;i--) {
    struct ta_watch *w=&ta.watch[i];
    int idx=ta_find(w->tid), owned=idx>=0;
    if (!owned && w->at==now) { warm++;continue; }
    struct ta_stat s;
    int rc=ta_stat_read(pid,w->tid,&s);
    enum ta_role role=rc==1 ? ta_role_for(s.name,w->tid==pid,s.nice,s.policy,game) : TA_SYSTEM;
    if (!role || s.start!=w->last.start || strcmp(s.name,w->last.name)) {
      if (owned) ta_restore(idx);
      if (rc<0) missing++;
      ta.watch[i]=ta.watch[--ta.n];continue;
    }
    if (w->yielded || w->denied) { skip++;denied+=w->denied;continue; }
    ta_mask live=owned?ta_get(w->tid):0;
    if (owned && live && plan.online && live!=ta_owned[idx].applied && live!=(ta_owned[idx].applied&plan.online)) {
      ta_drop(idx);w->yielded=1;skip++;continue;
    }
    struct ta_runtime cur=ta_runtime_read(pid,w->tid);
    struct ta_demand d=ta_delta(w->runtime,cur,w->last.ticks,s.ticks,now-w->at,hz);
    w->runtime=cur;w->last=s;w->at=now;
    int light=ta_load_ok(role,owned,d.run,d.wait,d.span);
    ta_mask zone=ta_zone(plan,role,options->role[role-1]);
    ta_mask allowed=0,before=0,target=0;
    if (zone && light && !blocked && !changed && budget.measured>=0 && now>=w->retry_at) {
      allowed=ta_allowed(pid,w->tid,1);
      if (!owned) live=ta_get(w->tid);
      before=owned?ta_owned[idx].before:live;
      target=ta_target(plan,zone,allowed,before);
    }
    unsigned cost=ta_cost(d);
    if (w->baseline!=before || w->candidate!=target) w->steady=0;
    unsigned peak_cost=w->steady && w->cost>cost ? w->cost : cost;
    w->cost=cost;w->baseline=before;w->candidate=target;
    w->steady=target ? (w->steady<2?w->steady+1:2) : 0;
    if (!target || (game && w->steady<2) || ta_bad) {
      if (owned) {
        ta_restore(idx);
        if (!blocked && !light) w->retry_at=now+4000;
      }
      if (!zone) no_topology++;
      else if (blocked || changed || !light || now<w->retry_at) busy++;
      else if (budget.measured<0) warm++;
      else if (!allowed || !live) missing++;
      else if (!target) skip++;
      else warm++;
      continue;
    }
    if (owned) {
      unsigned actual;
      if (live!=target || ta_owned[idx].applied!=target || ta_task_uid(pid,w->tid,&actual)!=1 || actual!=uid) {
        ta_restore(idx); w->steady=0;missing++;continue;
      }
      if (!ta_admit(&budget,target,peak_cost,1)) {
        ta_restore(idx);w->steady=0;w->retry_at=now+4000;ta.why="zone_busy";busy++;continue;
      }
      ta_confirm(role);continue;
    }
    if (now<ta.not_before) { warm++;ta.why="delay";continue; }
    queue[n++]=(struct ta_request){w->tid,role,__builtin_popcountll(target),peak_cost};
  }
  if (n>1) qsort(queue,n,sizeof queue[0],ta_order);
  for (int j=0;j<n;j++) {
    if (ta_pending() || ta_bad) break;
    int i=0;
    while (i<ta.n && ta.watch[i].tid!=queue[j].tid) i++;
    if (i==ta.n) continue;
    struct ta_watch *w=&ta.watch[i];
    struct ta_budget proposed=budget;
    if (!ta_admit(&proposed,w->candidate,queue[j].cost,0)) {
      w->steady=0;busy++;ta.why="zone_busy";continue;
    }
    struct ta_owner r={pid,w->tid,uid,start,w->last.start,w->baseline,w->candidate};
    int result=ta_commit(r,&w->last,plan);
    if (result==1) { budget=proposed;ta_confirm(queue[j].role);continue; }
    if (result==-1) { w->denied=1;denied++; }
    else { w->yielded=1;if (result==-2) missing++; }
    skip++;
  }
  if (ta_active()) ta.state=(skip || missing || denied || no_topology || busy)?"partial":"active";
  else if (no_topology && no_topology==ta.n) ta.state="topology";
  else if (denied) ta.state="denied";
  else if (missing) ta.state="unavailable";
  else if (blocked) ta.state="busy";
  else {
    ta.state=skip?"yield":warm?"sample":busy?"busy":"idle";
    if (!skip && !warm && busy && !ta.why) ta.why="load";
  }
}

static void ta_tick(int known) {
  if (!ta_enabled() && !ta.pid && !ta_count) return;
  const char *why = ta_gate(known, screen_sig_read());
  if (why || ta_bad) {
    int pause = why && (!strcmp(why, "off") || !strcmp(why, "smart") || !strcmp(why, "screen") ||
                       !strcmp(why, "handback") || !strcmp(why, "camera"));
    ta_release(pause ? why : "wait"); ta.why = why; return;
  }
  const char *last_why=ta.why;
  ta.why=NULL;
  int pid = ta_primary(g_fg, &g_fast_key);
  struct ta_stat leader;
  unsigned uid;
  if (!pid || !access(SF_DATADIR "/safemode", F_OK)) {
    why = pid ? "protected" : ta.why;
    ta_release("wait"); ta.why = why; return;
  }
  if (ta_task_uid(pid, pid, &uid) != 1 || ta_stat_read(pid, pid, &leader) != 1) {
    ta_release("unavailable"); ta.why = "identity"; return;
  }
  if (!ta_allowed(pid, pid, 1)) { ta_release("unavailable"); ta.why = "cpuset"; return; }
  ta.why=last_why; /* 事件早于下一次采样时，保留上次实际让位原因。 */
  ta_sample(mono_ms(), pid, uid, leader.start, psi_cpu_pct());
  /* 写入期间切换窗口时，不能把本轮较早核验过的线程留给旧前台。 */
  if (ta.pid && ta_count && !ta_current()) {
    why = ta.why; ta_release("wait"); ta.why = why ? why : "snapshot_changed";
  }
}
#endif
