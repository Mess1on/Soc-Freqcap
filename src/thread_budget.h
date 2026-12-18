#ifndef SF_THREAD_BUDGET_H
#define SF_THREAD_BUDGET_H

/* 只读本轮可用核的时间差。与频率调节器分开记基线，不消费它的采样。 */
struct ta_cpu_window {
  ta_mask online;
  int supported;
  long at;
  uint64_t idle[TA_CPUS], total[TA_CPUS];
};
struct ta_budget {
  int measured; /* 1 有效；0 从未提供；-1 等待完整差分或统计异常。 */
  unsigned spare[TA_CPUS];  /* 千分之一颗核心。游戏/日常共享所选区域的余量。 */
};
static int ta_read_counters(struct ta_cpu_window *cur) {
  FILE *fp=fopen(TA_PROC "/stat","re");
  if (!fp) return errno==ENOENT || errno==EACCES ? 0 : -1;
  char row[384];
  ta_mask seen=0;
  int ok=1;
  while (fgets(row,sizeof row,fp)) {
    if (strncmp(row,"cpu",3)) break;
    if (row[3]==' ' || row[3]=='\t') continue;
    if (!isdigit((unsigned char)row[3])) { ok=0;break; }
    char *p;
    long id=strtol(row+3,&p,10);
    if (id<0 || id>=TA_CPUS || !isspace((unsigned char)*p) || !strchr(p,'\n')) { ok=0; break; }
    if (!(cur->online&TA_BIT(id))) continue;
    if (seen&TA_BIT(id)) { ok=0; break; }
    seen|=TA_BIT(id);
    uint64_t sum=0;
    /* 忽略后面已经计入 user/nice 的 guest。iowait 不作为可立即使用的空闲。 */
    for (int k=0;k<8;k++) {
      p+=strspn(p," \t");
      if (!isdigit((unsigned char)*p)) { ok=0; break; }
      errno=0;
      char *end;
      uint64_t v=strtoull(p,&end,10);
      if (errno || end==p || !isspace((unsigned char)*end) || v>UINT64_MAX-sum) { ok=0; break; }
      p=end;
      sum+=v;
      if (k==3) cur->idle[id]=v;
    }
    if (!ok) break;
    cur->total[id]=sum;
  }
  ok=ok && !ferror(fp) && seen==cur->online;
  fclose(fp);
  return ok ? 1 : -1;
}
static struct ta_budget ta_spare(struct ta_cpu_window *last,ta_mask online,long now) {
  struct ta_budget budget={.measured=-1};
  struct ta_cpu_window cur={.online=online,.at=now,.supported=1};
  int rc=online ? ta_read_counters(&cur) : -1;
  if (rc!=1) {
    if (!rc && !last->supported) budget.measured=0;
    if (rc<0 && online) last->supported=1;
    last->online=0;
    return budget;
  }
  long dt=now-last->at;
  if (online==last->online && dt>=800 && dt<=15000) budget.measured=1;
  for (ta_mask bits=online;budget.measured==1 && bits;bits&=bits-1) {
    int i=__builtin_ctzll(bits);
    uint64_t total=cur.total[i]-last->total[i], free_ticks=cur.idle[i]-last->idle[i];
    if (cur.total[i]<=last->total[i] || cur.idle[i]<last->idle[i] || free_ticks>total || total>1500000) {
      budget.measured=-1;break;
    }
    budget.spare[i]=(unsigned)(1000*free_ticks/total);
  }
  *last=cur;
  return budget;
}

/* 先复核已经分配的线程。新请求从最窄区域开始，按空闲份额扣掉预计消耗，
 * 重叠的候选区不能分别花掉同一批空闲时间。持有者的执行已计入系统忙时。 */
static int ta_admit(struct ta_budget *b,ta_mask target,unsigned demand,int owned) {
  if (b->measured<0 || __builtin_popcountll(target)<2 || demand>1000) return 0;
  if (!b->measured) return 1; /* 旧内核缺逐核统计时仍须通过线程负载、PSI 和权限核验。 */
  unsigned total=0, viable=0, reserve=owned?40:100;
  for (ta_mask bits=target;bits;bits&=bits-1) {
    unsigned spare=b->spare[__builtin_ctzll(bits)];
    if (spare>reserve) { total+=spare-reserve; viable++; }
  }
  if (viable<2 || (!owned && demand>total)) return 0;
  if (!owned) for (ta_mask bits=target;bits;bits&=bits-1) {
    unsigned *v=&b->spare[__builtin_ctzll(bits)];
    if (*v>reserve) *v-=((*v-reserve)*demand+total-1)/total;
  }
  return 1;
}
#endif
