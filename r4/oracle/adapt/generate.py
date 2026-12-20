#!/usr/bin/env python3
"""Generate disposable fixtures and a C runner under build/r4-adapt only."""
from __future__ import annotations

import sys
import hashlib
import json
import re
from pathlib import Path

CFG = ["psi", "psi_gain", "psi_step", "psi_hold", "psi_back", "th",
       "th_high", "th_low", "th_step", "th_max", "th_back", "chg",
       "chg_pct", "up_max", "down_max", "batt", "batt_low",
       "batt_low_cut", "batt_crit", "batt_crit_cut"]
DEFAULT = [1, 10, 5, 30, 15, 1, 75, 68, 5, 25, 20,
           1, 90, 15, 30, 1, 20, 5, 10, 10]
FROZEN_C_SHA256 = "6eb5f7a0e579010ee524d9c9747bb7799f741319f4cb7819798900fff01e1fd8"
FROZEN_H_SHA256 = "0700596cf606c981e4c17c41f2b297689213841c96518f4e13f73d0ecc62d006"
STATE = ["now", "stall", "base", "base_warm", "base_min", "base_frozen",
         "avg10x100", "have_psi", "psi_valid", "temp_m", "charging",
         "psi_steps", "th_steps", "chg_on", "chg_pct", "delta", "capacity",
         "batt_cut", "lend_until", "back_until", "cool_until"]


def csv(values):
    return ",".join(str(int(x)) for x in values)


def cfg(**changes):
    out = DEFAULT[:]
    for key, value in changes.items():
        out[CFG.index(key)] = value
    return out


def state(**changes):
    out = [0] * len(STATE)
    for key, value in changes.items():
        out[STATE.index(key)] = value
    return out


