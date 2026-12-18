/* GPU 抬频控制。只撤销抬高的下限，不解除最高频限制，不修改节点权限。
 * 本文件由 socfreqd.c 引入，测试构建的所有路径均在隔离目录中。 */
#pragma once
#ifdef SF_TEST
#define GB_ROOT TMP_RUN "/gbo"
#define GPU_BOOST_SNAP GB_ROOT "/gpu_boost.saved"
#else
#define GB_ROOT ""
#define GPU_BOOST_SNAP TMP_RUN "/gpu_boost.saved"
#endif
#define GB_KGSL GB_ROOT "/sys/class/kgsl/kgsl-3d0/"
#define GB_GED  GB_ROOT "/sys/module/ged/parameters/"
#define GB_DF   GB_ROOT "/sys/class/devfreq/"
#define GB_HAL  GB_ROOT "/sys/kernel/ged/hal/"

/* 一个功能组只选一个写入口。特别是 KGSL 的三个下限别名不是三次机会，
 * devfreq 另有自己的请求，不能用它的读数替代 KGSL 的实测值。 */
enum boost_id {
  GB_DCVS, GB_MIN_LEVEL, GB_DEFAULT_LEVEL, GB_MHZ, GB_CLOCK, GB_HZ,
  GB_ENABLE, GB_ENABLE_ALT, GB_BOTTOM, GB_OPP,
  GB_CORE, GB_FREQ, GB_MALI, GB_MALI0, GB_MALI13, GB_MALI48, GB_DYNAMIC, GB_COUNT
};
enum boost_group { BG_DCVS, BG_DEF, BG_MIN, BG_DF, BG_GED, BG_OPP, BG_BOT, BG_COUNT };
static char boost_dynamic[256];
static const char *const boost_paths[GB_COUNT] = {
  [GB_DCVS] = GB_KGSL "dcvs_boost",
  [GB_MIN_LEVEL] = GB_KGSL "min_pwrlevel",
  [GB_DEFAULT_LEVEL] = GB_KGSL "default_pwrlevel",
  [GB_MHZ] = GB_KGSL "min_clock_mhz",
  [GB_CLOCK] = GB_ROOT "/sys/kernel/gpu/gpu_min_clock",
  [GB_HZ] = GB_KGSL "devfreq/min_freq",
  [GB_ENABLE] = GB_GED "boost_gpu_enable",
  [GB_ENABLE_ALT] = GB_GED "enable_gpu_boost",
  [GB_BOTTOM] = GB_GED "gpu_bottom_freq",
  [GB_OPP] = GB_HAL "custom_boost_gpu_freq",
  [GB_CORE] = GB_DF "gpufreq_core/min_freq",
  [GB_FREQ] = GB_DF "gpufreq/min_freq",
  [GB_MALI] = GB_DF "mtk-mali/min_freq",
  [GB_MALI0] = GB_DF "mali0/min_freq",
  [GB_MALI13] = GB_DF "13000000.mali/min_freq",
  [GB_MALI48] = GB_DF "48000000.mali/min_freq",
  [GB_DYNAMIC] = boost_dynamic
};
struct boost_slot {
  long before, target, alt, until;
  unsigned long long dev, ino;
};
struct boost_control {
  int selected, watch, tries, samples, met;
  long live, retry, since, last, candidate;
  long reset_at, last_try;
  const char *state;
};
static struct boost_slot boost_slots[GB_COUNT];
static struct boost_control boost_groups[BG_COUNT];
static unsigned g_boost_owned, boost_present;
static const char *g_boost_status = "off", *g_boost_source = "none";
static unsigned long g_boost_yields;  /* 已持有节点的回读被覆盖；不按等待拍数重复计数 */
static long boost_scan_at, boost_opp_khz;
static int boost_first, boost_end;
static char boost_fg[PKG_LEN];

static int boost_group_of(int i) {
  if (i==GB_DCVS) return BG_DCVS;
  if (i==GB_DEFAULT_LEVEL) return BG_DEF;
  if (i==GB_MIN_LEVEL || i==GB_MHZ || i==GB_CLOCK) return BG_MIN;
  if (i==GB_ENABLE || i==GB_ENABLE_ALT) return BG_GED;
  if (i==GB_OPP) return BG_OPP;
  if (i==GB_BOTTOM) return BG_BOT;
  return BG_DF;
}

