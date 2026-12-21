/* Build with a C11 compiler. No /proc, Android device or syscalls required. */
#include "re_thread_policy.h"
#include <assert.h>
#include <stdio.h>

static ta_mask move_bits(ta_mask a, const unsigned *id, unsigned n) {
  ta_mask b = 0;
  for (unsigned i = 0; i < n; ++i) if (a & TA_BIT(i)) b |= TA_BIT(id[i]);
  return b;
}

static void topology(void) {
  /* Two low, four intermediate across two bands, and two peak. No vendor names. */
  const long ranks[] = {360,365,560,575,805,810,990,1000};
  unsigned n = sizeof ranks / sizeof *ranks;
  for (unsigned rotation=0; rotation<64; ++rotation) {
    unsigned id[8]; long score[TA_CPUS] = {0};
    for (unsigned i=0; i<n; ++i) { id[i]=(rotation+13*i)%64; score[id[i]]=ranks[i]; }
    ta_mask all=move_bits(255,id,n), low=move_bits(3,id,n), mid=move_bits(60,id,n), peak=move_bits(192,id,n);
    struct ta_plan p=ta_choose(all,score);
    assert(p.low==low && p.mid==mid && p.peak==peak && p.io==(low|mid));
    assert(ta_zone(p,TA_GAME_RENDER,0)==(mid|peak) && ta_zone(p,TA_GAME_RENDER,1)==peak);
    assert(ta_zone(p,TA_GAME_WORK,1)==mid && ta_zone(p,TA_IO,1)==low);
    assert(ta_zone(p,TA_SYSTEM,0)==0 && ta_zone(p,TA_GAME_RENDER,2)==0);
    for (unsigned bits=0; bits<256; ++bits) {
      ta_mask allowed=move_bits(bits,id,n);
      for(int role=TA_MAINT; role<=TA_GAME_WORK; ++role) for (int mode=0; mode<=2; ++mode) {
        ta_mask goal=ta_target(p,ta_zone(p,(enum ta_role)role,mode),allowed,allowed);
        assert(!goal || (re_pool(goal) && !(goal & ~allowed) && goal != allowed));
        assert(!ta_target(p,all,allowed,allowed));
        if (allowed!=all) assert(!ta_target(p,p.maint,all,allowed));
      }
    }
  }
  long single[64]={400,405,410,1000};
  assert(!ta_choose(15,single).game); /* near-equal low band, one peak CPU */
  single[2]=0;
  assert(!ta_choose(15,single).maint && !ta_choose(15,single).game);
  assert(!ta_choose(7,NULL).peak && !ta_choose(0,single).online);
}

static void measurements(void) {
  const struct ta_runtime one=ta_parse_runtime("1000000 10000 90"), two=ta_parse_runtime("2000000 1000000 91");
  assert(one.valid && two.valid);
  assert(!ta_parse_runtime(NULL).valid && !ta_parse_runtime("1 0 1 junk").valid);
  assert(!ta_parse_runtime("18446744073709551616 0 1").valid);
  assert(ta_runtime_ok(TA_IO,0,one,two,10,11,1000,100));
  assert(!ta_runtime_ok(TA_IO,0,two,one,10,11,1000,100));
  assert(ta_light(TA_GAME_RENDER,0,100,108,1000,100));
  assert(!ta_light(TA_GAME_RENDER,0,100,107,1000,100));
  assert(!ta_light(TA_GAME_WORK,0,100,100,15001,100));
  uint64_t span=UINT64_MAX;
  uint64_t cap=(span/100)*7 + (span%100)*7/100;
  assert(ta_load_ok(TA_IO,0,cap,0,span));
  assert(!ta_load_ok(TA_IO,0,cap,1,span));
  assert(!ta_load_ok(TA_IO,0,1,UINT64_MAX,span));
  assert(!ta_load_ok(TA_SYSTEM,1,0,0,100));
}

int main(void) {
  assert(ta_cpulist("0-63")==~0ULL && ta_cpulist("63")==TA_BIT(63));
  assert(!ta_cpulist("0,64") && !ta_cpulist("1-2,2") && !ta_cpulist("63-") && !ta_cpulist(NULL));
  assert(ta_numbered("policy43","policy") && !ta_numbered("policy4x","policy"));
  assert(ta_role_of("arch_disk_io_2",0,0,0)==TA_IO && !ta_role_of("arch_disk_io_2x",0,0,0));
  assert(ta_game_role_of("RenderThread-4",0,0,0)==TA_GAME_RENDER && !ta_game_role_of("RenderThread-",0,0,0));
  assert(!ta_game_role_of("UnityMain",0,0,0) && !ta_role_of("RenderThread",0,0,0));
  assert(!ta_game_role_of("RenderThread",1,0,0) && !ta_game_role_of("TaskGraphNP",0,-1,0));
  assert(!ta_game_role_of("RHIThread",0,0,6));
  topology(); measurements();
  puts("PASS: 64 CPU-ID permutations x 256 allowed masks, role contracts, counters and fallback");
  return 0;
}