def c_source():
    return r'''#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
static long test_now;
static int test_clock(clockid_t, struct timespec *);
#define clock_gettime test_clock
#include "adapt.c"
#undef clock_gettime
static int test_clock(clockid_t id, struct timespec *ts) { (void)id; ts->tv_sec=test_now; ts->tv_nsec=0; return 0; }
static int num(const char *s) { return (int)strtol(s, 0, 10); }
static long lnum(const char *s) { return strtol(s, 0, 10); }
static int csv(const char *s, int *out, int n) {
  char b[4096]; char *save=0,*p; int i=0;
  if (strlen(s)>=sizeof b) return 0; strcpy(b,s);
  for (p=strtok_r(b,",",&save); p && i<n; p=strtok_r(0,",",&save)) out[i++]=num(p);
  return i==n && !p;
}
static void put(const char *p, const char *s) { FILE *f=fopen(p,"w"); if(!f){perror(p);exit(3);} fputs(s,f); fclose(f); }
static void rm(const char *p) { (void)remove(p); }
static void fixture(const char *r,long total,int avg,int t0,int t1,const char *status,int cap,int missing,int mode) {
  char p[1024], b[256];
  snprintf(p,sizeof p,"%s/proc-pressure-cpu",r);
  if(mode==1) rm(p); else if(mode==2) put(p,"malformed pressure\n");
  else { snprintf(b,sizeof b,"some avg10=%d.%02d avg60=0 total=%ld\n",avg/100,abs(avg)%100,total); put(p,b); }
  snprintf(p,sizeof p,"%s/status",r); put(p,status);
  snprintf(p,sizeof p,"%s/capacity",r); snprintf(b,sizeof b,"%d\n",cap); put(p,b);
  snprintf(p,sizeof p,"%s/thermal/thermal_zone0/type",r); put(p,"cpu-thermal\n");
  snprintf(p,sizeof p,"%s/thermal/thermal_zone1/type",r); put(p,"gpu-thermal\n");
  snprintf(p,sizeof p,"%s/thermal/thermal_zone2/type",r); put(p,"cpu-hw-trip-0\n");
  snprintf(p,sizeof p,"%s/thermal/thermal_zone3/type",r); put(p,"vbat\n");
  snprintf(p,sizeof p,"%s/thermal/thermal_zone0/temp",r);
  if(missing) rm(p); else { snprintf(b,sizeof b,"%d\n",t0); put(p,b); }
  snprintf(p,sizeof p,"%s/thermal/thermal_zone1/temp",r); snprintf(b,sizeof b,"%d\n",t1); put(p,b);
  snprintf(p,sizeof p,"%s/thermal/thermal_zone2/temp",r); put(p,"95000\n");
  snprintf(p,sizeof p,"%s/thermal/thermal_zone3/temp",r); put(p,"4091\n");
}
static void emit_state(const char *id,const char *api,int ret,const struct adapt *a) {
  int v[21]; _Static_assert(sizeof(v)==sizeof(*a),"state layout");
  memcpy(v,a,sizeof v); printf("%s|%s|%d|",id,api,ret);
  for(int i=0;i<21;i++) printf("%s%d",i?",":"",v[i]); putchar('\n');
}
static void emit_num(const char *id,const char *api,int ret,int v) { printf("%s|%s|%d|%d\n",id,api,ret,v); }
int main(int argc,char **argv) {
  if(argc!=2){fprintf(stderr,"usage: c_runner FIXTURE\n");return 2;}
  char p[1024]; snprintf(p,sizeof p,"%s/thermal",argv[1]); mkdir(argv[1],0777); mkdir(p,0777);
  for(int i=0;i<4;i++){snprintf(p,sizeof p,"%s/thermal/thermal_zone%d",argv[1],i);mkdir(p,0777);}
  snprintf(p,sizeof p,"%s/proc-pressure-cpu",argv[1]); setenv("SOCFREQ_PSI_PATH",p,1);
  snprintf(p,sizeof p,"%s/thermal",argv[1]); setenv("SOCFREQ_THERMAL_DIR",p,1);
  snprintf(p,sizeof p,"%s/status",argv[1]); setenv("SOCFREQ_BATT_PATH",p,1);
  snprintf(p,sizeof p,"%s/capacity",argv[1]); setenv("SOCFREQ_CAP_PATH",p,1);
  char line[16384];
  while(fgets(line,sizeof line,stdin)) {
    char *f[24]={0},*save=0,*p0; int n=0; line[strcspn(line,"\r\n")]=0;
    for(p0=strtok_r(line,"|",&save);p0&&n<24;p0=strtok_r(0,"|",&save))f[n++]=p0;
    if(n<3) continue;
    const char *kind=f[0],*id=f[1],*api=f[2];
    if(!strcmp(kind,"INIT")){adapt_init();struct adapt a;adapt_snapshot(&a);emit_state(id,api,0,&a);continue;}
    if(!strcmp(kind,"RESET")){adapt_reset();struct adapt a;adapt_snapshot(&a);emit_state(id,api,0,&a);continue;}
    if(!strcmp(kind,"CANCEL")){adapt_cancel();struct adapt a;adapt_snapshot(&a);emit_state(id,api,0,&a);continue;}
    if(!strcmp(kind,"SNAPSHOT")){struct adapt a;adapt_snapshot(&a);emit_state(id,api,0,&a);continue;}
    if(!strcmp(kind,"GET")){printf("%s|%s|0|%d,%d,%d\n",id,api,adapt_batt_cut(),adapt_delta(),adapt_active());continue;}
    if(!strcmp(kind,"TYPE")){emit_num(id,api,0,thermal_type_ok(f[3]));continue;}
    if(!strcmp(kind,"BATT")){int c[20];if(!csv(f[5],c,20))return 5;emit_num(id,api,0,batt_cut_pct(num(f[3]),num(f[4]),(const struct adapt_cfg *)c));continue;}
    if(!strcmp(kind,"APPLY")){int c[20],v[21];if(!csv(f[3],c,20)||!csv(f[4],v,21))return 6;struct adapt a;memcpy(&a,v,sizeof a);const struct adapt_cfg *q=(const struct adapt_cfg *)c;
      if(!strcmp(api,"adapt_apply"))adapt_apply(&a,q,num(f[5]),num(f[6]),num(f[7]),num(f[8]),num(f[9]));
      else if(!strcmp(api,"adapt_apply_gated"))adapt_apply_gated(&a,q,num(f[5]),num(f[6]),num(f[7]),num(f[8]),num(f[9]),num(f[10]));
      else if(!strcmp(api,"adapt_apply_cap"))adapt_apply_cap(&a,q,num(f[5]),num(f[6]),num(f[7]),num(f[8]),num(f[9]),num(f[10]),num(f[11]));
      else return 7; emit_state(id,api,0,&a);continue; }
    if(!strcmp(kind,"TICK")){int c[20];if(!csv(f[3],c,20))return 8;const struct adapt_cfg *q=(const struct adapt_cfg *)c;int now=num(f[4]),dt=num(f[5]),allow=num(f[6]),adv=1,interval=0,b;
      if(!strcmp(api,"adapt_tick"))b=7;else if(!strcmp(api,"adapt_tick_ex")){adv=num(f[7]);b=8;}else{adv=num(f[7]);interval=num(f[8]);b=9;}
      test_now=now;fixture(argv[1],lnum(f[b]),num(f[b+1]),num(f[b+2]),num(f[b+3]),f[b+4],num(f[b+5]),num(f[b+6]),num(f[b+7]));
      int ret=!strcmp(api,"adapt_tick")?adapt_tick(q,dt,allow):!strcmp(api,"adapt_tick_ex")?adapt_tick_ex(q,dt,allow,adv):adapt_tick_cadence(q,dt,allow,adv,interval);
      struct adapt a;adapt_snapshot(&a);emit_state(id,api,ret,&a);continue; }
    if(!strcmp(kind,"SCREEN")){int c[20];if(!csv(f[3],c,20))return 9;test_now=num(f[4]);fixture(argv[1],0,0,num(f[6]),num(f[7]),"Not charging",50,num(f[8]),0);int ret=adapt_screen_off_tick((const struct adapt_cfg *)c,num(f[5]));struct adapt a;adapt_snapshot(&a);emit_state(id,api,ret,&a);continue;}
    fprintf(stderr,"unknown kind %s\n",kind);return 10;
  }
  return 0;
}
'''


