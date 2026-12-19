/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
 * Deterministic cap-journal oracle.  It includes the untouched socfreqd.c so
 * every C result is from src/cap_journal.h, while the Rust side is the ABI
 * linked into libpolicy.a.  No node, journal, clock result, or write is used
 * as an oracle input; the few time predicates use deliberately distant values.
 */
#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <time.h>
static int fixture_time(clockid_t clock,struct timespec *value){
  (void)clock;value->tv_sec=1;value->tv_nsec=0;return 0;
}
#define clock_gettime fixture_time
#define main original_main
#include "../../src/socfreqd.c"
#undef main
#include "bridge.h"

static unsigned cases;

#define CHECK(expr) do { \
  ++cases; \
  if (!(expr)) { \
    fprintf(stderr, "ledger mismatch line=%d case=%u: %s\n", \
            __LINE__, cases, #expr); \
    return 1; \
  } \
} while (0)

static struct cap_record make_row(const char *path, long before, long previous,
                                  long wanted, int cpu, long settle,
                                  uint64_t dev, uint64_t ino, int preparing) {
  struct cap_record r;
  memset(&r, 0, sizeof r);
  snprintf(r.path, sizeof r.path, "%s", path);
  r.before = before;
  r.previous = previous;
  r.wanted = wanted;
  r.cpu = cpu;
  r.preparing = preparing;
  r.settle_until = settle;
  r.dev = dev;
  r.ino = ino;
  return r;
}

static int same_record(const struct cap_record *a, const struct cap_record *b) {
  return !memcmp(a, b, sizeof *a);
}

static int parse_cases(void) {
  static const char *const lines[] = {
    "/fake 2400000 1800000 1800000 1\n",
    "/fake 2400000 1800000 1800000 1 0\n",
    "/fake 2400000 1800000 1800000 1 0 44 55\n",
    "/fake 2400000 2400000 1800000 1 123 44 55 P\n",
    "/fake 900 800 700 0 0 0 0\n",
  };
  struct cap_record c, r;
  for (size_t i = 0; i < sizeof lines / sizeof lines[0]; ++i) {
    memset(&c,0,sizeof c);memset(&r,0,sizeof r);
    int x = cap_record_parse(lines[i], &c);
    int y = rs_ledger_record_parse(lines[i], &r);
    CHECK(x == y);
    if (x) CHECK(same_record(&c, &r));
  }
  static const char *const bad[] = {
    "/fake 2400000 1800000 1800000 1 0 44\n",
    "/fake 2400000 1800000 1800000 2 0\n",
    "/fake 2400000 0 1800000 1\n",
    "/fake 2400000 1800000 1800000 1 0 44 0\n",
    "/fake 2400000 1800000 1800000 1 123 44 55 Q\n",
    "/fake 2400000 1800000 1800000 1 0 44 55 P\n",
  };
  for (size_t i = 0; i < sizeof bad / sizeof bad[0]; ++i) {
    int x = cap_record_parse(bad[i], &c);
    int y = rs_ledger_record_parse(bad[i], &r);
    CHECK(x == y && !x);
  }
  return 0;
}

static int pure_rows(void) {
  const struct cap_record rows[] = {
    make_row("/sys/devices/policy0/scaling_max_freq", 2400000, 1800000,
             1800000, 1, 0, 11, 22, 0),
    make_row("/sys/devices/policy0/scaling_min_freq", 600000, 500000,
             500000, 0, 0, 11, 22, 0),
    make_row("/sys/devices/policy0/walt/rtg_boost_freq", 787200, 600000,
             600000, 0, 0, 11, 22, 0),
    make_row("/sys/devices/policy0/walt/hispeed_cond_freq", 787200, 600000,
             600000, 0, 0, 11, 22, 0),
  };
  for (size_t i = 0; i < sizeof rows / sizeof rows[0]; ++i) {
    CHECK(cap_record_is_floor(&rows[i]) == rs_ledger_is_floor(&rows[i]));
    CHECK(cap_record_is_walt(&rows[i]) == rs_ledger_is_walt(&rows[i]));
    CHECK(cap_restore_stage(&rows[i]) == rs_ledger_restore_stage(&rows[i]));
    for (long now = 1000; now <= 1000; now += 1) {
      long deadline[] = {now - 1, now + 1, now + CAP_SETTLE_MS,
                         now + CAP_SETTLE_MS + 1};
      for (size_t j = 0; j < sizeof deadline / sizeof deadline[0]; ++j)
        CHECK(cap_in_window(deadline[j]) == rs_ledger_in_window(deadline[j], now));
    }
    const long values[] = {-1, 0, rows[i].before, rows[i].previous,
                           rows[i].wanted, rows[i].wanted - 1};
    for (size_t j = 0; j < sizeof values / sizeof values[0]; ++j)
      CHECK(cap_cpu_masked(&rows[i], values[j]) == rs_ledger_cpu_masked(&rows[i], values[j]));
  }
  return 0;
}

