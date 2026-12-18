/* 只在 SF_TEST 的独立空目录运行，不连接真实窗口或写真实 policy。 */
#ifndef SOC_TEST_FAS_H
#define SOC_TEST_FAS_H
#include "test_fas_window.h"
#define FCHK(x,why) sf_check(!!(x),"FAS：" why,NULL)
#define FT_APP "org.example.play"
#define FT_MAX TA_CPU "/cpufreq/policy9/scaling_max_freq"
#define FT_MIN TA_CPU "/cpufreq/policy9/scaling_min_freq"
#define FT_CUR TA_CPU "/cpufreq/policy9/scaling_cur_freq"
#define FT_OPP TA_CPU "/cpufreq/policy9/scaling_available_frequencies"
#define FT_RATE "1000000 1600000 1800000 2000000\n"
static void sf_fas_tuning_checks(void) {
  struct fas_tuning t=fas_defaults;
  struct fas_goal a=fas_goals_for(60,8333333,&t);
  FCHK(a.avg==59 && a.low==48 && fas_goals_for(90,8333333,&t).avg==88.5 &&
       fas_goals_for(120,8333333,&t).avg==118,"均衡余量以 60 帧为基数按比例缩放");
  t.trim_pm=1;
  FCHK(fas_goals_for(60,8333333,&t).avg==59.06 && fas_goals_for(120,8333333,&t).avg==118.12,
       "每千分之一对应 60 帧 0.060、120 帧 0.120");
  t.trim_pm=5;t.margin_x10=2;t.low_fps=102;
  a=fas_goals_for(120,8333333,&t);
  FCHK(a.avg==120 && a.low==102,"收紧上限不超过原帧档，低帧独立");
  t.trim_pm=-50;t.margin_x10=30;
  FCHK(fas_goals_for(24,41666667,&t).avg==22.8,"低档放宽到 95% 封底");
  FCHK(fas_goals_for(90,8333333,&t).low==102,"不能擅自降低手动低帧目标");
  t.low_fps=0;
  FCHK(fas_goals_for(90,8333333,&t).low==59,"自动目标兼容分数节奏");
  int monotone=1;
  for(int f=24;f<=240;f++)for(int i=0;i<=30;i++) {
    double prev=0;t.margin_x10=i;
    for(int j=-50;j<=10;j++) {
      t.trim_pm=j;struct fas_goal g=fas_goals_for(f,4166667,&t);
      if(g.avg<prev || g.avg<f*0.95-0.00001 || g.avg>f || g.low<=0 || g.low>g.avg) monotone=0;
      prev=g.avg;
    }
  }
  FCHK(monotone,"全部档位与余量组合的均帧保护线单调且受限");
  /* 59.03 介于推荐值与 +1‰ 的阈值之间。只改显示、不改控制会在这里失败。 */
  for(int i=0;i<2;i++) {
    t=fas_defaults;t.trim_pm=i;a=fas_goals_for(60,8333333,&t);
    struct fas_epoch e={0};struct fas_stats stats;struct fas_batch batch={.n=60};
    for(int k=0;k<60;k++) batch.dt[k]=16940539;
    enum fas_action result=FAS_COLLECT;
    for(int k=0;k<6;k++) result=fas_evaluate(&e,&batch,a,0,&stats);
    FCHK(result==(i?FAS_MISS:FAS_PASS),"一格微调能影响真实长窗决策");
  }
  struct fas_correction c={0};struct fas_batch q={.n=30};
  a=fas_goals_for(100,10000000,&fas_defaults);
  for(int j=0;j<30;j++) q.dt[j]=10000000;
  FCHK(fas_correct(&c,&q,a,10000000) && !c.n,"正常短窗不触发修正");
  q.dt[29]=80000000;
  FCHK(fas_correct(&c,&q,a,10000000),"单个长帧不当作持续压力");
  for(int j=0;j<30;j++) q.dt[j]=10700000;
  FCHK(!fas_correct(&c,&q,a,10000000),"短窗平均帧时超预算触发撤回");
  for(int j=0;j<30;j++) q.dt[j]=j<4?13000000:9600000;
  FCHK(!fas_correct(&c,&q,a,10000000),"均帧尚可但 P90 拖慢也撤回");
  q.n=15;
  FCHK(fas_correct(&c,&q,a,10000000) && c.n==15 && !fas_correct(&c,&q,a,10000000),"短批拼窗而不是重放上一份帧");
}
static void sf_fas_control_checks(void) {
  struct fas_profile rule={165,55,1,1};struct fas_dynamic ctl={0};
  struct fas_pulse menu={.band=60,.fps=60,.seconds=.41,.p90=16666667,.worst=16666667};
  struct fas_pulse fast={.band=120,.fps=120,.seconds=.4,.p90=8333333,.worst=8333333};
  int gear=165;
  for(int i=1;i<=6;i++) gear=fas_gear(&ctl,rule,gear,menu,410*i,1);
  FCHK(gear==165 && !ctl.streak,"自限时低帧不能降低目标");
  for(int i=1;i<=6;i++) gear=fas_gear(&ctl,rule,gear,menu,3000+410*i,0);
  FCHK(gear==60 && ctl.gear_at==5460,"未限时连续足时慢拍允许临时换挡");
  FCHK(fas_gear(&ctl,rule,60,fast,5860,0)==60 && fas_gear(&ctl,rule,60,fast,6260,0)==120,"升档双票且间隔至少 800 ms");
  rule.low=90;
  for(int i=1;i<=15;i++) gear=fas_gear(&ctl,rule,120,menu,6260+410*i,0);
  FCHK(gear==120 && !ctl.vote,"逐款低帧线不可下调");
  struct fas_goal g={120,90};ctl=(struct fas_dynamic){0};
  for(int i=0;i<3;i++) FCHK(fas_decide(&ctl,fast,g,0,1,3000+i*400)==FAS_WAIT,"不足四票不试降");
  FCHK(fas_decide(&ctl,fast,g,0,1,4200)==FAS_EASE && ctl.pid.output<-.025,"四个稳定负反馈窗才试降");
  fast.isolated=1;
  FCHK(fas_decide(&ctl,fast,g,1,1,4600)==FAS_WAIT && !ctl.run && !ctl.pid.seeded,"孤立长帧不当作持续负载");
  FCHK(fas_decide(&ctl,menu,g,1,1,5000)==FAS_RELEASE,"规则低帧先撤上限");
  FCHK(fas_decide(&ctl,fast,g,1,0,5400)==FAS_RELEASE,"证据过期不继续持有");
  struct fas_pid pid={0};for(int i=0;i<90;i++) fas_pid_step(&pid,2,.3);
  FCHK(pid.output==1 && pid.area<=.4,"PID 饱和有界");
  for(int i=0;i<5;i++) fas_pid_step(&pid,-.5,.3);
  FCHK(pid.output<0 && pid.area>=-.30,"压力反转消退，积分不积压");
  struct fas_epoch e={.n=400};
  for(int i=0;i<400;i++) {e.dt[i]=i?10000000:80000000;e.span+=e.dt[i];}
  FCHK(fas_pacing(&e,(struct fas_goal){95,80},10000000,fas_measure(&e))==FAS_LOCAL_TAIL,"只在一个分段有长帧");
  for(int i=0;i<100;i++) e.dt[i]=15000000;
  FCHK(fas_pacing(&e,g,10000000,fas_measure(&e))==FAS_SCENE,"分段中位数跃迁识别场景变化");
  for(int i=0;i<400;i++) e.dt[i]=10000000;
  e.span=4000000000LL;
  FCHK(fas_pacing(&e,g,10000000,fas_measure(&e))==FAS_REGULAR_LOW,"低于目标的规则节拍不归因为 CPU");
  struct fas_correction shortwin={0};struct fas_batch frames={.n=6};struct fas_pulse pulse;
  for(int i=0;i<6;i++) frames.dt[i]=66666664;
  FCHK(!fas_pulse_take(&shortwin,&frames,16666666,15,&pulse) &&
       fas_pulse_take(&shortwin,&frames,16666666,15,&pulse)==1 && pulse.band==15,"15 FPS 专属目标合并短批确认");
  frames.dt[0]=251*FAS_MS;
  FCHK(fas_pulse_take(&shortwin,&frames,16666666,15,&pulse)<0,"畸形间隔不可进入动态决策");
  char profile[128];struct fas_profile parsed={0};
  FCHK(fas_profile_parse(strcpy(profile,"com.a=240,240,1,1\ncom.ab=15,5,0,0\n"),"com.ab",&parsed) &&
       parsed.avg==15 && parsed.low==5 && !parsed.dynamic,"专属目标首尾边界与完整包名");
  const char *bad_rules[]={"com.a=015,5,0,0\n","com.a=60,61,1,1\n","com.a=60,50,0,1\n","com.a=60,50,1,1",
    "com.a=241,5,0,0\n","com.a=60,05,0,0\n","com.a=60,5,0,0\ncom.b=14,5,0,0\n"};
  for(size_t i=0;i<sizeof bad_rules/sizeof *bad_rules;i++)
    FCHK(!fas_profile_parse(strcpy(profile,bad_rules[i]),"com.a",&parsed),"损坏的专属规则不得部分生效");
}
static void sf_fas_plan_checks(void) {
  char b[8192];
  FCHK(fas_excluded(strcpy(b,FT_APP "\nfoo.bar\n"),FT_APP)==1,"排除按整包匹配");
  FCHK(!fas_excluded(strcpy(b,FT_APP "2\n"),FT_APP),"排除相似包不影响本游戏");
  FCHK(!fas_excluded(strcpy(b,""),FT_APP),"空清单无需逐个配置");
  const char *bad[]={"dev.3bad\n","foo\n","x..bad\n","a.b","a.b=0,0\n","a.b:c\n","a.b\na.b\n",
    "a.b;id\n","a.b\n\n","a.b\r\n","a.b\nc.d", "a._a\n", "a.b.\n", "a.你好\n"};
  for(unsigned i=0;i<sizeof bad/sizeof bad[0];i++) FCHK(fas_excluded(strcpy(b,bad[i]),FT_APP)<0,"非法或重复排除项整体拒绝");
  int off=0;
  for(int i=0;i<513;i++) off+=snprintf(b+off,sizeof b-off,"a.g%d\n",i);
  FCHK(fas_excluded(b,"a.g1")<0,"超过排除上限不能部分放行");
  struct fas_ring r={0};struct fas_batch data;
#define DEC(t) fas_decode(&r,strcpy(b,t),2000000000LL,&data)
  FCHK(DEC("8333333\n0 0 0\n0 1950000000 2\n1 1966666667 2\n")==FAS_SEED && data.n==0,"第一批只立锚，不读刷新率为帧率");
  FCHK(DEC("8333333\n0 1966666667 0\n0 1966666667 2\n0 1983333334 2\n0 2000000000 0\n")==FAS_NEW &&
       data.n==2 && data.dt[0]==16666667 && data.dt[1]==16666666,"120 Hz 上的近 60 FPS 使用第二列，重复值去重");
  FCHK(DEC("8333333\n0 2000000000 2\n")==FAS_EMPTY,"不重复消费上一批");
  FCHK(DEC("8333333\n0 1990000000 2\n")==FAS_GAP,"丢失上一批锚点");
  FCHK(DEC("16666667\n0 2000000000 2\n")==FAS_GAP,"刷新模式变化失效");
  FCHK(DEC("8333333\n0 2000000001 2\n")==FAS_GAP,"拒绝未来值");
  FCHK(DEC("8333333\n0 9999999999999999999999999 0")==FAS_GAP,"拒绝时间戳溢出");
  FCHK(DEC("8333333\n0 1000000000 2\n")==FAS_EMPTY,"数据过期不报告零帧");
  FCHK(DEC("8333333\n0 9223372036854775807 2\n")==FAS_EMPTY,"过滤未决哨兵");
  FCHK(DEC("8333333\n0 1999999999 2\n0 1900000000 2\n")==FAS_GAP,"不对倒序时间戳排序造帧");
  FCHK(DEC("8333333\n0 1999999999\n")==FAS_GAP,"残缺行不能建立控制窗");
  r.anchor=1970000000;
  FCHK(DEC("8333333\n0 1970000000 0\n0 0 0\n0 1990000000 0\n")==FAS_GAP,"不跨越帧环空洞");
#undef DEC
  struct fas_epoch epoch={0};struct fas_stats stats={0};
  const int rates[]={15,24,30,45,60,90,120,144,165,240};
  for (int i=0;i<10;i++) {
    int rate=rates[i];enum fas_action action=FAS_COLLECT;
    epoch=(struct fas_epoch){0};data.n=1;
    for(int j=0;j<2000 && action==FAS_COLLECT;j++) {
      data.dt[0]=((j+1)*1000000000LL)/rate-(j*1000000000LL)/rate;
      action=fas_evaluate(&epoch,&data,(struct fas_goal){rate,rate-1},0,&stats);
    }
    FCHK(action==FAS_PASS && stats.count>=300 && stats.avg>=rate && stats.avg<rate+0.01,"跨常用帧率达到时间、计数与双目标");
  }
  epoch=(struct fas_epoch){0};data.n=60;
  for(int j=0;j<60;j++) data.dt[j]=16683350;
  for(int j=0;j<5;j++) FCHK(fas_evaluate(&epoch,&data,(struct fas_goal){60,40},0,&stats)==FAS_COLLECT,"不足六秒不控制");
  FCHK(fas_evaluate(&epoch,&data,(struct fas_goal){60,40},0,&stats)==FAS_MISS && stats.avg<60,"59.94 不偷换为 60");
  for(int j=0;j<360;j++) {epoch.dt[j]=j?16666667:66666667;epoch.span+=epoch.dt[j];epoch.n++;}
  stats=fas_measure(&epoch);
  FCHK(stats.avg>59.49 && stats.avg<59.52 && stats.low>34.27 && stats.low<34.30,"保留孤立长帧并用最慢 4 个间隔算 1% Low");
  /* 先逐档核对整数节拍，再单独检查高刷新率下的分数节拍。 */
  /* 按屏幕节拍量化时间戳，模拟每批帧数和相位变化。 */
  const int paced[][2]={{165,60},{165,90},{165,120},{165,144},{185,60},{185,90},
                        {185,120},{185,144},{185,165},{185,180},{185,185},{165,165},{185,110}};
  for(size_t i=0;i<sizeof paced/sizeof paced[0];i++) {
    int hz=paced[i][0],fps=paced[i][1],frame=0;
    int64_t period=1000000000LL/hz;
    struct fas_cadence sample={.requested=fps==110?110:0};
    for(int step=1;step<=30 && !sample.fps;step++) {
      data.n=0;
      while(frame<step*fps*3/10) {
        int ticks=(frame+1)*hz/fps-frame*hz/fps;
        data.dt[data.n++]=ticks*period;frame++;
      }
      if(fas_learn(&sample,&data,period,0)<0) break;
    }
    if(sample.fps!=fps) fprintf(stderr,"cadence %dHz/%dFPS got %d\n",hz,fps,sample.fps);
    FCHK(sample.fps==fps,"高刷整拍、分数拍及手动非内置档按呈现定档");
  }
  FCHK(fas_goals_for(165,6060606,&fas_defaults).avg==162.25 &&
       fas_goals_for(185,5405405,&fas_defaults).avg>181.91 &&
       fas_goals_for(180,5405405,&fas_defaults).low==91,"高刷保护线及稀疏慢拍的低帧线");
  const int bands[]={24,25,30,40,45,48,50,60,72,75,80,90,96,100,120,144,165,180,185,200,240};
  for(unsigned i=0;i<sizeof bands/sizeof *bands;i++) {
    struct fas_cadence c={0};int f=bands[i];data.n=1;
    for(int j=0;j<f*3;j++) {
      data.dt[0]=((j+1)*1000000000LL)/f-(j*1000000000LL)/f;
      fas_learn(&c,&data,1000000000LL/f,0);
    }
    FCHK(c.fps==f,"按真实时间确认内置帧档");
    struct fas_goal a=fas_goals_for(f,4166667,&fas_defaults);
    FCHK(a.avg>0 && a.avg<f && a.low>0 && a.low<=a.avg,"内置保护线合法");
  }
  struct fas_cadence c={0};data.n=60;
  for(int j=0;j<60;j++) data.dt[j]=16683350;
  FCHK(!fas_learn(&c,&data,8333333,0) && !c.fps,"单窗不能定档");
  for(int i=0;i<3;i++) fas_learn(&c,&data,8333333,0);
  FCHK(!c.fps && fas_learn(&c,&data,8333333,0)==1 && c.fps==60,"120Hz 上 59.94 需五票才识别 60 帧");
  data.n=120;for(int j=0;j<120;j++)data.dt[j]=8340000;
  FCHK(fas_learn(&c,&data,8333333,1)<0 && c.fps==60,"低帧菜单转对局，先还原再学习");
  c=(struct fas_cadence){0};
  for(int j=0;j<3;j++)fas_learn(&c,&data,16666667,0);
  FCHK(c.fps==0,"拒绝超出显示能力的假帧率");
  c=(struct fas_cadence){0};data.n=36;
  for(int j=0;j<data.n;j++)data.dt[j]=(j%3==2?2:1)*8333333LL;
  for(int j=0;j<6;j++)fas_learn(&c,&data,8333333,0);
  FCHK(!c.fps,"即使五票也要累计至少 2.4 秒");
  fas_learn(&c,&data,8333333,0);
  FCHK(c.fps==90 && fas_goals_for(90,8333333,&fas_defaults).low==59,"120Hz 下兼容 90 帧的分数节奏");
  c=(struct fas_cadence){0};
  for(int j=0;j<data.n;j++)data.dt[j]=(j<24?1:2)*8333333LL;
  for(int j=0;j<8;j++)fas_learn(&c,&data,8333333,0);
  FCHK(!c.fps && !c.votes,"平均 90 但相位漂移不匹配时不定档");
  for(int j=0;j<data.n;j++)data.dt[j]=11111111;
  for(int j=0;j<8;j++)fas_learn(&c,&data,8333333,0);
  FCHK(!c.fps && !c.votes,"120Hz 下等距的 90 不能冒充一拍两拍交错");
  c=(struct fas_cadence){.fps=60};data.n=44;
  for(int j=0;j<44;j++) data.dt[j]=(j%11==10?2:1)*8333333LL;
  FCHK(fas_learn(&c,&data,8333333,0)==1 && c.faster && fas_learn(&c,&data,8333333,0)<0,
       "60→110：第一窗禁写，第二窗丢弃旧目标");
  c=(struct fas_cadence){.fps=60};
  FCHK(fas_learn(&c,&data,8333333,1)<0 && c.fps==60,"已限时首个明显加速窗先撤旧帽");
  c=(struct fas_cadence){0};data.n=60;
  for(int j=0;j<60;j++)data.dt[j]=j%2?25000000:8333334;
  for(int j=0;j<6;j++)fas_learn(&c,&data,8333333,0);
  FCHK(!c.fps,"忽快忽慢凑出的 60 帧不授权");
  c=(struct fas_cadence){.fps=120};for(int j=0;j<60;j++)data.dt[j]=16683350;
  for(int j=0;j<4;j++) fas_learn(&c,&data,8333333,1);
  FCHK(fas_learn(&c,&data,8333333,1)<0 && c.fps==120,"持有限频期间绝不把掉帧学成低目标");
  char boost[128];
  FCHK(fas_neighbor(strcpy(b,"1800000 2000000 1900000 1800000"),strcpy(boost,"1900000"),1000000,2000000)==1800000,"乱序去重且排除 boost");
  FCHK(!fas_neighbor(strcpy(b,FT_RATE),strcpy(boost,""),1800000,2000000),"不与最低频相撞");
  FCHK(!fas_neighbor(strcpy(b,"1000000 2000000"),strcpy(boost,""),500000,2000000),"不跨越超幅频点");
  FCHK(!fas_neighbor(strcpy(b,"1800000x 2000000"),strcpy(boost,""),500000,2000000),"拒绝残缺频表");
}