static const char *boost_unit(int i) {
  switch (boost_group_of(i)) {
    case BG_DCVS: case BG_GED: return "bool";
    case BG_DEF: case BG_MIN: return i==GB_MIN_LEVEL || i==GB_DEFAULT_LEVEL ? "level" : "mhz";
    case BG_OPP: return "opp";
    case BG_BOT: return "khz";
    default: {
      long raw=boost_slots[i].target;
      if (raw<0) raw=boost_groups[BG_DF].live;
      return i==GB_HZ || raw>=10000000 ? "hz" : raw>=10000 ? "khz" : raw>0 ? "mhz" : "-1";
    }
  }
}

/* 状态输出只读本轮缓存，禁止 status 本身触发探测或写入。 */
static const char *boost_detail(void) {
  static const char *const ids[]={"dcvs","def","min","df","ged","opp","bot"};
  static char buf[256];
  size_t n=0; long now=mono_sec();
  buf[0]=0;
  for (int k=0;k<BG_COUNT;k++) {
    struct boost_control *g=&boost_groups[k];
    if (!g->selected || !g->state) continue;
    int i=g->selected-1;
    long wait=g->retry>now ? g->retry-now : 0;
    if (g->reset_at) wait=1;
    int len=snprintf(buf+n,sizeof buf-n,"%s%s,%s,%ld,%ld,%s,%ld",n ? ";" : "",
                     ids[k],g->state,g->live,boost_slots[i].target,boost_unit(i),wait);
    if (len<0 || (size_t)len>=sizeof buf-n) { buf[n]=0; break; }
    n+=(size_t)len;
  }
  return buf;
}

static int boost_switch(int id) { return id == GB_DCVS || id == GB_ENABLE || id == GB_ENABLE_ALT; }
static int boost_index(int id) { return id == GB_MIN_LEVEL || id == GB_DEFAULT_LEVEL || id == GB_OPP; }
static int boost_probe(const char *path) {
  struct stat st;
  if (!stat(path, &st)) return S_ISREG(st.st_mode) ? 1 : -1;
  return errno == ENOENT || errno == ENOTDIR ? 0 : -1;
}

/* GED HAL 只有第一行是索引，后面只能是驱动自己的命令记录。 */
static int boost_ged_debug(const char *p,long live) {
  if (strchr(p,'\n') || (strncmp(p,"pid:",4) && strncmp(p,"pid=",4))) return 0;
  p+=4; p+=strspn(p," \t");
  if (!isdigit((unsigned char)*p)) return 0;
  p+=strspn(p,"0123456789"); p+=strspn(p," \t,");
  if (strncmp(p,"comm:",5) && strncmp(p,"comm=",5)) return 0;
  p+=5; p+=strspn(p," \t");
  size_t n=strcspn(p," \t,");
  if (!n || n>64) return 0;
  p+=n; p+=strspn(p," \t,");
  if (!strncmp(p,"value:",6) || !strncmp(p,"value=",6)) p+=6;
  else if (!strncmp(p,"freq:",5) || !strncmp(p,"freq=",5)) p+=5;
  else return 0;
  p+=strspn(p," \t");
  return isdigit((unsigned char)*p) && !p[strspn(p,"0123456789")] && strtol(p,NULL,10)==live;
}

static int boost_read(int id, long *value) {
  char b[512], *end;
  if (read_file(boost_paths[id], b, sizeof b)) return -1;
  if (strlen(b) == sizeof b - 1) return 1;
  trim(b);
  if (boost_switch(id) && (!strcasecmp(b,"Y") || !strcasecmp(b,"N"))) {
    *value = !strcasecmp(b,"Y"); return 0;
  }
  if (!isdigit((unsigned char)b[0])) return 1;
  errno = 0;
  *value = strtol(b, &end, 10);
  if (id==GB_OPP && *end=='\n' && boost_ged_debug(end+1,*value)) return *value>255;
  if (errno || *end || *value < 0 || *value > 10000000000L) return 1;
  if (boost_switch(id)) return *value > 1;
  return boost_index(id) && *value > 255;
}

static long boost_number(const char *path) {
  char b[64],*end;
  if (read_file(path,b,sizeof b) || !isdigit((unsigned char)*b)) return -1;
  errno=0;
  long v=strtol(b,&end,10);
  return errno || *end ? -1 : v;
}

