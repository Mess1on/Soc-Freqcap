/* 独立执行：SF_TEST 且 TMP_RUN 指向专用 /data/local/tmp 子目录。
 * 虚拟进程树的 TID 永不传给内核；真实亲和性往返仅使用调用者自身 (tid=0)。 */
static ta_mask sf_ta_live[8];
static int sf_ta_writes, sf_ta_error, sf_ta_changed, sf_ta_unlogged;

static ta_mask sf_ta_get(int tid) {
  return tid >= 101 && tid < 108 ? sf_ta_live[tid - 100] : 0;
}
static int sf_ta_set(int tid, ta_mask m) {
  if (tid < 101 || tid >= 108) return 0;
  if (access(TA_JOURNAL, F_OK)) sf_ta_unlogged++;
  sf_ta_writes++;
  if (sf_ta_error==1 || sf_ta_error==tid) return 0;
  sf_ta_live[tid - 100] = sf_ta_changed ? 3 : m;
  return 1;
}
static void sf_ta_file(const char *path, const char *s) {
  if (write_text_file(path, s)) { perror(path); exit(2); }
}
static void sf_ta_task(int tid, const char *name, int start, int ticks, int uid) {
  char path[256], line[512];
  snprintf(path, sizeof path, TA_PROC "/100/task/%d", tid); mkdir(path, 0700);
  snprintf(path, sizeof path, TA_PROC "/100/task/%d/stat", tid);
  int n = snprintf(line, sizeof line, "%d (%s) S", tid, name);
  for (int f = 4; f <= 52; f++) n += snprintf(line+n, sizeof line-n, " %d", f == 14 ? ticks : f == 22 ? start : 0);
  sf_ta_file(path, line);
  snprintf(path, sizeof path, TA_PROC "/100/task/%d/status", tid);
  snprintf(line, sizeof line, "Name:\ttask\nTgid:\t100\nUid:\t%d\t%d\t%d\t%d\n", uid,uid,uid,uid);
  sf_ta_file(path, line);
  snprintf(path, sizeof path, TA_PROC "/100/task/%d/cpuset", tid);
  sf_ta_file(path, tid == 100 ? "/foreground" : "/top-app");
}
static void sf_ta_cpu(int cpu, int cap, int freq) {
  char path[256], line[32];
  snprintf(path, sizeof path, TA_CPU "/cpu%d", cpu); mkdir(path, 0700);
  snprintf(path, sizeof path, TA_CPU "/cpu%d/cpufreq", cpu); mkdir(path, 0700);
  snprintf(path, sizeof path, TA_CPU "/cpu%d/cpufreq/cpuinfo_max_freq", cpu);
  snprintf(line, sizeof line, "%d\n", freq); sf_ta_file(path, line);
  snprintf(path, sizeof path, TA_CPU "/cpu%d/cpu_capacity", cpu);
  snprintf(line, sizeof line, "%d\n", cap); sf_ta_file(path, line);
}
static void sf_ta_start(void) {
  ta_release("wait");
  sf_ta_error = sf_ta_changed = sf_ta_writes = 0;
  sf_ta_live[1] = 255; sf_ta_live[2] = 255;
  sf_ta_task(101, "Profile Saver", 20, 5, 10123);
  sf_ta_task(102, "arch_disk_io_0", 21, 6, 10123);
  sf_ta_file(TA_CPU "/online", "0-7");
  sf_ta_file(TA_SET "/top-app/effective_cpus", "0-7");
  sf_ta_file(TA_SET "/top-app/cgroup.procs", "100\n");
  ta_sample(1000, 100, 10123, 10, 1);
}
static void sf_ta_pair(void) {
  sf_ta_start();
  ta_sample(3000, 100, 10123, 10, 1);
}
/* 虚拟逐核计数：低算力四核独立控制，其他核保持空闲。 */
static void sf_ta_stat(int total,int low_idle) {
  char text[768]; int n=0;
  for (int i=0;i<8;i++) {
    int idle=i<4 ? low_idle : total;
    n+=snprintf(text+n,sizeof text-n,"cpu%d %d 0 0 %d 0 0 0 0 0 0\n",i,total-idle,idle);
  }
  sf_ta_file(TA_PROC "/stat",text);
}
static void sf_ta_rules(const char *text) {
  sf_ta_file(TA_RULES ".tmp",text);
  if (chmod(TA_RULES ".tmp",0600) || rename(TA_RULES ".tmp",TA_RULES)) { perror(TA_RULES); exit(2); }
}
static int sf_thread_checks(void) {
  if (strncmp(TMP_RUN, "/data/local/tmp/", 16) || strstr(TMP_RUN, "..") ||
      strncmp(SF_DATADIR,"/data/local/tmp/",16) || strstr(SF_DATADIR,"..") ||
      !access(TA_JOURNAL,F_OK) || !access(TA_PROC,F_OK) || !access(TA_RULES,F_OK) || !access(TA_RULES ".tmp",F_OK)) {
    fprintf(stderr, "请使用未占用的隔离目录\n"); return 2;
  }
  ta_get = sf_ta_get; ta_set = sf_ta_set;
  struct ta_plan p;
  const struct { const char *name; ta_mask online, maint, io; long v[TA_CPUS]; } shapes[] = {
    {"6+2",255,63,63,{792,792,792,792,792,792,1024,1024}},
    {"4+4 倒序",255,240,240,{1000,1000,1000,1000,500,500,500,500}},
    {"4+3+1",255,15,127,{400,400,400,400,760,760,760,1024}},
    {"3+4+1",255,7,127,{400,400,400,750,750,750,750,1024}},
    {"2+3+2+1",255,3,127,{400,400,600,600,600,820,820,1024}},
    {"7 核",127,31,31,{650,650,650,650,650,1024,1024}},
    {"9 核",511,15,255,{500,500,500,500,800,800,800,800,1024}},
    {"10 核交错",1023,85,255,{400,750,400,750,400,750,400,750,1000,1000}},
    {"非连续核号",0xa5,0x24,0xa4,{1000,0,400,0,0,400,0,800}},
    {"大核离线同构",15,0,0,{500,500,500,500,1024}},
    {"同档微小差异",15,0,0,{999,1000,1010,1024}},
    {"容量不完整",15,0,0,{0,500,700,1024}},
    {"只有一个可用低核",7,0,0,{500,1024,1024}},
    {"单核",1,0,0,{1024}}
  };
  for (size_t i=0; i<sizeof shapes/sizeof *shapes; i++) {
    p = ta_choose(shapes[i].online, shapes[i].v);
    sf_check(p.maint == shapes[i].maint && p.io == shapes[i].io, shapes[i].name, NULL);
  }
  p=ta_choose(255,shapes[4].v);
  sf_check(p.bands==4 && p.mid==124 && p.game==252 && p.peak==128 && ta_zone(p,TA_GAME_WORK,1)==124,
           "四档图形区和作业区保留全部中档",NULL);
  p=ta_choose(TA_BIT(63)|7,(long[TA_CPUS]){1024,975,940,[63]=915});
  sf_check(p.bands==2 && p.peak==3 && p.low==(TA_BIT(63)|4) && p.maint==p.low,
           "CPU63 与倒序分档，相邻差异不可串成一档",NULL);
  p=ta_choose(15,(long[TA_CPUS]){300,600,600,1000});
  sf_check(p.maint==7 && !ta_zone(p,TA_IO,1) && !ta_zone(p,TA_GAME_RENDER,1),"单低核仅自动维护可回退非峰值",NULL);
  sf_check(ta_role_of("DiskWriter-2",0,0,0)==TA_IO && ta_role_of("queued-work",0,0,0)==TA_IO &&
           ta_role_of("FileWriter",0,0,3)==TA_IO && !ta_role_of("FileWriter-",0,0,0) && !ta_role_of("DiskWriter-a",0,0,0),
           "读写角色只认精确名和合法编号",NULL);
  sf_check(ta_game_role_of("Job.worker_2",0,0,0)==TA_GAME_WORK && ta_game_role_of("TaskGraphBP 2",0,0,0)==TA_GAME_WORK &&
           ta_game_role_of("GLThread 7",0,0,0)==TA_GAME_RENDER && ta_game_role_of("Render Thread-3",0,0,0)==TA_GAME_RENDER &&
           !ta_game_role_of("GLThread_UI",0,0,0) && !ta_game_role_of("Job.worker--1",0,0,0) && !ta_role_of("GLThread 7",0,0,0),
           "游戏图形及作业按场景和后缀隔离",NULL);
  struct ta_request ranking[]={{10,TA_MAINT,4,30},{12,TA_GAME_RENDER,6,500},{13,TA_IO,4,10},{11,TA_IO,2,70},{9,TA_MAINT,4,30}};
  qsort(ranking,5,sizeof *ranking,ta_order);
  sf_check(ranking[0].tid==12 && ranking[1].tid==11 && ranking[2].tid==13 && ranking[3].tid==9 && ranking[4].tid==10,
           "新请求先图形，再按目标宽度、成本、线程号排序",NULL);
  struct ta_budget rooms={.measured=1,.spare={200,200,200,60}};
  sf_check(ta_admit(&rooms,3,180,0) && rooms.spare[0]==110 && rooms.spare[1]==110 && !ta_admit(&rooms,6,111,0) &&
           ta_admit(&rooms,6,110,0) && !ta_admit(&rooms,12,10,0) && ta_admit(&rooms,12,10,1),
           "重叠区按核扣预算，持有请求只复核空闲，不能重复占用",NULL);
  sf_check(ta_cost((struct ta_demand){0,0,100})==10 && ta_cost((struct ta_demand){21,10,300})==104 &&
           ta_cost((struct ta_demand){50,60,100})>1000,"预算成本包含排队、向上取整及空载下限",NULL);
  struct ta_options opts={.scan_s=7,.delay_s=2,.role={2,0,1,0}};
  char entries[]="org.example.notes=12--,10\norg.other.app=--01,-\n";
  sf_check(ta_profile_parse(entries,"org.example.notes",&opts) && opts.role[0]==2 && opts.role[1]==2 && opts.role[2]==1 &&
           opts.role[3]==0 && opts.scan_s==7 && opts.delay_s==10,"单包继承且不能重新授权全局系统角色",NULL);
  const char *bad_rows[]={"app.a=----,-\n","app.a=0000,01\n","app.a=0000,11\n","app.a=0030,-\n","app.a=12--,0",
                         "app.a=12--,0\napp.a=--01,-\n","app.a=12--,0\napp..b=----,2\n","app.2a=2222,0\n","app.a=2222,9\r\n"};
  for (unsigned i=0;i<sizeof bad_rows/sizeof *bad_rows;i++) {
    char copy[128]; strcpy(copy,bad_rows[i]); struct ta_options tmp=opts;
    sf_check(!ta_profile_parse(copy,"app.a",&tmp) && !memcmp(&tmp,&opts,sizeof tmp),"坏行整表拒绝且不部分覆盖",bad_rows[i]);
  }
  sf_check(ta_cpulist("1,4-5,63") == (TA_BIT(63)|50) && !ta_cpulist("0-64") && !ta_cpulist("7-3") &&
           !ta_cpulist("0-3,2") && !ta_cpulist("0-3,") && !ta_cpulist("0-3X"), "稀疏掩码与越界整组拒绝", NULL);
  p = ta_choose(255, shapes[2].v);
  sf_check(ta_target(p,p.maint,255,255)==15 && ta_target(p,p.io,255,255)==127 &&
           !ta_target(p,p.maint,255,63) && !ta_target(p,p.io,255,1) &&
           ta_target(p,p.maint,0xf3,0xf3)==3 && !ta_target(p,p.io,255,0), "只缩小完整允许范围，已有窄掩码不动", NULL);
  sf_check(ta_zone(p,TA_MAINT,1)==127 && ta_zone(p,TA_IO,1)==15 && ta_zone(p,TA_GAME_WORK,1)==112 &&
           !ta_zone(p,TA_GAME_RENDER,1) && !ta_zone(p,TA_GAME_WORK,2),"高级分组按实际多簇拓扑取值，单峰不绑单核",NULL);
  struct ta_plan dual=ta_choose(255,shapes[0].v);
  sf_check(!ta_zone(dual,TA_GAME_WORK,1) && ta_zone(dual,TA_GAME_RENDER,1)==192 && ta_zone(dual,TA_GAME_WORK,0)==63,
           "双簇没有中档就让回系统，不捏造中核",NULL);
  const char *protected[] = {"main","RenderThread","hwuiTask0","AnimationThread","UnityMain","binder:12_1",
    "AudioTrack","MediaCodec_23","VDecod2-0","Thread-0","pool-1-thread-1","arch_disk_io_X","DefaultDispatch"};
  for (size_t i=0; i<sizeof protected/sizeof *protected; i++)
    sf_check(ta_role_of(protected[i],0,0,0)==TA_SYSTEM,protected[i],NULL);
  sf_check(!ta_role_of("Profile Saver",1,0,0) && !ta_role_of("Profile Saver",0,-1,0) &&
           !ta_role_of("Profile Saver",0,0,1) && !ta_role_of("arch_disk_io_1",0,0,6),"主线程、负 nice、实时和截止期任务不碰",NULL);
  sf_check(ta_role_of("Jit thread pool",0,0,0)==TA_MAINT && ta_role_of("arch_disk_io_10",0,4,3)==TA_IO &&
           ta_role_of("glide-disk-cach",0,0,0)==TA_IO,"精确名、数字尾缀与 15 字节截断名",NULL);
  sf_check(ta_light(TA_IO,0,0,7,1000,100) && !ta_light(TA_IO,0,0,8,1000,100) &&
           ta_light(TA_IO,1,0,8,1000,100) && !ta_light(TA_IO,1,0,16,1000,100) &&
           !ta_light(TA_MAINT,1,10,9,2000,100) && !ta_light(TA_MAINT,0,1,1,16000,100),"进入与退出迟滞、回退及超时",NULL);
  sf_check(!ta_app_uid(1000) && ta_app_uid(110123) && !ta_app_uid(99001), "多用户应用 UID，排除系统和隔离服务", NULL);
  sf_check(ta_choose(255,shapes[0].v).game==192 && ta_choose(255,shapes[1].v).game==15 &&
           ta_choose(255,shapes[2].v).game==240 && ta_choose(0xa5,shapes[8].v).game==129,
           "游戏性能区按算力覆盖 6+2、倒序、三簇及稀疏核号",NULL);
  sf_check(ta_choose(255,(long[TA_CPUS]){400,400,400,400,560,560,560,1024}).game==240 &&
           ta_choose(0xa5,(long[TA_CPUS]){1024,0,400,0,0,560,0,560}).game==0xa1 &&
           !ta_choose(15,(long[TA_CPUS]){400,410,410,1024}).game,
           "单峰机按真实次高档补足，倒序稀疏核号与近同构安全降级",NULL);
  sf_check(!ta_choose(15,shapes[10].v).game && !ta_choose(255,(long[TA_CPUS]){1,1,1,1,1,1,1,4}).game &&
           !ta_target(p,p.game,255,63) && !ta_target(p,p.game,143,143),
           "同构、单峰单核、原有窄掩码或交集不足均不绑定",NULL);
  sf_check(ta_game_role_of("UnityGfxDeviceW",0,0,0)==TA_GAME_RENDER &&
           ta_game_role_of("Job.Worker 2",0,0,0)==TA_GAME_WORK && !ta_game_role_of("Job.Worker X",0,0,0) &&
           !ta_game_role_of("RenderThread",1,0,0) && !ta_game_role_of("RenderThread",0,-1,0) &&
           !ta_game_role_of("RHIThread",0,0,1),"游戏区分精确图形和编号作业，保护主线程及提权线程",NULL);
  sf_check(ta_game_role_of("TaskGraphNP 0",0,0,0)==TA_GAME_WORK && ta_game_role_of("Job.Worker",0,0,0)==TA_GAME_WORK &&
           ta_game_role_of("UnityGfxRenderS",0,0,0)==TA_GAME_RENDER && !ta_game_role_of("TaskGraphHP 0",0,0,0) &&
           !ta_game_role_of("TaskGraphNP bad",0,0,0) && !ta_game_role_of("TaskGraphNP",0,-2,0) &&
           !ta_role_of("UnityGfxRenderS",0,0,0),"引擎精确角色不跨日常、不匹配高优先级或任意后缀",NULL);
  const char *untouched[]={"UnityMain","UEGameThread","MediaCodec_loop","NativeThread","Thread-1","Profile Saver"};
  for (unsigned i=0; i<sizeof untouched/sizeof *untouched; i++)
    sf_check(!ta_game_role_of(untouched[i],0,0,0),untouched[i],NULL);
  sf_check(!ta_light(TA_GAME_RENDER,0,0,7,1000,100) && ta_light(TA_GAME_RENDER,0,0,8,1000,100) &&
           !ta_light(TA_GAME_RENDER,0,0,66,1000,100) && ta_light(TA_GAME_RENDER,1,0,79,1000,100) &&
           !ta_light(TA_GAME_RENDER,1,0,81,1000,100) && !ta_light(TA_GAME_WORK,0,0,4,1000,100),
           "游戏工作区间与持有区间分离，空闲或饱和回退",NULL);
  struct ta_runtime rt=ta_parse_runtime("  1000000000\t200000000 13");
  sf_check(rt.valid && rt.run==1000000000 && rt.wait==200000000 && !ta_parse_runtime("0 0 0").valid &&
           !ta_parse_runtime("1 2").valid && !ta_parse_runtime("1 -3 5").valid &&
           !ta_parse_runtime("1 2 3x").valid && !ta_parse_runtime("18446744073709551616 0 1").valid,
           "schedstat 三列解析，拒绝全零、残缺、负数、额外字段与溢出",NULL);
  sf_check(ta_runtime_ok(TA_MAINT,0,rt,ta_parse_runtime("1040000000 200000000 14"),0,4,1000,100) &&
           !ta_runtime_ok(TA_MAINT,0,rt,ta_parse_runtime("1040000000 200000001 14"),0,4,1000,100) &&
           !ta_runtime_ok(TA_IO,1,rt,ta_parse_runtime("1000000001 400000000 14"),0,0,1000,100),
           "执行加排队按纳秒判断，排队积压不能误判轻载",NULL);
  sf_check(!ta_runtime_ok(TA_GAME_RENDER,0,rt,ta_parse_runtime("1020000000 400000000 14"),0,2,1000,100) &&
           ta_runtime_ok(TA_GAME_RENDER,0,rt,ta_parse_runtime("1080000000 400000000 14"),0,8,1000,100) &&
           !ta_runtime_ok(TA_GAME_RENDER,1,rt,ta_parse_runtime("1100000000 910000000 14"),0,10,1000,100),
           "等待不算图形执行量，过度拥塞时即使已有分配也让位",NULL);
  sf_check(!ta_runtime_ok(TA_MAINT,1,rt,ta_parse_runtime("900000000 300000000 12"),0,0,1000,100) &&
           !ta_runtime_ok(TA_MAINT,1,rt,rt,0,30,1000,100) &&
           ta_runtime_ok(TA_MAINT,0,rt,(struct ta_runtime){0},1,4,1000,100),
           "调度计数回退不采信，缺失或停更用线程 CPU 时间判断",NULL);
  mkdir(TA_PROC,0700); mkdir(TA_CPU,0700); mkdir(TA_SET,0700);
  mkdir(TA_PROC "/100",0700); mkdir(TA_PROC "/100/task",0700); mkdir(TA_PROC "/200",0700);
  mkdir(TA_SET "/top-app",0700); mkdir(TA_SET "/foreground",0700);
  sf_ta_file(TA_SET "/foreground/cpus","0-7");
  sf_ta_file(TA_PROC "/100/cmdline","org.example.notes");
  sf_ta_file(TA_PROC "/200/cmdline","org.example.notes:push");
  sf_ta_task(100,"ui ) test",10,12,10123);
  sf_ta_task(103,"RenderThread",22,10,10123);
  struct ta_stat s;
  sf_check(ta_stat_read(100,100,&s)==1 && s.start==10 && s.ticks==12 && !strcmp(s.name,"ui ) test") &&
           !ta_parse_stat("100 (bad) S 0 0",100,&s),"stat 解析空格、右括号及截断",NULL);
  for (int i=0; i<8; i++) sf_ta_cpu(i,shapes[2].v[i],i<6?2200000:3100000);
  sf_ta_file(TA_CPU "/online","0-7");
  sf_check(ta_topology().source==TA_TOPO_CAPACITY,"优先使用每核容量来源",NULL);
  sf_check(ta_topology().io==127,"逐核算力优先于峰频",NULL);
  unlink(TA_CPU "/cpu2/cpu_capacity");
  sf_check(ta_topology().io==63,"缺一核容量时全组退回 policy 硬件峰频",NULL);
  sf_check(ta_topology().source==TA_TOPO_FREQ,"容量缺失时使用每核硬件频率",NULL);
  unlink(TA_CPU "/cpu2/cpufreq/cpuinfo_max_freq");
  sf_check(!ta_topology().io,"两种数据都不完整时不分配",NULL);
  mkdir(TA_CPU "/cpufreq",0700); mkdir(TA_CPU "/cpufreq/policy17",0700); mkdir(TA_CPU "/cpufreq/policy1",0700);
  sf_ta_file(TA_CPU "/cpufreq/policy17/related_cpus","2 0 4 6");
  sf_ta_file(TA_CPU "/cpufreq/policy17/cpuinfo_max_freq","2200000");
  sf_ta_file(TA_CPU "/cpufreq/policy1/affected_cpus","1,3,5,7");
  sf_ta_file(TA_CPU "/cpufreq/policy1/cpuinfo_max_freq","3100000");
  sf_check(ta_topology().game==170 && ta_topology().maint==85,"仅调频域时兼容乱序交错成员及非首核域号",NULL);
  sf_check(ta_topology().source==TA_TOPO_POLICY,"无逐核节点时按调频域重建拓扑",NULL);
  sf_ta_file(TA_CPU "/cpufreq/policy1/affected_cpus","0 1 3 5 7");
  sf_check(!ta_topology().game,"调频域重叠不猜算力",NULL);
  sf_ta_file(TA_CPU "/cpufreq/policy1/affected_cpus","1 3 5");
  sf_check(!ta_topology().io,"调频域覆盖不完整不写",NULL);
  sf_ta_cpu(2,400,2200000);
  sf_ta_file(TA_CPU "/present","0-6");
  sf_check(!ta_topology().online,"在线范围超出物理核心时整组让位",NULL);
  sf_ta_file(TA_CPU "/present","0-7");
  strcpy(g_scr_path,TMP_RUN "/ta-panel"); sf_ta_file(g_scr_path,"1");
  cfg.thread_alloc=1; cfg.thread_alloc_game=0; cfg.strategy=0; g_fast_ready=1;
  g_ai_fg_evidence=AI_FG_INFERRED; g_acc_kind=-1; g_fg_window_evidence=FG_WIN_UNKNOWN;
  strcpy(g_fg,"org.example.notes"); strcpy(g_fast_pkg,g_fg); strcpy(g_fg_src,"top");
  unsigned leader_hash=fg_hash(g_fg)*201u;
  sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n200\n");
  g_fast_key=(struct fg_top_key){.ids={100,200},.count=2,.names=leader_hash+fg_hash("org.example.notes:push")*401u};
  sf_check(ta_primary(g_fg,&g_fast_key)==100 && ta_allowed(100,100,1)==255,"同包子进程不分配，允许主线程在 foreground",NULL);
  sf_ta_file(TA_PROC "/200/cmdline","org.example.other");
  sf_check(!ta_primary(g_fg,&g_fast_key),"前台主进程集合中出现新包时让位",NULL);
  g_fast_key.mixed=1; g_ai_fg_evidence=AI_FG_UNKNOWN; strcpy(g_fg_src,"top");
  const char *helpers[]={"com.tencent.wetype:hld","com.oplus.ttsaccessibilityengine:tts",
    "com.google.android.webview:sandboxed_process0:org.chromium.content.app.SandboxedProcessService0:1"};
  for (unsigned k=0; k<sizeof helpers/sizeof *helpers; k++) {
    sf_ta_file(TA_PROC "/200/cmdline",helpers[k]);
    sf_check(!ta_primary(g_fg,&g_fast_key) && !strcmp(ta.why,"snapshot_changed"),"同 PID 改名使旧证据失效",NULL);
    g_fast_key.names=leader_hash+fg_hash(helpers[k])*401u;
    sf_check(!ta_gate(1,1) && ta_primary(g_fg,&g_fast_key)==100 && g_ai_fg_evidence==AI_FG_UNKNOWN,
             "已知服务与主进程共存，不借用或放宽 AI 证据",helpers[k]);
  }
  /* 重放常驻输入法 + 语音服务 + WebView，不手工伪造快路径的候选结果。 */
  sf_ta_start();
  sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n200\n201\n202\n");
  g_fast_key=(struct fg_top_key){.ids={100,200,201,202},.count=4,.names=leader_hash};
  char candidate[PKG_LEN]="", cmd[PKG_LEN];
  for (int k=0;k<3;k++) {
    char path[192]; snprintf(path,sizeof path,TA_PROC "/%d",200+k); mkdir(path,0700);
    snprintf(path,sizeof path,TA_PROC "/%d/cmdline",200+k); sf_ta_file(path,helpers[k]);
    g_fast_key.names+=fg_hash(helpers[k])*(401u+2u*k);
    strcpy(cmd,helpers[k]); fg_add_candidate(candidate,sizeof candidate,cmd,&g_fast_key.mixed,&g_fast_key.ambiguous);
  }
  strcpy(cmd,g_fg); fg_add_candidate(candidate,sizeof candidate,cmd,&g_fast_key.mixed,&g_fast_key.ambiguous);
  strcpy(g_fast_pkg,candidate);
  sf_check(g_fast_key.mixed && !g_fast_key.ambiguous && !ta_gate(1,1) && ta_primary(g_fg,&g_fast_key)==100,
           "实机组合：无窗口推送时唯一 top 主进程通过严格复核",NULL);
  sf_ta_file(TA_PROC "/100/oom_score_adj","200\n");
  sf_check(!ta_primary(g_fg,&g_fast_key) && !strcmp(ta.why,"need_window"),"前台服务残留 top-app 不能单独授权",NULL);
  g_fg_window_evidence=FG_WIN_DIRECT;
  sf_check(ta_primary(g_fg,&g_fast_key)==100,"同包直接窗口可以消除服务提示歧义",NULL);
  g_fg_window_evidence=FG_WIN_UNKNOWN;sf_ta_file(TA_PROC "/100/oom_score_adj","0\n");
  sf_check(ta_primary(g_fg,&g_fast_key)==100,"正常前台仍按完整快照复核",NULL);
  ta_sample(3000,100,10123,10,1);
  sf_check(ta_active()==2 && !ta_pending() && sf_ta_writes==2,"实机组合：日常两类通过写前与写后复核",NULL);
  /* 调度组中的非应用计时进程换 PID 时，不拆掉已核验的日用会话。 */
  mkdir(TA_PROC "/230",0700); mkdir(TA_PROC "/231",0700);
  sf_ta_file(TA_PROC "/230/cmdline","sleep"); sf_ta_file(TA_PROC "/231/cmdline","sleep");
  long rotated[]={100,200,201,202,231};
  sf_check(ta_keep_daily(rotated,5),"仅多出计时进程允许立刻复核，原分配不重置",NULL);
  g_fast_key.ids[4]=230; g_fast_key.count=5; g_fast_key.names+=fg_hash("sleep")*461u;
  sf_check(ta_primary(g_fg,&g_fast_key)==100 && ta_keep_daily(rotated,5) && ta_keep_daily(rotated,4) &&
           ta_active()==2 && sf_ta_writes==2,"计时进程轮换或退出不产生新写入",NULL);
  g_acc_kind=1; strcpy(g_acc_seen,g_fg);
  sf_check(ta_keep_daily(rotated,5),"已核验的同包窗口下计时进程变化不反复重绑",NULL);
  g_acc_kind=0;sf_check(!ta_keep_daily(rotated,5),"单行切换提示不能延续线程会话",NULL);g_acc_kind=-1;
  sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n200\n201\n202\n231\n");
  sf_check(!ta_current(),"等待可保留不等于授权写入，写入仍要求完整 PID 快照",NULL);
  sf_ta_file(TA_PROC "/231/cmdline","org.other.app");
  sf_check(!ta_keep_daily(rotated,5) && !ta_keep_daily(rotated,3) && !ta_keep_daily(rotated,-1),
           "新应用、非计时进程离开或缺测必须撤回",NULL);
  sf_ta_file(TA_PROC "/231/cmdline","sleep");
  sf_ta_task(100,"app",99,0,10123);
  sf_check(!ta_keep_daily(rotated,5),"同 PID 主进程启动时间变化不得保留",NULL);
  sf_ta_task(100,"ui ) test",10,12,10123);
  sf_ta_file(TA_PROC "/201/cmdline","org.example.second");
  sf_check(!ta_keep_daily(rotated,5),"计时轮换伴随其他进程改名必须撤回",NULL);
  ta_tick(1);
  sf_check(!ta_count && sf_ta_live[1]==255 && sf_ta_live[2]==255 && ta.why && !strcmp(ta.why,"multi_app"),
           "实机组合：真实竞争前台出现即撤回",NULL);
  g_fast_key=(struct fg_top_key){.ids={100,200},.count=2,.mixed=1};
  sf_ta_file(TA_PROC "/200/cmdline","com.android.systemui");
  g_fast_key.names=leader_hash+fg_hash("com.android.systemui")*401u;
  sf_check(!ta_primary(g_fg,&g_fast_key) && !strcmp(ta.why,"need_window"),"可显示窗口的辅助项另需确认",NULL);
  g_acc_kind=1; strcpy(g_acc_seen,g_fg);
  sf_check(!ta_gate(1,1) && ta_primary(g_fg,&g_fast_key)==100,"已核验同包窗口允许明确辅助项",NULL);
  g_acc_kind=0; sf_check(ta_gate(1,1)!=NULL,"仅切换提示时不写",NULL);
  g_acc_kind=1; strcpy(g_acc_seen,"org.example.next"); sf_check(ta_gate(1,1)!=NULL,"窗口推送冲突立即让位",NULL);
  g_acc_kind=-1; g_fg_window_evidence=FG_WIN_DIRECT;
  const char *other[]={"org.example.other:push","com.android.incallui","org.ime.live","com.oppo.launcher",
                      "org.example.gameassist","com.android.camera","org.example:sandboxed_processFake"};
  for (unsigned k=0; k<sizeof other/sizeof *other; k++) {
    sf_ta_file(TA_PROC "/200/cmdline",other[k]);
    g_fast_key.names=leader_hash+fg_hash(other[k])*401u;
    sf_check(!ta_primary(g_fg,&g_fast_key) && !strcmp(ta.why,"multi_app"),"独立焦点也不能放行其他应用或受保护进程",other[k]);
  }
  g_fg_window_evidence=FG_WIN_UNKNOWN; g_fast_key.mixed=0; g_ai_fg_evidence=AI_FG_INFERRED;
  g_fast_key.ambiguous=1; sf_check(!ta_primary(g_fg,&g_fast_key),"歧义快照拒绝",NULL); g_fast_key.ambiguous=0;
  sf_ta_file(TA_PROC "/200/cmdline",g_fg);
  sf_check(!ta_primary(g_fg,&g_fast_key),"同包多主进程拒绝猜测",NULL);
  g_fast_key.count=1; g_fast_key.mixed=1; g_fast_key.names=leader_hash;
  sf_check(!ta_primary(g_fg,&g_fast_key),"混合前台让位",NULL);
  g_fast_key.mixed=0; g_fast_key.incomplete=1;
  sf_check(!ta_primary(g_fg,&g_fast_key),"截断快照让位",NULL);
  g_fast_key.incomplete=0; strcpy(g_pkgs[0],g_fg); g_npkg=1;
  sf_check(!ta_primary(g_fg,&g_fast_key),"日常开关不得处理名单游戏",NULL); g_npkg=0;
  sf_check(!ta_gate(1,1) && ta_gate(0,1) && ta_gate(1,0) && ta_gate(1,-1),"只允许前台和亮屏均可信",NULL);
  sf_ta_start();
  sf_check(ta.n==2 && !ta_count && !sf_ta_writes && !strcmp(ta_status(),"sample"),"第一轮只采样，不碰渲染线程",NULL);
  sf_check(ta_wait_ms(1100,5000)==900 && ta_wait_ms(1100,250)==250 && !ta_wait_ms(2000,5000),
           "首个样本按剩余时间复核，不能延长更短的事件等待",NULL);
  ta_sample(1200,100,10123,10,1);
  sf_check(!sf_ta_writes && ta.next_scan==9000,"快速事件不重扫或抢写",NULL);
  ta_sample(3000,100,10123,10,1);
  sf_check(ta.maint==1 && ta.io==1 && sf_ta_live[1]==15 && sf_ta_live[2]==127 && !ta_pending() &&
           !strcmp(ta_status(),"active"),"维护和读写分别按实测拓扑分配",ta_status());
  sf_check(ta_wait_ms(3100,5000)==2900,"稳定期按原复核节奏，不高频唤醒",NULL);
  ta.next_scan=3500;
  sf_check(ta_wait_ms(3500,5000)==500,"扫描到期早于下一次采样时不能空转",NULL);
  ta.next_scan=9000;
  long begin=mono_ms();
  for(int i=0;i<100;i++) ta_sample(5000+2000*i,100,10123,10,1);
  printf("虚拟目录 100 轮复核：%ld ms，写入共 %d 次\n",mono_ms()-begin,sf_ta_writes);
  sf_check(sf_ta_writes==2 && !sf_ta_unlogged && !access(TA_JOURNAL,F_OK),"先落账，稳定期不复写",NULL);
  sf_ta_task(101,"Profile Saver",20,90,10123);
  ta_sample(205000,100,10123,10,1);
  sf_check(sf_ta_live[1]==255 && ta_count==1 && ta.io==1,"单线程负载反弹只撤该线程",NULL);
  ta_sample(207000,100,10123,10,25);
  sf_check(!ta_count && sf_ta_live[2]==255,"整机压力升高释放全部",NULL);
  sf_ta_file(TA_PROC "/100/task/101/schedstat","1000000000 30000000 100\n");sf_ta_pair();
  sf_ta_file(TA_PROC "/100/task/101/schedstat","1000100000 300000000 101\n");ta_sample(5000,100,10123,10,1);
  sf_check(!ta.maint && ta.io==1 && sf_ta_live[1]==255 && sf_ta_live[2]==127,"仅撤回排队繁忙的维护线程",NULL);
  unlink(TA_PROC "/100/task/101/schedstat");
  sf_ta_pair(); sf_ta_live[1]=255; sf_ta_live[2]=7;
  ta_sample(5000,100,10123,10,1); ta_sample(9000,100,10123,10,1);
  sf_check(!ta_count && sf_ta_writes==2 && sf_ta_live[2]==7 && !strcmp(ta_status(),"yield"),"外部扩大或收紧都不争抢",NULL);
  sf_ta_start(); sf_ta_live[1]=63; ta_sample(3000,100,10123,10,1);
  sf_check(ta_count==1 && sf_ta_live[1]==63 && !strcmp(ta_status(),"partial"),"保留原有较窄限制，显示部分生效",NULL);
  sf_ta_pair(); sf_ta_task(101,"RenderThread",20,5,10123); ta_sample(5000,100,10123,10,1);
  sf_check(ta_count==1 && sf_ta_live[1]==255,"同一线程改名立即撤回",NULL);
  sf_ta_pair(); sf_ta_task(101,"Profile Saver",88,5,10123); unlink(TA_PROC "/100/task/102/stat"); ta_release("wait");
  sf_check(!ta_count && sf_ta_writes==2,"TID 复用及线程退出都不重放",NULL);
  sf_ta_pair(); sf_ta_task(100,"app",55,0,10123); ta_release("wait");
  sf_check(sf_ta_writes==2 && !ta_count,"PID 复用不重放",NULL); sf_ta_task(100,"app",10,0,10123);
  sf_ta_pair(); sf_ta_task(101,"Profile Saver",20,5,10124); ta_release("wait");
  sf_check(sf_ta_writes==3 && sf_ta_live[1]==15,"UID 变化不写对应 TID",NULL);
  sf_ta_pair(); sf_ta_file(TA_SET "/top-app/effective_cpus","0-6"); ta_release("wait");
  sf_check(!ta_count && sf_ta_live[1]==127 && sf_ta_live[2]==127,"恢复不越过新 cpuset",NULL);
  sf_ta_pair(); sf_ta_file(TA_CPU "/online","0-6"); ta_release("wait");
  sf_check(ta_pending()==2 && sf_ta_writes==2,"原始范围有核离线时只保留凭据",NULL);
  sf_ta_file(TA_CPU "/online","0-7"); ta_release("wait");
  sf_check(!ta_count && sf_ta_live[1]==255 && sf_ta_live[2]==255,"重新在线后完成撤回",NULL);
  sf_ta_pair(); sf_ta_file(TA_CPU "/online","1-7"); sf_ta_live[1]=14; sf_ta_live[2]=126;
  ta_sample(5000,100,10123,10,1);
  sf_check(ta_pending()==2 && sf_ta_writes==2,"已分配核心离线造成的掩码遮挡不丢凭据",NULL);
  sf_ta_file(TA_CPU "/online","0-7"); sf_ta_live[1]=15; sf_ta_live[2]=127; ta_release("wait");
  sf_check(!ta_count && sf_ta_live[1]==255 && sf_ta_live[2]==255,"遮挡解除重新精确核验",NULL);
  sf_ta_start(); unlink(TA_PROC "/100/task/101/cpuset");
  mkdir(TA_UNIFIED,0700); mkdir(TA_UNIFIED "/top-app",0700);
  sf_ta_file(TA_UNIFIED "/top-app/cpuset.cpus.effective","0-7");
  sf_ta_file(TA_PROC "/100/task/101/cgroup","0::/top-app\n");
  sf_check(ta_allowed(100,101,1)==255,"统一层级使用实际有效 CPU 范围",NULL);
  sf_ta_file(TA_PROC "/100/task/101/cgroup","0::/background\n");
  sf_check(!ta_allowed(100,101,1),"统一层级后台组不分配",NULL);
  sf_ta_file(TA_PROC "/100/task/101/cgroup","4:cpuset:/foreground\n0::/background\n");
  sf_check(ta_allowed(100,101,1)==255,"混合挂载以实际 cpuset 控制器为准",NULL);
  mkdir(TA_SET "/top-app/other",0700);sf_ta_file(TA_SET "/top-app/other/cpus","0-7");
  sf_ta_file(TA_PROC "/100/task/101/cgroup","4:cpu,cpuset,cpuacct:/top-app/other\n0::/background\n");
  sf_check(!ta_allowed(100,101,1),"子组不能拿名义范围冒充有效范围",NULL);
  sf_check(!ta_allowed(100,101,0),"恢复也不能使用子组名义范围扩核",NULL);
  sf_ta_file(TA_SET "/top-app/other/effective_cpus","0,2-5");
  sf_check(ta_allowed(100,101,1)==61,"合并挂载的 cpuset 控制器读取子组实际允许范围",NULL);
  sf_ta_file(TA_PROC "/100/task/101/cgroup","4:cpuset:/top-app-fake/other\n");
  sf_check(!ta_allowed(100,101,1),"相似前缀不能冒充前台子组",NULL);
  mkdir(TA_UNIFIED "/top-app/worker",0700);sf_ta_file(TA_UNIFIED "/top-app/worker/cpuset.cpus.effective","0-3");
  sf_ta_file(TA_PROC "/100/task/101/cgroup","0::/top-app/worker\n");
  sf_check(ta_allowed(100,101,1)==15,"统一层级前台子组不借用父组",NULL);
  sf_ta_start(); sf_ta_error=1; ta_sample(3000,100,10123,10,1); ta_sample(5000,100,10123,10,1);
  sf_check(!ta_count && sf_ta_writes==2 && !strcmp(ta_status(),"denied"),"写入被拒不刷写、不报成功",NULL);
  sf_ta_start(); sf_ta_changed=1; ta_sample(3000,100,10123,10,1);
  sf_check(!ta_count && !ta_active() && sf_ta_live[1]==3,"写后回读不符让位",NULL);
  sf_ta_pair(); sf_ta_error=1; ta_release("handback");
  sf_check(ta_pending()==2 && game_release_pending() && !game_exit_blocked() && !strcmp(ta_status(),"pending"),"恢复失败可见且不锁死游戏退出",NULL);
  sf_ta_error=0; ta_release("wait"); sf_check(!ta_count && access(TA_JOURNAL,F_OK),"下轮重试恢复成功",NULL);
  sf_ta_pair(); ta_count=0; memset(ta_owned,0,sizeof ta_owned); ta_recover();
  sf_check(!ta_bad && !ta_count && sf_ta_writes==4 && sf_ta_live[1]==255,"崩溃重启后从同次启动账本恢复",NULL);
  sf_ta_pair(); ta_count=0; ta_boot[0]=ta_boot[0]=='0'?'1':'0'; ta_recover(); ta_boot[0]=0;
  sf_check(!ta_bad && !ta_count && sf_ta_writes==2,"跨启动周期拒绝重放",NULL);
  sf_ta_start(); sf_ta_file(TA_SET "/top-app/cgroup.procs","200"); ta_sample(3000,100,10123,10,1);
  sf_check(!ta_count && !sf_ta_writes,"写前前台已变则取消",NULL);
  sf_ta_start(); sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n?\n200\n");ta_sample(3000,100,10123,10,1);
  sf_check(!ta_count && !sf_ta_writes,"前台列表的合法前缀不能掩盖损坏尾部",NULL);
  sf_ta_start();sf_ta_file(GAME_LIST,"org.example.notes\n");ta_sample(3000,100,10123,10,1);
  sf_check(!ta_count && !sf_ta_writes,"写入前游戏名单已改变，不沿用日常授权",NULL);unlink(GAME_LIST);
  cfg.threads=(struct ta_options){.scan_s=2,.delay_s=4,.role={1,2,0,0}};
  sf_ta_start();ta_sample(3000,100,10123,10,1);
  sf_check(!ta_count && ta.n==1 && ta.next_scan==5000 && ta.why && !strcmp(ta.why,"delay"),"延迟期只采样，禁用读写，不缩短新线程扫描间隔",NULL);
  ta_sample(5000,100,10123,10,1);
  sf_check(ta.maint==1 && !ta.io && sf_ta_live[1]==127 && sf_ta_live[2]==255,"延迟到期按用户所选非峰值区分配",NULL);
  cfg.threads.role[0]=2;ta_tick(1);
  sf_check(!ta_count && ta.why && !strcmp(ta.why,"roles_off"),"两类都由系统处理时不扫描并还原旧归属",NULL);
  cfg.threads=(struct ta_options){.scan_s=8};
  sf_ta_pair(); sf_ta_rules("org.example.notes=22--,-\n");
  sf_check(!ta_current() && ta.why && !strcmp(ta.why,"rules_changed"),"写前拦截规则代次更换",NULL);
  ta_sample(3010,100,10123,10,1);
  sf_check(!ta_count && !ta.n && sf_ta_live[1]==255 && sf_ta_live[2]==255 && ta.why && !strcmp(ta.why,"app_system"),
           "未到采样期也撤回，专属全系统不扫描",NULL);
  uint64_t gen=ta.profile.generation;
  struct ta_profile profile;
  sf_check(gen && ta_profile_load(&profile,g_fg,110123,gen) && !profile.options.role[0] && !profile.options.role[1],
           "主用户规则不扩展到其他用户",NULL);
  sf_check(ta_profile_load(&profile,"org.example.other",10123,gen) && !profile.options.role[0],"不跨包继承",NULL);
  sf_ta_rules("org.example.notes=12--,3\n");
  sf_check(!ta_profile_load(&profile,g_fg,10123,gen),"旧版本号不接受替换后的文件",NULL);
  ta_sample(3100,100,10123,10,1); ta_sample(5100,100,10123,10,1);
  sf_check(!ta_count && ta.n==1 && ta.not_before==6100,"新偏好重建延迟及角色筛选",NULL);
  ta_sample(6100,100,10123,10,1);
  sf_check(ta.maint==1 && !ta.io && sf_ta_live[1]==127 && !cfg.threads.role[0],"应用偏好不改全局调节",NULL);
  sf_ta_rules("org.example.notes=0000,1\ninvalid\n"); ta_sample(6200,100,10123,10,1);
  sf_check(!ta.pid && !ta_count && sf_ta_live[1]==255 && ta.why && !strcmp(ta.why,"rules_invalid"),"坏行撤回，不能借全局回退授权",NULL);
  chmod(TA_RULES,0644); sf_check(!ta_rule_generation(&gen),"偏好权限过宽拒绝",NULL); chmod(TA_RULES,0600);
  sf_check(!link(TA_RULES,TA_RULES ".tmp") && !ta_rule_generation(&gen),"偏好多链接拒绝",NULL);
  unlink(TA_RULES ".tmp"); unlink(TA_RULES);
  sf_check(!symlink(TA_CPU "/online",TA_RULES) && !ta_rule_generation(&gen),"偏好软链拒绝",NULL); unlink(TA_RULES);
  sf_check(ta_rule_generation(&gen) && !gen,"删除偏好恢复全局",NULL);
  struct ta_cpu_window cpu_window={0};
  sf_check(!ta_spare(&cpu_window,3,1000).measured,"无逐核节点时按原安全策略降级",NULL);
  sf_ta_file(TA_PROC "/stat","cpu0 2 0 0 3 0 0 0 0\ncpu1 2 0 0 3 0 0 0 0\n");
  sf_check(ta_spare(&cpu_window,3,2000).measured<0,"首轮不推测有余量",NULL);
  sf_ta_file(TA_PROC "/stat","cpu0 2 0 0 23 70 0 0 10 70 1\ncpu1 12 0 0 93 0 0 0 0\n");
  rooms=ta_spare(&cpu_window,3,3000);
  sf_check(rooms.measured==1 && rooms.spare[0]==200 && rooms.spare[1]==900,"只算真正空闲，不把 iowait 或 guest 重复计入",NULL);
  sf_ta_stat(10,0); sf_check(ta_spare(&cpu_window,3,4000).measured<0,"逐核计数回退时不放行",NULL);
  sf_ta_file(TA_PROC "/stat","cpu0 1 1 1 1 1 1 1 1\ncpu0 2 2 2 2 2 2 2 2\n");
  sf_check(ta_spare(&cpu_window,1,5000).measured<0,"逐核重复拒绝",NULL);
  sf_ta_file(TA_PROC "/stat","cpu0 1 1 1 1 1 1 1 1");
  sf_check(ta_spare(&cpu_window,1,6000).measured<0,"无行尾的截断统计拒绝",NULL);
  unlink(TA_PROC "/stat"); sf_check(ta_spare(&cpu_window,1,7000).measured<0,"已支持统计后丢失不能切回无预算模式",NULL);
  sf_ta_stat(100,10); sf_ta_start(); sf_ta_stat(300,110); ta_sample(3000,100,10123,10,1);
  sf_check(ta_active()==2 && !ta_pending(),"余量充足允许两类线程",NULL);
  sf_ta_stat(500,110); ta_sample(5000,100,10123,10,1);
  sf_check(!ta.maint && ta.io && sf_ta_live[1]==255 && ta.why && !strcmp(ta.why,"zone_busy"),"低档拥塞仅撤回受影响区域",NULL);
  sf_ta_stat(700,210); ta_sample(7000,100,10123,10,1);
  sf_check(!ta.maint && ta.io && sf_ta_writes==3,"撤回后四秒内不抢回",NULL);
  sf_ta_stat(900,310); ta_sample(9000,100,10123,10,1);
  sf_check(ta_active()==2 && sf_ta_writes==4,"冷却后重新评估",NULL);
  sf_ta_cpu(2,760,2200000); sf_ta_stat(1100,410); ta_sample(11000,100,10123,10,1);
  sf_check(!ta_count && ta.why && !strcmp(ta.why,"layout_changed"),"在线集合未变但算力区变化，撤回旧目标",NULL);
  sf_ta_cpu(2,400,2200000); cfg.threads.role[1]=1;
  sf_ta_stat(100,0); sf_ta_start(); sf_ta_stat(1100,103); sf_ta_error=101; ta_sample(3000,100,10123,10,1);
  sf_check(ta.io && !ta.maint && sf_ta_writes==2 && sf_ta_live[2]==15,"首个请求被拒，不扣后续请求的预算",NULL);
  sf_ta_error=0; sf_ta_stat(100,0); sf_ta_start(); sf_ta_stat(1100,103); ta_sample(3000,100,10123,10,1);
  sf_check(ta.maint && !ta.io && sf_ta_writes==1,"共享预算只够一条时按稳定次序处理",NULL);
  sf_ta_task(101,"Profile Saver",20,100,10123); sf_ta_error=101; sf_ta_stat(1300,203); ta_sample(5000,100,10123,10,1);
  sf_check(ta_pending()==1 && !ta_active() && sf_ta_live[2]==255 && sf_ta_writes==2,"旧请求恢复失败阻止本轮新分配",NULL);
  sf_ta_error=0; ta_release("wait"); cfg.threads.role[1]=0; unlink(TA_PROC "/stat");
  sf_ta_pair(); ta_sample(5000,200,10124,25,1);
  sf_check(!ta_count && sf_ta_writes==4,"切换进程先恢复旧范围",NULL);
  sf_ta_pair(); cfg.thread_alloc=0; ta_tick(1);
  sf_check(!ta_count && !strcmp(ta_status(),"off"),"关闭开关释放",NULL); cfg.thread_alloc=1;
  sf_ta_pair(); cfg.strategy=1; ta_tick(1);
  sf_check(!ta_count && !strcmp(ta_status(),"smart"),"智能模式释放并保留选项",NULL); cfg.strategy=0;
  sf_ta_pair(); g_screen_off=1; ta_tick(1);
  sf_check(!ta_count && !strcmp(ta_status(),"screen"),"熄屏释放",NULL); g_screen_off=0;
  sf_ta_pair(); g_cam_hold=1; ta_tick(1);
  sf_check(!ta_count && !strcmp(ta_status(),"camera"),"相机保护释放",NULL); g_cam_hold=0;
  sf_ta_pair(); strcpy(g_state,"game"); strcpy(g_reason,"camera"); ta_tick(1);
  sf_check(!ta_count && !strcmp(ta_status(),"handback"),"扫码临时交权释放",NULL);
  sf_ta_pair(); strcpy(g_reason,"app"); ta_tick(1);
  sf_check(!ta_count && sf_ta_writes==4,"满血应用释放",NULL);
  sf_ta_pair(); strcpy(g_reason,"game"); ta_tick(1);
  sf_check(!ta_count && sf_ta_writes==4,"进入游戏先撤日用，游戏默认关闭",NULL);
  /* 同一个主进程在名单中时只有游戏开关能授权。使用模拟 TID，绝不触及真实游戏。 */
  strcpy(g_pkgs[0],g_fg); g_npkg=1; strcpy(g_game,g_fg); g_fast_key.game=1;
  cfg.thread_alloc=0; cfg.thread_alloc_game=1;
  sf_check(ta_gate(1,1) && !ta_primary(g_fg,&g_fast_key),"仅游戏进程和名单不能代替窗口确认",NULL);
  g_fg_window_evidence=FG_WIN_DIRECT;
  sf_check(!ta_gate(1,1) && ta_primary(g_fg,&g_fast_key)==100,"仅游戏开关配合名单和焦点可授权",NULL);
  g_nmode=1; strcpy(g_modes[0].pkg,g_fg); g_modes[0].pct=MODE_FULL;
  sf_check(ta_gate(1,1) && !strcmp(ta_gate(1,1),"handback"),"满血应用即使同时在游戏名单也不分配线程",NULL);
  g_nmode=0;
  sf_ta_task(104,"Job.Worker-2",23,0,10123);
  sf_ta_task(105,"UnityMain",24,0,10123);
  sf_ta_live[3]=sf_ta_live[4]=sf_ta_live[5]=255; sf_ta_writes=0;
  ta_sample(1000,100,10123,10,1);
  int step=(int)sysconf(_SC_CLK_TCK)/2;
  sf_ta_task(103,"RenderThread",22,10+step,10123);
  ta_sample(3000,100,10123,10,1);
  sf_check(ta.n==2 && !sf_ta_writes && !strcmp(ta_status(),"sample"),"游戏单段达标不写，不沿用日常角色",NULL);
  sf_check(ta_wait_ms(4000,410)==410,"仅观察保留帧源采样周期，不因线程到期空转",NULL);
  sf_ta_task(103,"RenderThread",22,10+2*step,10123);
  ta_sample(5000,100,10123,10,1);
  sf_check(ta.render==1 && ta.work==1 && ta_active()==2 && !ta_pending() && !game_release_pending() &&
           sf_ta_live[3]==240 && sf_ta_live[4]==127 && sf_ta_live[5]==255 && sf_ta_writes==2,
           "图形与轻作业各自回读，不阻塞频率交权也不动游戏主逻辑",NULL);
  ta_sample(7000,100,10123,10,-1);
  sf_check(!ta_count && sf_ta_live[3]==255 && sf_ta_live[4]==255 && ta.why && !strcmp(ta.why,"no_pressure"),
           "游戏压力缺测立即恢复，不沿用旧样本",NULL);
  ta_sample(9000,100,10123,10,1);
  sf_check(!ta_count,"压力恢复后重新积累连续样本",NULL);
  ta_sample(11000,100,10123,10,1);
  sf_check(ta.work==1 && !ta.render && sf_ta_live[3]==255,"图形空闲时仅处理稳定的轻作业",NULL);
  g_fg_window_evidence=FG_WIN_UNKNOWN; ta_tick(1);
  sf_check(!ta_count && !ta_active() && sf_ta_live[4]==255 && ta.why && !strcmp(ta.why,"need_window"),
           "窗口证据丢失时撤回所有游戏线程",NULL);
  g_fg_window_evidence=FG_WIN_DIRECT;
  ta_sample(12000,100,10123,10,1);ta_sample(13000,100,10123,10,1);
  sf_ta_file(TA_SET "/top-app/effective_cpus","0-6");sf_ta_live[4]=127;
  ta_sample(14000,100,10123,10,1);
  sf_ta_file(TA_SET "/top-app/effective_cpus","0-7");sf_ta_live[4]=255;
  ta_sample(15000,100,10123,10,1);
  sf_check(!ta.work && !ta_count,"切组后不能沿用上一个可用范围的游戏样本",NULL);
  ta_sample(16000,100,10123,10,1);
  sf_check(ta.work==1 && sf_ta_live[4]==127,"同一有效目标重新累计两次才允许写入",NULL);
  ta_release("wait");
  for(int tid=300;tid<330;tid++) sf_ta_task(tid,"TaskGraphNP 1",tid,0,10123);
  sf_ta_task(330,"UnityGfxRenderS",330,0,10123);
  ta_sample(18000,100,10123,10,1);
  int render_seen=0;
  for (int i=0;i<ta.n;i++) render_seen+=ta.watch[i].tid==103 || ta.watch[i].tid==330;
  sf_check(ta.n==TA_MAX && render_seen==2 && !ta_count,"游戏工作池再多也保留图形提交候选",NULL);
  ta_release("wait");g_fg_window_evidence=FG_WIN_UNKNOWN;
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nTHREAD_SCAN_SEC=30\nTHREAD_DELAY_SEC=10\nTHREAD_MAINT=2\nTHREAD_IO=1\nTHREAD_WORK=2\nTHREAD_RENDER=1\n");
  sf_check(cfg_load_stable(cfg_stamp()) && !ta_enabled() && cfg.threads.scan_s==30 && cfg.threads.delay_s==10 &&
           cfg.threads.role[0]==2 && cfg.threads.role[1]==1 && cfg.threads.role[2]==1 && cfg.threads.role[3]==2,
           "高级配置精确读取，不能单独授权日常或游戏",NULL);
  sf_ta_file(CFG_FILE,"THREAD_SCAN_SEC=01\nTHREAD_DELAY_SEC=11\nTHREAD_MAINT=1x\n");
  sf_check(cfg_load_stable(cfg_stamp()) && cfg.threads.scan_s==8 && !cfg.threads.delay_s && !cfg.threads.role[0] &&
           !cfg.threads.role[3],"损坏及缺省高级项逐项回退推荐值",NULL);unlink(CFG_FILE);
  sf_check(ta_wait_ms(14000,5000)==5000,"无会话时不缩短等待",NULL);
  strcpy(g_state,"normal"); strcpy(g_reason,"-");
  g_npkg=0; g_game[0]=0; g_fast_key.game=0;
  sf_check(ta_gate(1,1) && !strcmp(ta_gate(1,1),"off"),"游戏开关不会授权日常应用",NULL);
  cfg.thread_alloc=1; cfg.thread_alloc_game=0;
  sf_ta_pair(); g_stop=1; ta_tick(1); g_stop=0;
  sf_check(!ta_count && sf_ta_writes==4,"守护停止释放",NULL);
  sf_ta_start(); mkdir(TA_JOURNAL ".new",0700); ta_sample(3000,100,10123,10,1); rmdir(TA_JOURNAL ".new");
  sf_check(ta_bad && !sf_ta_writes && !ta_count,"写前账本不可用时不发系统调用",NULL); ta_bad=0;
  sf_ta_file(TA_JOURNAL,"v1 incomplete"); ta_recover();
  sf_check(ta_bad && !ta_count && !strcmp(ta_status(),"journal"),"损坏凭据禁止认领",NULL); unlink(TA_JOURNAL); ta_bad=0;
  for (int tid=110;tid<280;tid++) sf_ta_task(tid,"RenderThread",tid,1,10123);
  sf_ta_start();
  sf_check(ta.tasks!=NULL && ta.n<=TA_MAX,"大进程按批扫描，单次不遍历全部目录",NULL);
  ta_sample(9000,100,10123,10,1);
  sf_check(!ta.tasks && ta.n==2,"下一批继续扫描，不重复计入旧线程",NULL);
  ta_release("wait");
  for (int tid=110;tid<135;tid++) sf_ta_task(tid,"Profile Saver",tid,1,10123);
  sf_ta_start(); ta_sample(9000,100,10123,10,1);
  sf_check(ta.n==TA_MAX && ta_count<=TA_MAX,"候选及账本均有硬上限",NULL);
  ta_release("wait");
  ta_mask orig=ta_kernel_get(0), narrowed=orig & (orig-1);
  int ok=__builtin_popcountll(narrowed)>=2 && ta_kernel_set(0,narrowed) && ta_kernel_get(0)==narrowed;
  int back=orig && ta_kernel_set(0,orig) && ta_kernel_get(0)==orig;
  sf_check(ok && back,"隔离进程自身真实 affinity 缩小、回读及恢复",NULL);
  printf("线程专项：通过 %d，失败 %d\n",sf_passes,sf_fails);
  return sf_fails ? 1 : 0;
}