#define FT_WIN "Window{a91 u0 org.example.play/.Game}"
#define FT_TOKEN "ActivityRecord{fa33 u0 org.example.play/.Game t7}"
#define FT_LAYER "SurfaceView[org.example.play/.Game](BLAST)#88"
static int ft_stop_source=-1,ft_hidden,ft_hot,ft_calls;
static int ft_hz=100;
static int ft_fake_dump(enum fas_source src,const char *layer,char *out,size_t cap) {
  ft_calls++;
  if ((int)src==ft_stop_source) return 0;
  switch(src) {
    case FAS_DISPLAY: snprintf(out,cap,"Display: mDisplayId=0\nmCurrentFocus=" FT_WIN "\nmFocusedApp=" FT_TOKEN
      "\nmAwake=true mScreenOnEarly=true mScreenOnFully=true\nisKeyguardShowing=false\nmTopFullscreenOpaqueWindowState=" FT_WIN
      "\nmObscuringWindow=null\nmShowingDream=false mDreamingLockscreen=false\n"); break;
    case FAS_VISIBLE: snprintf(out,cap,"Window #0 " FT_WIN ":\n mDisplayId=0 mSession=Session{a31 100:u0a123}\n"
      "mOwnerUid=10123 package=" FT_APP "\nmAttrs={(0,0)(fillxfill) ty=BASE_APPLICATION fmt=OPAQUE}\n"
      "mActivityRecord=" FT_TOKEN "\nmViewVisibility=0x0 mHaveFrame=true mObscured=false\n"
      "Frames: parent=[0,0][1920,1080] display=[0,0][1920,1080] frame=[0,0][1920,1080]\n"
      "isOnScreen=true\nisVisible=%s\n",ft_hidden?"false":"true");break;
    case FAS_LIST: snprintf(out,cap,FT_LAYER "\n");break;
    case FAS_LATENCY: {
      if (!layer || strcmp(layer,FT_LAYER)) return 0;
      long long period=1000000000LL/ft_hz;
      int n=snprintf(out,cap,"%lld\n",period);
      for(int j=127;j>=0;j--)
        n+=snprintf(out+n,cap-n,"1 %lld 3\n",(long long)fas_mock_clock-j*period);
      break;
    }
    case FAS_THERMAL: snprintf(out,cap,"IsStatusOverride: false\nThermal Status: %d\nHAL Ready: true\n",ft_hot?2:0);break;
  }
  return 1;
}
static void ft_inputs(void) {
  mkdir_p(TA_PROC "/100/task");mkdir_p(TA_SET "/top-app");mkdir_p(FAS_BAT);
  mkdir_p(TA_CPU "/cpufreq/policy9");mkdir_p(TA_CPU "/cpufreq/policy3");
  sf_ta_task(100,"main",17,1,10123);
  sf_ta_file(TA_PROC "/100/cmdline",FT_APP);sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n");
  sf_ta_file(TA_CPU "/online","0,2,4,7");
  sf_ta_file(TA_CPU "/cpufreq/policy9/related_cpus","0 4");
  sf_ta_file(TA_CPU "/cpufreq/policy3/related_cpus","2 7");
  sf_ta_file(FT_MAX,"2000000\n");sf_ta_file(FT_MIN,"1000000\n");sf_ta_file(FT_CUR,"1600000\n");
  sf_ta_file(FT_OPP,FT_RATE);sf_ta_file(TA_CPU "/cpufreq/policy9/cpuinfo_max_freq","2000000\n");
  sf_ta_file(FAS_BAT "status","Discharging\n");sf_ta_file(FAS_BAT "capacity","75\n");sf_ta_file(FAS_BAT "temp","310\n");
  sf_ta_file(GAME_LIST,FT_APP "\n");sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\n");
  sf_ta_file(TMP_RUN "/test-display","1");strcpy(g_scr_path,TMP_RUN "/test-display");g_scr_invert=0;
  g_have_lock=1;cfg.fg_acc=0;cfg.fas_enabled=1;cfg.strategy=0;cfg.thread_alloc_game=1;
  g_npol=2;
  for(int i=0;i<2;i++) {
    struct policy *p=&g_pol[i];p->pol_no=i?3:9;p->hw_max=2000000;p->hw_min=1000000;p->be=CAP_BE_SYSFS;
    snprintf(p->name,sizeof p->name,"policy%d",p->pol_no);
    snprintf(p->dir,sizeof p->dir,TA_CPU "/cpufreq/policy%d",p->pol_no);
  }
  strcpy(g_state,"game");strcpy(g_reason,"game");strcpy(g_game,FT_APP);strcpy(g_fg,FT_APP);
  strcpy(g_pkgs[0],FT_APP);g_npkg=1;g_pkg_stamp=file_stamp(GAME_LIST);
  fas_fixture_dump=ft_fake_dump;fas_mock_clock=INT64_C(50000000000);
}
/* 每批推进 0.4 秒合成帧，不伪造文件的 CPU 上限读回。 */
static int ft_batch(int index) {
  char buf[256];
  snprintf(buf,sizeof buf,"cpu0\n1000000 1\n1600000 %d\ncpu2\n1000000 %d\n",100+index*25,50+index*3);
  sf_ta_file(TA_PROC "/100/time_in_state",buf);
  fas_mock_clock+=(ft_hz*4/10)*(1000000000LL/ft_hz);
  if (fas.usage.at) fas.usage.at=mono_ms()-800;
  if(fas.stable_ms) fas.stable_ms=mono_ms()-4000;
  return fas_poll();
}
static int ft_trial(void) {
  fas_leave("config");cfg.fas_enabled=1;ft_hidden=ft_hot=fas_test_pressure=0;ft_stop_source=-1;
  if(!fas_begin(cfg_stamp())) return 0;
  for(int i=0;i<28 && !fas.held;i++) if(!ft_batch(i)) return 0;
  return fas_owned() && read_num(FT_MAX)==1800000 && g_cap_records_n==1;
}

