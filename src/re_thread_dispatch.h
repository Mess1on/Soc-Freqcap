/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
 * A foreground session is a bounded set of observations, not a list of TIDs
 * to re-pin. Sample first, withdraw all stale leases, then admit new leases.
 * Only the ownership adapter can write affinity. Included by thread_alloc.h. */
#ifndef RE_THREAD_DISPATCH_H
#define RE_THREAD_DISPATCH_H

enum re_result {
  RE_SAMPLE, RE_DELAY, RE_LOAD, RE_YIELD, RE_DENIED, RE_UNREADABLE, RE_NO_POOL,
  RE_GONE, RE_KEEP, RE_ADMIT, RE_RESULTS
};
struct re_proposal {
  enum re_result result;
  unsigned retire, external;
  struct ta_owner lease;
};

/* Keep a cursor across batches. A pool of game workers must not prevent a
 * later render thread from being discovered. The leader is never a candidate. */
static int ta_discover(long now) {
  if (now < ta.next_scan) return 1;
  int interval = cfg.threads.scan_s;
  ta.next_scan = now + 1000L * (interval >= 2 && interval <= 30 ? interval : 8);
  if (ta.n == TA_MAX) return 1;
  if (!ta.tasks) {
    char path[112];
    snprintf(path, sizeof path, TA_PROC "/%d/task", ta.pid);
    ta.tasks = opendir(path);
    if (!ta.tasks) return 0;
  }
  int workers = 0;
  for (int i = 0; i < ta.n; ++i) workers += ta.watch[i].role == TA_GAME_WORK;
  for (int budget = TA_SCAN_MAX; budget && ta.n < TA_MAX; --budget) {
    errno = 0;
    struct dirent *entry = readdir(ta.tasks);
    if (!entry) {
      int done = errno == 0;
      closedir(ta.tasks); ta.tasks = NULL;
      return done;
    }
    const char *p = entry->d_name;
    uint64_t number;
    if (!re_nat(&p, &number) || *p || number <= 1 || number > INT_MAX || (int)number == ta.pid) continue;
    int tid = (int)number, i = 0;
    while (i < ta.n && ta.watch[i].tid != tid) ++i;
    if (i != ta.n) continue;
    struct ta_stat st;
    if (ta_stat_read(ta.pid, tid, &st) != 1) continue;
    enum ta_role role = ta_role_for(st.name, 0, st.nice, st.policy, ta.game);
    if (!role || cfg.threads.role[role-1] == 2) continue;
    if (role == TA_GAME_WORK && cfg.threads.role[TA_GAME_RENDER-1] != 2 && workers >= TA_MAX-2) continue;
    ta.watch[ta.n++] = (struct ta_watch){ .tid=tid, .role=role, .last=st,
                                          .runtime=ta_runtime_read(ta.pid,tid), .at=now };
    if (role == TA_GAME_WORK) ++workers;
  }
  return 1;
}

static struct re_proposal re_observe(struct ta_watch *w, struct ta_plan plan, long now, long hz, int blocked) {
  struct re_proposal out = { .result = RE_SAMPLE };
  if (w->at == now) return out; /* discovery already took the baseline */
  int idx = ta_find(w->tid);
  const struct ta_owner *owned = idx < 0 ? NULL : &ta_owned[idx];
  struct ta_stat st;
  int seen = ta_stat_read(ta.pid, w->tid, &st);
  if (seen != 1 || st.start != w->last.start || strcmp(st.name,w->last.name) ||
      ta_role_for(st.name,0,st.nice,st.policy,ta.game) != w->role) {
    out.result = seen < 0 ? RE_UNREADABLE : RE_GONE;
    out.retire = 1;
    return out;
  }
  if (w->yielded || w->denied) { out.result = w->denied ? RE_DENIED : RE_YIELD; return out; }

  ta_mask live = owned ? ta_get(w->tid) : 0;
  if (owned && live && plan.online && live != owned->applied && live != (owned->applied & plan.online)) {
    /* A different controller has written its own mask. Never widen it. */
    out.external = 1; out.result = RE_YIELD; return out;
  }
  struct ta_runtime runtime = ta_runtime_read(ta.pid, w->tid);
  int load_ok = ta_runtime_ok(w->role, !!owned, w->runtime, runtime, w->last.ticks, st.ticks, now-w->at, hz);
  w->runtime = runtime; w->last = st; w->at = now;
  ta_mask zone = ta_zone(plan, w->role, cfg.threads.role[w->role-1]);
  ta_mask baseline = 0, goal = 0;
  if (blocked || !load_ok) out.result = RE_LOAD;
  else if (!zone) out.result = RE_NO_POOL;
  else {
    if (!owned) live = ta_get(w->tid);
    ta_mask allowed = ta_allowed(ta.pid,w->tid,1);
    baseline = owned ? owned->before : live;
    goal = ta_target(plan,zone,allowed,baseline);
    out.result = !allowed || !live ? RE_UNREADABLE : RE_YIELD;
    if (!live || (owned && (live != owned->applied || (owned->before & ~plan.online)))) goal = 0;
  }
  if (!goal || goal != w->candidate || baseline != w->baseline) w->steady = 0;
  w->candidate = goal; w->baseline = baseline;
  if (!goal) return out;
  if (w->steady < 2) ++w->steady;
  if (owned) {
    struct ta_stat identity;
    if (goal == owned->applied && ta_identity(owned,&identity) == 1 &&
        !strcmp(identity.name,st.name) && ta_role_for(identity.name,0,identity.nice,identity.policy,ta.game) == w->role)
      out.result = RE_KEEP;
    else { w->steady = 0; out.result = RE_UNREADABLE; }
  } else if (ta.game && w->steady < 2) out.result = RE_SAMPLE;
  else if (now < ta.not_before) out.result = RE_DELAY;
  else {
    out.result = RE_ADMIT;
    out.lease = (struct ta_owner){ta.pid,w->tid,ta.uid,ta.start,st.start,baseline,goal};
  }
  return out;
}