/* 直接提取真实 OPP 编号，不把稀疏表的行数当作编号。 */
static int boost_opp_parse(char *text, long *khz, int real) {
  long at_real=-1;
  int idx = -1, count = 0;
  long low = 0;
  char *save = NULL;
  for (char *line = strtok_r(text,"\n",&save); line; line = strtok_r(NULL,"\n",&save)) {
    char *p = strchr(line,'['), *end;
    if (!p || !isdigit((unsigned char)p[1])) continue;
    long i = strtol(p+1,&end,10);
    if (*end != ']' || i > 255) return -1;
    p = strstr(end,"freq");
    if (!p) return -1;
    p += 4;
    while (isspace((unsigned char)*p)) p++;
    if (*p != ':' && *p != '=') return -1;
    long f = strtol(p+1,&end,10);
    if (*end && *end != ',' && !isspace((unsigned char)*end)) return -1;
    if (f >= 10000000 && f % 1000 == 0) f /= 1000;
    if (f < 10000 || f > 10000000 || (count && (i <= idx || f > low))) return -1;
    low = f; idx = (int)i; count++;
    if (i==real) at_real=f;
  }
  if (count < 2) return -1;
  *khz = real<0 ? low : at_real;
  return *khz>0 ? (real<0 ? idx : real) : -1;
}

static int boost_opp_lowest(char *text,long *khz) {
  return boost_opp_parse(text,khz,-1);
}

static int boost_ged_table(long *khz) {
  static const char *const paths[] = {
    GB_ROOT MTK_OPP,
    GB_ROOT "/proc/gpufreqv2/gpu_working_opp_table", GB_ROOT MTK_OLD_OPP
  };
  char text[32768];
  /* custom_boost 使用真实最低档。DCS 追加的虚拟档与 signed 表均不能直接写入。 */
  long count=boost_number(GB_HAL "total_gpu_freq_level_count");
  if (count>256 || count==1) return -1;
  int real=count>=2 ? (int)count-1 : -1;
  if (!read_file(GB_HAL "eb_dvfs_policy",text,sizeof text)) {
    char *p=strstr(text,"OPP-- Real min:");
    if (p) {
      int a,b,n=0;
      if (sscanf(p,"OPP-- Real min: %3d Virtual min: %3d%n",&a,&b,&n)!=2 ||
          (p[n] && p[n]!='\n' && p[n]!='\r') || a<1 || b<a || b>255 || (real>=0 && a!=real)) return -1;
      real=a;
    }
  }
  for (size_t i=0; i<sizeof paths/sizeof *paths; i++) {
    /* procfs 可能分多次返回一张表，不能把第一页的最后一行当成最低档。 */
    FILE *f = fopen(paths[i], "r");
    if (!f) continue;
    size_t n = fread(text, 1, sizeof text - 1, f);
    int complete = feof(f) && !ferror(f);
    fclose(f);
    if (!complete || !n) return -1;
    text[n] = 0;
    return real<0 ? boost_opp_lowest(text,khz) : boost_opp_parse(text,khz,real);
  }
  /* 只有档数且缺少 kHz 对照表时，不写无法用镜像验证的请求。 */
  return boost_probe(GB_GED "gpu_cust_boost_freq") ? -1 : real;
}

/* devfreq 使用该设备自身频表的原始单位，不混用其它设备或总线频表。 */
static long boost_min_freq(const char *table) {
  char text[8192], *save = NULL;
  if (read_file(table,text,sizeof text) || strlen(text) >= sizeof text-2) return -1;
  long low = 0, peak = 0;
  for (char *t=strtok_r(text," \t,\r\n",&save); t; t=strtok_r(NULL," \t,\r\n",&save)) {
    char *end;
    long v = strtol(t,&end,10);
    if (*end || v < 1 || v > 10000000000L) return -1;
    if (!low || v < low) low = v;
    if (v > peak) peak = v;
  }
  return low && peak > low && peak <= low*100 ? low : -1;
}

/* devfreq 只认完整实例名，不匹配 gpu-bus、mali-mem、总线或任意外来路径。
 * 同一白名单也用于崩溃交权，不能依赖当时的枚举结果。 */
static int boost_mali_path(const char *path) {
  if (strncmp(path,GB_DF,sizeof GB_DF-1)) return 0;
  const char *name=path+sizeof GB_DF-1, *p=name;
  while (isxdigit((unsigned char)*p)) p++;
  if (p!=name && (p-name<4 || p-name>16 || *p++!='.')) return 0;
  if (!strncmp(p,"mali",4)) p+=4;
  else if (!strncmp(p,"gpu",3)) p+=3;
  else return 0;
  if (isdigit((unsigned char)*p)) p++;
  return !strcmp(p,"/min_freq");
}

static long boost_df_table(const char *node) {
  char path[288];
  snprintf(path,sizeof path,"%.*s/available_frequencies",(int)(strrchr(node,'/')-node),node);
  return boost_min_freq(path);
}

