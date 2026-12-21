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
    s=change(s,'#define SF_VERSION "2.6 Beta4"','#define SF_VERSION "2.6 R3 Down Only"')
    marker='  if (!strcmp(cmd, "ai-active-mode")) {'
    s=change(s,marker,'  if (!strcmp(cmd,"cap-probe")) return sf_event_probe(argc,argv);\n'+marker)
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
  /* Explicit thread-affinity settings are independent of frequency control. */
  cfg.cap_backend=CAP_BE_SYSFS;
  profile_load();''')
    # An explicit probe must not silently change the hardware floor either.
    start=s.index('  if (!strcmp(cmd, "probe_min")) {');stop=s.index('\n  }',start)+4
    s=s[:start]+'''  if (!strcmp(cmd,"probe_min")) { puts("min=system"); return 0; }'''+s[stop:]
    # Single foreground-aware writer. Only the poll() dispatcher observes events.
    start=s.index('static void caps_patrol_v20(')
    stop=s.index('static void caps_patrol(int force)',start)
    heads='\n'.join(Path('rust/ci',name).read_text() for name in ('fast.h','limit_events.h','downonly.h','events_probe.h'))
    s=s[:start]+heads+'''
static void caps_patrol_ex(int force, unsigned ai_groups) {
  (void)force; (void)ai_groups;
  sf_patrol();
}

