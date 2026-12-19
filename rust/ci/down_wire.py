# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""R3 post-parity wiring. Keep baseline under src/ byte-for-byte unchanged."""

def watch(s,change):
    s=change(s,'  if (ours && !p->max_owned) p->cap_yield_until = mono_ms() + 15000;',
             '  if (ours && !p->max_owned) p->cap_yield_until = 0;')
    s=change(s,'{off_event.panel, POLLPRI, 0}, {off_event.expiry, POLLIN, 0}};',
             '{off_event.panel, POLLPRI, 0}, {off_event.expiry, POLLIN, 0}, {sf_observer_fd(),POLLIN,0}};')
    # Screen/config changes take priority. Do not let trace data write nodes
    # directly or trigger a stale decision outside the normal foreground loop.
    s=change(s,'    int rc = poll(fds, g_screen_off ? 4 : 1, slice && left > slice ? slice : (int)left);', '''    if (!g_screen_off) {
      fds[1].fd=fds[2].fd=fds[3].fd=-1;
      slice=sf_slice(slice,mono_ms());
    }
    int rc=poll(fds,g_screen_off?4:5,slice && left>slice?slice:(int)left);
    if (rc>=0 && !g_screen_off && !fds[0].revents) {
      if (fds[4].revents & (POLLNVAL|POLLHUP|POLLERR)) {
        sf_use_perf=sf_backend==1;sf_error=EIO;sf_suspend();return 1;
      }
      if (sf_may_wake(mono_ms(),fds[4].revents & POLLIN)) return 1;
      if (rc>0) continue;
    }''')
    s=change(s,'      if (count < 0 || mono_ms() >= end) break;', '''      if (mono_ms() >= end) break;
      if (count < 0) continue;''')
    s=change(s,'static void release_owned_caps(int verbose) {','static void release_owned_caps(int verbose) {\n  sf_suspend();')
    s=change(s,'static void cleanup(void) {','static void cleanup(void) {\n  sf_suspend();')
    return s

def guards(h,change):
    # The new-write permit is stack-local to the only daily owner. No legacy
    # min, governor, direct FAS or alternate override can acquire this path.
    marker='static int cap_write_checked(const struct cap_record *r, long current, long want) {'
    h=change(h,marker,'''static const char *sf_cap_permit;
static int sf_max_path(const char *path){
#ifdef SF_TEST
  const char *prefix=TMP_RUN "/ta-cpu/cpufreq/policy";
#else
  const char *prefix=CPUFREQ "/policy";
#endif
  if(!path || strncmp(path,prefix,strlen(prefix)))return 0;
  const char *s=path+strlen(prefix);size_t n=strspn(s,"0123456789");
  return n>0 && n<=3 && !strcmp(s+n,"/scaling_max_freq");
}
'''+marker)
    h=change(h,'  if (cpu || sf_cpu_path(path)) return CAP_REJECTED;', '''  if (cpu) {
    if (!sf_cap_permit || strcmp(path,sf_cap_permit) || !sf_max_path(path) || !expected ||
        !g_have_lock || g_stop || strcmp(g_state,"normal") || want>=current || want<=0) return CAP_REJECTED;
  } else if(sf_cpu_path(path)) return CAP_REJECTED;''')
    old='''    const char *leaf=strrchr(r->path,'/');
    if(!leaf || strcmp(leaf,"/scaling_max_freq") || !r->ino || !r->dev || r->preparing ||
       current!=r->wanted || want!=r->before || want<=current) return CAP_REJECTED;'''
    h=change(h,old,'''    if(!sf_max_path(r->path) || !r->ino || !r->dev) return CAP_REJECTED;
    if(r->preparing){
      if(!sf_cap_permit || strcmp(sf_cap_permit,r->path) || !g_have_lock || g_stop ||
         strcmp(g_state,"normal") || current!=r->previous || want!=r->wanted || want<=0 ||
         want>=current || want>=r->before) return CAP_REJECTED;
    }else if(current!=r->wanted || want!=r->before || want<=current)return CAP_REJECTED;''')
    return h