static void ta_sample(long now, int pid, unsigned uid, unsigned long long start, int pressure) {
  const int game = ta_in_game();
  if (ta_bad || ta_pending() || (ta.pid && (pid != ta.pid || uid != ta.uid || start != ta.start || game != ta.game)))
    ta_release("wait");
  if (ta_bad || ta_pending()) return;
  if (!pid) { ta_release("wait"); return; }
  if (now < ta.next_sample) return;
  if (!ta.pid) {
    ta.pid=pid; ta.uid=uid; ta.start=start; ta.game=game;
    ta.not_before=now + 1000L * cfg.threads.delay_s;
  }
  ta.why=NULL; ta.next_sample=now+1000;
  if (!ta_discover(now)) { ta_release("unavailable"); return; }
  if (!ta.n) { ta.state="idle"; return; }
  int needs_delta = 0;
  for (int i=0; i<ta.n; ++i) needs_delta |= ta.watch[i].at != now;
  if (!needs_delta && !ta_count) { ta.state="sample"; return; }
  int blocked = pressure >= 15 || (game && pressure < 0);
  if (blocked) ta.why = pressure < 0 ? "no_pressure" : "pressure";
  /* Under pressure only the online mask is needed to distinguish hotplug from
   * an external write. Do not walk all capacity/frequency nodes on that path. */
  struct ta_plan plan = blocked ? (struct ta_plan){ .online=ta_read_mask(TA_CPU "/online") } : ta_topology();
  struct re_proposal offers[TA_MAX];
  long hz = sysconf(_SC_CLK_TCK);
  for (int i=0; i<ta.n; ++i) offers[i] = re_observe(&ta.watch[i],plan,now,hz,blocked);

  int debt = 0;
  for (int i=0; i<ta.n; ++i) {
    struct ta_watch *w = &ta.watch[i];
    int idx = ta_find(w->tid);
    if (idx < 0 || offers[i].result == RE_KEEP) continue;
    if (offers[i].external) { ta_drop(idx); w->yielded=1; }
    else if (!ta_restore(idx)) debt=1;
  }
  unsigned events[RE_RESULTS] = {0};
  int roles[5] = {0}, kept = 0;
  for (int i=0; i<ta.n; ++i) {
    struct ta_watch *w = &ta.watch[i];
    enum re_result result = offers[i].result;
    if (result == RE_ADMIT) {
      if (debt || ta_bad) result=RE_UNREADABLE;
      else {
        int rc=ta_commit(offers[i].lease, &w->last, plan);
        if (rc == 1) result=RE_KEEP;
        else if (rc == -1) { w->denied=1; result=RE_DENIED; }
        else {
          w->yielded=1; result=rc == -2 ? RE_UNREADABLE : RE_YIELD;
          if (ta_find(w->tid) >= 0) debt=1;
        }
      }
    }
    ++events[result];
    if (result == RE_KEEP) ++roles[w->role];
    if (!offers[i].retire) { if (kept != i) ta.watch[kept]=*w; ++kept; }
  }
  ta.n=kept; ta.maint=roles[TA_MAINT]; ta.io=roles[TA_IO];
  ta.render=roles[TA_GAME_RENDER]; ta.work=roles[TA_GAME_WORK];
  unsigned skipped=events[RE_YIELD]+events[RE_DENIED]+events[RE_UNREADABLE]+events[RE_NO_POOL];
  if (events[RE_KEEP]) ta.state=skipped ? "partial" : "active";
  else if (events[RE_DENIED]) ta.state="denied";
  else if (events[RE_UNREADABLE]) ta.state="unavailable";
  else if (blocked) ta.state="busy";
  else if (events[RE_YIELD]) ta.state="yield";
  else if (events[RE_DELAY] || events[RE_SAMPLE]) { ta.state="sample"; if (events[RE_DELAY]) ta.why="delay"; }
  else if (events[RE_NO_POOL]) ta.state="topology";
  else if (events[RE_LOAD]) { ta.state="busy"; ta.why="load"; }
  else ta.state="idle";
}
#endif
