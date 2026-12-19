/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
 * Exercise the actual Rust main via link-time device fakes. Never open a node. */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stddef.h>
struct cycle {
  long missing,last; uint64_t stamp;
  int refresh,change,adapt,wake,old1,old2,rc,game,held;
  unsigned char previous[3], fg[256];
};
_Static_assert(sizeof(struct cycle)==320 && offsetof(struct cycle,fg)==63,"ABI mismatch");
static int tick,boots,finishes;
static char events[256];
static void report(char c){size_t n=strlen(events);assert(n<255);events[n]=c;}
void sf_load_overrides(void){report('O');}
const char *sf_version_text(void){return "mock";}
const char *sf_status_path(void){return "/dev/null";}
int sf_cli(int n,char **v){(void)n;(void)v;assert(0);return -1;}
int sf_boot(void){assert(!boots++);report('B');return 2;}
uint64_t sf_stamp(void){return 99;}
int sf_stopping(void){return 0;}
int sf_begin(struct cycle *c){
    assert(c->stamp==99 && c->adapt==0);tick++;assert(tick<=11);
    report('|');c->change=tick<=4 ? -1 : 0;
    return tick==11;
}
void sf_failed(struct cycle *c,int phase){assert(c->change<0);report("WRP"[phase]);}
void sf_reloaded(struct cycle *c,int recovered){assert(c->change==0);report(recovered?'Y':'C');}
int sf_screen(struct cycle *c){(void)c;report('S');return tick==5;}
void sf_sample(struct cycle *c){
    assert(!c->fg[0]); c->fg[0]='x'; c->adapt=1;
    c->game=tick==6||tick==7; c->held=tick>=7&&tick<=9;report('F');
}
int sf_grace(struct cycle *c){assert(c->held&&!c->game);report('H');return tick==8;}
void sf_game(struct cycle *c){assert(c->game);report('G');}
void sf_daily(struct cycle *c){assert(!c->game);report('D');}
void sf_finish(void){
    report('E');assert(!finishes++);puts(events);
    assert(!strcmp(events,"OB|W|W|R|P|YS|CSFG|CSFG|CSFH|CSFHD|CSFD|E"));
}
