/* 仅在隔离的 SF_TEST 进程内运行，不接触设备调频域或输入设备。 */
#define DC_DIR TMP_RUN "/dc-domain"
#define DC_MAX DC_DIR "/scaling_max_freq"
#define DC_MIN DC_DIR "/scaling_min_freq"
#define DC_TABLE DC_DIR "/scaling_available_frequencies"
static int sf_dc_async(const char *path,long value) {
  (void)path; (void)value;
  return CAP_READY;
}
static int sf_dc_reject(const char *path,long value) {
  (void)path; (void)value;
  return CAP_REJECTED;
}
static int sf_dynamic_checks(void) {
  if (strncmp(TMP_RUN,"/data/local/tmp/",16) || strstr(TMP_RUN,"..") ||
      !access(CAPS_JOURNAL,F_OK) || mkdir(DC_DIR,0700)) return 2;
#define DC_CHECK(x,name) sf_check(!!(x),name,NULL)
  char value[512];
  DC_CHECK(cfg_lookup("SUPPRESS=1\nSUP_STYLE=sav\n","DYNAMIC_CAP",value)!=0,"旧版不授权");
  DC_CHECK(!cfg_lookup("DYNAMIC_CAP=1\n","DYNAMIC_CAP",value) && !strcmp(value,"1"),"独立授权");
  DC_CHECK(cfg_lookup("DYNAMIC_CAP=1\nDYNAMIC_CAP=1\n","DYNAMIC_CAP",value)!=0,"重复授权拒绝");
  DC_CHECK(cfg_lookup("DYNAMIC_CAP=1\nDYNAMIC_CAP =0\n","DYNAMIC_CAP",value)!=0,"冲突授权拒绝");
  struct dc_plan plan={0};
  for (long t=1000;t<=7000;t+=1000) {
    DC_CHECK(!dc_step(&plan,t,1000,8,28,5,1),"连续低载可观察");
    DC_CHECK(plan.level==(t<3000?0:t<7000?1:2),"持续时长达到才逐级收紧");
  }
  DC_CHECK(plan.deadline==15000 && !dc_step(&plan,14500,250,8,28,6,1) && plan.deadline==15000,"低载不能续期");
  DC_CHECK(!strcmp(dc_step(&plan,15000,250,8,28,6,1),"timeout"),"到期退出静置");
  DC_CHECK(!strcmp(dc_step(&plan,8000,250,9,63,5,1),"load"),"单核反弹当拍退出");
  DC_CHECK(!strcmp(dc_step(&plan,8000,250,25,32,5,1),"load"),"整体负载反弹退出");
  DC_CHECK(!strcmp(dc_step(&plan,8000,250,9,20,16,1),"pressure"),"排队就退出");
  DC_CHECK(!strcmp(dc_step(&plan,8000,250,9,20,6,0),"sample"),"触控信号丢失退出");
  DC_CHECK(!strcmp(dc_step(&plan,8000,1800,9,20,6,1),"sample"),"有效窗断裂退出");
  plan=(struct dc_plan){.cooldown=3000};
  for (long t=1000;t<=12000;t+=1000) dc_step(&plan,t,1000,7,18,2,0);
  DC_CHECK(plan.level==DC_MID && plan.deadline==18000,"冷却不计时，无触控最多中档");
  DC_CHECK(!strcmp(dc_step(&plan,18000,500,5,10,2,0),"timeout"),"中档也有限时");
  plan=(struct dc_plan){.quiet=2900};
  dc_step(&plan,4000,300,21,40,8,1);
  DC_CHECK(!plan.level && !plan.quiet,"边缘负载打断低载连续性");
  plan=(struct dc_plan){.level=DC_MID,.deadline=15000};
  for (int k=1;k<=16;k++) {
    int pulse=k%4==2;
    DC_CHECK(!dc_step(&plan,3000+250*k,250,pulse?15:6,pulse?40:19,pulse?12:5,1) &&
             plan.level==(k==16?DC_IDLE:DC_MID),"孤立轻脉冲不阻断连续四个有效秒窗");
  }
  plan=(struct dc_plan){.level=DC_MID,.deadline=15000};
  for (int k=1;k<=20;k++) dc_step(&plan,3000+250*k,250,7,40,6,1);
  DC_CHECK(plan.level==DC_MID && !plan.quiet,"持续单核忙碌不误进静置");
  for (int k=1;k<=15;k++) dc_step(&plan,8000+250*k,250,6,20,6,1);
  dc_step(&plan,12000,250,10,53,7,1);
  DC_CHECK(plan.level==DC_MID && !plan.quiet,"最后一拍负载反弹不追加限制");
  DC_CHECK(!strcmp(dc_step(&plan,12250,250,11,70,4,1),"load"),"短窗高载直接退出不等秒窗");
  DC_CHECK(!strcmp(dc_step(&plan,12250,250,11,21,20,1),"pressure"),"短窗拥塞不被平滑掩盖");
  struct ta_cpu_window a={.online=TA_BIT(0)|TA_BIT(39),.at=1000},b=a;
  b.at=2000; b.total[0]=b.total[39]=100; b.idle[0]=95; b.idle[39]=25;
  int mean,peak,psi;
#define DC_SAMPLE(v) dc_load(&a,&b,100,v,&mean,&peak,&psi)
  DC_CHECK(DC_SAMPLE(90100) && mean==40 && peak==75 && psi==9,"稀疏拓扑与短窗 PSI");
  DC_CHECK(!DC_SAMPLE(99),"压力计数回退");
  b.online=1; DC_CHECK(!DC_SAMPLE(90100),"CPU 热插拔"); b.online=a.online;
  a.total[39]=101; DC_CHECK(!DC_SAMPLE(90100),"时间回退"); a.total[39]=0;
  b.idle[39]=101; DC_CHECK(!DC_SAMPLE(90100),"空闲溢出");
  int fds[2]; if (pipe(fds)) return 2;
  dc.input=fds[0]; DC_CHECK(!dc_touch(),"未触碰");
  if (write(fds[1],"x",1)!=1) return 2;
  DC_CHECK(dc_touch() && !strcmp(dc_tick(mono_ms()),"touch"),"仅可读通知就能触发退出");
  dc_stop("touch",0); close(fds[1]);
  DC_CHECK(dc.input<0 && dc.plan.cooldown>mono_ms(),"触控关闭描述符并冷却");
  cfg.dynamic_cap=1; cfg.limiter=1;
  DC_CHECK(!strcmp(dc_gate(1),"limiter"),"辅助调速优先"); cfg.limiter=0;
  cfg.strategy=1; DC_CHECK(!strcmp(dc_gate(1),"smart"),"智能策略互斥"); cfg.strategy=0;
  g_screen_off=1; DC_CHECK(!strcmp(dc_gate(1),"screen"),"熄屏让位"); g_screen_off=0;
  snprintf(g_scr_path,sizeof g_scr_path,DC_DIR "/screen"); sf_ta_file(g_scr_path,"1\n");
  long home_at=mono_ms();
  strcpy(g_fg,"com.android.launcher"); g_fast_ready=1;
  g_fast_key=(struct fg_top_key){.ids={101,104},.count=2,.ambiguous=1};
  DC_CHECK(!dc_foreground() && dc_gate(1)!=NULL,"桌面常驻进程不代表焦点");
  g_home_verified_ms=g_fg_probed_at=home_at; strcpy(g_fg_probe.pkg,g_fg); g_fg_probe.top=g_fast_key;
  DC_CHECK(dc_foreground() && !dc_gate(1),"桌面直接焦点和完整快照允许观察");
  DC_CHECK(!dc_home(home_at+20000),"桌面焦点不能续期");
  g_fast_key.ids[1]++; DC_CHECK(!dc_foreground(),"桌面快照变更失效"); g_fast_key.ids[1]--;
  g_fast_key.game=1; DC_CHECK(!dc_foreground(),"桌面混入游戏不授权"); g_fast_key.game=0;
  g_acc_kind=1; strcpy(g_acc_seen,"org.example.other"); DC_CHECK(!dc_foreground(),"桌面与无障碍冲突退出");
  g_acc_kind=-1; g_fast_key=(struct fg_top_key){0}; g_home_verified_ms=g_fg_probed_at=0;
  g_fast_ready=0; g_fg_probe.pkg[0]=0;
  strcpy(g_fg,"org.example.daily");
  DC_CHECK(!strcmp(dc_gate(0),"scene"),"前台失证");
  strcpy(g_state,"game"); DC_CHECK(!strcmp(dc_gate(1),"scene"),"游戏交权");
  strcpy(g_state,"full"); DC_CHECK(!strcmp(dc_gate(1),"scene"),"满血交权"); strcpy(g_state,"normal");
  g_cam_hold=1; DC_CHECK(!strcmp(dc_gate(1),"camera"),"相机保护"); g_cam_hold=0;
  fas.restore_pending=1; DC_CHECK(!strcmp(dc_gate(1),"pending"),"FAS 待恢复阻断"); fas.restore_pending=0;
  cfg.thread_alloc=1; cfg.gpu_boost_off=1; cfg.kernel_tune=2;
  DC_CHECK(dc_gate(1)==NULL,"可与日常线程、GPU 及内核调优并用");
  struct policy *p=&g_pol[0]; g_npol=1;
  *p=(struct policy){.hw_min=1017600,.hw_max=4320000,.cap=1958400,.be=CAP_BE_SYSFS};
  strcpy(p->dir,DC_DIR);
  DC_CHECK(!dc_opp(p,p->cap,p->hw_min,DC_IDLE),"缺频表不猜测");
  if (mkdir(DC_DIR "/stats",0700)) return 2;
  sf_ta_file(DC_DIR "/stats/time_in_state","1017600 123\n1209600 5\n1689600 1401600\n1958400 0\n");
  DC_CHECK(dc_opp(p,p->cap,p->hw_min,DC_IDLE)==1209600,"缺常规频表时只取同域驻留表第一列");
  sf_ta_file(DC_DIR "/stats/time_in_state","1209600 11 1209600\n1958400 0\n");
  DC_CHECK(!dc_opp(p,p->cap,p->hw_min,DC_IDLE),"残缺驻留表不能充当频点");
  unlink(DC_DIR "/stats/time_in_state");
  struct policy small={.hw_min=200000,.hw_max=1200000,.tier=3}; strcpy(small.dir,DC_DIR);
  sf_ta_file(DC_TABLE,"800000 200000 675000 450000 350000 1200000\n");
  DC_CHECK(dc_opp(&small,800000,200000,DC_IDLE)==450000,"无固定参考频率，低频簇可按比例选 450 MHz");
  DC_CHECK(dc_opp(&small,800000,200000,DC_MID)==675000,"乱序稀疏表按基础帽选中档");
  DC_CHECK(dc_opp(&small,800000,450000,DC_IDLE)==675000,"实时下限抬高，静置仍须留余量");
  DC_CHECK(!dc_opp(&small,850000,200000,DC_IDLE),"基线不在频表时跳过");
  sf_ta_file(DC_TABLE,"200000 800000 1200000\n");
  DC_CHECK(!dc_opp(&small,800000,200000,DC_IDLE) && !dc_opp(&small,800000,200000,DC_MID),"没有安全档位不强压");
  sf_ta_file(DC_TABLE,"1017600 1209600 1401600 1689600 1958400 2100000 2400000 3000000 4320000\n");
  DC_CHECK(dc_opp(p,3000000,1017600,DC_IDLE)==1689600,"高频簇按实时下限和可用跨度选档");
  sf_ta_file(DC_TABLE,"1017600 1209600 1401600 1689600 1958400 4320000\n");
  DC_CHECK(dc_opp(p,p->cap,p->hw_min,DC_IDLE)==1209600,"高下限选真实档，不能夹住最低频");
  DC_CHECK(dc_opp(p,p->cap,p->hw_min,DC_MID)==1689600,"中档按各簇频表");
  DC_CHECK(!dc_opp(p,p->cap,1800000,DC_IDLE),"厂商下限过高让位");
  DC_CHECK(!dc_opp(p,p->cap,0,DC_IDLE),"无下限不写");
  sf_ta_file(DC_TABLE,"1017600 1209600x 1958400\n");
  DC_CHECK(!dc_opp(p,p->cap,p->hw_min,DC_IDLE),"残缺频点拒绝");
  p->hw_min=384000; p->hw_max=3532800; p->cap=1996800; p->cat_cap=1785600; p->tier=3;
  sf_ta_file(DC_TABLE,"3532800 1996800 1785600 1555200 1363200 1152000 960000 748800 556800 384000\n");
  sf_ta_file(DC_MAX,"3532800\n"); sf_ta_file(DC_MIN,"556800\n");
  cfg.cap_floor_m=1363200;
  DC_CHECK(dc_opp(p,p->cat_cap,556800,DC_IDLE)==1363200,"保留 M 簇用户底线"); cfg.cap_floor_m=0;
  DC_CHECK(dc_opp(p,p->cat_cap,556800,DC_IDLE)==960000,"合适的簇可选 960 MHz");
  DC_CHECK(cpu_cap_write(p,DC_MAX,p->hw_max,p->cat_cap)==1,"统一账本建立基础分类帽");
  dc.watching=1; dc.plan=(struct dc_plan){.level=DC_MID,.deadline=mono_ms()+12000};
  DC_CHECK(!dc_apply(DC_MID) && read_num(DC_MAX)==1555200 && p->dc_base==1785600,"中档来自分类基线");
  caps_patrol_v20(1,0);
  DC_CHECK(read_num(DC_MAX)==1555200 && p->cap==1996800 && p->cat_cap==1785600,"常规巡检不反复打架");
  dc.plan.level=DC_IDLE;
  DC_CHECK(!dc_apply(DC_IDLE) && read_num(DC_MAX)==960000 && read_num(DC_MIN)==556800,"静置只动上限");
  DC_CHECK(cap_record_find(DC_MAX) && cap_record_find(DC_MAX)->before==3532800,"两次降档不污染交权原值");
  sf_ta_file(DC_MAX,"748800\n"); dc_stop("touch",0);
  DC_CHECK(read_num(DC_MAX)==748800 && !p->max_owned && dc_pending() && cap_record_find(DC_MAX),"更低厂商帽遮挡时不写不清账");
  caps_patrol_v20(1,0); dc_restore(0);
  DC_CHECK(read_num(DC_MAX)==748800 && !strcmp(dc_state(),"restore"),"常态复核也保留更低帽");
  sf_ta_file(DC_MAX,"960000\n"); dc_restore(0);
  DC_CHECK(!dc_pending() && read_num(DC_MAX)==1785600,"厂商解除后只退回分类帽");
  dc.plan=(struct dc_plan){.level=DC_MID,.deadline=mono_ms()+12000};
  DC_CHECK(!dc_apply(DC_MID),"新轮次可再次取证");
  cap_test_write=sf_dc_reject; dc_stop("timeout",0); cap_test_write=NULL;
  DC_CHECK(dc_pending() && read_num(DC_MAX)==1555200 && p->cap_yield_until<=mono_ms()+500,"恢复拒写保留原凭据，短退避");
  p->cap_yield_until=0; dc_restore(0);
  DC_CHECK(!dc_pending() && read_num(DC_MAX)==1785600,"恢复可重试");
  dc.plan=(struct dc_plan){.level=DC_MID,.deadline=mono_ms()+12000};
  cap_test_write=sf_dc_async;
  DC_CHECK(dc_apply(DC_MID) && dc_pending() && !dc_confirmed(p,cap_record_find(DC_MAX),1785600),"异步未确认不算生效");
  cap_test_write=NULL; dc_stop("pending",0); sf_ta_file(DC_MAX,"1555200\n"); dc_restore(0);
  DC_CHECK(!dc_pending() && read_num(DC_MAX)==1785600,"迟到回执仍能撤回");
  dc.plan=(struct dc_plan){.level=DC_MID,.deadline=mono_ms()+12000};
  DC_CHECK(!dc_apply(DC_MID),"再建临时帽");
  dc_stop("scene",1);
  DC_CHECK(!dc_pending() && !cap_restore_pending(DC_MAX) && read_num(DC_MAX)==3532800,"交权只由统一账本恢复最初厂商值");
  sf_ta_file(DC_MAX,"1785600\n"); dc.plan.deadline=mono_ms()+12000;
  DC_CHECK(dc_apply(DC_MID) && read_num(DC_MAX)==1785600 && !cap_record_find(DC_MAX),"外部同值不认领");
  sf_ta_file(DC_MAX,"3532800\n"); p->cap_yield_until=0;
  DC_CHECK(cpu_cap_write(p,DC_MAX,p->hw_max,p->cat_cap)==1 && !dc_apply(DC_MID),"重建前已确认");
  if (rename(DC_MAX,DC_MAX ".old")) return 2;
  sf_ta_file(DC_MAX,"1555200\n"); dc_stop("config",0);
  DC_CHECK(!dc_pending() && !cap_record_find(DC_MAX) && read_num(DC_MAX)==1555200,"同名新节点不写旧基线");
  struct app_caps row={0};
  DC_CHECK(app_caps_parse("cap_50_0_36_61_28",&row) && row.cpu[0]==50 && !row.cpu[1] &&
           row.cpu[2]==36 && row.cpu[3]==61 && row.gpu==28,"应用四档 CPU 和 GPU 独立解析");
  const char *bad[]={"cap_0_0_0_0_0","cap_101_0_0_0_0","cap_0_1_2_03_4","cap_0_0_0_0_6_", "cap_1_2_3_4", "cap_10_20_30_40_50:60"};
  for (size_t j=0;j<sizeof bad/sizeof *bad;j++) DC_CHECK(!app_caps_parse(bad[j],&row),"拒绝残缺或非法专属档");
  sf_ta_file(DC_DIR "/modes","org.example.daily=cap_0_55_40_0_25\norg.example.legacy=75/55:40\n"
             "org.example.swap=cap_0_55_0_0_0\norg.example.swap=full\norg.example.invalid=cap_10_20_30_40_50:60\n");
  DC_CHECK(load_app_modes_from(DC_DIR "/modes")==3,"新旧档位共存，重复规则完整替换");
  const struct app_mode *m=app_mode_for("org.example.daily");
  DC_CHECK(m && m->caps.cpu[1]==55 && m->caps.cpu[2]==40 && m->caps.gpu==25,"独立中核规则");
  if (!m) return 1;
  const struct app_mode *legacy=app_mode_for("org.example.legacy"), *full=app_mode_for("org.example.swap");
  DC_CHECK(legacy && legacy->big==75 && legacy->little==55 && legacy->gpu==40,"原双簇格式仍可用");
  DC_CHECK(full && full->pct==MODE_FULL && !app_caps_any(full->caps),"满血不会继承旧专属上限");
  cfg.strategy=1;
  DC_CHECK(!app_mode_for("org.example.daily") && app_mode_for("org.example.swap"),"智能暂停新增规则，不破坏满血");
  cfg.strategy=0; g_screen_off=1;
  DC_CHECK(!app_mode_for("org.example.daily"),"熄屏不沿用前台专属档"); g_screen_off=0;
  g_npol=4;
  for(int j=0;j<4;j++) {
    g_pol[j]=(struct policy){.hw_min=384000,.hw_max=3532800,.cap=1996800,.cat_cap=1785600,.tier=(j+2)%4};
    strcpy(g_pol[j].dir,DC_DIR);
  }
  app_caps_apply(m->caps);
  DC_CHECK(g_pol[0].cap==1363200 && g_pol[3].cap==1785600 && g_pol[0].cap_explicit && g_pol[3].cap_explicit,"按算力档映射，不按 policy 顺序");
  DC_CHECK(!g_pol[1].cap_explicit && !g_pol[2].cap_explicit && cap_with_cat(&g_pol[1],g_pol[1].cap)==1785600,"未指定的簇继续跟随原分类");
  g_app_caps=m->caps; g_app_gpu=m->caps.gpu;
  g_gpu.ok=1; g_gpu.max_hz=1000000000L; g_gpu.min_hz=100000000; g_gpu.ntbl=4;
  g_gpu.tbl[0]=1000000000L;g_gpu.tbl[1]=400000000;g_gpu.tbl[2]=200000000;g_gpu.tbl[3]=100000000;
  cfg.gpu_pct=45; g_cat_gpu_cur=15;
  DC_CHECK(gpu_target()==200000000,"显式 GPU 按真实频表向下取档");
  g_app_gpu=0; g_app_caps=(struct app_caps){0};
  DC_CHECK(gpu_target()==100000000,"撤销专属 GPU 后恢复分类");
  printf("动态封顶专项：通过 %d，失败 %d\n",sf_passes,sf_fails);
  return sf_fails?1:0;
#undef DC_CHECK
#undef DC_SAMPLE
}
