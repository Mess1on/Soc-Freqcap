#ifndef SF_THREAD_PLAN_H
#define SF_THREAD_PLAN_H

/* 纯决策层只给出候选集合，不能授权写入，也不决定调度优先级。 */
typedef unsigned long long ta_mask;
#define TA_CPUS 64
#define TA_BIT(i) (1ULL << (i))
enum ta_role { TA_SYSTEM, TA_MAINT, TA_IO, TA_GAME_RENDER, TA_GAME_WORK };
enum ta_topology_source { TA_TOPO_NONE, TA_TOPO_CAPACITY, TA_TOPO_FREQ, TA_TOPO_POLICY };
struct ta_plan {
  ta_mask online, maint, io, game, low, mid, peak;
  enum ta_topology_source source;
  unsigned bands;
};
static const char *ta_source_name(enum ta_topology_source src) {
  switch (src) {
    case TA_TOPO_CAPACITY: return "capacity";
    case TA_TOPO_FREQ: return "frequency";
    case TA_TOPO_POLICY: return "policy";
    default: return "none";
  }
}
static struct ta_plan ta_with_source(struct ta_plan p, enum ta_topology_source src) {
  p.source = src;
  return p;
}

/* 内核 cpulist：区间倒序、重复、越界都整组拒绝。 */
static ta_mask ta_cpulist(const char *s) {
  ta_mask m = 0;
  while (s && *s) {
    char *end;
    if (!isdigit((unsigned char)*s)) return 0;
    unsigned long a = strtoul(s, &end, 10), b = a;
    if (*end == '-') {
      s = end + 1;
      if (!isdigit((unsigned char)*s)) return 0;
      b = strtoul(s, &end, 10);
    }
    if (a > b || b >= TA_CPUS) return 0;
    for (; a <= b; a++) {
      if (m & TA_BIT(a)) return 0;
      m |= TA_BIT(a);
    }
    if (!*end) return m;
    if (*end != ',' || !end[1]) return 0;
    s = end + 1;
  }
  return 0;
}

/* 逐档剥离：始终和该档最高值比较，避免相邻小差异串成同一档。
 * 中间区是所有独立中档的并集，不假定正好三簇或大核总在末尾。 */
static struct ta_plan ta_choose(ta_mask online, const long score[TA_CPUS]) {
  struct ta_plan p = { .online = online };
  ta_mask left = online;
  while (left) {
    long top = 0;
    for (ta_mask b = left; b; b &= b-1) {
      long v = score[__builtin_ctzll(b)];
      if (v <= 0 || v > 10000000) return (struct ta_plan){0};
      if (v > top) top = v;
    }
    ta_mask band = 0;
    for (ta_mask b = left; b; b &= b-1) {
      int cpu = __builtin_ctzll(b);
      if (score[cpu]*100 >= top*95) band |= TA_BIT(cpu);
    }
    left &= ~band;
    p.bands++;
    if (p.bands == 1) p.peak = band;
    else if (!left) p.low = band;
    else p.mid |= band;
  }
  if (p.bands < 2) { p.peak = 0; return p; }
  ta_mask nonpeak = p.low | p.mid, performance = p.mid | p.peak;
  p.io = __builtin_popcountll(nonpeak) >= 2 ? nonpeak : 0;
  p.maint = __builtin_popcountll(p.low) >= 2 ? p.low : p.io;
  p.game = __builtin_popcountll(performance) >= 2 ? performance : 0;
  return p;
}

static int ta_numbered(const char *name, const char *stem) {
  size_t n = strlen(stem);
  if (strncmp(name, stem, n) || !name[n]) return 0;
  return strspn(name+n, "0123456789") == strlen(name+n);
}
static int ta_numbered_sep(const char *name, const char *stem) {
  size_t n = strlen(stem);
  if (strncmp(name, stem, n) || !name[n]) return 0;
  const char *p = name+n;
  if (*p == ' ' || *p == '_' || *p == '-') p++;
  return *p && strspn(p, "0123456789") == strlen(p);
}

/* 识别职责而非应用品牌。精确名（含已知的 comm 截断形式）优先于编号族。
 * 无通用线程池兜底，主逻辑、音视频、Binder 和未知线程一律留给系统。 */