def rows():
    out = []
    serial = 0

    def add(kind, api, *fields):
        nonlocal serial
        serial += 1
        if kind == 'TICK':
            count = {'adapt_tick': 12, 'adapt_tick_ex': 13, 'adapt_tick_cadence': 14}[api]
            if len(fields) != count or not isinstance(fields[-4], str):
                raise ValueError((api, fields))
        out.append("|".join([kind, f"case-{serial:04d}", api] + [str(x) for x in fields]))

    add("INIT", "adapt_init")
    for typ in ["CPU-THERMAL", "gpu-junction", "soc_hot", "CPU-HW-TRIP-0", "vbat", "ambient"]:
        add("TYPE", "thermal_type_ok", typ)
    profiles = [cfg(), cfg(psi=0, th=0, chg=0, batt=0),
                cfg(psi_gain=3, psi_step=5, th_max=4, th_step=5),
                cfg(psi_gain=30, th_max=60, down_max=0, up_max=0),
                cfg(psi_step=0, th_step=0)]
    for pi, c in enumerate(profiles):
        for cap in [-1, 0, 1, 9, 10, 19, 20, 21, 99, 100]:
            for charge in [0, 1, 2]:
                add("BATT", "batt_cut_pct", cap, charge, csv(c))
    c = cfg()
    direct = [
        ("adapt_apply", state(), 10, 74000, 0, -1, 50, 5, 1),
        ("adapt_apply", state(base_warm=1, base_min=50), 10, 74000, 0, -1, 55, 5, 1),
        ("adapt_apply", state(base=10, psi_steps=1, lend_until=100, back_until=80), 100, 68000, 0, -1, 110, 5, 1),
        ("adapt_apply", state(base=10, psi_steps=2, lend_until=100, back_until=80), 0, 60000, 0, -1, 120, 20, 1),
        ("adapt_apply", state(base=10, th_steps=2, temp_m=90000), 900, 95000, 0, -1, 130, 5, 1),
        ("adapt_apply_gated", state(base=10, base_warm=2, base_min=10), 500, 50000, 0, -1, 140, 5, 0),
        ("adapt_apply_gated", state(base=10, psi_steps=1, lend_until=100), -1, 50000, 0, -1, 150, 5, 1),
        ("adapt_apply_cap", state(base=10), 500, 50000, 0, 9, 160, 5, 1),
        ("adapt_apply_cap", state(base=10), 500, 50000, 1, 9, 170, 5, 1),
        ("adapt_apply_cap", state(base=10, th_steps=1), 0, 75000, 0, 9, 180, 5, 1),
        ("adapt_apply_cap", state(base=10, th_steps=3), 0, 67000, 0, 9, 200, 20, 1),
        ("adapt_apply_cap", state(base=10, psi_steps=1, th_steps=2, batt_cut=7), 500, 0, 0, 50, 220, 5, 1),
        ("adapt_apply_cap", state(base=1, base_warm=2, base_min=1), 1000, 200000, 0, 50, 230, 1, 1),
        ("adapt_apply_cap", state(base=10, psi_steps=1), 50, 69000, 0, 50, 240, 5, 1),
        ("adapt_apply_cap", state(base=10, psi_steps=2, lend_until=10, back_until=0), 0, 50000, 0, 50, 20, 10, 1),
    ]
    for api, av, stall, temp, charge, cap, now, dt, allow in direct:
        fields = [csv(c), csv(av), stall, temp, charge]
        if api == "adapt_apply": fields += [now, dt]
        elif api == "adapt_apply_gated": fields += [now, dt, allow]
        else: fields += [cap, now, dt, allow]
        add("APPLY", api, *fields)
    add("RESET", "adapt_reset")
    ticks = [
        ("adapt_tick", c, 10, 5, 1, 1000, 10, 47000, 51000, "Not charging", 50, 0, 0),
        ("adapt_tick", c, 15, 5, 1, 6000, 12, 47000, 51000, "Not charging", 50, 0, 0),
        ("adapt_tick", c, 20, 5, 1, 26000, 90, 94000, 96000, "Charging", 19, 0, 0),
    ]
    for api, cc, now, dt, allow, total, avg, t0, t1, status, cap, missing, mode in ticks:
        add("TICK", api, csv(cc), now, dt, allow, total, avg, t0, t1, status, cap, missing, mode)
    add("TICK", "adapt_tick_ex", csv(c), 25, 5, 1, 0, 300, 0, 47000, 51000, "Not charging", 19, 0, 0)
    add("TICK", "adapt_tick_ex", csv(c), 30, 5, 1, 1, 9000, 300, 47000, 51000, "Not charging", 19, 0, 0)
    add("TICK", "adapt_tick_ex", csv(c), 35, 5, 0, 1, 15000, 400, 47000, 51000, "Full", 80, 0, 0)
    add("TICK", "adapt_tick_cadence", csv(c), 40, 5, 1, 1, 10, 20000, 500, 47000, 51000, "Not charging", 50, 0, 0)
    add("TICK", "adapt_tick_cadence", csv(c), 45, 5, 1, 1, 10, 25000, 600, 25000, 26000, "Not charging", 50, 0, 0)
    add("TICK", "adapt_tick_cadence", csv(c), 50, 5, 1, 1, 10, 30000, 700, 25000, 26000, "Not charging", 50, 1, 0)
    add("TICK", "adapt_tick_cadence", csv(c), 55, 5, 1, 1, 10, 35000, 800, 0, 0, "Not charging", 50, 0, 1)
    add("SCREEN", "adapt_screen_off_tick", csv(c), 60, 5, 95000, 91000, 0)
    for api in ["adapt_batt_cut", "adapt_delta", "adapt_active"]: add("GET", api)
    add("SNAPSHOT", "adapt_snapshot")
    add("CANCEL", "adapt_cancel")
    for api in ["adapt_batt_cut", "adapt_delta", "adapt_active"]: add("GET", api)
    add("RESET", "adapt_reset")
    add("SNAPSHOT", "adapt_snapshot")
    for i, temp in enumerate([-1, 0, 67999, 68000, 68001, 74999, 75000, 75001, 200000]):
        for j, stall in enumerate([-1, 0, 1, 10, 30, 50, 120, 1000]):
            av = state(now=100+i, base=10, base_warm=2, base_min=10,
                       psi_steps=(i+j)%3, th_steps=(i+j)%4,
                       lend_until=100, back_until=85, cool_until=100)
            add("APPLY", "adapt_apply_cap", csv(c), csv(av), stall, temp,
                j%3, 50-j, 101+i, 5+j%4, j%2)
    return out


