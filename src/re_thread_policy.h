/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
 * RE3 affinity policy. Pure functions: no paths, privileges or scheduler writes.
 * The C caller owns evidence, the before-image and exact readback. */
#ifndef RE_THREAD_POLICY_H
#define RE_THREAD_POLICY_H
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <limits.h>

typedef unsigned long long ta_mask;
#define TA_CPUS 64
#define TA_BIT(i) (1ULL << (i))
enum ta_role { TA_SYSTEM, TA_MAINT, TA_IO, TA_GAME_RENDER, TA_GAME_WORK };
struct ta_plan { ta_mask online, maint, io, game, low, mid, peak; };
struct ta_runtime { uint64_t run, wait; int valid; };

static int re_nat(const char **input, uint64_t *out) {
  const char *p = *input;
  uint64_t v = 0;
  if (*p < '0' || *p > '9') return 0;
  do {
    unsigned d = (unsigned)(*p++ - '0');
    if (v > (UINT64_MAX - d) / 10) return 0;
    v = v * 10 + d;
  } while (*p >= '0' && *p <= '9');
  *input = p; *out = v; return 1;
}

/* A malformed suffix must not turn a partially parsed mask into permission. */
static ta_mask ta_cpulist(const char *s) {
  ta_mask result = 0;
  if (!s) return 0;
  for (;;) {
    uint64_t first, last;
    if (!re_nat(&s, &first)) return 0;
    last = first;
    if (*s == '-') { ++s; if (!re_nat(&s, &last)) return 0; }
    if (last < first || last >= TA_CPUS) return 0;
    ta_mask range = (~0ULL << first) & (~0ULL >> (TA_CPUS - 1 - last));
    if (range & result) return 0;
    result |= range;
    if (!*s) return result;
    if (*s++ != ',') return 0;
  }
}

static ta_mask re_pool(ta_mask bits) { return bits & (bits - 1) ? bits : 0; }

/* Rank actual online CPU IDs by a single hardware metric. Coalesce near-equal
 * cores against the *highest* member of each band (no transitive chaining).
 * With two bands there is no middle; with four or more retain every middle tier. */
static struct ta_plan ta_choose(ta_mask online, const long score[TA_CPUS]) {
  struct ta_plan p = { .online = online };
  ta_mask remaining = online, lowest = 0;
  unsigned bands = 0;
  if (!score) return p;
  for (int cpu = 0; cpu < TA_CPUS; ++cpu)
    if ((online & TA_BIT(cpu)) && (score[cpu] <= 0 || score[cpu] > 10000000)) return p;
  while (remaining) {
    long top = 0;
    ta_mask group = 0;
    for (ta_mask b = remaining; b; b &= b - 1) {
      long v = score[__builtin_ctzll(b)];
      if (v > top) top = v;
    }
    for (ta_mask b = remaining; b; b &= b - 1) {
      int cpu = __builtin_ctzll(b);
      if (score[cpu] * 100 >= top * 95) group |= TA_BIT(cpu);
    }
    if (!bands++) p.peak = group;
    lowest = group;
    remaining &= ~group;
  }
  if (bands < 2) { p.peak = 0; return p; }
  p.low = lowest;
  p.mid = online & ~(p.peak | lowest);
  p.io = re_pool(online & ~p.peak);
  p.maint = re_pool(lowest) ? lowest : p.io;
  p.game = re_pool(p.mid | p.peak);
  return p;
}

static int ta_numbered(const char *name, const char *stem) {
  if (!name || !stem) return 0;
  size_t n = strlen(stem);
  if (strncmp(name, stem, n)) return 0;
  name += n;
  return *name && name[strspn(name, "0123456789")] == 0;
}

enum re_suffix { RE_EXACT, RE_DECIMAL, RE_INSTANCE };
struct re_name { const char *stem; enum re_suffix suffix; enum ta_role role; };

/* Names are the existing RE3 role contract, not a third-party app database.
 * Unknowns (including generic worker pools) and privileged threads stay with Android. */
