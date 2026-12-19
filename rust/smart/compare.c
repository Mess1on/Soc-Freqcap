/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
#define _GNU_SOURCE
/* -include limits.h may have processed glibc features before _GNU_SOURCE. */
#if defined(__GLIBC__) && !defined(__USE_GNU)
#define __USE_GNU 1
#endif
#include <unistd.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>

/* The oracle still parses the two independent samples itself. No real I/O. */
static int loads[2], reads_seen;
static int sm_open(const char *path, int flags, ...) {
  (void)flags;
  return !strcmp(path, "/proc/loadavg") ? 101 : -1;
}
static ssize_t sm_read(int fd, void *dst, size_t size) {
  if (fd != 101 || reads_seen >= 2) { ++reads_seen; return -1; }
  int value = loads[reads_seen++];
  if (value < 0) return -1;
  return snprintf(dst, size, "%d.%02d 0.00", value / 100, value % 100);
}
static int sm_close(int fd) { (void)fd; return 0; }
#define open sm_open
#define read sm_read
#define close sm_close
#define main original_main
#include "socfreqd.c"
#undef main
#undef open
#undef read
#undef close
#include "bridge.h"

#define SM_N(a) ((int)(sizeof(a) / sizeof((a)[0])))
static int caps_n, effective_n, pct_n, desired_n, tick_n;
#define CHECK_SM(cond) do { if (!(cond)) { \
  fprintf(stderr, "smart mismatch line=%d caps=%d effective=%d pct=%d desired=%d ticks=%d: %s\n", \
          __LINE__, caps_n, effective_n, pct_n, desired_n, tick_n, #cond); \
  exit(1); } } while (0)

static void check_mapping(void) {
  const long ranges[][2] = {
    {-1, -1}, {0, 800000}, {200000, 400000}, {1000000, 0}, {2035200, 307200},
    {2400000, 614400}, {3302400, 300000}, {4000123, 1100000}, {4999999, 4999999}
  };
  for (int slot = -1; slot <= 1; ++slot)
    for (int state = -1; state <= SMART_STATE_COUNT; ++state)
      for (int h = 0; h < SM_N(ranges); ++h)
        for (int a = -2000; a <= 2000; a += a < 0 || a >= 1000 ? 10 : 1) {
          long hi = ranges[h][0], lo = ranges[h][1], x, y, r, t;
          fsm_caps_at(slot, state, hi, lo, &x, &y, a);
          sm_caps_bridge(slot, state, hi, lo, &r, &t, a);
          ++caps_n;
          CHECK_SM(r == x && t == y);
          sm_caps_bridge(slot, state, hi, lo, &r, &r, a);
          CHECK_SM(r == y);
        }
  const int ceilings[] = {-3, 0, 1, 2, 49, 90, 100, 117};
  const int overrides[] = {-1, 0, 1, 18, 70, 99, 100};
  for (int key = -4; key <= 7; ++key)
    for (int m = 0; m <= 5; ++m)
      for (int s = -2; s <= 7; ++s) {
        for (int p = -2; p <= 6; ++p) {
          ++effective_n;
          CHECK_SM(smart_effective_state(key, s, p, m) == rs_sm_effective(key, s, p, m));
        }
        if (s < 0 || s >= SMART_STATE_COUNT) continue;
        for (int c = 0; c < SM_N(ceilings); ++c)
          for (int o = 0; o < SM_N(overrides); ++o) {
            cfg.pct[key & 3] = ceilings[c];
            cfg.fsm_cpu[s][(key & 3) != 0] = overrides[o];
            ++pct_n;
            CHECK_SM(smart_pct_for_state(key, m, s) == sm_pct_bridge(key, m, s));
          }
      }
}

static unsigned sm_seed = 17813;
static unsigned pick(unsigned n) {
  sm_seed = sm_seed * 1664525u + 1013904223u;
  return (sm_seed >> 8) % n;
}
#define SM_PICK(values) ((values)[pick(SM_N(values))])

