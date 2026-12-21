# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Isolate C device effects without forking a worker or changing the oracle."""
from hashlib import sha256
from pathlib import Path
import re, runpy, shutil
from decisions import adapter, locate

SRC=Path('src')
DEST=Path('build/wired')


def lifecycle(text):
    # Locked slices preserve the order of side effects, including signal / pause
    # handling. Any upstream change requires an explicit adapter review.
    if sha256(text.encode()).hexdigest()!='daf751e7c337e00b809485e5dd43a8f840b5eac63f07027ef0d152e240931a7b':
        raise ValueError('socfreqd.c drift: review lifecycle, policy and ABI')
    src=text.splitlines(keepends=True)
    def part(a,b):return ''.join(src[a-1:b])
    prefix=part(1,10726)
    cli=part(10729,10730)+part(10732,10777)+part(10782,10787)+part(10796,11170)
    boot=part(11171,11258)+part(11264,11265)
    begin=part(11269,11290).replace('break;', 'return 1;')
    begin=begin.replace('struct ai_app_cap ai_prev =','ai_prev =').replace('int fast_wake=', 'fast_wake=')
    begin=begin.replace('int old_screen_policy=cfg.screen_policy, old_strategy=', 'old_screen_policy=cfg.screen_policy; old_strategy=')
    begin=begin.replace('int cfg_changed =', 'cfg_changed =')
    failed=part(11292,11304).replace('++cfg_retry>=3','phase!=0').replace('cfg_retry==3','phase==1').replace('cfg_retry<3','phase==0')
    reloaded=part(11307,11307).replace('cfg_retry>=3','recovering')+part(11309,11315)
    panel=part(11316,11396).replace('continue;', 'return 1;')
    sample=(part(11397,11426)+part(11428,11439))
    for name in ('fg_rc','game','held_game'):sample=sample.replace('int '+name+' =',name+' =')
    grace=part(11441,11461).replace('continue;', 'return 1;')
    game_body=part(11464,11494)
    daily=part(11497,11779).replace('continue;', 'return;')
    finish=part(11782,11783)
    # Token substitution is restricted to identifiers, excluding comments and literals.
    def scoped(b):
        names={k:'ctx->'+k for k in 'missing_since ad_last seen daily_refresh cfg_changed adapt_changed fast_wake old_screen_policy old_strategy fg_rc game held_game ai_prev fg'.split()}
        return re.sub(r'/\*.*?\*/|//[^\n]*|"(?:[^"\\]|\\.)*"|\b\w+\b',lambda m:names.get(m[0],m[0]),b,flags=re.S)
    defs='''
#include <stddef.h>
#include <limits.h>
struct sf_cycle {
  long missing_since, ad_last;
  uint64_t seen;
  int daily_refresh, cfg_changed, adapt_changed, fast_wake, old_screen_policy, old_strategy;
  int fg_rc, game, held_game;
  struct ai_app_cap ai_prev;
  char fg[PKG_LEN];
};
_Static_assert(sizeof(struct sf_cycle)==320 && offsetof(struct sf_cycle,fg)==63 &&
               sizeof(struct ai_app_cap)==3 && PKG_LEN==256, "Rust Cycle ABI mismatch");
void sf_load_overrides(void){ovr_load();}
const char *sf_version_text(void){return SF_VERSION;}
const char *sf_status_path(void){return STATUS_FILE;}
int sf_stopping(void){return g_stop;}
uint64_t sf_stamp(void){return cfg_loaded_stamp;}
'''
    def fn(sig,body,ret=''):
        return sig+' {\n'+body+'\n'+ret+'\n}\n'
    return prefix+defs+fn('int sf_cli(int argc, char **argv)',cli,'return INT_MIN;')+fn('int sf_boot(void)',boot,'return 2;')+''.join(
        fn(sig+'(struct sf_cycle *ctx'+ex+')',scoped(body),ret) for sig,body,ex,ret in [
            ('int sf_begin',begin,'','return 0;'),('void sf_failed',failed,', int phase',''),
            ('void sf_reloaded',reloaded,', int recovering',''),('int sf_screen',panel,'','return 0;'),
            ('void sf_sample',sample,'',''),('int sf_grace',grace,'','return 0;'),
            ('void sf_game',game_body,'',''),('void sf_daily',daily,'','')]
    )+fn('void sf_finish(void)',finish)+'#endif /* !SF_TEST */\n'


