/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Included before the normal cap patrol. Never claim a limit solely because
 * a number happens to match configuration. A boot-local file in tmpfs holds
 * the vector transaction independently of the existing scalar journal. */
#define SF_WALT_FILE TMP_RUN "/soc-walt.saved"
#if defined(SF_TEST) && defined(SF_WALT_FIXTURE)
#define SF_WALT_NODE TMP_RUN "/walt-vector"
#else
#define SF_WALT_NODE "/proc/sys/walt/sched_high_perf_cluster_freq_cap"
#endif
struct sf_cluster {int id, target; uint64_t dev, ino;};
_Static_assert(sizeof(struct sf_cluster)==24,"cluster ABI");
extern int rs_walt_cap(const char *,const struct sf_cluster *,int);
static int sf_walt_count, sf_walt_pending;
static long sf_walt_retry;
static int sf_walt_available(void){
#if defined(SF_TEST) && !defined(SF_WALT_FIXTURE)
  return 0;
#else
  struct stat s;
  return !lstat(SF_WALT_NODE,&s) && S_ISREG(s.st_mode) && (s.st_mode&0222);
#endif
}
static void sf_walt_sync(int daily) {
  if(!g_have_lock) return;
  struct sf_cluster slots[4]={{0}};
  int active=0, candidate=daily && !g_stop && !g_screen_off && !strcmp(g_state,"normal") &&
      !g_cap_records_bad && g_npol>0 && g_npol<=4 && sf_walt_available();
  long now=mono_ms();
  if(candidate) for(int i=0;i<g_npol;i++) {
    struct policy *p=g_pol+i;
    slots[i].id=p->pol_no;
    if(p->offline || p->max_owned<=p->hw_min || p->hw_min<=0 || p->max_owned>=p->max_before || p->max_owned>10000000)continue;
    char path[256],gov[32];
    snprintf(path,sizeof path,"%s/scaling_governor",p->dir);
    if(read_file(path,gov,sizeof gov)||strcmp(gov,"walt"))continue;
    snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
    const struct cap_record *r=cap_record_find(path);
    if(!r||!r->cpu||r->preparing||r->settle_until||!r->ino||r->wanted!=p->max_owned||
       r->before!=p->max_before||cap_identity(r)!=1||read_num(path)!=r->wanted) continue;
    slots[i].dev=r->dev;slots[i].ino=r->ino;slots[i].target=(int)r->wanted;active++;
  }
  if(!active && access(SF_WALT_FILE,F_OK) && errno==ENOENT){
    sf_walt_count=sf_walt_pending=0;
    if(!daily)sf_walt_retry=0;
    return;
  }
  if(active && now<sf_walt_retry)return;
  int n=rs_walt_cap(SF_WALT_FILE,active?slots:NULL,active?g_npol:0);
  static long warn_after;
  if(n<0 && now>=warn_after){
    log("WARN WALT sync: candidates=%d daily=%d journal=%d",active,daily,!access(SF_WALT_FILE,F_OK));
    warn_after=now+60000;
  }
  if(n<0 && active){
    sf_walt_retry=now+1000;
    /* Never let an invalid topology leave a known mirror in place. */
    if(!access(SF_WALT_FILE,F_OK))n=rs_walt_cap(SF_WALT_FILE,NULL,0);
  }
  sf_walt_count=n;
  sf_walt_pending=(n<0 && !access(SF_WALT_FILE,F_OK)) || (!daily && n>0);
  if(!daily)sf_walt_retry=0;
}

/* Cap-only R1 originally kept a module-owned scaling_max_freq in normal use.
 * That is a hard ceiling, not "system owns Max".  In system-takeover mode
 * release only our CPU max/min records and WALT; GPU ownership is untouched.
 * External lower values are never raised and failed restores remain journaled
 * for a later retry. */
static void sf_cpu_system_takeover(void) {
  if(!g_have_lock)return;
  sf_walt_sync(0);
  for(int i=0;i<g_npol;i++) {
    char path[256];
    snprintf(path,sizeof path,"%s/scaling_max_freq",g_pol[i].dir);
    if(cap_record_find(path)) (void)cap_restore_pending(path);
    g_pol[i].max_owned=0;
    g_pol[i].max_before=0;
    g_pol[i].cap_yield_until=0;
    g_pol[i].cap_check_at=0;
    g_pol[i].cap_last_target=0;
  }
  /* Legacy/old-profile floor records are safe to release; no new min write is
   * made by this build. GPU records are deliberately not included. */
  cap_release_remaining(1);
}

/* A lightweight clock check, never another policy loop. A change wakes the
 * normal foreground check, so a stale app cannot write via the fast path. */
static int sf_fast_drift(long now){
  if(g_screen_off || !g_have_lock || g_stop || strcmp(g_state,"normal") || !g_fg[0])return 0;
  for(int i=0;i<g_npol;i++){
    const struct policy *p=&g_pol[i];
    if(p->offline || p->cap_last_target<=0 || p->cap_yield_until>now || p->unreach_cap)continue;
    char path[256];snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
    long cur=read_num(path);
    if(cur>p->cap_last_target && (p->max_owned>0 || p->cap_check_at<=now))return 1;
  }
  return 0;
}