static void boost_find_mali(void) {
  if ((g_boost_owned & (1u<<GB_DYNAMIC)) ||
      (boost_groups[BG_DF].selected==GB_DYNAMIC+1 && boost_groups[BG_DF].watch)) return;
  DIR *d=opendir(GB_DF);
  if (!d) return;
  struct dirent *e;
  boost_dynamic[0]=0;
  while ((e=readdir(d))) {
    char path[256];
    if (snprintf(path,sizeof path,GB_DF "%s/min_freq",e->d_name)>=(int)sizeof path ||
        !boost_mali_path(path) || boost_probe(path)!=1) continue;
    int id=GB_CORE;
    while (id<GB_DYNAMIC && strcmp(path,boost_paths[id])) id++;
    if (id!=GB_DYNAMIC) continue;
    long low=boost_df_table(path);
    if (!*boost_dynamic || low>0) snprintf(boost_dynamic,sizeof boost_dynamic,"%s",path);
    if (low>0) break;
  }
  closedir(d);
}

static void boost_scan(void) {
  boost_first=0; boost_end=GB_ENABLE;
  long saved[GB_COUNT];
  boost_present=0; boost_opp_khz=-1;
  long count=boost_number(GB_KGSL "num_pwrlevels");
  int kgsl=count>0;
  for (int i=0;i<GB_COUNT;i++) {
    saved[i]=boost_slots[i].target;
    boost_slots[i].target=-1;
    if (i<GB_ENABLE && i!=GB_CLOCK && boost_probe(boost_paths[i])) kgsl=1;
  }
  if (kgsl) {
    boost_end = GB_ENABLE;
    boost_slots[GB_DCVS].target = 0;
    if (count >= 2 && count <= 256) {
      boost_slots[GB_MIN_LEVEL].target = count-1;
      if (!access(GB_KGSL "devfreq",F_OK)) boost_slots[GB_DEFAULT_LEVEL].target = count-1;
    }
    long hz = boost_min_freq(GB_KGSL "devfreq/available_frequencies");
    if (hz < 0) hz = boost_min_freq(GB_KGSL "gpu_available_frequencies");
    long mhz = boost_min_freq(GB_KGSL "freq_table_mhz");
    if (mhz < 0 && hz >= 10000000 && hz%1000000 == 0) mhz = hz/1000000;
    if (mhz < 0 && hz > 0 && hz < 10000) mhz = hz;
    if (mhz > 0 && mhz < 10000) {
      boost_slots[GB_CLOCK].target=boost_slots[GB_MHZ].target=mhz;
    }
    if (hz >= 10000000) boost_slots[GB_HZ].target = hz;
    else if (mhz > 0 && mhz < 10000) boost_slots[GB_HZ].target = mhz * 1000000L;
    g_boost_source = "kgsl";
  } else {
    boost_first = GB_ENABLE; boost_end = GB_COUNT;
    boost_slots[GB_ENABLE].target = boost_slots[GB_ENABLE_ALT].target = 0;
    boost_slots[GB_OPP].target=boost_ged_table(&boost_opp_khz);
    boost_slots[GB_BOTTOM].target=boost_opp_khz;
    boost_find_mali();
    for (int i=GB_CORE;i<GB_COUNT;i++) if (boost_probe(boost_paths[i])>0)
      boost_slots[i].target=boost_df_table(boost_paths[i]);
    g_boost_source="ged";
  }
  for (int i=boost_first;i<boost_end;i++) {
    if (i==GB_DEFAULT_LEVEL && access(GB_KGSL "devfreq",F_OK)) continue;
    /* 新 GED 中 gpu_bottom_freq 是 module_param 镜像，写回显不等于真正设置地板。 */
    if (i==GB_BOTTOM && (boost_probe(GB_GED "gpu_cust_boost_freq") ||
        boost_probe(GB_HAL "total_gpu_freq_level_count") || boost_probe(GB_HAL "eb_dvfs_policy"))) continue;
    if (boost_probe(boost_paths[i])) boost_present|=1u<<i;
  }
  /* 驱动重挂后补探测；旧账仍要按写入当时的目标归还。 */
  for (int i=0; i<GB_COUNT; i++) if (g_boost_owned & (1u<<i)) {
    boost_slots[i].target = saved[i];
    if (i<boost_first) boost_first=i;
    if (i>=boost_end) boost_end=i+1;
  }
  /* 优先有目标且能读的入口。持有或让位后固定原入口，不借补探测绕过退避。 */
  for (int k=0;k<BG_COUNT;k++) {
    struct boost_control *g=&boost_groups[k];
    int pick=-1,rank=-1;
    for (int i=boost_first;i<boost_end;i++) if (boost_group_of(i)==k) {
      if (g_boost_owned & (1u<<i)) { pick=i; break; }
      if (!(boost_present & (1u<<i))) continue;
      long v;
      int score=(boost_slots[i].target>=0)*2 + !boost_read(i,&v);
      if (score>rank) { rank=score; pick=i; }
    }
    if (g->selected && (g->watch || (g->met && (boost_present & (1u<<(g->selected-1)))))) continue;
    if (g->selected!=pick+1) *g=(struct boost_control){.selected=pick+1,.live=-1};
  }
  if (!kgsl && boost_groups[BG_DF].selected && !boost_groups[BG_GED].selected &&
      !boost_groups[BG_OPP].selected && !boost_groups[BG_BOT].selected) g_boost_source="devfreq";
  boost_scan_at = mono_sec()+60;
}

