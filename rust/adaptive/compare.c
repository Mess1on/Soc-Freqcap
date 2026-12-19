/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
 * Compile against the untouched reference src/, never the wired build copy.
 * No filesystem, clocks or device sensors are consulted by the test cases. */
#include "adapt.c"
#include "abi.h"
#include <stdint.h>

static uint32_t seed = 0x83872df1u;
static unsigned cases, thermal, psi, battery, cancels;

static int draw(int range) {
  seed ^= seed << 13;
  seed ^= seed >> 17;
  seed ^= seed << 5;
  return (int)(seed % (uint32_t)range);
}

static struct adapt_cfg settings(int profile) {
  struct adapt_cfg c = {
    .psi = 1, .psi_gain = 10, .psi_step = 5, .psi_hold = 30, .psi_back = 15,
    .th = 1, .th_high = 75, .th_low = 68, .th_step = 5, .th_max = 25, .th_back = 20,
    .chg = 1, .chg_pct = 100, .up_max = 15, .down_max = 30,
    .batt = 1, .batt_low = 20, .batt_low_cut = 5, .batt_crit = 10, .batt_crit_cut = 10
  };
  switch (profile % 8) {
    case 0: break;
    case 1: c.th = c.chg = c.batt = 0; c.psi_gain = 5; break;
    case 2: c.psi = 0; c.down_max = 10; break;
    case 3: c.psi_gain = 3; c.th_max = 4; break;
    case 4: c.psi_gain = 30; c.th_max = 60; c.down_max = 0; break;
    case 5: c.th_step = 0; c.psi_step = 0; break;
    default:
      c.th = draw(5) != 0;
      c.th_high = 45 + draw(66);
      c.th_low = c.th_high - 1 - draw(15);
      c.th_step = draw(11);
      c.th_max = draw(61);
      c.th_back = draw(601);
      c.psi = draw(5) != 0;
      c.psi_gain = draw(31);
      c.psi_step = draw(11);
      c.psi_hold = draw(601);
      c.psi_back = draw(601);
      c.batt = draw(5) != 0;
      c.batt_low = 5 + draw(91);
      c.batt_crit = 1 + draw(c.batt_low - 1);
      c.batt_low_cut = draw(31);
      c.batt_crit_cut = draw(31);
      c.chg = draw(2);
      c.chg_pct = 20 + draw(81);
      c.up_max = draw(101);
      c.down_max = draw(101);
  }
  return c;
}

/* 21 contiguous int members, no padding (see abi.h). Compare untouched fields
 * too; copying out with memcpy avoids pointer arithmetic between members. */
static int differs(const char *step, const struct adapt *a, const struct adapt *b) {
  if (memcmp(a, b, sizeof *a) == 0) return 0;
  int before[21], after[21];
  memcpy(before, a, sizeof before);
  memcpy(after, b, sizeof after);
  for (int i = 0; i < 21; ++i) {
    if (before[i] != after[i])
      fprintf(stderr, "adaptive %s case=%u field[%d]: C=%d Rust=%d\n",
              step, cases, i, before[i], after[i]);
  }
  return 1;
}

static int check(struct adapt *ref, struct adapt *port, const struct adapt_cfg *c,
                 int stall, int temp, int charge, int cap, int now, int dt, int allow) {
  int cut = batt_cut_pct(cap, charge, c);
  int result = rs_ad_batt_cut_pct(cap, charge, c);
  ++battery;
  if (cut != result) {
    fprintf(stderr, "adaptive battery case=%u C=%d Rust=%d\n", cases, cut, result);
    return 1;
  }
  // Probe the static step functions as well as their composition, so that an
  // incorrect intermediate value cannot be masked by a later update or clamp.
  struct adapt a = *ref;
  a.now = now;
  a.temp_m = temp;
  a.batt_cut = cut;
  struct adapt b = a;
  step_thermal(&a, c, temp);
  rs_ad_step_thermal(&b, c, temp);
  ++thermal;
  if (differs("thermal", &a, &b)) return 1;
  step_psi(&a, c, stall, dt, allow);
  rs_ad_step_psi(&b, c, stall, dt, allow);
  ++psi;
  if (differs("psi", &a, &b)) return 1;

  adapt_apply_cap(ref, c, stall, temp, charge, cap, now, dt, allow);
  rs_ad_apply_cap(port, c, stall, temp, charge, cap, now, dt, allow);
  if (differs("apply", ref, port)) return 1;
  ++cases;
  return 0;
}

static int boundaries(void) {
  struct adapt_cfg c = settings(0);
  const int temps[] = {-1, 0, 67999, 68000, 68001, 74999, 75000, 75001, 200000};
  const int stalls[] = {-1, 0, 1, 119, 120, 121, 1000};
  for (size_t t = 0; t < sizeof temps / sizeof temps[0]; ++t)
    for (size_t s = 0; s < sizeof stalls / sizeof stalls[0]; ++s)
      for (int cap = -1; cap <= 100; ++cap)
        for (int charge = 0; charge <= 2; ++charge)
          for (int now = 99; now <= 101; ++now) {
            struct adapt a = {
              .base = 45, .base_frozen = 25, .base_min = 10, .base_warm = 2,
              .avg10x100 = 917, .have_psi = 1, .psi_valid = 1,
              .psi_steps = cap % 2 == 0, .th_steps = (cap + 1) % 3,
              .cool_until = 100, .lend_until = 100, .back_until = 85
            };
            struct adapt b = a;
            if (check(&a, &b, &c, stalls[s], temps[t], charge, cap, now, 5, 0)) return 1;
          }
  return 0;
}

static int sequences(void) {
  for (int run = 0; run < 1024; ++run) {
    struct adapt_cfg c = settings(run);
    struct adapt ref = { .avg10x100 = 103, .have_psi = 1, .psi_valid = 1 };
    struct adapt port = ref;
    int now = 60 + draw(80000);
    for (int i = 0; i < 512; ++i) {
      if (i == 360) c = settings(run + 3);
      if (i == 177 || i == 400) {
        g = ref;
        adapt_cancel();
        ref = g;
        rs_ad_cancel(&port);
        ++cancels;
        if (differs("cancel", &ref, &port)) return 1;
      }
      int dt = i < 240 ? 5 : 1 + draw(120);
      now += dt;
      int temp = 47000 + draw(8000);
      int stall = 30 + draw(30);
      int charge = 0, cap = 75, allow = 1;
      if (i >= 10 && i < 110) stall = 320 + draw(200);
      if (i >= 50 && i < 70) temp = 94000;
      if (i >= 70 && i < 105) temp = 0;
      if (i >= 120 && i < 180) cap = (180 - i) / 3;
      if (i >= 180 && i < 200) charge = 1;
      if (i >= 200 && i < 240) allow = 0;
      if (i >= 240) {
        stall = draw(6) ? draw(1001) : -1;
        temp = draw(6) ? 25000 + draw(90001) : 0;
        charge = draw(4) == 0;
        cap = draw(102) - 1;
        allow = draw(4) != 0;
      }
      if (check(&ref, &port, &c, stall, temp, charge, cap, now, dt, allow)) return 1;
    }
  }
  return 0;
}

int main(void) {
  int failed = boundaries() || sequences();
  printf("adaptive: battery=%u thermal=%u psi=%u apply=%u cancel=%u %s\n",
         battery, thermal, psi, cases, cancels, failed ? "FAIL" : "OK");
  return failed;
}
