/* 在 test_real.c 定义 sf_check 后引入，原有 GPU Boost 夹具清理后调用。 */
#pragma once
#ifdef SF_TEST
static int sf_test_gpu_boost_v3(void) {
  const char *level=boost_paths[GB_MIN_LEVEL], *mhz=boost_paths[GB_MHZ];
  const char *clock=boost_paths[GB_CLOCK], *df=boost_paths[GB_HZ], *opp=boost_paths[GB_OPP];
  const char *old=GB_ROOT "/previous", *mirror=GB_GED "gpu_cust_boost_freq";
  const char *mali=GB_DF "180a0000.mali/min_freq", *bus=GB_DF "180a0000.mali-bus/min_freq";
  int enabled=cfg.gpu_boost_off, lock=cfg.gpu_min_lock, interval=cfg.interval;
  char fg[PKG_LEN],min_node[sizeof g_gpu.min_node];
  memcpy(fg,g_fg,sizeof fg); memcpy(min_node,g_gpu.min_node,sizeof min_node);
  long resume=g_cpu_reacquire_at;
  cfg.gpu_boost_off=1; cfg.gpu_min_lock=0; cfg.interval=10;
  snprintf(g_fg,sizeof g_fg,"test.daily");
  mkdir_p(GB_ROOT "/sys/kernel/gpu"); mkdir_p(GB_KGSL "devfreq");
  mkdir_p(GB_HAL); mkdir_p(GB_GED); mkdir_p(GB_ROOT "/proc/gpufreqv2");
  mkdir_p(GB_DF "180a0000.mali"); mkdir_p(GB_DF "180a0000.mali-bus");
  if (write_text_file(GB_KGSL "num_pwrlevels","14\n") || write_text_file(GB_KGSL "freq_table_mhz","900 222 160\n") ||
      write_text_file(boost_paths[GB_DCVS],"0\n") || write_text_file(boost_paths[GB_DEFAULT_LEVEL],"13\n") ||
      write_text_file(level,"10\n") || write_text_file(mhz,"222\n") || write_text_file(clock,"222\n") ||
      write_text_file(df,"222000000\n")) return 2;
  g_cpu_reacquire_at=mono_ms()+5000;
  boost_off_apply();
  sf_check(!g_boost_owned && read_num(level)==10,"刚退游戏不保存临时地板",boost_detail());
  g_cpu_reacquire_at=0; boost_off_restore(); boost_off_apply();
  sf_check(read_num(level)==13 && read_num(mhz)==222 && read_num(clock)==222 && read_num(df)==160000000 &&
           g_boost_owned==((1u<<GB_MIN_LEVEL)|(1u<<GB_HZ)),"KGSL 别名只选一个，devfreq 独立控制",boost_detail());
  if (write_num(level,12)) return 2;
  boost_off_apply(); boost_scan_at=0; boost_off_apply();
  const char *detail=boost_detail();
  sf_check(strstr(detail,"min,watch,12,13,level,") && strstr(detail,"df,ok,160000000,160000000,hz,") &&
           !strpbrk(detail,"= /\n") && !strcmp(g_boost_status,"partial") && read_num(clock)==222,
           "PJZ110 下限让位可见，不因新一轮探测改写别名",detail);
  struct boost_control *g=&boost_groups[BG_MIN];
  long t=mono_sec()+10;
  boost_load=3; boost_apply_one(GB_MIN_LEVEL,t);
  boost_load=90; boost_apply_one(GB_MIN_LEVEL,t+10);
  boost_load=-1; boost_apply_one(GB_MIN_LEVEL,t+20);
  snprintf(g_fg,sizeof g_fg,"com.oplus.camera"); boost_load=3; boost_apply_one(GB_MIN_LEVEL,t+30);
  sf_check(!g->samples && !g->tries && read_num(level)==12,"高负载、未知或切换前台中断观察",NULL);
  snprintf(g_fg,sizeof g_fg,"test.daily");
  for (int j=4;j<=6;j++) boost_apply_one(GB_MIN_LEVEL,t+j*10);
  sf_check(g->tries==1 && read_num(level)==13 && boost_slots[GB_MIN_LEVEL].before==12,
           "连续三次低载才重试，记录最新厂商值而非最初值",NULL);
  if (write_num(level,11)) return 2;
  for (int j=7;j<=10;j++) boost_apply_one(GB_MIN_LEVEL,t+j*10);
  if (write_num(level,12)) return 2;
  for (int j=11;j<=16;j++) g->state=boost_apply_one(GB_MIN_LEVEL,t+j*10);
  sf_check(g->tries==2 && g->retry==t+230 && read_num(level)==12 && strstr(boost_detail(),"min,backoff,12,13,level,"),
           "反复覆盖最多补写两次，再退避两分钟",boost_detail());
  boost_apply_one(GB_MIN_LEVEL,t+230);
  sf_check(!g->tries && g->samples==1 && read_num(level)==12,"退避到期重新取证，不用旧样本补写",NULL);
  boost_apply_one(GB_MIN_LEVEL,t+235); boost_apply_one(GB_MIN_LEVEL,t+240);
  sf_check(read_num(level)==13 && g->tries==1,"重新确认连续低载才恢复下限控制",NULL);
  boost_off_restore();
  cfg.gpu_min_lock=1; snprintf(g_gpu.min_node,sizeof g_gpu.min_node,"%s",clock);
  boost_off_apply();
  sf_check(read_num(level)==12 && read_num(df)==160000000 && strstr(boost_detail(),"min,lock,"),
           "GPU_MIN_LOCK 同源互斥不阻碍独立请求",boost_detail());
  cfg.gpu_min_lock=0; memcpy(g_gpu.min_node,min_node,sizeof min_node);
  if (rename(df,old) || write_text_file(df,"160000000\n")) return 2;
  boost_off_restore();
  sf_check(read_num(df)==160000000 && !g_boost_owned && access(GPU_BOOST_SNAP,F_OK),
           "同路径同值的替换实例不回放、不阻塞退出",NULL);
  const char *freqs=GB_KGSL "devfreq/available_frequencies", *max=GB_KGSL "devfreq/max_freq";
  if (write_text_file(freqs,"900000000 389000000 222000000 160000000\n") ||
      write_text_file(df,"222000000\n") || write_text_file(GB_KGSL "devfreq/cur_freq","160000000\n") ||
      write_text_file(GB_KGSL "gpu_busy_percentage","6 %\n")) return 2;
  boost_test_load=6;
  boost_off_apply();
  sf_check(!read_num(df) && boost_slots[GB_HZ].target==160000000 && !boost_slots[GB_HZ].alt &&
           (g_boost_owned & (1u<<GB_HZ)),"KGSL 独立下限按实际频表撤销投票",boost_detail());
  sf_check(!strcmp(gpu_guard_clock(),"160000000,6"),"时钟、忙碌度取自驱动，不用上限替代",gpu_guard_clock());
  boost_off_apply();
  sf_check(!read_num(df) && !strcmp(g_boost_status,"active"),"无请求回显 0 不误判为覆盖",boost_detail());
  g_boost_owned=0; memset(boost_slots,0,sizeof boost_slots); boost_off_restore();
  sf_check(read_num(df)==222000000 && !g_boost_owned && access(GPU_BOOST_SNAP,F_OK),"撤票后崩溃按同实例记录还原",NULL);
  boost_off_apply();
  if (write_num(df,160000000)) return 2;
  boost_off_apply();
  sf_check((g_boost_owned & (1u<<GB_HZ)) && !strcmp(g_boost_status,"active"),"驱动也可回显有效最低频",boost_detail());
  if (write_num(level,12)) return 2;
  long ms=mono_ms();gpu_guard_begin(ms);
  sf_check(!gpu_guard_changed(ms+100) && gpu_guard_changed(ms+500) && read_num(level)==12,
           "只读巡检发现被改回，不直接写入",NULL);
  boost_off_apply();
  sf_check(g->reset_at && !g->tries && read_num(level)==12 && !(g_boost_owned & (1u<<GB_MIN_LEVEL)),
           "下限回到原值先撤账，首个样本不抢写",boost_detail());
  g->reset_at=mono_ms()-1; boost_off_apply();
  sf_check(read_num(level)==13 && g->tries==1 && !g->reset_at,"同前台连续低载快速确认",boost_detail());
  if (write_num(level,12)) return 2;
  boost_off_apply();
  sf_check(!g->reset_at && g->watch && read_num(level)==12,"同组反复覆盖不再快速补写",NULL);
  boost_off_restore();
  sf_check(read_num(df)==222000000 && !strcmp(gpu_guard_clock(),"-1,-1"),"退出还原投票且不沿用时钟",NULL);
  if (write_num(df,160000000) || write_num(mhz,160) || write_text_file(max,"900000000\n")) return 2;
  struct gpu saved_gpu=g_gpu;
  g_gpu=(struct gpu){.ok=1,.backend=1,.max_hz=900000000,.min_hz=160000000,.snapped=389000000,
                     .ntbl=4,.tbl={900000000,389000000,222000000,160000000}};
  snprintf(g_gpu.max_node,sizeof g_gpu.max_node,"%s",max);
  boost_off_apply(); write_gpu(g_gpu.snapped);
  if (read_num(max)!=389000000 || !cap_record_find(max) || write_num(max,900000000)) return 2;
  ms=mono_ms(); gpu_guard_begin(ms);
  sf_check(gpu_guard_changed(ms+500) && gpu_guard_due && read_num(max)==900000000,
           "下限正常但 Devfreq 上限回到峰值时也唤醒复核",NULL);
  write_gpu(g_gpu.snapped);
  sf_check(g_gpu.reset_at && !cap_record_find(max) && read_num(max)==900000000,"上限复核期不认领外部值",NULL);
  g_gpu.reset_at=mono_ms()-1; write_gpu(g_gpu.snapped);
  const struct cap_record *record=cap_record_find(max);
  sf_check(record && record->before==900000000 && record->wanted==389000000 && read_num(max)==389000000,
           "二次低载只重提交当前目标，统一上限账本可撤回",NULL);
  if (write_num(max,900000000)) return 2;
  write_gpu(g_gpu.snapped);
  sf_check(!g_gpu.reset_at && !cap_record_find(max) && read_num(max)==900000000,"峰值反复覆盖保留原退避",NULL);
  for (int fault=0;fault<9;fault++) {
    g_gpu.yield_until=g_gpu.reset_after=0;boost_test_load=5;
    if (write_num(max,900000000)) return 2;
    write_gpu(g_gpu.snapped);
    if (!cap_record_find(max) || write_num(max,900000000)) return 2;
    write_gpu(g_gpu.snapped);
    if (!g_gpu.reset_at) return 2;
    g_gpu.reset_at=mono_ms()-1;
    switch (fault) {
      case 0: boost_test_load=70;break;
      case 1: boost_test_load=-1;break;
      case 2: g_screen_off=1;break;
      case 3: cfg.strategy=1;break;
      case 4: strcpy(g_fg,"test.other");break;
      case 5: if (write_num(max,222000000)) return 2;break;
      case 6: if (rename(max,GB_ROOT "/old-max") || write_text_file(max,"900000000\n")) return 2;break;
      case 7: g_cam_hold=1;break;
      case 8: if (write_num(df,500000000)) return 2;break;
    }
    write_gpu(g_gpu.snapped);
    sf_check(!g_gpu.reset_at && !cap_record_find(max) && read_num(max)==(fault==5?222000000:900000000),
             "高载、缺测、交权、切包、低帽、换节点、相机及地板冲突都撤销短窗",NULL);
    g_screen_off=cfg.strategy=g_cam_hold=0; strcpy(g_fg,"test.daily");
    if (write_num(df,160000000)) return 2;
  }
  g_gpu.yield_until=0; write_gpu(g_gpu.snapped); gpu_handoff();
  sf_check(read_num(max)==900000000 && !cap_record_find(max) && !g_gpu.reset_at,"交权只撤回自有封顶",NULL);
  boost_off_restore(); gpu_guard_begin(0); g_gpu=saved_gpu; boost_test_load=-1;
  unlink(max);unlink(GB_ROOT "/old-max");unlink(freqs);unlink(GB_KGSL "devfreq/cur_freq");unlink(GB_KGSL "gpu_busy_percentage");
  unlink(old); unlink(GB_KGSL "num_pwrlevels"); unlink(GB_KGSL "freq_table_mhz");
  for (int i=0;i<GB_ENABLE;i++) unlink(boost_paths[i]);

  if (write_text_file(GB_ROOT MTK_OPP,"[00] freq: 900000\n[10] freq: 350000\n[12] freq: 200000\n") ||
      write_text_file(GB_HAL "eb_dvfs_policy","OPP-- Real min: 10  Virtual min: 12\n") ||
      write_text_file(GB_HAL "total_gpu_freq_level_count","11\n") || write_text_file(mirror,"900000\n") ||
      write_text_file(opp,"0\nunknown\n") || write_text_file(boost_paths[GB_BOTTOM],"900000\n")) return 2;
  long v;
  sf_check(boost_read(GB_OPP,&v)>0,"GED 未知调试尾部不可当作有效回读",NULL);
  if (write_text_file(opp,"0\npid:1 comm:test value:0\n")) return 2;
  boost_off_apply();
  sf_check(read_num(opp)==10 && read_num(boost_paths[GB_BOTTOM])==900000 && strstr(boost_detail(),"opp,pending,") &&
           g_boost_owned==(1u<<GB_OPP),"GED 真实档优先于虚拟档，镜像未变不报成功",boost_detail());
  if (write_num(mirror,350000)) return 2;
  boost_off_apply();
  sf_check(!strcmp(g_boost_status,"floor") && !boost_slots[GB_OPP].until,"异步确认后保留可恢复账本",boost_detail());
  boost_off_restore();
  sf_check(read_num(opp)==0,"GED 还原原始 OPP 0",NULL);
  unlink(opp); unlink(mirror); unlink(boost_paths[GB_BOTTOM]); unlink(GB_ROOT MTK_OPP);
  unlink(GB_HAL "eb_dvfs_policy"); unlink(GB_HAL "total_gpu_freq_level_count");

  if (write_text_file(mali,"500000000\n") || write_text_file(bus,"600000000\n") ||
      write_text_file(GB_DF "180a0000.mali-bus/available_frequencies","100000000 600000000\n")) return 2;
  boost_off_apply();
  sf_check(!g_boost_owned && !strcmp(g_boost_status,"no-table"),"Mali 不借用总线或其他实例频表",boost_detail());
  if (write_text_file(GB_DF "180a0000.mali/available_frequencies","500000000 200000000\n")) return 2;
  boost_scan_at=0; boost_off_apply();
  sf_check(read_num(mali)==200000000 && read_num(bus)==600000000,"动态匹配 Mali 实例而非总线",boost_detail());
  g_boost_owned=0; boost_dynamic[0]=0; boost_off_restore();
  sf_check(read_num(mali)==500000000 && access(GPU_BOOST_SNAP,F_OK),"动态路径可独立从磁盘恢复",NULL);
  unlink(mali); unlink(bus); unlink(GB_DF "180a0000.mali/available_frequencies");
  unlink(GB_DF "180a0000.mali-bus/available_frequencies");
  cfg.gpu_boost_off=enabled; cfg.gpu_min_lock=lock; cfg.interval=interval; g_cpu_reacquire_at=resume;
  memcpy(g_fg,fg,sizeof fg); boost_off_restore();
  return 0;
}
#endif