static int ownership_cases(void) {
  const struct cap_record cpu = make_row(
      "/sys/devices/policy0/scaling_max_freq", 2400000, 2400000, 1800000,
      1, 9000000, 11, 22, 0);
  const struct cap_record gpu = make_row(
      "/sys/class/devfreq/gpu/max_freq", 900, 700, 700, 0, 9000000,
      11, 22, 0);
  const long now = 1000;
  const struct {
    const struct cap_record *row;
    long current;
  } unresolved[] = {
    {&cpu, 2400000}, {&gpu, 700}, {&gpu, 900},
  };
  for (size_t i = 0; i < sizeof unresolved / sizeof unresolved[0]; ++i)
    CHECK(cap_request_unresolved(unresolved[i].row, unresolved[i].current) ==
          rs_ledger_request_unresolved(unresolved[i].row, unresolved[i].current, now));

  /* cap_observe_record is exercised only on paths that return before the
   * persistence branch: no journal or device node is touched. */
  g_cap_records_n = 0;
  CHECK(cap_observe_record("/no/ledger/row", 1800) ==
        rs_ledger_observe(NULL, 1800, 1, now, NULL));
  struct cap_record row = cpu, next;
  row.ino=row.dev=0; g_cap_records_n=1; g_cap_records[0]=row;
  CHECK(cap_observe_record(row.path, -1) == rs_ledger_observe(&row, -1, 1, now, &next));
  CHECK(cap_observe_record(row.path, 1700000) == rs_ledger_observe(&row, 1700000, 1, now, &next));
  row.settle_until = 0; g_cap_records[0]=row;
  CHECK(cap_observe_record(row.path, row.wanted) == rs_ledger_observe(&row, row.wanted, 1, now, &next));
  g_cap_records_n=0;
  return 0;
}

static int prepare_and_recovery_cases(void) {
  const char *path = "/sys/devices/policy0/scaling_max_freq";
  struct cap_record c, r;
  CHECK(rs_ledger_apply_prepare(path, 2400000, 2400000, 1800000, 1,
                                4000, 11, 22, &r));
  c = make_row(path, 2400000, 2400000, 1800000, 1, 4000, 11, 22, 1);
  CHECK(same_record(&c, &r));
  CHECK(!rs_ledger_apply_prepare("bad path", 1, 1, 1, 0, 1, 0, 0, &r));
  CHECK(rs_ledger_apply_outcome(CAP_READY, 1800000, 1800000) == CAP_READY);
  CHECK(rs_ledger_apply_outcome(CAP_READY, 1700000, 1800000) == CAP_ERROR);
  CHECK(rs_ledger_apply_outcome(CAP_SETTLING, 1700000, 1800000) == CAP_SETTLING);

  const struct cap_record normal = make_row(
      "/sys/devices/policy0/scaling_max_freq", 2400000, 1800000, 1800000,
      1, 0, 11, 22, 0);
  const struct cap_record floor = make_row(
      "/sys/devices/policy0/scaling_min_freq", 600000, 500000, 500000,
      0, 0, 11, 22, 0);
  const struct {
    const struct cap_record *row;
    long current;
    int identity;
    long maximum;
    int expected;
  } decisions[] = {
    {&normal, 1800000, 1, 0, 1},
    {&normal, 2400000, 1, 0, 0},
    {&normal, 1500000, 1, 0, -1},
    {&normal, 1800000, 0, 0, 0},
    {&floor, 500000, 1, 900000, 1},
    {&floor, 500000, 1, 400000, -1},
  };
  for (size_t i = 0; i < sizeof decisions / sizeof decisions[0]; ++i)
    CHECK(rs_ledger_restore_decision(decisions[i].row, decisions[i].current,
                                     decisions[i].identity, 1000,
                                     decisions[i].maximum) == decisions[i].expected);
  struct cap_record pending = make_row(path, 2400000, 2400000, 1800000, 1,
                                       4000, 11, 22, 1);
  CHECK(rs_ledger_restore_prepare(&pending) == 0);
  pending.previous = 1800000;
  pending.preparing = 1;
  pending.settle_until = 4000;
  CHECK(rs_ledger_restore_prepare(&pending) == 1);
  CHECK(pending.wanted == 1800000 && pending.settle_until == 0 && !pending.preparing);
  CHECK(rs_ledger_restore_readback(&normal, 1800000, 2400000) == 0);
  CHECK(rs_ledger_restore_readback(&normal, 1800000, 1700000) == -1);
  CHECK(rs_ledger_restore_readback(&floor, 500000, 500000) == -1);
  CHECK(rs_ledger_restore_readback(&floor, 500000, 600000) == 0);
  return 0;
}

int main(void) {
  int failed = parse_cases() || pure_rows() || ownership_cases() ||
               prepare_and_recovery_cases();
  printf("ledger: cases=%u %s\n", cases, failed ? "FAIL" : "OK");
  return failed;
}
