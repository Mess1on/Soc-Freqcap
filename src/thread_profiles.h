#ifndef SF_THREAD_PROFILES_H
#define SF_THREAD_PROFILES_H

/* 仅保存角色偏好，不保存某台设备的核号、进程号或授权。规则只作用于主用户。 */
#define TA_RULES SF_DATADIR "/thread_rules.txt"
#define TA_RULE_LIMIT 512
#define TA_RULE_BYTES (TA_RULE_LIMIT * 169)
struct ta_profile {
  struct ta_options options;
  uint64_t generation;
  char pkg[PKG_LEN];
};

/* 每行：包名=维护、读写、图形、作业四位选择,延迟；- 代表继承。 */
static int ta_profile_parse(char *text, const char *pkg, struct ta_options *options) {
  const char *seen[TA_RULE_LIMIT];
  int count=0;
  struct ta_options next=*options;
  while (*text) {
    char *line=text, *end=strchr(line,'\n');
    if (!end || count==TA_RULE_LIMIT) return 0;
    *end=0; text=end+1;
    char *v=strchr(line,'=');
    if (!v || v-line>160) return 0;
    *v++=0;
    int first=1, dotted=0;
    for (char *p=line;*p;p++) {
      if (!first && *p=='.') { first=1; dotted=1; continue; }
      if (!((*p>='a' && *p<='z') || (*p>='A' && *p<='Z') ||
            (!first && (*p=='_' || (*p>='0' && *p<='9'))))) return 0;
      first=0;
    }
    if (!dotted || first || strspn(v,"-012")!=4 || v[4]!=',' || !strcmp(v,"----,-")) return 0;
    for (int i=0;i<count;i++) if (!strcmp(seen[i],line)) return 0;
    seen[count++]=line;
    const char *delay=v+5;
    if (strcmp(delay,"-") && strcmp(delay,"10") && !(isdigit((unsigned char)*delay) && !delay[1])) return 0;
    if (strcmp(line,pkg)) continue;
    for (int i=0;i<4;i++) {
      /* 全局明确交给系统的角色，单应用不能重新授权。 */
      if (v[i]!='-' && next.role[i]!=2) next.role[i]=v[i]-'0';
    }
    if (*delay!='-') next.delay_s=atoi(delay);
  }
  *options=next;
  return 1;
}

static uint64_t ta_rule_stamp(const struct stat *st) {
  if (!S_ISREG(st->st_mode) || st->st_nlink!=1 || st->st_uid!=geteuid() ||
      (st->st_mode&07777)!=0600 || st->st_size<0 || st->st_size>TA_RULE_BYTES) return 0;
  return ((uint64_t)st->st_ctim.tv_sec*1000000000ULL+st->st_ctim.tv_nsec) ^
         ((uint64_t)st->st_size<<32) ^ st->st_ino ^ st->st_dev;
}
static int ta_rule_generation(uint64_t *out) {
  struct stat st;
  *out=0;
  if (lstat(TA_RULES,&st)) return errno==ENOENT;
  *out=ta_rule_stamp(&st);
  return *out!=0;
}
static int ta_profile_load(struct ta_profile *profile,const char *pkg,unsigned uid,uint64_t generation) {
  struct ta_profile next={.options=cfg.threads,.generation=generation};
  if (!pkg || !*pkg || strlen(pkg)>=sizeof next.pkg) return 0;
  strcpy(next.pkg,pkg);
  if (generation && uid<100000) {
    int fd=open(TA_RULES,O_RDONLY|O_CLOEXEC|O_NONBLOCK|O_NOFOLLOW);
    if (fd<0) return 0;
    struct stat st;
    static char text[TA_RULE_BYTES+2];
    int ok=!fstat(fd,&st) && ta_rule_stamp(&st)==generation;
    ssize_t n=ok ? fg_read_ids(fd,text,sizeof text) : -1;
    uint64_t after=0;
    if (n>=0 && n<(ssize_t)sizeof text) text[n]=0;
    close(fd);
    if (n<0 || n>= (ssize_t)sizeof text || n!=st.st_size || memchr(text,0,(size_t)n) || !ta_rule_generation(&after) ||
        generation!=after || !ta_profile_parse(text,pkg,&next.options)) return 0;
  }
  *profile=next;
  return 1;
}
#endif