static int ft_rejections;
static int ft_refused(const char *path,long want) {
  ft_rejections++;
  if(!strcmp(path,FT_MAX) && want==1800000) sf_ta_file(path,"1800000\n");
  return CAP_REJECTED;
}
static void ft_residency_checks(void) {
  struct fas_map m;
  struct fas_owner who={100,10123,17};
  struct fas_residency r={0};
  FCHK(fas_map_read(&m) && fas_primary(&r,&who,&m,1000)==-2,"驻留接口缺失不猜主域");
  sf_ta_task(101,"Worker",19,1,10123);
  const char *main=TA_PROC "/100/task/100/time_in_state",*child=TA_PROC "/100/task/101/time_in_state";
  sf_ta_file(main,"cpu0\n1000000 0\ncpu2\n1000000 0\n");
  FCHK(fas_primary(&r,&who,&m,1000)==-2,"只有主线程可读，拒绝低覆盖率采样");
  sf_ta_file(child,"cpu0\n1000000 0\ncpu2\n1000000 0\n");
  FCHK(fas_primary(&r,&who,&m,1000)==-1 && r.count==2 && !r.seeded,"首批只记录驻留基线");
  sf_ta_file(main,"cpu0\n1000000 4\ncpu2\n1000000 0\n");
  sf_ta_file(child,"cpu0\n1000000 0\ncpu2\n1000000 35\n");
  FCHK(fas_primary(&r,&who,&m,1499)==-1 && r.at==1000,"同批写前复核不会重复扫描");
  FCHK(fas_primary(&r,&who,&m,1500)==-1 && r.votes==1 && r.candidate==1,"工作线程而不是主线程决定候选域");
  sf_ta_file(main,"cpu0\n1000000 8\ncpu2\n1000000 0\n");
  sf_ta_file(child,"cpu0\n1000000 0\ncpu2\n1000000 70\n");
  FCHK(fas_primary(&r,&who,&m,2000)==1 && r.share[1]>.89,"连续两次有效差分确认工作线程主域");
  sf_ta_task(101,"Worker",20,1,10123);
  sf_ta_file(child,"cpu0\n1000000 0\ncpu2\n1000000 110\n");
  FCHK(fas_primary(&r,&who,&m,2500)==-1 && !r.seeded,"TID 复用不能继承旧线程计数");
  sf_ta_file(child,"cpu0\n1000000 0\ncpu2\n1000000 1\n");
  FCHK(fas_primary(&r,&who,&m,3000)==-2,"同代计数回退撤销驻留证据");
  sf_ta_file(child,"cpu0\n1000000 0\ncpu2\n1000000 99999\n");
  FCHK(fas_primary(&r,&who,&m,3000)==-2,"不可能的驻留增量不能参与投票");
  sf_ta_file(child,"cpu0\n1000000 0\ncpu4\n1000000 1\n");
  FCHK(fas_primary(&r,&who,&m,3000)==-2,"同域多表且缺少另一域时拒绝");
  uint64_t even[]={52,48},big[]={95,5},small[]={0,100};
  FCHK(fas_vote(&r,even,2)==-1 && fas_vote(&r,even,2)==-1 && !r.votes,"领先不够不会选主域");
  FCHK(fas_vote(&r,big,2)==-1 && fas_vote(&r,big,2)==0,"平滑后的占比连续领先才选主域");
  FCHK(fas_vote(&r,small,2)==0 && fas_vote(&r,small,2)==0 && fas_vote(&r,small,2)==1,"换域要连续两次领先");
  unlink(main);unlink(child);unlink(TA_PROC "/100/task/101/stat");unlink(TA_PROC "/100/task/101/status");
  unlink(TA_PROC "/100/task/101/cpuset");rmdir(TA_PROC "/100/task/101");
}
/* 复用隔离 policy9（成员 0、4，不能拿 policy 号当核号）。 */
static void ft_snapshot_checks(void) {
  struct policy saved=g_pol[0], *p=&g_pol[0];
  char dump[1024];
  const char *header="cnt, 3\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n";
  const char *store="freq_qos_update_request<-store_scaling_max_freq<-store";
  strcpy(g_state,"normal");
  sf_ta_file(FT_MAX,"1800000\n");
  strcpy(g_msm_max_path,TMP_RUN "/msm");g_msm_ok=1;
  sf_ta_file(g_msm_max_path,"0:2000000 4:1850000 9:2000000\n");
  FCHK(!cpu_cap_write(p,FT_MAX,1800000,1600000) && !g_cap_records_n && read_num(FT_MAX)==1800000,
       "非首核 MSM 请求取整后遮挡，拒绝建立聚合基线");
  sf_ta_file(g_msm_max_path,"0:2000000 9:2000000\n");
  FCHK(cpu_snapshot_busy(p,1800000,mono_ms()),"缺少同域请求不接管");
  sf_ta_file(g_msm_max_path,"0:2000000 4:2000000\n");
  mkdir_p(SNAP_FQM);mkdir_p(SNAP_CPU "/cpu0/topology");mkdir_p(SNAP_CPU "/cpu4/topology");
  sf_ta_file(SNAP_CPU "/cpu0/topology/cluster_id","3\n");
  sf_ta_file(SNAP_CPU "/cpu4/topology/cluster_id","3\n");
  sf_ta_file(SNAP_FQM "/fqm_enable","enabled=1\n");sf_ta_file(SNAP_FQM "/fqm_dump_enable","1\n");
  long now=mono_ms();
  snprintf(dump,sizeof dump,"%s42, 0, %ld, 3, 1, 0, 1800000, 0, 2000000, 3, init, t, %s\n"
           "42, 24, %ld, 3, 1, 0, 1800000, 0, 1800000, 3, init, t, %s\n"
           "2, 1, %ld, 3, 1, 0, 1800000, 0, 1800000, 3, init, t, freq_qos_update_request<-cpu_max_freq_proc_write\n",
           header,now,store,now-1,store,now);
  sf_ta_file(SNAP_FQM "/fqm_dump",dump);
  FCHK(!cpu_cap_write(p,FT_MAX,1800000,1600000) && !g_cap_records_n && read_num(FT_MAX)==1800000,
       "MSM 已放开但另一请求压低有效值，按环形时间识别遮挡，不把历史同值当原值");
  sf_ta_file(FT_MAX,"2000000\n");
  FCHK(cpu_cap_write(p,FT_MAX,2000000,1600000)==1 && p->max_before==2000000,"平台放开后重新取样");
  strcpy(g_state,"game");release_owned_caps(0);
  FCHK(!g_cap_records_n && read_num(FT_MAX)==2000000,"游戏交权不固化过渡档");
  strcpy(g_state,"normal");sf_ta_file(FT_MAX,"1800000\n");
  snprintf(dump,sizeof dump,"%s42, 0, %ld, 3, 1, 0, 1600000, 0, 1800000, 3, init, t, %s\n",header,now,store);
  sf_ta_file(SNAP_FQM "/fqm_dump",dump);
  FILE *f=fopen(SNAP_FQM "/fqm_dump","r");
  FCHK(f && !cpu_fqm_matches(f,3,1800000,now+60001),"过期记录不作凭据");if(f) fclose(f);
  FCHK(cpu_cap_write(p,FT_MAX,1800000,1600000)==1 && p->max_before==1800000,"独立请求与现场一致才记录低原值");
  strcpy(g_state,"game");release_owned_caps(0);
  FCHK(!g_cap_records_n && read_num(FT_MAX)==1800000,"真实低上限交权不抬到峰值");
  sf_ta_file(FT_MAX,"2000000\n");g_pol[0]=saved;
  unlink(g_msm_max_path);g_msm_ok=0;*g_msm_max_path=0;
  unlink(SNAP_FQM "/fqm_enable");unlink(SNAP_FQM "/fqm_dump_enable");unlink(SNAP_FQM "/fqm_dump");rmdir(SNAP_FQM);
}
static void ft_high_refresh_checks(void) {
  char text[256];
  const int speeds[]={165,185,240};
  for(int i=0;i<3;i++) {
    ft_hz=speeds[i];
    snprintf(text,sizeof text,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_FPS=%d\n",ft_hz);
    sf_ta_file(CFG_FILE,text);
    FCHK(ft_trial() && fas.cadence.fps==ft_hz && fas.tune.target_fps==ft_hz && fas.goal.avg>120,
         "手动高帧目标完成采样链路与模拟单域试降");
    fas_leave("config");
    FCHK(!g_cap_records_n && read_num(FT_MAX)==2000000,"高帧退出撤回试降");
  }
  ft_hz=165;
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_FPS=185\n");
  FCHK(!ft_trial() && !strcmp(fas_reason,"refresh") && !g_cap_records_n,"165 Hz 不能以 185 FPS 为由试降");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_FPS=120\n");
  FCHK(!ft_trial() && !strcmp(fas_reason,"fps_mismatch") && !g_cap_records_n,"真实 165 帧不能误用手动 120 帧目标");
  const char *bad[]={"23","241","0185","185.0","165\nFAS_TARGET_FPS=185",""};
  for(size_t i=0;i<sizeof bad/sizeof bad[0];i++) {
    snprintf(text,sizeof text,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_FPS=%s\n",bad[i]);
    sf_ta_file(CFG_FILE,text);struct fas_tuning tune;
    FCHK(!fas_read_config(&tune),"损坏或重复目标不回落自动控制");
  }
  ft_hz=100;fas_leave("config");
}
static void ft_profile_checks(void) {
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_FPS=185\n");
  sf_ta_file(FAS_RULES,FT_APP "=98,80,0,0\n");chmod(FAS_RULES,0600);
  chmod(FAS_RULES,0644);
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved && !strcmp(fas_reason,"profile_error"),"专属规则权限与写端一致");
  chmod(FAS_RULES,0600);
  FCHK(ft_trial() && fas.goal.avg==98 && fas.goal.low==80 && fas.skip_until,"专属双目标是独立下界，不扣全局余量");
  struct fas_stats tail={.count=600,.avg=99,.low=77,.pace=FAS_LOCAL_TAIL};
  FCHK(!fas_review(tail,FAS_MISS) && fas_owned() && fas.rechecked && !fas.verified && !strcmp(fas_reason,"recheck"),
       "局部低帧先同档复核一次，不直接进入保持");
  FCHK(fas_review(tail,FAS_MISS)!=NULL,"同档复核不能无限延长");
  sf_ta_file(FAS_RULES,FT_APP "=100,80,1,0\n");
  FCHK(!ft_batch(25) && !g_cap_records_n && read_num(FT_MAX)==2000000,"逐游戏配置变化先还原再切控制器");
  fas_leave("config");int ok=fas_begin(cfg_stamp());fas.control.changed=mono_ms()-3000;
  for(int i=0;ok && i<12 && !fas.held;i++) ok=ft_batch(i);
  FCHK(ok && fas.held && fas_owned() && !fas.verified && !fas.skip_until && !fas.epoch.n,
       "动态 PID 通过唯一账本试降，清空旧帧，不冒充已验证");
  char report[2048];fas_report(report,sizeof report,0);
  FCHK(strstr(report,"fas_tune_api=4\n") && strstr(report,"fas_profile=2\n") && strstr(report,"fas_goal=100\n"),"动态模式与双目标独立上报");
  struct fas_batch lag={.n=20};for(int i=0;i<20;i++) lag.dt[i]=20000000;
  FCHK(!fas_feedback(&lag) && !fas.held && !g_cap_records_n && !*fas_path && read_num(FT_MAX)==2000000 &&
       !strcmp(fas_reason,"pressure_release") && fas.applied && fas.rule.dynamic && !fas.epoch.n && !fas.control.run,
       "动态压力撤回后保留本局，不带入原档积分和统计");
  for(int i=8;i<12 && ok;i++) ok=ft_batch(i);
  FCHK(ok && !fas.held && !g_cap_records_n,"动态撤回后未满两秒不重试");
  fas.control.changed=mono_ms()-3000;
  FCHK(ft_batch(12) && fas_owned() && g_cap_records_n==1,"动态恢复后在相同主域重新验证再试降");
  sf_ta_file(FAS_BAT "temp","336\n");
  FCHK(!ft_batch(12) && !g_cap_records_n && read_num(FT_MIN)==1000000 && read_num(FT_MAX)==2000000,"电池温差超过 2.5 度撤回且不抬最低频");
  sf_ta_file(FAS_BAT "temp","310\n");fas_leave("config");
  const int hz[]={165,185};
  for(int j=0;j<2;j++) {
    ft_hz=hz[j];char row[128];snprintf(row,sizeof row,FT_APP "=%d,90,1,1\n",ft_hz);
    sf_ta_file(FAS_RULES,row);ok=fas_begin(cfg_stamp());fas.control.changed=mono_ms()-3000;
    for(int i=0;ok && i<12 && !fas.held;i++) ok=ft_batch(i);
    FCHK(ok && fas_owned() && fas.cadence.fps==ft_hz && !fas.changes,"高刷动态控制在真实帧环夹具独立试降");
    if(j==1 && fas_owned()) {
      ft_rejections=0;cap_test_write=ft_refused;
      const char *failure=fas_feedback(&lag);
      if(failure) fas_stop(failure,fas_retry_delay(failure));
      cap_test_write=NULL;
      FCHK(failure && !strcmp(failure,"readback") && ft_rejections==1 && fas_debt() && !fas_reserved,
           "动态撤回拒写只尝试一次，保留账本等待恢复");
      FCHK(!cap_restore_pending(FT_MAX) && !fas_debt() && read_num(FT_MAX)==2000000,"外层巡检恢复动态请求");
    }
    fas_leave("config");
  }
  ft_hz=100;
  sf_ta_file(FAS_RULES,FT_APP "=100,80,0,1\n");
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved,"没有动态授权不能独立启用换挡");
  sf_ta_file(FAS_RULES,FT_APP "=100,80,1,1\n" FT_APP "=60,40,0,0\n");
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved,"重复游戏规则不授权");
  sf_ta_file(FAS_RULES,FT_APP "=100,80,1,1\n");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE=1\n");
  ok=fas_begin(cfg_stamp());for(int i=0;i<24 && ok;i++) ok=ft_batch(i);
  FCHK(ok && !fas_reserved && !fas.held && !g_cap_records_n && fas.last.avg==100,"仅观察压过游戏动态授权");
  fas_leave("config");unlink(FAS_RULES);
}
static void ft_observation_checks(void) {
  char report[2048];
  g_nmode=1;strcpy(g_modes[0].pkg,FT_APP);g_modes[0].pct=MODE_FULL;
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved,"满血名单游戏也必须交权");g_nmode=0;
  FCHK(fas_begin(cfg_stamp()) && !fas_poll() && !ft_calls && !fas_reserved && !strcmp(fas_reason,"residency"),
       "主线程缺接口：不启动窗口命令并交还游戏线程");
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved && !ft_calls,"同包退避不重复抢占");
  fas_leave("config");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE=1\n");
  ta.pid=100;ta.game=1;ta.render=ta_count=1;fas_test_pressure=100;ft_hot=1;
  int ok=fas_begin(cfg_stamp());
  for(int i=0;i<23 && ok;i++) {fas_mock_clock+=400*FAS_MS;ok=fas_poll();}
  FCHK(ok && !fas_reserved && ta.pid==100 && ta_count==1 && ta_active()==1 && !game_release_pending(),
       "仅观察不抢占游戏线程，不依赖驻留和温压授权");
  fas_report(report,sizeof report,0);
  FCHK(strstr(report,"fas_state=observe\n") && strstr(report,"fas_avg=100.00\n") && strstr(report,"fas_low=100.00\n") &&
       strstr(report,"fas_exclusive=0\n") && strstr(report,"fas_effective=0\n") && strstr(report,"fas_actual=0\n"),
       "仅观察有可信帧数据，没有生效上限");
  FCHK(fas_apply() && !g_cap_records_n && read_num(FT_MAX)==2000000,"观察路径强制调用试降仍禁写");
  ft_hidden=1;fas_mock_clock+=400*FAS_MS;
  FCHK(!fas_poll() && !strcmp(fas_reason,"overlay") && ta_count==1,"观察也需要无遮挡窗口");
  ta.pid=ta.game=ta.render=ta_count=0;ft_hidden=ft_hot=fas_test_pressure=0;
  fas_leave("config");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_LOW_FPS=110\n");
  ok=fas_begin(cfg_stamp());for(int i=0;ok && i<15;i++) ok=ft_batch(i);
  FCHK(!ok && !strcmp(fas_reason,"low_target") && !fas_reserved && !g_cap_records_n,"低帧目标过高时不试降");
  fas_leave("config");
  cap_test_write=ft_refused;
  int rc=cap_apply_checked(FT_MAX,2000000,2000000,1800000,1,NULL);
  cap_test_write=NULL;
  FCHK(rc==CAP_REJECTED && !g_cap_records_n && !cap_restore_pending(FT_MAX) && read_num(FT_MAX)==1800000,
       "写入遭拒即使回读同值也不能认领或抬高外部限制");
  struct stat node;
  FCHK(!stat(FT_MAX,&node),"读取临时频率节点代次");
  struct cap_record intent={.before=2000000,.previous=2000000,.wanted=1800000,.cpu=1,.preparing=1,
                            .dev=node.st_dev,.ino=node.st_ino,.settle_until=mono_ms()+CAP_SETTLE_MS};
  strcpy(intent.path,FT_MAX);
  FCHK(!cap_records_save(&intent,1),"模拟写前中断");
  cap_restore_saved();
  FCHK(!g_cap_records_bad && !g_cap_records_n && read_num(FT_MAX)==1800000 && access(CAPS_JOURNAL,F_OK),
       "写前中断重启也不认领相同目标");
  intent.previous=1800000;intent.wanted=1600000;
  FCHK(!cap_records_save(&intent,1),"模拟二次写前中断");
  cap_restore_saved();
  FCHK(!g_cap_records_bad && !g_cap_records_n && read_num(FT_MAX)==2000000,"只归还前一笔已经确认的旧请求");
  sf_ta_file(FT_MAX,"2000000\n");
}
static int sf_fas_checks(void) {
  if(strncmp(TMP_RUN,"/data/local/tmp/",16) || strncmp(SF_DATADIR,"/data/local/tmp/",16) ||
     strncmp(SF_MODDIR,"/data/local/tmp/",16) || strstr(TMP_RUN,"..") || strstr(SF_DATADIR,"..") ||
     !access(TA_PROC,F_OK) || !access(TA_CPU,F_OK) || !access(FAS_FILE,F_OK) || !access(FAS_RULES,F_OK) ||
     !access(CAPS_JOURNAL,F_OK) || !access(CFG_FILE,F_OK)) return 2;
  sf_fas_tuning_checks();sf_fas_plan_checks();sf_fas_window_checks();ft_inputs();
  sf_fas_control_checks();
  struct fas_tuning defaults,custom;
  FCHK(fas_read_config(&defaults) && defaults.margin_x10==10 && !defaults.trim_pm && defaults.correct &&
       !defaults.low_fps && !defaults.observe,"旧一键版无高级键仍取推荐值");
  const char *malformed[]={"01","-0","+1","-51","0.1"," 1","1 ","1#","\"1\"","2147483648","-","1e1"};
  for(unsigned i=0;i<sizeof malformed/sizeof *malformed;i++) {
    char line[128];snprintf(line,sizeof line,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_PM=%s\n",malformed[i]);
    sf_ta_file(CFG_FILE,line);
    FCHK(fas_read_config(&custom) && !custom.trim_pm,"坏值不按前缀解释");
  }
  const char broken[]="STRATEGY=cap\nFAS_ENABLED=1\0bad\nFAS_TARGET_PM=6\0truncated\nFAS_TARGET_PM=7\n";
  int cfgfd=open(CFG_FILE,O_WRONLY|O_TRUNC|O_CLOEXEC);
  FCHK(cfgfd>=0 && write(cfgfd,broken,sizeof broken-1)==sizeof broken-1,"配置二进制异常夹具");
  if(cfgfd>=0) close(cfgfd);
  FCHK(!fas_read_config(&custom) && !custom.trim_pm && !fas_begin(cfg_stamp()),"NUL 前缀不授予控制或解释为合法参数");
  char comment[600];memset(comment,'#',511);strcpy(comment+511,"FAS_ENABLED=1\nSTRATEGY=cap\n");
  sf_ta_file(CFG_FILE,comment);
  FCHK(!fas_begin(cfg_stamp()),"长注释后半段不能伪造开关");
  const char *blocked[]={"STRATEGY=smart","FAS_ENABLED=0","FAS_OBSERVE=1\nFAS_OBSERVE=0","FAS_OBSERVE=", "FAS_OBSERVE=01", "FAS_OBSERVE =1"};
  for(size_t i=0;i<sizeof blocked/sizeof *blocked;i++) {
    snprintf(comment,sizeof comment,"STRATEGY=cap\nFAS_ENABLED=1\n%s\n",blocked[i]);sf_ta_file(CFG_FILE,comment);
    FCHK(!fas_begin(cfg_stamp()) && !fas_reserved,"重复授权或损坏的观察标志不能控制");
  }
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\n FAS_MARGIN_60_X10=0\nFAS_TARGET_PM=-50\nFAS_LOW_FPS=240\nFAS_CORRECT=0\nFAS_OBSERVE=1\n");
  FCHK(fas_read_config(&custom) && !custom.margin_x10 && custom.trim_pm==-50 && !custom.correct &&
       custom.low_fps==240 && custom.observe,"完整配置按规范带符号输入生效");
  uint64_t old=cfg_stamp();
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_MARGIN_60_X10=31\nFAS_TARGET_PM=10\nFAS_LOW_FPS=4\nFAS_CORRECT=2\nFAS_COOLDOWN_S=15\n");
  FCHK(!cfg_load_stable(old) && !cfg_loaded_stamp && !fas_begin(old),"文件替换不能借旧配置推进已读指纹");
  FCHK(fas_read_config(&custom) && custom.margin_x10==10 && custom.trim_pm==10 && custom.correct &&
       !custom.low_fps && !custom.observe,"越界按单项回落，旧键不改变新含义");
  FCHK(!truncate(CFG_FILE,CFG_BYTES+1) && !cfg_load_stable(cfg_stamp()) && !cfg_loaded_stamp &&
       cfg.thread_alloc_game,"超大文件不提交全默认配置");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\n");
  char tmp[2048];struct fas_map m;
  FCHK(fas_map_read(&m) && m.cpus[0]==17 && m.cpus[1]==132,"同频稀疏域不合并，不依赖域编号");
  sf_ta_file(TA_CPU "/cpufreq/policy3/related_cpus","0 2 7");
  FCHK(!fas_map_read(&m),"重叠的调频域让位");
  sf_ta_file(TA_CPU "/cpufreq/policy3/related_cpus","2 7");
  FCHK(!fas_thermal(strcpy(tmp,"Thermal Status: 0\nIsStatusOverride: false\n")),"缺 HAL 就绪信息时拒绝控制");
  FCHK(!fas_thermal(strcpy(tmp,"Thermal Status: 0\nIsStatusOverride: true\nHAL Ready: true\n")),"不使用被覆盖的温控状态");
  FCHK(!fas_dump(FAS_LATENCY,"--clear",tmp,sizeof tmp,mono_ms()+100),"层名不能充当命令参数");
  FCHK(!fas_dump(FAS_LATENCY,"line\nnext",tmp,sizeof tmp,mono_ms()+100),"拒绝多行层名");
  uint64_t stamp=cfg_stamp();
  cfg.fas_enabled=0;FCHK(!fas_begin(stamp) && !ft_calls && !fas_reserved,"关闭无采样、无互斥");
  cfg.fas_enabled=1;cfg.strategy=1;FCHK(!fas_begin(stamp) && !ft_calls,"智能策略不启动帧控制");cfg.strategy=0;
  const char *reasons[]={"boot","app","camera","screen"};
  for(int i=0;i<4;i++) {strcpy(g_reason,reasons[i]);FCHK(!fas_begin(stamp) && !ft_calls,"非游戏交权分支不启动");}
  strcpy(g_reason,"game");g_npkg=0;FCHK(!fas_begin(stamp),"无游戏名单拒绝");g_npkg=1;
  g_screen_off=1;FCHK(!fas_begin(stamp),"熄屏暂停");g_screen_off=0;
  sf_ta_file(FAS_FILE,FT_APP "\n");chmod(FAS_FILE,0600);
  FCHK(!fas_begin(stamp) && !fas_reserved && !ft_calls && !strcmp(fas_reason,"excluded"),"被排除的游戏不采样、不抢线程");
  sf_ta_file(FAS_FILE,"org.example.other\ninvalid");
  FCHK(!fas_begin(stamp) && !fas_reserved && !ft_calls,"排除清单损坏不授权");
  unlink(FAS_FILE);
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_MODE=1\n"); stamp=cfg_stamp();
  FCHK(!fas_begin(stamp) && !ft_calls,"旧版开关不授予自动调频权限");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\n");
  ft_snapshot_checks();ft_residency_checks();ft_observation_checks();
  ft_high_refresh_checks();
  ft_profile_checks();
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\n");stamp=cfg_stamp();
  FCHK(fas_begin(stamp) && fas_reserved && !access(GAME_LIST,F_OK),"新开关自动匹配已识别的名单游戏");
  int ok=1;for(int i=0;i<10;i++) ok &= ft_batch(i);
  FCHK(ok && fas.cadence.fps==100 && fas.goal.avg==295.0/3 && !fas.held && read_num(FT_MAX)==2000000 &&
       !g_cap_records_n && access(CAPS_JOURNAL,F_OK),"定档阶段不写入，基线须独立积累");
  fas_leave("foreground");
  FCHK(!strcmp(fas_history.pkg,FT_APP) && !fas_history.applied && fas_history.fps==100,"上局帧档不冒充调频");
  FCHK(ft_trial(),"自动定档、主域、频表和窗口合格后才提交一次试降");
  FCHK(cfg.thread_alloc_game && fas_reserved && !game_release_pending() && !ta_active(),"试降不是交权债务，线程设置不改写");
  FCHK(cpu_cap_write(&g_pol[0],FT_MAX,1800000,1600000)<0 && read_num(FT_MAX)==1800000,"普通写手在游戏仍被禁止");
  fas_report(tmp,sizeof tmp,0);FCHK(strstr(tmp,"fas_effective=1\n") && strstr(tmp,"fas_policy=policy9\n"),"只把已核验差异写入报告");
  fas.skip_until=0;ok=1;
  for(int i=24;i<40;i++) ok &= ft_batch(i);
  FCHK(ok && fas.verified && !strcmp(fas_state,"hold"),"试降后新帧长窗验证，保持不再降第二档");
  struct fas_batch slow={.n=18};for(int i=0;i<18;i++)slow.dt[i]=30000000;
  const char *why=fas_feedback(&slow);FCHK(why && !strcmp(why,"drop"),"短窗压力提前撤回");
  fas_stop("drop",fas_retry_delay("drop"));
  FCHK(!g_cap_records_n && read_num(FT_MAX)==2000000 && read_num(FT_MIN)==1000000 && !fas_begin(stamp),"交还原始上限且退避，最低频未改");
  struct fas_batch mild={.n=40};
  for(int i=0;i<40;i++)mild.dt[i]=i%2?11700000:9700000;
  FCHK(ft_trial() && fas.tune.correct,"推荐值自动启用短窗修正");
  why=fas_feedback(&mild);
  FCHK(why && !strcmp(why,"drop") && fas_retry_delay(why)==60000,"稳定期内也能提前撤回");
  fas_stop("drop",fas_retry_delay("drop"));
  FCHK(!fas.correction.n && read_num(FT_MAX)==2000000,"退出清零修正并恢复原值");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nFAS_MARGIN_60_X10=12\nFAS_TARGET_PM=5\nFAS_LOW_FPS=88\nFAS_CORRECT=0\nFAS_COOLDOWN_S=15\n");
  FCHK(ft_trial() && !fas.tune.correct && fas.goal.avg==98.5 && fas.goal.low==88,"新参数由真实配置进入会话");
  FCHK(fas_retry_delay("drop")==60000 && fas_retry_delay("target")==60000 &&
       fas_retry_delay("readback")==30000 && fas_retry_delay("external")==30000 && fas_retry_delay("timeout")==6000,
       "废弃冷却键不能削弱保护");
  fas.skip_until=0;fas.cadence=(struct fas_cadence){.fps=100};
  FCHK(!fas_feedback(&mild) && !fas_feedback(&mild) && !fas_feedback(&mild) &&
       !fas.correction.n,"关闭实时修正不触发轻度波动分支");
  fas.epoch=(struct fas_epoch){0};fas.cadence=(struct fas_cadence){.fps=100};
  FCHK(!fas_feedback(&slow) && fas_feedback(&slow),"关闭实时修正仍有两窗严重掉帧硬保护");
  fas_stop("drop",fas_retry_delay("drop"));
  FCHK(ft_trial() && !fas.tune.correct && fas.skip_until,"准备关闭修正的过渡期");
  FCHK(!fas_feedback(&slow) && !fas.epoch.n && fas_feedback(&slow),"稳定期不计入长窗，但严重掉帧仍撤回");
  fas_stop("drop",fas_retry_delay("drop"));
  FCHK(ft_trial(),"准备同局修改高级设置");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\n");
  FCHK(!ft_batch(24) && !fas.held && !g_cap_records_n && read_num(FT_MAX)==2000000,"高级项变化时整批失效，先撤回再学习");
  FCHK(ft_trial(),"重入重新建窗");ft_hidden=1;
  FCHK(!ft_batch(24) && !g_cap_records_n && read_num(FT_MAX)==2000000,"窗口遮挡撤回");
  FCHK(ft_trial(),"准备断帧");ft_stop_source=FAS_LATENCY;
  FCHK(!ft_batch(24) && !fas.held && read_num(FT_MAX)==2000000,"命令超时撤回");
  FCHK(ft_trial(),"准备压力保护");fas_test_pressure=15;
  FCHK(!ft_batch(24) && read_num(FT_MAX)==2000000,"CPU 压力升高归还");
  FCHK(ft_trial(),"准备热态变化");fas.thermal_ms=0;ft_hot=1;
  FCHK(!ft_batch(24) && read_num(FT_MAX)==2000000,"过热归还");
  FCHK(ft_trial(),"准备外部低帽遮挡");sf_ta_file(FT_MAX,"1500000\n");
  FCHK(!ft_batch(24) && game_release_pending() && fas_debt() && read_num(FT_MAX)==1500000,"外部更低的上限不抬高，保留原凭据");
  sf_ta_file(FT_MAX,"1800000\n");
  FCHK(!cap_restore_pending(FT_MAX) && read_num(FT_MAX)==2000000,"仅自身目标重新可见后恢复");
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved && !strcmp(fas_state,"cooldown"),"恢复确认后即使仍处于退避也交还线程");
  FCHK(ft_trial(),"准备模拟归还拒写");
  cap_test_write=ft_refused;fas_leave("foreground");cap_test_write=NULL;
  FCHK(fas_debt() && game_release_pending() && read_num(FT_MAX)==1800000 && !access(CAPS_JOURNAL,F_OK),
       "撤回失败必须保留账本和待恢复状态");
  FCHK(!cap_restore_pending(FT_MAX) && !fas_debt() && read_num(FT_MAX)==2000000,"恢复条件成立后只还自己的请求");
  FCHK(ft_trial(),"准备进程重启");sf_ta_task(100,"main",18,2,10123);
  FCHK(!ft_batch(24) && !g_cap_records_n && read_num(FT_MAX)==2000000,"PID 复用不继承控制");
  FCHK(ft_trial(),"准备前台组异常");sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n?\n202\n");
  FCHK(!ft_batch(24) && !fas.held && !g_cap_records_n,"不接受半份前台组列表");
  sf_ta_file(TA_SET "/top-app/cgroup.procs","100\n");
  FCHK(ft_trial(),"准备插电保护");sf_ta_file(FAS_BAT "status","Charging\n");
  FCHK(!ft_batch(24) && !fas.held && read_num(FT_MAX)==2000000,"插电时归还上限");
  sf_ta_file(FAS_BAT "status","Discharging\n");
  FCHK(ft_trial(),"准备智能策略切换");cfg.strategy=1;
  FCHK(!ft_batch(24) && !fas.held && !g_cap_records_n,"切回智能不持有 FAS 上限");cfg.strategy=0;
  FCHK(ft_trial(),"准备核热插拔");sf_ta_file(TA_CPU "/online","0,2,4\n");
  FCHK(!ft_batch(24) && read_num(FT_MAX)==2000000,"拓扑变更撤回不跨域重放");
  sf_ta_file(TA_CPU "/online","0,2,4,7\n");
  FCHK(ft_trial(),"准备暂停");sf_ta_file(PAUSE_FILE,"1");
  FCHK(!ft_batch(24) && !g_cap_records_n && read_num(FT_MAX)==2000000,"暂停标记即时撤销");unlink(PAUSE_FILE);
  FCHK(ft_trial(),"准备模块停用");sf_ta_file(SF_MODDIR "/disable","1");
  FCHK(!ft_batch(24) && !g_cap_records_n && read_num(FT_MAX)==2000000,"模块停用即时撤销");unlink(SF_MODDIR "/disable");
  FCHK(ft_trial(),"准备低电量");sf_ta_file(FAS_BAT "capacity","15\n");
  FCHK(!ft_batch(24) && !g_cap_records_n && read_num(FT_MAX)==2000000,"低电量释放");sf_ta_file(FAS_BAT "capacity","75\n");
  FCHK(ft_trial(),"准备单独排除游戏");sf_ta_file(FAS_FILE,FT_APP "\n");chmod(FAS_FILE,0600);
  FCHK(!ft_batch(24) && !fas.held && read_num(FT_MAX)==2000000,"排除游戏即时释放，不延续退游宽限");
  FCHK(!fas_begin(cfg_stamp()) && !fas_reserved && !strcmp(fas_reason,"excluded") && cfg.thread_alloc_game,
       "排除游戏不改游戏线程设置，恢复原调度");
  sf_ta_file(FAS_FILE,"");
  FCHK(fas_begin(cfg_stamp()) && fas_reserved && !fas.cadence.fps && !fas.held,"重新参与从零识别，不复用旧档");
  fas_leave("config");
  FCHK(ft_trial(),"准备关闭总开关");sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=0\n");
  FCHK(!ft_batch(24) && !fas.held && !g_cap_records_n && read_num(FT_MAX)==2000000,"关闭开关即时恢复");
  sf_ta_file(CFG_FILE,"STRATEGY=cap\nFAS_ENABLED=1\nTHREAD_ALLOC_GAME=1\nTHREAD_ALLOC_GAME=0\nINTERVAL=8\nCPU_GOVERNOR=\n");
  FCHK(cfg_load_stable(cfg_stamp()) && cfg_loaded_stamp==cfg_stamp() && cfg.interval==8 && cfg.fas_enabled &&
       !cfg.thread_alloc_game && cfg_key_present("CPU_GOVERNOR") && !*cfg.governor,"稳定快照保留空值与日用参数，重复线程开关不授权");
  sf_ta_file(CFG_FILE,"STRATEGY=smart\nSTRATEGY=cap\nFAS_ENABLED=1\nTHREAD_ALLOC_GAME=1\n");
  FCHK(cfg_load_stable(cfg_stamp()) && !cfg.fas_enabled && !cfg.thread_alloc_game,"冲突的策略不能授权 FAS 或游戏线程");
  printf("FAS 专项：通过 %d，失败 %d\n",sf_passes,sf_fails);
  return sf_fails!=0;
}
#undef FCHK
#endif