/* 一条路径一条记录。先写临时文件再原子替换，单个节点恢复失败不影响其它节点。 */
static int boost_save(unsigned mask) {
  if (!mask) return unlink(GPU_BOOST_SNAP) && errno!=ENOENT ? -1 : 0;
  char buf[4096]; size_t used=0;
  for (int i=0;i<GB_COUNT;i++) if (mask & (1u<<i)) {
    struct boost_slot *s=&boost_slots[i];
    int n=s->ino ? snprintf(buf+used,sizeof buf-used,"%s %ld %ld %ld %llu %llu %ld\n",
                           boost_paths[i],s->before,s->target,s->alt,s->dev,s->ino,s->until) :
                   snprintf(buf+used,sizeof buf-used,"%s %ld %ld %ld\n",boost_paths[i],s->before,s->target,s->alt);
    if (n<0 || (size_t)n>=sizeof buf-used) return -1;
    used += (size_t)n;
  }
  const char *tmp=GPU_BOOST_SNAP ".tmp";
  if (!write_text_file(tmp,buf) && !rename(tmp,GPU_BOOST_SNAP)) return 0;
  unlink(tmp); return -1;
}

static int boost_valid_pair(int i,long before,long target) {
  if (boost_switch(i)) return before==1 && target==0;
  if (boost_index(i)) return before>=0 && before<target && target<=255;
  long limit = i==GB_MHZ || i==GB_CLOCK ? 10000L : i==GB_BOTTOM ? 10000000L : 10000000000L;
  return target>0 && target<before && before<=limit;
}

/* 新账本保存 sysfs 的设备号、节点号和异步确认期限。路径相同不等于同一节点。 */
static int boost_same(const struct stat *st,const struct boost_slot *s) {
  return S_ISREG(st->st_mode) && (!s->ino || (s->dev==st->st_dev && s->ino==st->st_ino));
}

static int boost_write_checked(int i,const struct boost_slot *s,long value) {
  int fd=open(boost_paths[i],O_WRONLY|O_CLOEXEC|O_NOFOLLOW);
  if (fd<0) return -1;
  struct stat st;
  if (fstat(fd,&st) || !boost_same(&st,s)) { close(fd); errno=ESTALE; return -1; }
#ifdef SF_TEST
  if (ftruncate(fd,0)) { close(fd); return -1; }
#endif
  char b[32]; int len=snprintf(b,sizeof b,"%ld\n",value);
  ssize_t n=write(fd,b,len);
  int error=n<0 ? errno : EIO;
  close(fd);
  if (n==len) return 0;
  errno=error; return -1;
}

static int boost_commit(unsigned mask) {
  if (boost_save(mask)) return -1;
  g_boost_owned=mask;
  return 0;
}

