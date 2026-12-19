/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
#define SF_WALT_FIXTURE 1
#define main baseline_test_main
#include "socfreqd.c"
#undef main
#include <assert.h>
#define MAXF TMP_RUN "/scaling_max_freq"
#define MINF TMP_RUN "/scaling_min_freq"
#define GPUF TMP_RUN "/max_gpu"
#define GOVF TMP_RUN "/scaling_governor"
static void put(const char *p,const char *s){assert(!write_text_file(p,s));}
static unsigned mode(const char *p){struct stat st;assert(!stat(p,&st));return st.st_mode&0777;}
int main(void){
  assert(!strncmp(TMP_RUN,"/data/local/tmp/",16));assert(!mkdir(TMP_RUN,0700));
  mkdir_p(SF_MODDIR);mkdir_p(RUN_DIR);
  cfg_text=strdup("STRATEGY=cap\nCPU_GOVERNOR=walt\nKERNEL_TUNE=2\nGPU_MIN_LOCK=1\nCPU_MIN_LOCK=1\nBIG_OFFLINE=1\nTHREAD_ALLOC=1\nTHREAD_ALLOC_GAME=1\nGOV_WALT_FOLLOW=1\nGPU_BOOST_OFF=1\n");
  load_cfg();assert(!cfg.kernel_tune && !cfg.governor[0] && !cfg.cpu_min_lock && !cfg.gpu_min_lock && !cfg.big_offline && !cfg.thread_alloc && !cfg.thread_alloc_game && !cfg.gov_walt_follow && !cfg.gpu_boost_off);
  g_npol=1;g_have_lock=1;g_screen_off=0;g_stop=0;strcpy(g_state,"normal");strcpy(g_fg,"com.example.test");
  struct policy *p=g_pol;*p=(struct policy){.hw_min=300000,.hw_max=3000000,.vendor_max=3000000,.cap=1600000,.tier=0};
  strcpy(p->dir,TMP_RUN);strcpy(p->name,"policy0");
  put(MAXF,"3000000\n");put(MINF,"600000\n");put(GOVF,"schedutil\n");put(GPUF,"1200000000\n");
  put(PERM_JOURNAL,MAXF " 0 0644\n");assert(!chmod(MAXF,0444));perms_restore();perms_reclaim_world_writable();
  assert(mode(MAXF)==0444 && !access(PERM_JOURNAL,F_OK));
  assert(cpu_cap_write(p,MAXF,3000000,1600000)<0 && read_num(MAXF)==3000000 && !g_cap_records_n);
  assert(mode(MAXF)==0444);assert(!chmod(MAXF,0666));perms_reclaim_world_writable();assert(mode(MAXF)==0666);
  p->cap_yield_until=0;put(MAXF,"1300000\n");assert(cpu_cap_write(p,MAXF,1300000,1600000)<0);assert(read_num(MAXF)==1300000);
  put(MAXF,"3000000\n");put(MINF,"1650000\n");assert(cpu_cap_write(p,MAXF,3000000,1600000)<0 && read_num(MAXF)==3000000);
  put(MINF,"600000\n");g_cpu_reacquire_at=mono_ms()+3000;
  assert(cpu_snapshot_busy(p,2400000,mono_ms()));
  long t=mono_ms();caps_patrol_ex(1,0);long elapsed=mono_ms()-t;
  sf_cpu_system_takeover();
  assert(read_num(MAXF)==3000000 && p->max_owned==0 && !g_cap_records_n);
  assert(!sf_walt_count && read_num(MINF)==600000 && mode(MAXF)==0666);
  char gov[32];assert(!read_file(GOVF,gov,sizeof gov) && !strcmp(gov,"schedutil"));
  g_gpu=(struct gpu){.ok=1,.max_hz=1200000000,.min_hz=160000000,.ntbl=3,.tbl={1200000000,660000000,160000000}};
  strcpy(g_gpu.max_node,GPUF);write_gpu(660000000);assert(read_num(GPUF)==660000000);
  caps_patrol_ex(1,3);assert(read_num(GPUF)==660000000 && cap_record_find(GPUF) && !sf_cpu_pending());
  strcpy(g_state,"game");strcpy(g_reason,"game");release_owned_caps(0);
  assert(read_num(MAXF)==3000000 && read_num(GPUF)==1200000000 && !g_cap_records_n);
  for(int i=0;i<2;i++) {
    strcpy(g_state,i?"full":"game");
    assert(cpu_cap_write(p,MAXF,3000000,1600000)<0);caps_patrol_ex(1,0);write_gpu(660000000);sf_walt_release();
    assert(read_num(MAXF)==3000000 && read_num(GPUF)==1200000000 && !g_cap_records_n);
  }
  strcpy(g_state,"normal");put(MAXF,"3000000\n");p->cap_check_at=0;
  assert(write_num(MINF,300000)<0 && write_num(MAXF,1500000)<0);
  assert(cap_apply_tracked(MAXF,3000000,3000000,1600000,1)==CAP_REJECTED);
  assert(cap_apply_tracked(MINF,600000,600000,400000,0)==CAP_REJECTED);
  for(int i=0;i<4;i++){
    cfg.strategy=i&1;g_screen_off=i>>1;caps_patrol_ex(1,3);
    assert(!g_cap_records_n && read_num(MAXF)==3000000 && read_num(MINF)==600000);
  }
  cfg.strategy=g_screen_off=0;
  assert(!chmod(MAXF,0644));assert(!unlink(PERM_JOURNAL));
  g_have_lock=0;g_npol=0;g_gpu=(struct gpu){0};
  ft_inputs();uint64_t stamp=cfg_stamp();assert(fas_begin(stamp) && fas.tune.observe && !fas_reserved);
  for(int i=0;i<40;i++){(void)ft_batch(i);assert(!fas.held && !g_cap_records_n && read_num(FT_MAX)==2000000);}
  #include "regular_test.h"
  printf("PASS cap-only: fixed first tick=%ldms; 0444,0666 preserved; non-WALT, lower external, pinned floor, GPU, game/full, 40 FAS batches\n",elapsed);
}