def opp(text):
    def replace(name, body):
        nonlocal text
        h,_,_,_,end=locate(text,name)
        text=text[:h.end()]+'\n'+body+'\n}'+text[end:]
    decl='''
extern long rs_table(const char *,long,long,int);
extern long rs_gap(const char *,long,int);
extern long rs_gpu(const long *,const int *,int,long,long,long,int);
_Static_assert(MAX_NODE==64 && sizeof(long)==8,"table ABI");
struct sf_gpu_in {
  int app,strategy,fixed,global,off,cat,fsm,steps,step,battery,cut,high,temp,protect,charging,charge_pct;
};
struct sf_gpu_out { int base,d; };
extern struct sf_gpu_out rs_gpu_target(struct sf_gpu_in);
'''
    text=text.replace('static long snap_best_from_list(',decl+'static long snap_best_from_list(',1)
    replace('snap_best_from_list','  return rs_table(list,want,0,0);')
    replace('snap_freq_near','''  if (want <= 0) return 0;
  if (p->hw_max>0 && want>=p->hw_max) return p->hw_max;
  char b[4096], path[224]; long best=0;
  for (int pass=0;pass<2;pass++) {
    snprintf(path,sizeof path,"%s/scaling_%sfrequencies",p->dir,pass?"boost_":"available_");
    if(!read_file(path,b,sizeof b)) best=rs_table(b,want,best,1);
  }
  return best>0?best:want;''')
    replace('freq_gap_down','''  if(gap<1 || from<=0) return 0;
  char b[4096],path[224];
  snprintf(path,sizeof path,"%s/scaling_available_frequencies",p->dir);
  if(read_file(path,b,sizeof b)) return -1;
  return rs_gap(b,from,gap);''')
    for op,(name,query) in enumerate([('gpu_snap','pct'),('gpu_pwr_for','hz'),('gpu_ged_idx_for','hz'),('gpu_ged_freq_of','idx')]):
        replace(name,f'  return rs_gpu(g_gpu.tbl,g_gpu.opidx,g_gpu.ntbl,g_gpu.max_hz,g_gpu.min_hz,{query},{op});')
    h,_,_,_,_=locate(text,'gpu_target')
    rest=text.index('  g_gpu.requested =', h.end())
    text=text[:h.end()]+'''
  struct adapt a;
  adapt_snapshot(&a);
  int fsm=0;
  if(cfg.strategy==1) fsm=cfg.fsm_gpu[g_sm.fsm]>0 ? cfg.fsm_gpu[g_sm.fsm] : kSmartGpuPct[g_sm.fsm];
  struct sf_gpu_out v=rs_gpu_target((struct sf_gpu_in){
    g_app_gpu,cfg.strategy,cfg.ai_fixed_gpu,cfg.gpu_pct,g_screen_off,g_cat_gpu_cur,fsm,
    a.th_steps,cfg.ad.th_step,cfg.auto_batt,a.batt_cut,cfg.ad.th_high,a.temp_m,cfg.th_protect,
    a.chg_on,a.chg_pct});
  int base=v.base,d=v.d;
'''+text[rest:]
    return text


def foreground(root):
    p=root/'socfreqd.c'
    s=p.read_text()
    for name,expr in {
        'grab_pkg_relaxed':'rs_grab_pkg(line,out,0)', 'grab_pkg':'rs_grab_pkg(line,out,1)',
        'focus_aux':'rs_pkg_check(p,1)', 'is_game_overlay':'rs_pkg_check(p,3)',
        'fg_launcher':'rs_pkg_check(p,2)', 'fg_valid_pkg':'rs_pkg_check(p,0)',
        'pkg_base_eq':'rs_pkg_equal(a,b)',
        'game_grace_left':'rs_grace(since,now,grace,confirmed_exit)',
        'batt_current_ma':'rs_current(raw,unit_ma,0,0)',
        'batt_current_ma_auto':'rs_current(raw,unit_ma,auto_unit,1)',
        'idle_step':'rs_idle(ema,hold,ma,valid,idle_ma,hold_cycle,wake_delta)',
    }.items():
        h,_,_,_,end=locate(s,name)
        s=s[:h.end()]+'\n  return '+expr+';\n}'+s[end:]
    p.write_text('''extern int rs_grab_pkg(const char *,char *,int);
extern int rs_pkg_check(const char *,int);
extern int rs_pkg_equal(const char *,const char *);
extern long rs_grace(long *,long,int,int);
extern long rs_current(long,int,int,int);
extern int rs_idle(long *,int *,long,int,int,int,int);
'''+s)
    p=root/'scan_camera.h'
    s=p.read_text(); h,_,_,_,end=locate(s,'scan_step')
    p.write_text(s[:h.start()]+'''_Static_assert(sizeof(struct scan_state)==40,"scan state ABI");
extern int rs_scan(struct scan_state *,int,long,int,long,int,int);
'''+h[0]+'\n  return rs_scan(&g_scan,app,now,event,at,active,assisted);\n}'+s[end:])


def wire():
    shutil.copytree(SRC,DEST)
    # The lifecycle split is pinned before any secondary rewrites.
    p=DEST/'socfreqd.c'
    p.write_text(opp(lifecycle(p.read_text())))
    adapter(DEST,None,wire=True)
    foreground(DEST)
    # RE3 thread_plan.h already uses the same placement code as the test fixture.
    runpy.run_path('rust/ci/node_io.py')['wire'](DEST)
    for unit in ['adaptive','frames','smart','config','ledger']:
        runpy.run_path('rust/'+unit+'/wire.py')['wire'](DEST)

if __name__=='__main__':wire()