static int boost_restore_snapshot(void) {
  FILE *f=fopen(GPU_BOOST_SNAP,"r");
  if (!f) return errno==ENOENT && !g_boost_owned ? 0 : -1;
  struct boost_slot rows[GB_COUNT]={0};
  char line[384], path[256], extra, dynamic[256]={0}; unsigned mask=0;
  long now=mono_sec();
  while (fgets(line,sizeof line,f)) {
    struct boost_slot s={0};
    if (!strchr(line,'\n')) goto bad;
    int n=sscanf(line,"%255s %ld %ld %ld %llu %llu %ld %c",path,&s.before,&s.target,&s.alt,&s.dev,&s.ino,&s.until,&extra);
    if (n!=7 && (n!=4 || sscanf(line,"%255s %ld %ld %ld %c",path,&s.before,&s.target,&s.alt,&extra)!=4)) goto bad;
    int i=0; while (i<GB_DYNAMIC && strcmp(path,boost_paths[i])) i++;
    if (i==GB_DYNAMIC) {
      if (n!=7 || !boost_mali_path(path)) goto bad;
      snprintf(dynamic,sizeof dynamic,"%s",path);
    }
    if ((mask & (1u<<i)) || (n==7 && (!s.ino || s.until<0 || s.until>now+5))) goto bad;
    int legacy=n==4 && i==GB_OPP && s.target==99 && s.before>=0 && s.before<=255 && s.alt>=-1 && s.alt<=255;
    int released=n==7 && i==GB_HZ && s.alt==0 && boost_valid_pair(i,s.before,s.target);
    if (!legacy && !released && (s.target!=s.alt || !boost_valid_pair(i,s.before,s.target))) goto bad;
    rows[i]=s; mask|=1u<<i;
  }
  if (ferror(f) || !mask || (g_boost_owned & ~mask)) goto bad;
  fclose(f);
  if (*dynamic) snprintf(boost_dynamic,sizeof boost_dynamic,"%s",dynamic);
  memcpy(boost_slots,rows,sizeof rows);
  g_boost_owned=mask;
  for (int i=GB_COUNT-1;i>=0;i--) if (mask & (1u<<i)) {
    struct stat st;
    struct boost_slot *s=&rows[i];
    long cur,check;
    if (stat(boost_paths[i],&st) || !S_ISREG(st.st_mode)) continue;
    /* 已证实是另一个实例，旧写入不再属于此路径；与暂时离线分开处理。 */
    if (!boost_same(&st,s)) { mask &= ~(1u<<i); continue; }
    if (boost_read(i,&cur)) continue;
    if (cur==s->target || cur==s->alt) {
      if (cur!=s->before && (boost_read(i,&check) || check!=cur || boost_write_checked(i,s,s->before) ||
          boost_read(i,&check) || check!=s->before)) continue;
    } else if (now<s->until) continue;
    if (stat(boost_paths[i],&st) || !boost_same(&st,s)) continue;
    mask &= ~(1u<<i);
  }
  if (mask!=g_boost_owned && boost_commit(mask)) return -1;
  return mask ? -1 : 0;
 bad:
  fclose(f);return -1;
}

static const char *boost_write_result(int rc,int error,int rd,long mismatch) {
  if (rc) return error==EACCES || error==EPERM || error==EROFS ? "inaccessible" : "ineffective";
  if (rd<0) return "inaccessible";
  return rd || mismatch ? "ineffective" : "active";
}

/* 与旧下限锁按同一功能组互斥，不妨碍独立的 devfreq 请求。 */
static int boost_conflict(int k) {
  if (k==BG_DCVS || k==BG_GED || k==BG_DEF) return 0;
  if (g_cap_records_bad) return 1;
  int locked=cfg.gpu_min_lock || (g_gpu.min_node[0] && cap_record_find(g_gpu.min_node));
  int match=-1;
  for (int j=0;j<GB_COUNT;j++) {
    if (!*boost_paths[j]) continue;
    if (boost_group_of(j)==k && cap_record_find(boost_paths[j])) return 1;
    if (!strcmp(g_gpu.min_node,boost_paths[j])) match=boost_group_of(j);
  }
  return locked && (match<0 || match==k);
}

/* 只在有外部覆盖时额外采样，每拍共用一次；未知负载和切前台不累计。 */
static int camera_is(const char *pkg);
#ifdef SF_TEST
static int boost_test_load=-1;
#endif
static int boost_load;
static int gpu_guard_daily(void);
static int boost_light(void) {
  if (boost_load==-2) {
#ifdef SF_TEST
    boost_load=boost_test_load;
#else
    boost_load=gpu_busy_pct();
#endif
  }
  return boost_load>=0 && boost_load<=15;
}
static int boost_quiet(struct boost_control *g,long now,long cur) {
  if (!g_fg[0] || strcmp(g_fg,boost_fg) || strcmp(g_state,"normal") || g_screen_off || g_game[0] ||
      g_cam_hold || camera_is(g_fg) || g_cpu_reacquire_at>mono_ms()) {
    g->samples=0; return 0;
  }
  if (!boost_light()) { g->samples=0; return 0; }
  long gap=cfg.interval>3 ? 2L*cfg.interval : 6;
  if (!g->samples || cur!=g->candidate || now-g->last>gap || now<g->last) {
    g->samples=1; g->since=now; g->candidate=cur;
  } else if (now>g->last) g->samples++;
  g->last=now;
  return g->samples>=3 && now-g->since>=5 && now>=g->retry;
}

static void boost_yield(struct boost_control *g,long now) {
  g->watch=1; g->met=0; g->samples=0;
  g->reset_at=0;
  g->retry=now+(g->tries>=2 ? 120 : g->tries ? 30 : 5);
}

