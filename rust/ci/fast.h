/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* R2. The WALT adapter is only a recovery client. No target vector may be
 * submitted by the daemon, even while transitioning out of game or sleep. */
#define SF_WALT_FILE TMP_RUN "/soc-walt.saved"
#if defined(SF_TEST) && defined(SF_WALT_FIXTURE)
#define SF_WALT_NODE TMP_RUN "/walt-vector"
#else
#define SF_WALT_NODE "/proc/sys/walt/sched_high_perf_cluster_freq_cap"
#endif
struct sf_cluster;
extern int rs_walt_cap(const char *,const struct sf_cluster *,int);
static int sf_walt_count,sf_walt_pending;
static void sf_walt_release(void) {
  if(!g_have_lock)return;
  struct stat st;
  if(lstat(SF_WALT_FILE,&st)){
    sf_walt_pending=errno!=ENOENT;
    sf_walt_count=sf_walt_pending?-1:0;
    return;
  }
  int n=S_ISREG(st.st_mode)?rs_walt_cap(SF_WALT_FILE,NULL,0):-1;
  sf_walt_pending=n!=0 || !lstat(SF_WALT_FILE,&st) || errno!=ENOENT;
  sf_walt_count=sf_walt_pending?-1:0;
  static long warn_after;
  if(sf_walt_pending && mono_ms()>=warn_after){
    log("WARN WALT: previous release pending; no new request");
    warn_after=mono_ms()+60000;
  }
}
static int sf_cpu_pending(void) {
  if(g_cap_records_bad || sf_walt_pending)return 1;
  for(int i=0;i<g_cap_records_n;i++)
    if(g_cap_records[i].cpu || cap_record_is_walt(&g_cap_records[i]))return 1;
  return 0;
}
static void sf_cpu_system_takeover(void) {
  if(!g_have_lock)return;
  sf_walt_release();
  if(g_cap_records_bad)return;
  /* Retry only a previous boot-local CPU request; a masked external value
   * stays untouched. Never call cap_release_remaining(0) here: that is GPU too. */
  for(int i=0;i<g_cap_records_n;){
    const struct cap_record *r=g_cap_records+i;
    if(!r->cpu && !cap_record_is_walt(r) && !cap_record_is_floor(r)){i++;continue;}
    char path[sizeof r->path];snprintf(path,sizeof path,"%s",r->path);
    if(cap_restore_pending(path))i++;
  }
}

/* Live reads are keyed by policy number, not position, frequency tier or
 * saved target. The CLI uses fresh values even when the daemon is paused. */
static long sf_cpu_read(const struct policy *p,const char *name) {
  char path[256];snprintf(path,sizeof path,"%s/%s",p->dir,name);
  long v=read_num(path);return v>0 && v<=10000000?v:0;
}
static void sf_cpu_sample(const struct policy *p,long maximum,char *out,size_t size) {
  int id=p->pol_no;out[0]=0;
  if(id<0 || id>=64)return;
  long lo=sf_cpu_read(p,"scaling_min_freq"),live=sf_cpu_read(p,"cpuinfo_cur_freq");
  if(!live)live=sf_cpu_read(p,"scaling_cur_freq");
  snprintf(out,size,"cpu_min_khz_%d=%ld\ncpu_max_khz_%d=%ld\ncpu_cur_khz_%d=%ld\n",
           id,lo,id,maximum>0 && maximum<=10000000?maximum:0L,id,live);
}
static void sf_cpu_control(char *out,size_t size) {
  snprintf(out,size,"cap_only=1\ncpu_control=%s\nmin_control=system\nwalt_cap_active=%d\nwalt_cap_pending=%d\ngame_cap=0\n",
           sf_cpu_pending()?"pending":"system",sf_walt_count,sf_walt_pending);
}