'''+s[stop:]
    s=body(s,'cpu_cap_write','(void)p; (void)path; (void)current; (void)want; return -1;')
    s=body(s,'cpu_min_to_floor','return;')
    s=body(s,'floor_commit','(void)i; (void)target; (void)soft; (void)now;')
    s=body(s,'sup_exit','sup_cancel();')
    s=body(s,'suppress_tick','return;')
    s=body(s,'restore_governors_core','(void)keep; return 0;')
    s=body(s,'be_handback','return;')
    s=body(s,'be_restore_cleanup','return;')
    from down_wire import watch, gpu
    s=watch(s,change)
    s=gpu(s,change)
    s=body(s,'cap_backend_init','cap_backend_detect(); log("R3: CPU/GPU down only; Min/WALT system");')
    s=body(s,'cap_backend_report',r'(void)p; (void)n; puts("cpu_downonly=1\ncapbe_cfg=sysfs\ncapbe=sysfs");')
    s=change(s,'cfg.cpu_min_lock=cfg.min_window=cfg.big_offline=0;',
             'cfg.cpu_min_lock=cfg.min_window=cfg.big_min=cfg.big_offline=0;')
    s=change(s,'log("→ 常态封顶");','log("→ R3 CPU/GPU 超限下压，Min/WALT 交给系统");')
    s=change(s,'档位%d/%d 厂商%ld 硬件%ld 意图%d%% 生效%d%% 封顶%ld',
             '档位%d/%d 厂商%ld 硬件%ld 设置%d%% 动态参考%d%% 吸附前参考%ld')
    s=change(s,'static void apply_gpu_cap(int force) {','''static void apply_gpu_cap(int force) {
  if (g_stop || strcmp(g_state,"normal")) return;''')
    s=change(s,'static void write_gpu(long want_hz) {','''static void write_gpu(long want_hz) {
  if (g_stop || strcmp(g_state,"normal")) return;''')
    # No unowned governor/scheduler/CPU recovery from obsolete text snapshots.
    # Tracked legacy CPU ceilings go only through cap_restore_one below.
    marker='static int write_text(const char *path, const char *s) {'
    s=change(s,marker,'''static int sf_cpu_path(const char *path) {
  return strstr(path,"/scaling_min_freq") || strstr(path,"/scaling_max_freq") ||
         strstr(path,"/scaling_governor") || strstr(path,"/walt/") ||
         strstr(path,"/sys/devices/system/cpu/") || strstr(path,"/msm_performance/") ||
         strstr(path,"/proc/ppm/");
}
'''+marker)
    for name in ['write_text','write_num','write_str']:
        pos=s.index('{',s.index('static int '+name+'(const char *path,'))+1
        s=s[:pos]+'\n  if (sf_cpu_path(path)) return -1;'+s[pos:]
    s=change(s,'      if (strstr(node, "/scaling_max_freq") ||',
             '      if (sf_cpu_path(node) || strstr(node, "/scaling_max_freq") ||')
    s=change(s,'  cap_release_walt();\n  for (int i = 0; i < g_npol; i++) {','  sf_walt_release();\n  cap_release_walt();\n  for (int i = 0; i < g_npol; i++) {')
    s=change(s,'static int release_pending_except_caps(void) {','static int release_pending_except_caps(void) {\n  if(sf_walt_pending)return 1;')
    s=change(s,'  g_game_release_next = now + (g_cap_records_n ? 1 : 5);','  g_game_release_next = now + ((g_cap_records_n || sf_walt_pending) ? 1 : 5);')
    s=change(s,'  big_offline_restore_boot();','  sf_walt_release();\n  big_offline_restore_boot();')
    s=change(s,'  if (!g_have_lock) return;\n  ta_recover();','  if (!g_have_lock) return;\n  sf_walt_release();\n  ta_recover();')
    s=change(s,'  g_screen_off = 1;\n  sleep_invalidate();','  g_screen_off = 1;\n  sf_suspend(); sf_walt_release();\n  sleep_invalidate();')
    # Report actual readback in all states. Never present an unused percent
    # target as a live CPU cap, nor hide a failed restore behind a constant 0.
    start=s.index('  int game_readback = ',s.index('  int show_caps = '))
    stop=s.index('  if (show_caps && g_gpu.ok)',start)
    s=s[:start]+r'''  char system_row[448];
  sf_cpu_control(system_row,sizeof system_row);
  n=ps_append(buf,sizeof buf,n,"%s",system_row);
  sf_event_status(system_row,sizeof system_row);
  n=ps_append(buf,sizeof buf,n,"%s",system_row);
  for (int i=0;i<g_npol;i++) {
    struct policy *p=g_pol+i;
    long maximum=sf_cpu_read(p,"scaling_max_freq");
    sf_cpu_sample(p,maximum,system_row,sizeof system_row);
    n=ps_append(buf,sizeof buf,n,"%scpu_goal_%d=%ld\ncpu_result_%d=%s\n",system_row,p->pol_no,
                sf_daily_active()?sf_down[i].goal:0L,p->pol_no,sf_result(i,maximum));
  }
'''+s[stop:]
    start=s.index('    long target = g_lim_target[i] > 0 ?',s.index('static size_t kin_status('))
    stop=s.index('  }\n  if (cfg.strategy && cfg.fsm_bounds)',start)
    s=s[:start]+r'''    long maximum=sf_cpu_read(p,"scaling_max_freq");
    n=ps_append(buf,size,n,"kin_cpu%d=%d,%ld,%ld,%ld,%ld,%d,%d,0\n",
        i,p->pol_no,p->hw_min,p->hw_max,maximum,maximum,!maximum,(r && (r->settle_until || r->preparing)) || sf_cpu_pending());
'''+s[stop:]
    start=s.index('      printf("cpucap_%s=')
    stop=s.index('      printf("cpucfg_%s=',start)
    s=s[:start]+r'''      char live[192];sf_cpu_sample(&p[i],cur,live,sizeof live);fputs(live,stdout);
      printf("cpucap_%s=0\ncpupct_%s=0\n",p[i].name+6,p[i].name+6);
'''+s[stop:]
    start=s.index('    printf("=== cpufreq policy ===')
    stop=s.index('    printf("=== cap backend ===',start)
    s=s[:start]+'''    puts("=== CPU: down only (kHz); Min and WALT: system ===");
    for(int i=0;i<n;i++){
      char row[192];sf_cpu_sample(&p[i],sf_cpu_read(&p[i],"scaling_max_freq"),row,sizeof row);
      fputs(row,stdout);
    }
'''+s[stop:]
    # No drift polling or re-acquisition. Keep the GPU cadence unchanged.
    s=change(s,'g_gpu.check_at = now + 5000;', 'g_gpu.check_at = now + (g_screen_off?5000:250);')
    s=change(s,'int slice = count >= 0 ? 500 : guard;', 'int slice = count >= 0 ? 250 : guard;')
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
    # Keep the oracle's ring parser. Only the R3 writer can supply storage
    # for corroborating an old request across two independent observations.
    h=change(h,'static int cpu_fqm_matches(FILE *f, long cluster, long current, long now) {',
        'static int sf_fqm_read(FILE *f, long cluster, long current, long now, long *request, long *stamp_out) {')
    h=change(h,'  return !ferror(f) && !conflict && latest > 0 && now - latest <= 60000 && value == current;',
        '''  if (ferror(f) || conflict || latest <= 0 || value != current) return 0;
  *request = req;
  *stamp_out = latest;
  return 1;''')
    marker='static int cpu_snapshot_busy(const struct policy *p, long current, long now) {'
    h=change(h,marker,Path('rust/ci/regular.h').read_text()+'''
static int sf_snapshot_busy(const struct policy *p,long current,long now,struct sf_fqm_vote *vote) {''')
    h=change(h,'''  int match = cpu_fqm_matches(f, cluster, current, mono_ms());
  fclose(f);
  return !match;''','''  long req, stamp;
  int match = sf_fqm_read(f,cluster,current,now,&req,&stamp);
  if (fclose(f) || !match) return 1;
  if (now - stamp <= 60000) return 0;
  return !sf_mtk_vote(p,members,cluster,req,stamp,vote);
}

static int cpu_snapshot_busy(const struct policy *p,long current,long now) {
  return sf_snapshot_busy(p,current,now,NULL);''')
    q.write_text(h)
    assert not re.search(r'\b(?:f?chmod|chown)\s*\(',s)
    p.write_text(s)
    q=dst/'cap_journal.h';h=q.read_text()
    # Even a direct FAS call or a GPU override must not create a CPU request.
    marker='  int had_record = cap_record_find(path) != NULL;'
    h=change(h,marker,'  if (cpu || sf_cpu_path(path)) return CAP_REJECTED;\n'+marker)
    # Old scalar min and governor records cannot authorize a new write. An
    # old CPU max can only be withdrawn, with exact identity and readback.
    marker='static int cap_restore_one(const struct cap_record *r) {'
    h=change(h,marker,marker+'''
  if (cap_record_is_floor(r) || cap_record_is_walt(r)) return 0;
  if (r->cpu) {
#ifdef SF_TEST
    const char *prefix=TMP_RUN "/ta-cpu/cpufreq/policy";
#else
    const char *prefix=CPUFREQ "/policy";
#endif
    if(!r->ino || !r->dev || r->before<=r->wanted || r->wanted<=0 || r->before>10000000 ||
       strncmp(r->path,prefix,strlen(prefix))) return -1;
    const char *suffix=r->path+strlen(prefix);
    size_t digits=strspn(suffix,"0123456789");
    if(!digits || digits>3 || strcmp(suffix+digits,"/scaling_max_freq")) return -1;
  }''')
    h=change(h,'  int fd = open(r->path, O_WRONLY | O_CLOEXEC);','''  if (r->cpu) {
    const char *leaf=strrchr(r->path,'/');
    if(!leaf || strcmp(leaf,"/scaling_max_freq") || !r->ino || !r->dev || r->preparing ||
       current!=r->wanted || want!=r->before || want<=current) return CAP_REJECTED;
  } else if (sf_cpu_path(r->path)) return CAP_REJECTED;
  struct stat guard;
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
    from down_wire import guards
    q.write_text(guards(h,change))
    q=dst/'fas_runtime.h';h=q.read_text()
    h=change(h,'  fas_reserved=!tune.observe;', '  tune.observe=1; /* game is always exempt */\n  fas_reserved=!tune.observe;')
    h=change(h,'static const char *fas_apply(void) {','static const char *fas_apply(void) {\n  return "observe"; /* no CPU trial, even for a stale session */')
    q.write_text(h)

if __name__=='__main__':fast(Path('build/wired'),Path('build/cap'))