/* GED command 节点和实际 kHz 镜像同时存在时要一致，禁止只凭命令回显报成功。 */
static int boost_verified(int i,long cur) {
  if (i!=GB_OPP || !boost_probe(GB_GED "gpu_cust_boost_freq")) return 1;
  return cur==boost_slots[i].target && boost_opp_khz>0 &&
         boost_number(GB_GED "gpu_cust_boost_freq")==boost_opp_khz;
}

/* 仅当已确认的控制被改回原值，才允许两次低载读数走短窗。 */
static int boost_reset_ready(struct boost_control *g,long cur,long ms) {
  if (!g->reset_at) return 0;
  if (cur!=g->candidate || ms-g->reset_at>2000 || strcmp(g_fg,boost_fg) ||
      !gpu_guard_daily() || !boost_light()) { g->reset_at=0; return 0; }
  return ms>=g->reset_at;
}

/* KGSL 的 Devfreq 最低频是独立投票。只有该实例频表确认单位时才用 0 撤票，
 * 兼容回显 0 或硬件最低频的内核。MHz 入口仍使用有效频点，不能盲写 0。 */
static long boost_vote(int i,long target) {
  return i==GB_HZ && boost_min_freq(GB_KGSL "devfreq/available_frequencies")==target ? 0 : target;
}

static const char *boost_apply_one(int i,long now) {
  struct boost_slot *s=&boost_slots[i]; unsigned bit=1u<<i;
  int k=boost_group_of(i);
  struct boost_control *g=&boost_groups[k];
  struct stat st;
  long cur,got=-1;
  g->live=-1;
  if (stat(boost_paths[i],&st) || !S_ISREG(st.st_mode)) {
    g->samples=0; g->reset_at=0;
    if (boost_scan_at>now+5) boost_scan_at=now+5;
    return "denied";
  }
  if (!boost_same(&st,s)) {
    g->samples=0; boost_scan_at=0;
    if ((g_boost_owned & bit) && boost_commit(g_boost_owned & ~bit)) return "denied";
    s->ino=0; s->until=0; boost_yield(g,now);
    return "stale";
  }
  s->dev=st.st_dev; s->ino=st.st_ino;
  int rd=boost_read(i,&cur);
  if (rd) { g->samples=0; g->reset_at=0; return rd<0 ? "denied" : "invalid"; }
  g->live=cur;
  if (s->target<0) { g->samples=0; return "table"; }
  if ((g_boost_owned & bit) && cur!=s->target && cur!=s->alt) {
    if (now<s->until) return "pending";
    int reset=g->met && !s->until && cur==s->before && !g->tries && !strcmp(g_fg,boost_fg);
    if (boost_commit(g_boost_owned & ~bit)) return "denied";
    s->until=0;
    g_boost_yields++;
    boost_yield(g,now);
    if (reset && gpu_guard_daily() && boost_light()) {
      g->reset_at=mono_ms()+450; g->candidate=cur;
    }
  }
  int freq=!boost_index(i) && !boost_switch(i);
  if (freq && cur && (cur>s->target*100 || s->target>cur*100)) { g->samples=0; return "invalid"; }
  if (cur==s->target || (freq && cur<s->target)) {
    if (!boost_verified(i,cur)) return now<s->until ? "pending" : "fail";
    if (s->until) { s->until=0; if (boost_save(g_boost_owned)) return "denied"; }
    g->met=1; g->watch=0; g->samples=0; g->retry=0;
    g->reset_at=0;
    return "ok";
  }
  /* 刚退出游戏/满血应用，先让厂商撤销临时地板，不能把过渡值当作还原基线。 */
  if (g->met || (!g->watch && (g_cpu_reacquire_at>mono_ms() || g_cam_hold || camera_is(g_fg)))) boost_yield(g,now);
  if (boost_conflict(k)) { boost_yield(g,now); return "lock"; }
  if (!boost_valid_pair(i,cur,s->target)) { g->samples=0; return "invalid"; }
  if (g->watch) {
    if (g->tries>=2) {
      if (now<g->retry) return "backoff";
      g->tries=0; g->samples=0;
    }
    if (!boost_reset_ready(g,cur,mono_ms()) && !boost_quiet(g,now,cur))
      return g->tries && now<g->retry ? "backoff" : "watch";
    g->tries++; g->last_try=now; g->samples=0; g->reset_at=0;
  }
  s->before=cur; s->alt=boost_vote(i,s->target); s->until=now+3;
  if (boost_commit(g_boost_owned|bit)) { s->until=0; return "denied"; }
  rd=boost_read(i,&got);
  if (rd || got!=cur || stat(boost_paths[i],&st) || !boost_same(&st,s)) {
    boost_yield(g,now);
    if (boost_commit(g_boost_owned & ~bit)) return "denied";
    s->until=0;
    return rd<0 ? "denied" : rd ? "invalid" : "watch";
  }
  int rc=boost_write_checked(i,s,s->alt), error=errno;
  rd=boost_read(i,&got);
  g->live=rd ? -1 : got;
  if (rc) {
    /* 拒写时即使外部写入同值或回读失败也不能认领。 */
    if (boost_commit(g_boost_owned & ~bit)) return "denied";
    s->until=0; boost_yield(g,now);
    if (!rd && got!=cur) return "watch";
    return !strcmp(boost_write_result(rc,error,rd,1),"inaccessible") ? "denied" : "fail";
  }
  if (stat(boost_paths[i],&st) || !boost_same(&st,s)) return "stale";
  if (!rd && (got==s->target || got==s->alt) && boost_verified(i,got)) {
    s->until=0; g->met=1; g->watch=0; g->retry=0;
    if (boost_save(g_boost_owned)) return "denied";
    log("禁止 GPU Boost：%s %ld→%ld",boost_paths[i],cur,got);
    return "ok";
  }
  /* 只有完整提交才允许保留异步回读凭据。 */
  g->retry=s->until; return "pending";
}