def gpu(s,change):
    # Hertz and descending table indices have opposite ordering. A 0 Hz
    # ceiling is the driver's unlimited sentinel (index 0 is instead peak).
    marker='static int gpu_cap_node(const char *path, long want, int index,'
    s=change(s,marker,'''static unsigned long long sf_gpu_writes;
static unsigned sf_gpu_failures;
static void sf_gpu_retry(void){
  if(sf_gpu_failures<4)sf_gpu_failures++;
  g_gpu.yield_until=mono_ms()+(140L<<sf_gpu_failures);
}
'''+marker)
    s=change(s,'  if ((had || owner->owned) && !r) g_gpu.yield_until = mono_ms() + 15000;',
        '  if ((had || owner->owned) && !r) owner->owned=0;')
    s=change(s,'''  if (cur == want || (!r && (index ? cur > want : cur > 0 && cur < want)) ||
      mono_ms() < g_gpu.yield_until) return CAP_READY;''','''  if (index ? cur>=want : cur>0 && cur<=want) {
    sf_gpu_failures=0;return CAP_READY;
  }
  if(mono_ms()<g_gpu.yield_until)return CAP_SETTLING;''')
    s=change(s,'    owner->written = want;\n  } else if (rc == CAP_ERROR) g_gpu.yield_until = mono_ms() + 15000;',
        '''    owner->written = want;
    sf_gpu_writes++;sf_gpu_failures=0;g_gpu.yield_until=mono_ms()+150;
  } else if(rc!=CAP_SETTLING)sf_gpu_retry();''')
    # Do not use a fallback write to undo a lower value on another axis.
    s=change(s,'    if (gpu_release_node(g_gpu.max_node, &g_gpu.max_owner)) return;',
        '    if (cap_record_find(g_gpu.max_node) || g_gpu.max_owner.owned) return;')
    s=change(s,'    if (mono_ms() < g_gpu.yield_until || (!g_gpu.mtk_dirty && cur > idx)) return;',
        '    if (mono_ms() < g_gpu.yield_until || (cur>=0 && cur>=idx) || (fl>=0 && idx>=fl)) return;')
    s=change(s,'    if (cur == idx && fl == want_floor) return;',
        '    if ((cur>=0 && idx<=cur) || fl!=want_floor) return;')
    s=change(s,'    if (mtk_write_row(g_gpu.mtk_layer, idx, want_floor)) g_gpu.yield_until = mono_ms() + 15000;',
        '    if (mtk_write_row(g_gpu.mtk_layer, idx, want_floor)) sf_gpu_retry();')
    a=s.index('static void write_gpu(long want_hz) {');z=s.index('static void gpu_handoff(void) {',a)
    s=s[:a]+s[a:z].replace('g_gpu.yield_until = mono_ms() + 15000;','g_gpu.yield_until = mono_ms() + 350;')+s[z:]
    s=change(s,'  g_gpu.requested = g_gpu.snapped = g_gpu.check_at = 0;',
        '  g_gpu.requested = g_gpu.snapped = g_gpu.check_at = g_gpu.yield_until = 0; sf_gpu_failures=0;')
    s=change(s,'  long t = gpu_target(), now = mono_ms();','''  long t = gpu_target(), now = mono_ms();
  if(cfg.gpu_pct<1 || cfg.gpu_pct>100 || g_gpu.max_hz<=0 || g_gpu.max_hz>10000000000L)return;
  long raw=g_gpu.max_hz*cfg.gpu_pct/100;
  if(g_gpu.requested>raw)g_gpu.requested=raw;
  if(t>g_gpu.requested)t=gpu_snap(cfg.gpu_pct);
  if(t>raw || t>g_gpu.requested || t<=0){
    g_gpu.snapped=0;g_gpu.last_result=CAP_REJECTED;g_gpu.active=gpu_cap_readback();return;
  }''')
    s=change(s,'  if (t > 0) write_gpu(t);','''  long lo=0;
  if(g_gpu.min_node[0]){
    lo=read_num(g_gpu.min_node);
    if(g_gpu.min_is_mhz && lo>0 && lo<=10000)lo*=1000000;
  }
  /* The minimum can change independently during input or thermal boosts.
     Never force it, never pin the GPU to a conflicting equal floor. */
  if(lo<0 || (lo>0 && t<=lo && lo>g_gpu.min_hz)){
    g_gpu.last_result=CAP_REJECTED;g_gpu.active=gpu_cap_readback();
    g_gpu.yield_until=now+350;return;
  }
  if (t>0) write_gpu(t);''')
    return s