static void one_sample(int full, int cpu, int gpu, int temp, int screen,
                       int switched, int below, int non_game) {
  struct smart_state before = g_sm;
  int fast = g_sm_fast_n, cache = g_fsm_cache;
  reads_seen = 0;
  int ref = full ? smart_tick_ex(cpu, gpu, temp, screen, switched, below, non_game)
                 : smart_fsm_desired(cpu, gpu, temp, non_game, screen);
  struct smart_state after = g_sm;
  int fast_after = g_sm_fast_n, cache_after = g_fsm_cache;
  CHECK_SM(reads_seen == (screen && cpu < 0 ? 2 : 0));
  g_sm = before;
  g_sm_fast_n = fast;
  g_fsm_cache = cache;
  reads_seen = 0;
  int got = full ? sm_tick_bridge(cpu, gpu, temp, screen, switched, below, non_game)
                 : sm_desired_bridge(cpu, gpu, temp, non_game, screen);
  if (full) ++tick_n; else ++desired_n;
  CHECK_SM(reads_seen == (screen && cpu < 0 ? 2 : 0));
  CHECK_SM(got == ref && fast_after == g_sm_fast_n && cache_after == g_fsm_cache);
#define SAME(field) CHECK_SM(after.field == g_sm.field)
  SAME(state); SAME(pending); SAME(pend_n); SAME(switches);
  SAME(fsm); SAME(fsm_pending); SAME(fsm_pend_n); SAME(fsm_enter_tick);
  SAME(session_tick); SAME(tick); SAME(wait); SAME(gaming_streak); SAME(cpu_est);
#undef SAME
  CHECK_SM(!memcmp(after.reason, g_sm.reason, sizeof after.reason));
}

static void check_policy(void) {
  const int load[] = {-1, 0, 1599, 1600, 2199, 2200};
  const int busy[] = {-1, -1, 0, 44, 45, 49, 50, 59, 60, 69, 70, 79, 80, 90, 100};
  const int gpu[] = {-1, 0, 64, 65, 77, 78, 79, 80, 89, 90, 100};
  const int temp[] = {-1, 0, 47, 48, 53, 54, 59, 60, 76};
  const int ma[] = {-1, 0, 119, 120, 149, 150};
  for (int trial = 0; trial < 5000; ++trial) {
    memset(&cfg, 0, sizeof cfg);
    memset(&g_sm, 0, sizeof g_sm);
    g_sm.cpu_est = -1;
    g_sm.fsm = pick(6);
    g_sm.fsm_pending = pick(6);
    g_sm.fsm_pend_n = pick(7);
    g_sm.tick = 100;
    g_sm.fsm_enter_tick = 100 - pick(100);
    g_sm.session_tick = pick(2) ? 0 : 100 - pick(30);
    g_sm.gaming_streak = pick(7);
    g_sm_fast_n = pick(2);
    g_fsm_cache = -1;
    cfg.app_switch_tier = pick(4);
    cfg.fsm_cur_heavy = 150;
    cfg.fsm_cur_mod = 120;
    if (trial % 2) {
      cfg.fsm_psi_hi = 50; cfg.fsm_psi_mod = 30;
      cfg.fsm_skin_hi = 46; cfg.fsm_skin_lo = 42; cfg.fsm_adpf_hi = 85;
      cfg.fsm_cpu_hi_in = 92; cfg.fsm_cpu_hi_out = 78;
      cfg.fsm_cpu_mod_in = 67; cfg.fsm_cpu_mod_out = 48;
      cfg.fsm_gpu_hi_in = 76; cfg.fsm_gpu_hi_out = 62;
      cfg.fsm_gpu_game_in = 88; cfg.fsm_gpu_game_out = 72;
      cfg.fsm_temp_in = 50; cfg.fsm_temp_out = 44;
      cfg.fsm_warmup_s = 7; cfg.fsm_up_s = 1; cfg.fsm_down_s = 3;
      cfg.fsm_pair_s = 9; cfg.fsm_thermal_hold_s = 11;
      cfg.fsm_dwell_heavy_s = 5; cfg.fsm_dwell_game_s = 3; cfg.fsm_dwell_sustain_s = 9;
    }
    for (int i = 0; i < 36; ++i) {
      g_smart_game_hint = !pick(13);
      g_fsm_psi = pick(3) ? -1 : (int)pick(61);
      g_fsm_skin = 39 + pick(10); g_fsm_adpf = 80 + pick(8);
      g_fsm_cur_ma = SM_PICK(ma); g_fsm_chg = !pick(5);
      g_fsm_disputed = !pick(4); g_core_peak = 80 + pick(10);
      loads[0] = SM_PICK(load); loads[1] = SM_PICK(load);
      int b = SM_PICK(busy), g = SM_PICK(gpu), t = SM_PICK(temp);
      int on = !!pick(8), change = !pick(6), half = pick(2), other = !pick(4);
      int streak = g_sm.gaming_streak;
      one_sample(0, b, g, t, on, change, half, other);
      g_sm.gaming_streak = streak;
      one_sample(1, b, g, t, on, change, half, other);
    }
  }
}

int main(void) {
  check_mapping();
  check_policy();
  printf("smart: caps=%d effective=%d pct=%d desired=%d ticks=%d\n",
         caps_n, effective_n, pct_n, desired_n, tick_n);
  return 0;
}
