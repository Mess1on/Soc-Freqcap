# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Deliberate post-parity policy change. Never touch the C oracle or user config."""
from pathlib import Path
import shutil,re


def change(s,a,b):
    if s.count(a)!=1: raise ValueError(('fast anchor',a,s.count(a)))
    return s.replace(a,b,1)


def body(s,name,code):
    m=re.search(r'^static (?:int|void|long) '+name+r'\([^;{}]*?\)\s*\{',s,re.M)
    if not m: raise ValueError(name)
    return s[:m.end()]+'\n  '+code+'\n'+s[s.index('\n}',m.end()):]


def fast(src,dst):
    shutil.copytree(src,dst)
    p=dst/'socfreqd.c';s=p.read_text()
    s=change(s,'#define SF_VERSION "2.6 Beta4"','#define SF_VERSION "2.6 KTU Cap-only Rust"')
    start=s.index('static void load_game_pkgs(void) {')
    end=s.index('\n}',start)+2
    s=s[:start]+Path('rust/ci/games.h').read_text()+s[end:]
    s=change(s,'static int is_game(const char *pkg) {','''static int is_game(const char *pkg) {
  if (sf_index_rows==g_npkg) return rs_is_game(&sf_games,g_pkgs,pkg);''')
    # No node permission recovery, even for legacy 0666 entries; leave their journal intact.
    s=body(s,'perms_restore','return 0; /* no chmod, leave legacy metadata intact */')
    s=body(s,'perms_reclaim_world_writable','return;')
    s=body(s,'apply_governor','(void)p;')
    s=body(s,'be_apply_max','(void)p; (void)want; /* cpufreq is the only CPU applicant */')
    s=body(s,'gpu_min_to_floor','return;')
    s=body(s,'idle_uclamp_apply','return;')
    s=change(s,'  profile_load();','''  /* Requested ceiling-only runtime profile. The input file stays untouched. */
  cfg.governor[0]=0; cfg.gov_walt_follow=0;
  cfg.kernel_tune=cfg.kt_cpuset=cfg.gpu_boost_off=cfg.gpu_min_lock=0;
  cfg.cpu_min_lock=cfg.min_window=cfg.big_offline=0;
  cfg.limiter=cfg.limiter_apps=cfg.suppress=0; cfg.sup_style=0;
  cfg.sys_tune=cfg.bg_trim=cfg.boot_trim=cfg.idle_uclamp=cfg.wifi_ps=cfg.game_dnd=0;
  cfg.thread_alloc=cfg.thread_alloc_game=0;
  cfg.cap_backend=CAP_BE_SYSFS;
  profile_load();''')
    # An explicit probe must not silently change the hardware floor either.
    start=s.index('  if (!strcmp(cmd, "probe_min")) {');stop=s.index('\n  }',start)+4
    s=s[:start]+'''  if (!strcmp(cmd,"probe_min")) { puts("min=system"); return 0; }'''+s[stop:]
    s=change(s,'static void caps_patrol_v20(',Path('rust/ci/fast.h').read_text()+'\nstatic void caps_patrol_v20(')
    s=change(s,'if (cfg.strategy != 1) { caps_patrol_v20(force, ai_groups); return; }','''if (g_stop || strcmp(g_state,"normal")) return;
  sf_cpu_system_takeover();
  /* R2: CPU Max/Min/WALT belong to the system. GPU remains independent. */
  apply_gpu_cap(force); return;''')
    s=change(s,'  walt_follow_apply();\n  min_window_guard();','  sf_walt_sync(1);')
    s=change(s,'static void apply_gpu_cap(int force) {','''static void apply_gpu_cap(int force) {
  if (g_stop || strcmp(g_state,"normal")) return;''')
    s=change(s,'static void write_gpu(long want_hz) {','''static void write_gpu(long want_hz) {
  if (g_stop || strcmp(g_state,"normal")) return;''')
    s=change(s,'static int cpu_cap_write(struct policy *p, const char *path, long current, long want) {','''static int cpu_cap_write(struct policy *p, const char *path, long current, long want) {
  /* System takeover: there is no CPU ceiling writer in R2.  A stale branch
   * calling this function must fail closed instead of reclaiming a max. */
  (void)p; (void)path; (void)current; (void)want; return -1;''')
    s=change(s,'  cap_release_walt();\n  for (int i = 0; i < g_npol; i++) {','  sf_walt_sync(0);\n  cap_release_walt();\n  for (int i = 0; i < g_npol; i++) {')
    s=change(s,'static int release_pending_except_caps(void) {','static int release_pending_except_caps(void) {\n  if(sf_walt_pending)return 1;')
    s=change(s,'  g_game_release_next = now + (g_cap_records_n ? 1 : 5);','  g_game_release_next = now + ((g_cap_records_n || sf_walt_pending) ? 1 : 5);')
    s=change(s,'  big_offline_restore_boot();','  sf_walt_sync(0);\n  big_offline_restore_boot();')
    s=change(s,'  if (!g_have_lock) return;\n  ta_recover();','  if (!g_have_lock) return;\n  sf_walt_sync(0);\n  ta_recover();')
    s=change(s,'  g_screen_off = 1;\n  sleep_invalidate();','  g_screen_off = 1;\n  sf_walt_sync(0);\n  sleep_invalidate();')
    s=change(s,'  int smart_live = cfg.strategy == 1 && !strcmp(g_state, "normal") && !g_screen_off;', '''  n=ps_append(buf,sizeof buf,n,"cap_only=1\\ncpu_control=system\\nmin_control=system\\nwalt_cap_active=0\\nwalt_cap_pending=0\\ngame_cap=0\\n");
  int smart_live = cfg.strategy == 1 && !strcmp(g_state, "normal") && !g_screen_off;''')
    # Polling cost is paid only when awake; never advance the FSM to make a poll faster.
    s=change(s,'p->cap_check_at = now + 5000;', 'p->cap_check_at = now + (g_screen_off?5000:250);')
    s=change(s,'g_gpu.check_at = now + 5000;', 'g_gpu.check_at = now + (g_screen_off?5000:250);')
    s=change(s,'int slice = count >= 0 ? 500 : guard;', 'int slice = count >= 0 ? 250 : guard;')
    s=change(s,'if (count < 0 || mono_ms() >= end) break;', 'if (count < 0 || mono_ms() >= end) break;')
    s=change(s,'if (n < 0 || !same_pids(ids, count, next, n)) {','if (n < 0 || !same_pids(ids, count, next, n) || sf_fast_drift(mono_ms())) {')
    marker='static int cpu_cap_sync(struct policy *p, const char *path, long current) {'
    s=change(s,marker,'static int sf_regular_peak(const struct policy *,long);\n'+marker)
    s=change(s,'if (ours && !p->max_owned) p->cap_yield_until = mono_ms() + 15000;', '''if (ours && !p->max_owned) {
    /* Early recheck only. Never bypass floor/MSM/FQM or the transition guard. */
    int peak=current==p->hw_max || sf_regular_peak(p,current);
    p->cap_yield_until=mono_ms()+(peak && current>p->cap ? 400 : 15000);
    p->cap_check_at=p->cap_yield_until;
  }''')
    s=change(s,'    want = sleep_target(&g_pol[i], cur, want);','    want = sleep_target(&g_pol[i], cur, want);\n    g_pol[i].cap_last_target=want;')
    s=change(s,'  int slice = count >= 0 ? 250 : guard;', '  int slice = count >= 0 ? 250 : guard;')
    # Never use a temporary post-game QoS value as a restore point. A verified
    # return to the real peak can, however, be used on the first normal tick.
    q=dst/'cpu_snapshot.h'
    h=q.read_text()
    h=change(h,'if (now < g_cpu_reacquire_at || current <= 0 || current > p->hw_max) return 1;',
        'if (current <= 0 || current > p->hw_max || (now < g_cpu_reacquire_at && current != p->hw_max)) return 1;')
    # Retain the member, MSM and topology checks before the narrow exception.
    h=change(h,'      strcmp(enabled, "enabled=1") || read_num(SNAP_FQM "/fqm_dump_enable") != 1) return 1;',
        '''      !enabled[0]) return 1;
  if (!strcmp(enabled,"enabled=0")) return !sf_regular_stable(p,current,now);
  if (strcmp(enabled,"enabled=1") || read_num(SNAP_FQM "/fqm_dump_enable") != 1) return 1;''')
    marker='static int cpu_snapshot_busy(const struct policy *p, long current, long now) {'
    h=change(h,marker,Path('rust/ci/regular.h').read_text()+'\n'+marker)
    q.write_text(h)
    assert not re.search(r'\b(?:f?chmod|chown)\s*\(',s)
    p.write_text(s)
    q=dst/'cap_journal.h';h=q.read_text()
    h=change(h,'  int fd = open(r->path, O_WRONLY | O_CLOEXEC);','''  struct stat guard;
  if(lstat(r->path,&guard) || !S_ISREG(guard.st_mode) || !(guard.st_mode & 0222))return CAP_REJECTED;
  int fd = open(r->path, O_WRONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);''')
    h=change(h,'  if (fd < 0) return CAP_REJECTED;', '''  if (fd < 0) return CAP_REJECTED;
  struct stat live;
  if (fstat(fd,&live) || guard.st_dev!=live.st_dev || guard.st_ino!=live.st_ino ||
      guard.st_mode!=live.st_mode || guard.st_uid!=live.st_uid || guard.st_gid!=live.st_gid) {
    close(fd); return CAP_REJECTED;
  }''')
    h=change(h,'  if (cpu) for (int i = 0; i < 2 && (got < 0 || got == current); i++) {\n    usleep(1000);',
        '  if (cpu) for (int i = 0; i < 7 && (got < 0 || got == current); i++) {\n    usleep(5000);')
    q.write_text(h)
    q=dst/'fas_runtime.h';h=q.read_text()
    h=change(h,'  fas_reserved=!tune.observe;', '  tune.observe=1; /* game is always exempt */\n  fas_reserved=!tune.observe;')
    h=change(h,'static const char *fas_apply(void) {','static const char *fas_apply(void) {\n  return "observe"; /* no CPU trial, even for a stale session */')
    q.write_text(h)

if __name__=='__main__':fast(Path('build/wired'),Path('build/cap'))
