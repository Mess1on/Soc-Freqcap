#pragma once

/* 借用亮屏等待时已有的前台复核，不另起线程或定时器。发现漂移只结束
 * 本次等待，必须回到主循环重新判断前台、交权、配置和频点后才能写入。 */
static int gpu_guard_due;
static long gpu_guard_next;

static int gpu_guard_daily(void) {
  if (!cfg.gpu_boost_off || cfg.strategy || g_stop || g_screen_off || g_game[0] ||
      strcmp(g_state,"normal") || !g_fg[0] || g_cam_hold || camera_is(g_fg) ||
      g_cpu_reacquire_at>mono_ms() || g_energy_relief || g_sup_chg_pause ||
      g_cap_records_bad || !strcmp(g_boost_status,"restore-pending")) return 0;
#ifndef SF_TEST
  if (screen_sig_read()!=1 || is_game(g_fg) || game_protected(g_fg) ||
      g_acc_kind==0 || (g_acc_kind==1 && strcmp(g_acc_seen,g_fg)) ||
      !cfg_loaded_stamp || cfg_loaded_stamp!=cfg_stamp() ||
      !access(PAUSE_FILE,F_OK) || !access(SF_DATADIR "/safemode",F_OK) ||
      !access(SF_MODDIR "/disable",F_OK) || !access(SF_MODDIR "/remove",F_OK)) return 0;
#endif
  return 1;
}

/* 仅识别同一 KGSL Devfreq 实例退回硬件峰频。频表、节点或单位不明，
 * 外部给出的中间档和更低上限，都不能缩短原有让位时间。 */
static int gpu_guard_peak(const char *path,long cur,long want,struct stat *node) {
  if (!g_gpu.ok || g_gpu.backend!=1 || g_gpu.mtk || g_gpu.ged || g_gpu.max_is_mhz ||
      cur!=g_gpu.max_hz || cur<=want || want<g_gpu.min_hz || g_gpu.min_hz<10000000 ||
      g_gpu.ntbl<2 || g_gpu.ntbl>MAX_NODE || g_gpu.tbl[0]!=cur ||
      g_gpu.tbl[g_gpu.ntbl-1]!=g_gpu.min_hz || strcmp(path,g_gpu.max_node)) return 0;
  int found=0;
  for (int i=1;i<g_gpu.ntbl;i++) if (g_gpu.tbl[i]==want) found=1;
  struct stat kgsl;
  if (!found || stat(path,node) || !S_ISREG(node->st_mode) || !node->st_ino ||
      stat(GB_KGSL "devfreq/max_freq",&kgsl) || kgsl.st_ino!=node->st_ino ||
      kgsl.st_dev!=node->st_dev || boost_number(path)!=cur) return 0;
  long df=boost_number(GB_KGSL "devfreq/min_freq");
  long mhz=boost_number(GB_KGSL "min_clock_mhz");
  return df>=0 && df<=want && mhz>=0 && mhz<=want/1000000;
}

static int gpu_guard_light(void) {
#ifdef SF_TEST
  int load=boost_test_load;
#else
  int load=gpu_busy_pct();
#endif
  return load>=0 && load<=15;
}

static int gpu_reset_arm(const struct cap_record *r,long cur,long want,long now) {
  struct stat st;
  g_gpu.reset_at=0;
  if (now<g_gpu.reset_after || r->cpu || r->preparing || r->settle_until ||
      !r->ino || r->before<=r->wanted || cur<=r->wanted || !gpu_guard_daily() ||
      !gpu_guard_peak(r->path,cur,want,&st) || st.st_ino!=r->ino || st.st_dev!=r->dev ||
      !gpu_guard_light()) return 0;
  g_gpu.reset_dev=st.st_dev; g_gpu.reset_ino=st.st_ino;
  snprintf(g_gpu.reset_fg,sizeof g_gpu.reset_fg,"%s",g_fg);
  g_gpu.reset_at=now+450;
  return 1;
}

static int gpu_reset_confirm(const char *path,long cur,long want,long now,struct stat *expected) {
  long due=g_gpu.reset_at;
  if (!due) return 0;
  if (now<due && cur==g_gpu.max_hz && !strcmp(g_gpu.reset_fg,g_fg)) return 0;
  if (now>due+2000 || strcmp(g_gpu.reset_fg,g_fg) || !gpu_guard_daily() ||
      !gpu_guard_peak(path,cur,want,expected) || expected->st_dev!=g_gpu.reset_dev ||
      expected->st_ino!=g_gpu.reset_ino || !gpu_guard_light()) {
    g_gpu.reset_at=0; return 0;
  }
  g_gpu.reset_at=0;
  g_gpu.reset_after=now+15000; /* 反复重置时不与系统逐拍竞争。 */
  return 1;
}

static void gpu_guard_begin(long now) {
  gpu_guard_due=0;
  gpu_guard_next=now+450;
}

static int gpu_guard_changed(long ms) {
  if (ms<gpu_guard_next || !cfg.gpu_boost_off || cfg.strategy || g_screen_off ||
      g_stop || g_game[0] || strcmp(g_state,"normal") || !g_fg[0] || g_cam_hold ||
      !*boost_fg || strcmp(g_fg,boost_fg) || g_cap_records_bad || !strcmp(g_boost_status,"restore-pending")) return 0;
  gpu_guard_next=ms+450;
  int changed=g_gpu.reset_at && ms>=g_gpu.reset_at;
  if (!changed && !strcmp(g_boost_source,"kgsl") && g_gpu.backend==1 && g_gpu.max_owner.owned && !g_gpu.ged &&
      !g_gpu.max_is_mhz && g_gpu.snapped>0 && g_gpu.snapped<g_gpu.max_hz &&
      ms>=g_gpu.reset_after && ms>=g_gpu.yield_until) {
    const struct cap_record *r=cap_record_find(g_gpu.max_node);
    if (r && !r->settle_until && !r->preparing && r->wanted==g_gpu.snapped &&
        boost_number(g_gpu.max_node)==g_gpu.max_hz) changed=1;
  }
  if (changed) g_gpu.check_at=0;
  for (int k=0;!changed && k<BG_COUNT;k++) {
    const struct boost_control *g=&boost_groups[k];
    if (g->reset_at && ms>=g->reset_at) { changed=1; break; }
    if (!g->selected || !g->met || g->watch) continue;
    int i=g->selected-1; long v;
    if (!boost_read(i,&v) && v!=g->live && (boost_index(i) || boost_switch(i) || v>boost_slots[i].target))
      changed=1;
  }
  if (!changed) return 0;
  gpu_guard_due=1;
  return 1;
}

/* 瞬时工作频率和驱动负载只用于展示，不能据此推导额外的频率帽。 */
static const char *gpu_guard_clock(void) {
  static char sample[48];
  if (!cfg.gpu_boost_off || cfg.strategy || g_screen_off || strcmp(g_state,"normal") ||
      strcmp(g_boost_source,"kgsl") || !strcmp(g_boost_status,"restore-pending")) return "-1,-1";
  long hz=boost_number(GB_KGSL "devfreq/cur_freq");
  if (hz<0) {
    long mhz=boost_number(GB_KGSL "clock_mhz");
    if (mhz>0 && mhz<=10000) hz=mhz*1000000;
  }
  if (hz<10000000 || hz>10000000000L) hz=-1;
  char text[96];
  int load=read_file(GB_KGSL "gpu_busy_percentage",text,sizeof text) ? -1 : gpu_load_parse(text,0,0);
  snprintf(sample,sizeof sample,"%ld,%d",hz,load);
  return sample;
}