static void boost_off_restore(void) {
  g_gpu.reset_at=0;
  if ((g_boost_owned || boost_probe(GPU_BOOST_SNAP)) && boost_restore_snapshot()) {
    memset(boost_groups,0,sizeof boost_groups);
    for (int i=0;i<GB_COUNT;i++) if (g_boost_owned & (1u<<i)) {
      struct boost_control *g=&boost_groups[boost_group_of(i)];
      g->selected=i+1; g->state="pending"; g->live=-1; g->retry=boost_slots[i].until;
      long v;
      if (boost_probe(boost_paths[i])==1 && !boost_read(i,&v)) g->live=v;
    }
    g_boost_status="restore-pending";return;
  }
  memset(boost_slots,0,sizeof boost_slots); boost_scan_at=0;
  memset(boost_groups,0,sizeof boost_groups); boost_fg[0]=0;
  g_boost_source="none";g_boost_status=cfg.gpu_boost_off ? "paused" : "off";
}

static void boost_off_apply(void) {
  if (!strcmp(g_boost_status,"restore-pending") || (!g_boost_owned && boost_probe(GPU_BOOST_SNAP))) {
    boost_off_restore();
    if (!strcmp(g_boost_status,"restore-pending")) return;
  }
  long now=mono_sec();
  if (!boost_scan_at || now>=boost_scan_at) boost_scan();
  int success=0,failed=0,has_switch=0;
  const char *reason=NULL;
  boost_load=-2;
  for (int k=0;k<BG_COUNT;k++) {
    struct boost_control *g=&boost_groups[k];
    if (!g->selected) continue;
    int i=g->selected-1;
    if (g->met && g->tries && now-g->last_try>=120) g->tries=0;
    g->state=boost_apply_one(i,now);
    if (!strcmp(g->state,"ok")) {
      success++; if (boost_switch(i)) has_switch=1;
    } else {
      const char *r=!strcmp(g->state,"table") ? "no-table" : !strcmp(g->state,"invalid") ? "incompatible" :
                    !strcmp(g->state,"denied") || !strcmp(g->state,"stale") ? "inaccessible" :
                    !strcmp(g->state,"fail") || !strcmp(g->state,"pending") ? "ineffective" : "external";
      failed++;
      if (!reason || !strcmp(reason,"no-table") || !strcmp(r,"external")) reason=r;
    }
  }
  snprintf(boost_fg,sizeof boost_fg,"%s",g_fg);
  if (!success) g_boost_status=reason ? reason : "unsupported";
  else if (failed) g_boost_status="partial";
  else g_boost_status=has_switch ? "active" : "floor";
  if (!success && !failed) g_boost_source="none";
}

#ifndef SF_TEST
static void boost_info(void) {
  boost_scan();
  for (int i=boost_first;i<boost_end;i++) {
    int p=boost_probe(boost_paths[i]); if (!p) continue;
    long v=-1; int rc=boost_read(i,&v);
    printf("%s current=%ld target=%ld read=%s\n",boost_paths[i],v,boost_slots[i].target,
           rc<0 ? "denied" : rc ? "invalid" : "ok");
  }
}
#endif
