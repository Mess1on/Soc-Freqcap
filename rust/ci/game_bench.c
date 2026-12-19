/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
#define main sf_old_main
#include "socfreqd.c"
#undef main
#include <assert.h>
#include <stdint.h>
static char queries[2048][PKG_LEN+16];
static volatile unsigned total;
static __attribute__((noinline)) int linear(const char *q){
  for(int i=0;i<g_npkg;i++)if(pkg_base_eq(g_pkgs[i],q))return 1;
  return 0;
}
static __attribute__((noinline)) int active_game(const char *q){return is_game(q);}
static long stamp_ns(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1000000000L+t.tv_nsec;}
static long trial(int (*fn)(const char*),int rounds){
  long t=stamp_ns();unsigned hits=0;
  for(int n=0;n<rounds;n++) for(int j=0;j<2048;j++) hits+=fn(queries[(n*31+j)&2047]);
  total+=hits;return stamp_ns()-t;
}
static void group(const char *name){
  assert(g_npkg>0 && g_npkg<=512);
  for(int i=0;i<2048;i++){
    const char *p=g_pkgs[(i*313+17)%g_npkg];
    if(i%4==0)snprintf(queries[i],sizeof queries[i],"%s",p);
    else if(i%4==1)snprintf(queries[i],sizeof queries[i],"%s:renderer",p);
    else if(i%4==2)snprintf(queries[i],sizeof queries[i],"%s.extra",p);
    else snprintf(queries[i],sizeof queries[i],"org.fixture.%d",i);
    assert(linear(queries[i])==active_game(queries[i]));
  }
  for(int i=0;i<g_npkg;i++)assert(active_game(g_pkgs[i]));
  trial(linear,2);trial(active_game,2);
  for(int i=0;i<7;i++){
    long a,b;
    if(i%2){a=trial(linear,12);b=trial(active_game,12);}else{b=trial(active_game,12);a=trial(linear,12);}
    printf("%s %d %d %d %ld %ld\n",name,g_npkg,i,2048*12,a,b);
  }
}
int main(void){
  assert(!strncmp(GAME_LIST,"/data/local/tmp/",16));mkdir_p(SF_DATADIR);
  load_game_pkgs();group("shipped");
  FILE *f=fopen(GAME_LIST,"w");assert(f);
  for(int i=0;i<512;i++)fprintf(f,"com.example.mobile.title%03d\n",i);
  assert(!fclose(f));load_game_pkgs();assert(g_npkg==512);group("full");
  assert(!write_text_file(GAME_LIST,"com.one.title:sub\ncom.one.title:sub\ncom.old.demo\n"));
  load_game_pkgs();assert(g_npkg==2 && is_game("com.one.title") && is_game("com.old.demo:gpu") && !is_game("com.example.mobile.title421"));
  assert(!write_text_file(GAME_LIST,"# no games\n"));load_game_pkgs();assert(g_npkg==0 && !is_game("com.one.title"));
  assert(total);return 0;
}
