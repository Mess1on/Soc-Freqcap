/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Included in socfreqd.c (build copy) and in the independent oracle driver. */
struct sm_caps { long max, min; };
extern struct sm_caps rs_sm_caps(int, int, long, long, int);
extern int rs_sm_effective(int, int, int, int);
extern int rs_sm_pct(int, int, int, int, int);

static void sm_caps_bridge(int slot, int state, long hw, long bottom,
                           long *max, long *min, int alpha) {
  struct sm_caps c = rs_sm_caps(slot, state, hw, bottom, alpha);
  if (max) *max = c.max;
  if (min) *min = c.min;
}

static int sm_pct_bridge(int key, int m, int state) {
  int tier = key & 3;
  int row = state >= 0 && state < SMART_STATE_COUNT ? state : SMART_DEEP_IDLE;
  return rs_sm_pct(key, m, row, cfg.pct[tier], cfg.fsm_cpu[row][tier != 0]);
}

/* SMART_SAMPLE_BRIDGE */
struct sm_sample {
  int current, cpu, gpu, temp, non_game, screen, streak, hint, peak, psi;
  int ma, charging, skin, adpf, load, load_again;
  int cpu_hi_in, cpu_hi_out, cpu_mod_in, cpu_mod_out;
  int gpu_hi_in, gpu_hi_out, game_in, game_out;
  int psi_hi, psi_mod, cur_heavy, cur_mod, skin_hi, adpf_hi, temp_in, warmup_s;
  long session, tick;
};
struct sm_decision { int state, streak; };
extern struct sm_decision rs_sm_desired(struct sm_sample);

static int sm_desired_bridge(int cpu, int gpu, int temp, int non_game, int screen) {
  int load = -1, again = -1;
  if (screen && cpu < 0) {
    load = loadavg1_x100();
    again = loadavg1_x100();
  }
  struct sm_decision d = rs_sm_desired((struct sm_sample){
    g_sm.fsm, cpu, gpu, temp, non_game, screen, g_sm.gaming_streak,
    g_smart_game_hint, g_core_peak, g_fsm_psi, g_fsm_cur_ma, g_fsm_chg,
    g_fsm_skin, g_fsm_adpf, load, again,
    cfg.fsm_cpu_hi_in, cfg.fsm_cpu_hi_out, cfg.fsm_cpu_mod_in, cfg.fsm_cpu_mod_out,
    cfg.fsm_gpu_hi_in, cfg.fsm_gpu_hi_out, cfg.fsm_gpu_game_in, cfg.fsm_gpu_game_out,
    cfg.fsm_psi_hi, cfg.fsm_psi_mod, cfg.fsm_cur_heavy, cfg.fsm_cur_mod,
    cfg.fsm_skin_hi, cfg.fsm_adpf_hi, cfg.fsm_temp_in, cfg.fsm_warmup_s,
    g_sm.session_tick, g_sm.tick
  });
  g_sm.gaming_streak = d.streak;
  return d.state;
}

struct sm_start { long tick, session; int cpu_est, cpu, streak; };
extern struct sm_start rs_sm_begin(long, long, int, int, int, int, int);
struct sm_step {
  int state, want, pending, n, fast, non_game, switch_app, tier, hint, below;
  int screen, busy, peak, disputed, temp, skin, adpf, temp_out, skin_lo, adpf_hi;
  int up_s, down_s, pair_s, hold_s, heavy_s, game_s, sustain_s;
  long tick, entered;
};
struct sm_action { int state, reason, first_exit, fast, pending, n, wait; };
extern struct sm_action rs_sm_step(struct sm_step);

static int sm_tick_bridge(int busy, int gpu, int temp, int screen,
                          int switched, int below, int non_game) {
  static const char *const reasons[] = {
    "", "非游戏前台", "预热", "游戏包", "静置", "单核高负载", "热降", "升载", "回载"
  };
  struct sm_start b = rs_sm_begin(g_sm.tick, g_sm.session_tick, g_sm.cpu_est,
                                  busy, screen, switched, g_sm.gaming_streak);
  g_sm.tick = b.tick;
  g_sm.wait = 0;
  g_sm.session_tick = b.session;
  g_sm.cpu_est = b.cpu_est;
  g_sm.gaming_streak = b.streak;
  int want = sm_desired_bridge(b.cpu, gpu, temp, non_game, screen);
  struct sm_action a = rs_sm_step((struct sm_step){
    g_sm.fsm, want, g_sm.fsm_pending, g_sm.fsm_pend_n, g_sm_fast_n,
    non_game, switched, cfg.app_switch_tier, g_smart_game_hint, below,
    screen, busy, g_core_peak, g_fsm_disputed, temp, g_fsm_skin, g_fsm_adpf,
    cfg.fsm_temp_out, cfg.fsm_skin_lo, cfg.fsm_adpf_hi,
    cfg.fsm_up_s, cfg.fsm_down_s, cfg.fsm_pair_s, cfg.fsm_thermal_hold_s,
    cfg.fsm_dwell_heavy_s, cfg.fsm_dwell_game_s, cfg.fsm_dwell_sustain_s,
    g_sm.tick, g_sm.fsm_enter_tick
  });
  if (a.first_exit) smart_fsm_enter(want, reasons[1]);
  g_sm_fast_n = a.fast;
  if (a.reason) {
    smart_fsm_enter(a.state, reasons[a.reason]);
    if (a.reason == 3 || a.reason >= 5) g_sm.switches++;
  } else {
    g_sm.fsm_pending = a.pending;
    g_sm.fsm_pend_n = a.n;
    g_sm.wait = a.wait;
  }
  if (a.reason == 2)
    log("智能模式：切前台，预热到%s（大核 %d%% / 其余 %d%%）",
        smart_state_cn(g_sm.fsm), smart_pct(0), smart_pct(3));
  if (a.reason == 4)
    log("智能模式：静置且各簇低于半帽 → %s（大核 %d%% / 其余 %d%%）",
        smart_state_cn(g_sm.fsm), smart_pct(0), smart_pct(3));
  g_sm.state = g_sm.fsm;
  g_sm.pending = g_sm.fsm;
  g_sm.pend_n = 0;
  if (a.reason && a.reason != 2 && a.reason != 4)
    log("智能模式：负载 %d%% / GPU %d%% → %s（大核 %d%% / 其余 %d%%）",
        busy, gpu, smart_state_cn(g_sm.fsm), smart_pct(0), smart_pct(3));
  return a.reason != 0;
}