struct ta_signature {
  const char *stem;
  enum ta_role role;
  enum { TA_EXACT, TA_DIGITS, TA_OPTIONAL_INDEX } suffix;
};
static enum ta_role ta_role_for(const char *name, int leader, long nice, unsigned policy, int game) {
  if (!name || !*name || leader || nice < 0 || (policy != 0 && policy != 3)) return TA_SYSTEM;
  static const struct ta_signature daily[] = {
    {"Profile Saver",TA_MAINT,TA_EXACT}, {"Jit thread pool",TA_MAINT,TA_EXACT},
    {"FinalizerDaemon",TA_MAINT,TA_EXACT}, {"HeapTaskDaemon",TA_MAINT,TA_EXACT},
    {"ReferenceQueueD",TA_MAINT,TA_EXACT}, {"CleanupReferenc",TA_MAINT,TA_EXACT},
    {"FileObserver",TA_MAINT,TA_EXACT}, {"PerfettoHprof",TA_MAINT,TA_EXACT},
    {"queued-work-loo",TA_IO,TA_EXACT}, {"SharedPreferenc",TA_IO,TA_EXACT},
    {"OkHttp DiskLruC",TA_IO,TA_EXACT}, {"DiskLruCache",TA_IO,TA_EXACT},
    {"glide-disk-cach",TA_IO,TA_EXACT}, {"Chrome_FileThre",TA_IO,TA_EXACT},
    {"Chrome_CacheThr",TA_IO,TA_EXACT}, {"CookieMonster",TA_IO,TA_EXACT},
    {"RoomDatabase",TA_IO,TA_EXACT}, {"AsyncDiskWrite",TA_IO,TA_EXACT},
    {"SQLiteLog",TA_IO,TA_EXACT}, {"queued-work",TA_IO,TA_EXACT},
    {"DiskCacheWrite",TA_IO,TA_EXACT}, {"SharedPreferencesImpl-load",TA_IO,TA_EXACT},
    {"arch_disk_io_",TA_IO,TA_DIGITS}, {"WM.task-",TA_IO,TA_DIGITS},
    {"disk-cache-",TA_IO,TA_DIGITS}, {"Room-IO-",TA_IO,TA_DIGITS},
    {"DiskWriter",TA_IO,TA_OPTIONAL_INDEX}, {"FileWriter",TA_IO,TA_OPTIONAL_INDEX}
  };
  static const struct ta_signature play[] = {
    {"UnityGfxDeviceW",TA_GAME_RENDER,TA_EXACT}, {"UnityGfxRenderS",TA_GAME_RENDER,TA_EXACT},
    {"UnityGfxDeviceWorker",TA_GAME_RENDER,TA_OPTIONAL_INDEX},
    {"RenderingThread",TA_GAME_RENDER,TA_OPTIONAL_INDEX}, {"RHIThread",TA_GAME_RENDER,TA_OPTIONAL_INDEX},
    {"RenderThread",TA_GAME_RENDER,TA_OPTIONAL_INDEX}, {"Render Thread",TA_GAME_RENDER,TA_OPTIONAL_INDEX},
    {"GLThread",TA_GAME_RENDER,TA_OPTIONAL_INDEX}, {"Job.Worker",TA_GAME_WORK,TA_OPTIONAL_INDEX},
    {"Job.worker",TA_GAME_WORK,TA_OPTIONAL_INDEX}, {"TaskGraphNP",TA_GAME_WORK,TA_OPTIONAL_INDEX},
    {"TaskGraphBP",TA_GAME_WORK,TA_OPTIONAL_INDEX}
  };
  const struct ta_signature *rules = game ? play : daily;
  size_t count = game ? sizeof play/sizeof *play : sizeof daily/sizeof *daily;
  for (size_t i=0; i<count; i++)
    if (rules[i].suffix != TA_DIGITS && !strcmp(name,rules[i].stem)) return rules[i].role;
  for (size_t i=0; i<count; i++) {
    const struct ta_signature *r = &rules[i];
    if ((r->suffix == TA_DIGITS && ta_numbered(name,r->stem)) ||
        (r->suffix == TA_OPTIONAL_INDEX && ta_numbered_sep(name,r->stem))) return r->role;
  }
  return TA_SYSTEM;
}
static enum ta_role ta_game_role_of(const char *name, int leader, long nice, unsigned policy) {
  return ta_role_for(name,leader,nice,policy,1);
}
#ifdef SF_TEST
static enum ta_role ta_role_of(const char *name, int leader, long nice, unsigned policy) {
  return ta_role_for(name,leader,nice,policy,0);
}
#endif

/* 手动组不足两核不擅自换组；自动维护才允许退到非峰值区。 */
static ta_mask ta_zone(struct ta_plan p, enum ta_role role, int mode) {
  if (mode != 0 && mode != 1) return 0;
  ta_mask m = 0;
  switch (role) {
    case TA_MAINT: m = mode ? p.io : p.maint; break;
    case TA_IO: m = mode ? p.low : p.io; break;
    case TA_GAME_RENDER: m = mode ? p.peak : p.game; break;
    case TA_GAME_WORK: m = mode ? p.mid : p.io; break;
    default: break;
  }
  return __builtin_popcountll(m) >= 2 ? m : 0;
}
static ta_mask ta_target(struct ta_plan p, ta_mask zone, ta_mask allowed, ta_mask before) {
  if (!before || before != (allowed & p.online)) return 0;
  ta_mask m = before & zone;
  return m != before && __builtin_popcountll(m) >= 2 ? m : 0;
}