static enum ta_role ta_role_for(const char *name, int leader, long nice, unsigned policy, int game) {
  static const struct re_name names[] = {
    {"Profile Saver",RE_EXACT,TA_MAINT}, {"Jit thread pool",RE_EXACT,TA_MAINT},
    {"FinalizerDaemon",RE_EXACT,TA_MAINT}, {"HeapTaskDaemon",RE_EXACT,TA_MAINT},
    {"ReferenceQueueD",RE_EXACT,TA_MAINT}, {"CleanupReferenc",RE_EXACT,TA_MAINT},
    {"FileObserver",RE_EXACT,TA_MAINT}, {"PerfettoHprof",RE_EXACT,TA_MAINT},
    {"queued-work-loo",RE_EXACT,TA_IO}, {"SharedPreferenc",RE_EXACT,TA_IO},
    {"OkHttp DiskLruC",RE_EXACT,TA_IO}, {"DiskLruCache",RE_EXACT,TA_IO},
    {"glide-disk-cach",RE_EXACT,TA_IO}, {"Chrome_FileThre",RE_EXACT,TA_IO},
    {"Chrome_CacheThr",RE_EXACT,TA_IO}, {"CookieMonster",RE_EXACT,TA_IO},
    {"RoomDatabase",RE_EXACT,TA_IO}, {"AsyncDiskWrite",RE_EXACT,TA_IO}, {"SQLiteLog",RE_EXACT,TA_IO},
    {"arch_disk_io_",RE_DECIMAL,TA_IO}, {"WM.task-",RE_DECIMAL,TA_IO},
    {"disk-cache-",RE_DECIMAL,TA_IO}, {"Room-IO-",RE_DECIMAL,TA_IO},
    {"RenderThread",RE_INSTANCE,TA_GAME_RENDER}, {"Render Thread",RE_INSTANCE,TA_GAME_RENDER},
    {"UnityGfxDeviceW",RE_EXACT,TA_GAME_RENDER}, {"UnityGfxRenderS",RE_EXACT,TA_GAME_RENDER},
    {"RenderingThread",RE_EXACT,TA_GAME_RENDER}, {"RHIThread",RE_EXACT,TA_GAME_RENDER},
    {"Job.Worker",RE_INSTANCE,TA_GAME_WORK}, {"Job.worker",RE_INSTANCE,TA_GAME_WORK},
    {"TaskGraphNP",RE_INSTANCE,TA_GAME_WORK}
  };
  if (!name || !*name || leader || nice < 0 || (policy != 0 && policy != 3)) return TA_SYSTEM;
  for (size_t i = 0; i < sizeof names / sizeof *names; ++i) {
    const struct re_name *r = names + i;
    if ((r->role >= TA_GAME_RENDER) != !!game) continue;
    size_t n = strlen(r->stem);
    if (strncmp(name, r->stem, n)) continue;
    const char *tail = name + n;
    if (!*tail && r->suffix != RE_DECIMAL) return r->role;
    if (r->suffix == RE_EXACT) continue;
    if (r->suffix == RE_INSTANCE && (*tail == '-' || *tail == '_' || *tail == ' ')) ++tail;
    if (*tail && tail[strspn(tail, "0123456789")] == 0) return r->role;
  }
  return TA_SYSTEM;
}

static enum ta_role ta_role_of(const char *s, int leader, long nice, unsigned sched) {
  return ta_role_for(s, leader, nice, sched, 0);
}
static enum ta_role ta_game_role_of(const char *s, int leader, long nice, unsigned sched) {
  return ta_role_for(s, leader, nice, sched, 1);
}

static ta_mask ta_zone(struct ta_plan p, enum ta_role role, int mode) {
  if (mode < 0 || mode > 1 || role < TA_MAINT || role > TA_GAME_WORK) return 0;
  const ta_mask pools[4][2] = {{p.maint,p.io},{p.io,p.low},{p.game,p.peak},{p.io,p.mid}};
  return re_pool(pools[role - 1][mode]);
}
static ta_mask ta_target(struct ta_plan p, ta_mask want, ta_mask allowed, ta_mask before) {
  const ta_mask base = allowed & p.online;
  const ta_mask pick = want & base;
  return before == base && pick != base ? re_pool(pick) : 0;
}

/* Multiply percentages only after dividing by 100: no overflow, even with
 * adversarial counter values. Inclusive boundaries match the public RE3 options. */
static uint64_t re_percent(uint64_t span, unsigned pct, int round_up) {
  return span / 100 * pct + ((span % 100) * pct + (round_up ? 99 : 0)) / 100;
}
static int ta_load_ok(enum ta_role role, int owned, uint64_t run, uint64_t wait, uint64_t span) {
  static const unsigned ceilings[4][2] = {{4,9},{7,15},{65,80},{3,8}};
  if (!span || role < TA_MAINT || role > TA_GAME_WORK || run > span || wait > span-run) return 0;
  if (role == TA_GAME_RENDER && run < re_percent(span, owned ? 4 : 8, 1)) return 0;
  return run + wait <= re_percent(span, ceilings[role-1][!!owned], 0);
}
static int ta_light(enum ta_role role, int owned, uint64_t from, uint64_t to, long dt, long hz) {
  if (dt < 800 || dt > 15000 || hz < 1 || hz > 100000 || to < from) return 0;
  uint64_t span = (uint64_t)dt * hz;
  if (to-from > span/1000) return 0;
  return ta_load_ok(role, owned, (to-from)*1000, 0, span);
}
static struct ta_runtime ta_parse_runtime(const char *s) {
  struct ta_runtime none = {0};
  uint64_t field[3];
  if (!s) return none;
  for (unsigned i = 0; i != 3; ++i) {
    s += strspn(s, " \t");
    if (!re_nat(&s, &field[i]) || (*s && *s != ' ' && *s != '\t')) return none;
  }
  if (s[strspn(s," \t")] || !field[0] || !field[2]) return none;
  return (struct ta_runtime){field[0], field[1], 1};
}
static int ta_runtime_ok(enum ta_role role, int owned, struct ta_runtime a, struct ta_runtime b,
                         uint64_t from, uint64_t to, long dt, long hz) {
  if (dt < 800 || dt > 15000 || to < from) return 0;
  if (a.valid && b.valid) {
    if (b.run < a.run || b.wait < a.wait) return 0;
    if (b.run != a.run || to == from)
      return ta_load_ok(role, owned, b.run-a.run, b.wait-a.wait, (uint64_t)dt*1000000);
  }
  return ta_light(role, owned, from, to, dt, hz);
}
#endif
