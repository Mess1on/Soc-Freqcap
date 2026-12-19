/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Post-parity: prove the non-boost peak, never infer it from a transient max.
 * This is read-only. The caller journals the observed max, NOT cpuinfo_max. */
static int sf_peak_read(const char *path,char *buf,size_t cap) {
  int fd=open(path,O_RDONLY|O_NOFOLLOW|O_CLOEXEC|O_NONBLOCK);
  if(fd<0)return 0;
  ssize_t n=read(fd,buf,cap-1);
  close(fd);
  if(n<=0 || (size_t)n>=cap-1 || memchr(buf,0,(size_t)n))return 0;
  while(n>0 && isspace((unsigned char)buf[n-1]))n--;
  buf[n]=0;
  return n>0;
}
static int sf_peak_table(const char *path,long low,long high,int normal) {
  char text[4096];
  if(!sf_peak_read(path,text,sizeof text) || low<=0 || high<=low || high>10000000)return 0;
  long min=LONG_MAX,max=0;
  char *save=NULL;
  for(char *s=strtok_r(text," \t\r\n",&save);s;s=strtok_r(NULL," \t\r\n",&save)) {
    if(!isdigit((unsigned char)*s))return 0;
    char *end;long v=strtol(s,&end,10);
    if(*end || v<low || v>high || (!normal && v==low))return 0;
    if(v>max)max=v;
    if(v<min)min=v;
  }
  return max==high && (!normal || min==low);
}
static int sf_regular_peak(const struct policy *p,long current) {
  if(!p->dir[0] || p->pol_no<0 || p->pol_no>=MAX_CORES ||
     current<=p->hw_min || current>=p->hw_max)return 0;
  char path[256],b[32];
  snprintf(path,sizeof path,"%s/boost",p->dir);
  if(!sf_peak_read(path,b,sizeof b) || strcmp(b,"0") ||
     !sf_peak_read(SNAP_CPU "/cpufreq/boost",b,sizeof b) || strcmp(b,"0"))return 0;
  snprintf(path,sizeof path,"%s/scaling_available_frequencies",p->dir);
  if(!sf_peak_table(path,p->hw_min,current,1))return 0;
  snprintf(path,sizeof path,"%s/scaling_boost_frequencies",p->dir);
  return sf_peak_table(path,current,p->hw_max,0);
}
struct sf_peak_sample { long at,peak; dev_t dev; ino_t ino; };
static struct sf_peak_sample sf_peaks[MAX_CORES];
static int sf_regular_stable(const struct policy *p,long current,long now) {
  if(p->pol_no<0 || p->pol_no>=MAX_CORES)return 0;
  struct sf_peak_sample *last=sf_peaks+p->pol_no;
  char path[256];struct stat st;
  snprintf(path,sizeof path,"%s/scaling_max_freq",p->dir);
  if(!g_have_lock || g_stop || g_screen_off || strcmp(g_state,"normal") ||
     !sf_regular_peak(p,current) || lstat(path,&st) || !S_ISREG(st.st_mode) ||
     !st.st_ino || !(st.st_mode&0222) || read_num(path)!=current){last->at=0;return 0;}
  if(!last->at || now<last->at || now-last->at>6500 || last->peak!=current ||
     last->dev!=st.st_dev || last->ino!=st.st_ino){
    *last=(struct sf_peak_sample){now,current,st.st_dev,st.st_ino};return 0;
  }
  if(now-last->at<200)return 0;
  last->at=0;
  return 1;
}