struct ta_stat {
  char name[32];
  unsigned long long start, ticks;
  long nice;
  unsigned policy;
};
/* comm 内可以有空格或右括号，不能从行首按空格数列。 */
static int ta_parse_stat(const char *line, int tid, struct ta_stat *out) {
  const char *a = strchr(line, '('), *b = strrchr(line, ')');
  char *end;
  if (!a || !b || b <= a+1 || (size_t)(b-a-1) >= sizeof out->name ||
      !isdigit((unsigned char)*line) || strtol(line,&end,10) != tid || *end!=' ' || end+1!=a ||
      b[1]!=' ' || !b[2] || b[3]!=' ') return 0;
  memcpy(out->name,a+1,b-a-1);
  out->name[b-a-1]=0;
  const char *s = b+4;
  unsigned long long user = 0, sys = 0;
  for (int col=4; col<=41; col++) {
    if (col==14 || col==15 || col==19 || col==22 || col==41) {
      errno=0;
      if (col==19) out->nice=strtol(s,&end,10);
      else {
        if (!isdigit((unsigned char)*s)) return 0;
        unsigned long long v=strtoull(s,&end,10);
        if (col==14) user=v;
        if (col==15) sys=v;
        if (col==22) out->start=v;
        if (col==41) {
          if (v>0xffffffffU) return 0;
          out->policy=(unsigned)v;
        }
      }
      if (errno || s==end || (*end!=' ' && *end)) return 0;
    }
    if (col==41) break;
    s=strchr(s,' ');
    if (!s || !*++s) return 0;
  }
  out->ticks=user+sys;
  return out->start && out->ticks>=user;
}

/* 进入、保持分开。排队消耗预算，却不能冒充图形线程实际执行。 */
static int ta_load_ok(enum ta_role role, int owned, uint64_t run, uint64_t wait, uint64_t span) {
  if (!span || run>span || wait>span-run) return 0;
  unsigned high;
  switch (role) {
    case TA_MAINT: high=owned ? 9 : 4; break;
    case TA_IO: high=owned ? 15 : 7; break;
    case TA_GAME_WORK: high=owned ? 8 : 3; break;
    case TA_GAME_RENDER:
      if (run*100 < span*(owned ? 4 : 8)) return 0;
      high=owned ? 80 : 65; break;
    default: return 0;
  }
  return (run+wait)*100 <= span*high;
}
struct ta_demand { uint64_t run, wait, span; };
static struct ta_demand ta_tick_demand(uint64_t from,uint64_t to,long dt,long hz) {
  if (dt<800 || dt>15000 || hz<=0 || hz>100000 || to<from || to-from>(uint64_t)dt*hz/1000)
    return (struct ta_demand){0};
  return (struct ta_demand){(to-from)*1000,0,(uint64_t)dt*hz};
}
struct ta_runtime { uint64_t run, wait; int valid; };
static struct ta_runtime ta_parse_runtime(const char *s) {
  uint64_t col[3];
  for (int i=0;i<3;i++) {
    s+=strspn(s," \t");
    char *end;
    if (!isdigit((unsigned char)*s)) return (struct ta_runtime){0};
    errno=0; col[i]=strtoull(s,&end,10);
    if (errno || (*end && *end!=' ' && *end!='\t')) return (struct ta_runtime){0};
    s=end;
  }
  if (s[strspn(s," \t")] || !col[0] || !col[2]) return (struct ta_runtime){0};
  return (struct ta_runtime){col[0],col[1],1};
}
static struct ta_demand ta_delta(struct ta_runtime old,struct ta_runtime cur,
                                 uint64_t ticks0,uint64_t ticks1,long dt,long hz) {
  if (dt<800 || dt>15000 || ticks1<ticks0) return (struct ta_demand){0};
  if (!old.valid || !cur.valid) return ta_tick_demand(ticks0,ticks1,dt,hz);
  if (cur.run<old.run || cur.wait<old.wait) return (struct ta_demand){0};
  if (cur.run==old.run && ticks1!=ticks0) {
    if (cur.wait!=old.wait) return (struct ta_demand){0};
    return ta_tick_demand(ticks0,ticks1,dt,hz);
  }
  return (struct ta_demand){cur.run-old.run,cur.wait-old.wait,(uint64_t)dt*1000000};
}
static unsigned ta_cost(struct ta_demand d) {
  if (!d.span || d.run>d.span || d.wait>d.span-d.run) return 1001;
  unsigned cost=(unsigned)(((d.run+d.wait)*1000+d.span-1)/d.span);
  return cost<10 ? 10 : cost;
}
#ifdef SF_TEST
static int ta_light(enum ta_role role,int owned,uint64_t from,uint64_t to,long dt,long hz) {
  struct ta_demand d=ta_tick_demand(from,to,dt,hz);
  return ta_load_ok(role,owned,d.run,d.wait,d.span);
}
static int ta_runtime_ok(enum ta_role role,int owned,struct ta_runtime old,struct ta_runtime cur,
                         uint64_t t0,uint64_t t1,long dt,long hz) {
  struct ta_demand d=ta_delta(old,cur,t0,t1,dt,hz);
  return ta_load_ok(role,owned,d.run,d.wait,d.span);
}
#endif
#endif