def main():
    if len(sys.argv) != 5 or sys.argv[1] != "--root" or sys.argv[3] != "--build":
        raise SystemExit("usage: generate.py --root ROOT --build BUILD")
    root, build = Path(sys.argv[2]).resolve(), Path(sys.argv[4]).resolve()
    if hashlib.sha256((root / "src/adapt.c").read_bytes()).hexdigest() != FROZEN_C_SHA256:
        raise SystemExit("src/adapt.c differs from frozen oracle; refusing to generate")
    if hashlib.sha256((root / "src/adapt.h").read_bytes()).hexdigest() != FROZEN_H_SHA256:
        raise SystemExit("src/adapt.h differs from frozen ABI; refusing to generate")
    build.mkdir(parents=True, exist_ok=True)
    data = rows()
    (build / "c_runner.c").write_text(c_source(), encoding="utf-8")
    (build / "cases.tsv").write_text("\n".join(data) + "\n", encoding="utf-8")
    header = (root / "src/adapt.h").read_text(encoding="utf-8")
    exports = []
    for match in re.finditer(r"^\s*(?:int|void)\s+(adapt_[A-Za-z0-9_]+|batt_cut_pct|thermal_type_ok)\s*\(", header, re.M):
        if match.group(1) not in exports:
            exports.append(match.group(1))
    manifest = {"source": str(root / "src/adapt.c"), "header": str(root / "src/adapt.h"),
                "source_sha256": hashlib.sha256((root / "src/adapt.c").read_bytes()).hexdigest(),
                "header_sha256": hashlib.sha256((root / "src/adapt.h").read_bytes()).hexdigest(),
                "cases": len(data), "exports": exports}
    (build / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
