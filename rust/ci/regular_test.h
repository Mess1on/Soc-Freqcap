/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* Linux only: isolated post-parity patrol, actual Rust FFI and both journals. */
#define R0 SNAP_CPU "/cpufreq/policy0"
#define R6 SNAP_CPU "/cpufreq/policy6"
#define M6 R6 "/scaling_max_freq"
#define CHECK_VECTOR(a,b) do {int x,y;char v[80];assert(!read_file(SF_WALT_NODE,v,sizeof v));assert(sscanf(v,"%d %d",&x,&y)==2 && x==(a) && y==(b));}while(0)
{
  assert(!g_cap_records_n && !sf_walt_pending);
  memset(g_pol,0,sizeof g_pol);g_npol=2;g_have_lock=1;g_screen_off=g_stop=0;
  strcpy(g_state,"normal");strcpy(g_reason,"-");strcpy(g_fg,"org.fixture.daily");
  cfg.strategy=0;cfg.limiter_sample=0;g_cpu_reacquire_at=0;
  mkdir_p(R0);mkdir_p(R6);mkdir_p(SNAP_FQM);
  put(TMP_RUN "/boot-id","11111111-1111-1111-1111-111111111111\n");
  put(SF_WALT_NODE,"2147483647\t2147483647\n");
  put(SNAP_CPU "/possible","0-7\n");put(SNAP_CPU "/cpufreq/boost","0\n");
  for(int k=0;k<8;k++) {
    char f[256];snprintf(f,sizeof f,SNAP_CPU "/cpu%d/topology",k);mkdir_p(f);
    strcat(f,"/cluster_id");put(f,k<6?"0\n":"1\n");
    snprintf(f,sizeof f,SNAP_CPU "/cpu%d/cpu_capacity",k);put(f,k<6?"762\n":"1024\n");
  }
  g_pol[0]=(struct policy){.name="policy0",.dir=R0,.pol_no=0,.hw_min=384000,.hw_max=3628800,.vendor_max=3628800,.cap=1996800,.tier=3};
  g_pol[1]=(struct policy){.name="policy6",.dir=R6,.pol_no=6,.hw_min=768000,.hw_max=4608000,.vendor_max=4608000,.cap=2112000,.tier=0};
  struct policy *big=&g_pol[1];
  put(R0 "/related_cpus","0 1 2 3 4 5\n");put(R6 "/related_cpus","6 7\n");
  put(R0 "/scaling_governor","walt\n");put(R6 "/scaling_governor","walt\n");
  put(R0 "/cpuinfo_min_freq","384000\n");put(R6 "/cpuinfo_min_freq","768000\n");
  put(R0 "/scaling_min_freq","787200\n");put(R6 "/scaling_min_freq","883200\n");
  put(R0 "/scaling_max_freq","3628800\n");put(M6,"4396800\n");
  put(R6 "/scaling_available_frequencies","768000 883200 2112000 2438400 3398400 4396800 \n");
  put(R6 "/scaling_boost_frequencies","4512000\t4608000 \n");put(R6 "/boost","0\n");
  put(SNAP_FQM "/fqm_enable","enabled=0\n");
  strcpy(g_msm_max_path,TMP_RUN "/msm_max");g_msm_ok=1;
  put(g_msm_max_path,"6:2147483647 7:4396800\n");
  assert(sf_regular_peak(big,4396800) && !sf_regular_peak(big,3398400));
  assert(cpu_snapshot_busy(big,4396800,mono_ms()));assert(!sf_peaks[6].at);
  put(g_msm_max_path,"6:2147483647 7:2147483647\n");
  put(SNAP_FQM "/fqm_enable","broken\n");assert(cpu_snapshot_busy(big,4396800,mono_ms()));
  put(SNAP_FQM "/fqm_enable","enabled=1\n");assert(cpu_snapshot_busy(big,4396800,mono_ms()));
  put(SNAP_FQM "/fqm_enable","enabled=0\n");
  put(R6 "/boost","1\n");assert(cpu_snapshot_busy(big,4396800,mono_ms()));
  put(R6 "/boost","0\n");put(R6 "/scaling_boost_frequencies","4512000 4608000x\n");
  assert(!sf_regular_peak(big,4396800));put(R6 "/scaling_boost_frequencies","4512000 4608000\n");
  g_cpu_reacquire_at=mono_ms()+3000;assert(cpu_snapshot_busy(big,4396800,mono_ms()));g_cpu_reacquire_at=0;
  cfg.pct[0]=cfg.pct[3]=100;big->cap=4396800;
  put(R0 "/scaling_available_frequencies","384000 787200 1900800 1996800 2112000 2227200 3628800\n");
  g_pol[0].cap=3628800;
  put(M6,"3398400\n");caps_patrol_ex(1,0);
  assert(read_num(M6)==3398400 && !big->max_owned && !cap_record_find(M6));
  CHECK_VECTOR(INT_MAX,INT_MAX); assert(!sf_walt_count);
  put(M6,"1977600\n");caps_patrol_ex(1,0);
  assert(read_num(M6)==1977600 && !big->max_owned && !cap_record_find(M6));
  put(M6,"2112000\n");caps_patrol_ex(1,0);
  assert(!big->max_owned && !cap_record_find(M6));
  put(M6,"4396800\n");put(R6 "/scaling_min_freq","4396800\n");
  caps_patrol_ex(1,0);assert(read_num(M6)==4396800 && !big->max_owned);
  put(R6 "/scaling_min_freq","883200\n");caps_patrol_ex(1,0);
  assert(!big->max_owned && !cap_record_find(M6));assert(read_num(M6)==4396800);
  /* No synthetic limit if the requested ceiling is already satisfied. */
  big->cap=4396800;caps_patrol_ex(1,0);
  assert(read_num(M6)==4396800 && !cap_record_find(M6));
  assert(read_num(R6 "/scaling_min_freq")==883200 && !sf_walt_count);
  CHECK_VECTOR(INT_MAX,INT_MAX);
  char report[512];struct stat mx,fl,w;assert(!stat(M6,&mx));
  assert(!stat(R6 "/scaling_min_freq",&fl) && !stat(SF_WALT_NODE,&w));
  put(R6 "/scaling_cur_freq","1017600\n");
  sf_cpu_sample(big,sf_cpu_read(big,"scaling_max_freq"),report,sizeof report);
  assert(!strcmp(report,"cpu_min_khz_6=883200\ncpu_max_khz_6=4396800\ncpu_cur_khz_6=1017600\n"));
  put(R6 "/cpuinfo_cur_freq","1497600\n");sf_cpu_sample(big,4396800,report,sizeof report);
  assert(strstr(report,"cpu_cur_khz_6=1497600\n"));
  /* Recovery is allowed only for an actual earlier, verified max. A lower
   * platform vote remains untouched. Never replay the old Min. */
  struct cap_record oldmax={.path=M6,.before=4396800,.previous=2112000,.wanted=2112000,.cpu=1,.dev=mx.st_dev,.ino=mx.st_ino};
  struct cap_record oldmin={.path=R6 "/scaling_min_freq",.before=768000,.previous=883200,.wanted=883200,.dev=fl.st_dev,.ino=fl.st_ino};
  assert(!cap_record_set(M6,&oldmax) && !cap_record_set(oldmin.path,&oldmin));
  put(M6,"1977600\n");put(SF_WALT_NODE,"1440000\t2112000\n");
  put(SF_WALT_FILE,"malformed\n");sf_walt_release();sf_cpu_control(report,sizeof report);
  assert(strstr(report,"cpu_control=pending\n") && strstr(report,"walt_cap_pending=1\n"));
  CHECK_VECTOR(1440000,2112000);assert(read_num(M6)==1977600 && read_num(oldmin.path)==883200);
  snprintf(report,sizeof report,"soc-walt-2 11111111-1111-1111-1111-111111111111 %llu 2\n2147483647 1996800 0 0\n2147483647 2112000 0 0\n",(unsigned long long)w.st_dev);
  put(SF_WALT_FILE,report);strcpy(g_state,"game");release_owned_caps(0);
  assert(!sf_walt_pending && cap_record_find(M6) && read_num(M6)==1977600 && !cap_record_find(oldmin.path));
  CHECK_VECTOR(1440000,INT_MAX);
  put(M6,"2112000\n");release_owned_caps(0);sf_cpu_control(report,sizeof report);
  assert(!g_cap_records_n && !sf_cpu_pending() && read_num(M6)==4396800);
  assert(strstr(report,"cpu_control=downonly\n") && strstr(report,"min_control=system\n") && strstr(report,"walt_cap_pending=0\n"));
  puts("PASS R1 recovery: masked max deferred, min untouched, WALT per-slot yield, pending and min/max/cur readback");
  strcpy(g_state,"normal");cfg.pct[0]=46; cfg.pct[3]=55;big->cap=2438400;
  memset(cfg.ai_fixed_pct,0,sizeof cfg.ai_fixed_pct);g_app_big=g_app_little=g_app_pct=0;
  put(M6,"1977600\n");caps_patrol_ex(1,0);assert(read_num(M6)==1977600 && !cap_record_find(M6));
  /* 55% is 1995840, below 1996800 by 960 kHz. */
  assert(read_num(R0 "/scaling_max_freq")==1900800 && sf_down[0].goal==1900800 && sf_down[1].goal==2112000);
  cfg.pct[3]=56;caps_patrol_ex(1,0);
  assert(read_num(R0 "/scaling_max_freq")==1900800 && sf_down[0].goal==1996800);
  put(M6,"2112000\n");caps_patrol_ex(1,0);assert(!cap_record_find(M6));
  put(M6,"4396800\n");put(R6 "/scaling_min_freq","2112000\n");caps_patrol_ex(1,0);
  assert(!cap_record_find(M6) && read_num(R6 "/scaling_min_freq")==2112000);
  put(R6 "/scaling_min_freq","883200\n");caps_patrol_ex(1,0);
  assert(sf_down[1].stable && sf_peaks[6].at);
  sf_down[1].stable-=250;sf_peaks[6].at-=250;caps_patrol_ex(1,0);
  assert(read_num(M6)==2112000 && big->max_owned==2112000 && big->max_before==4396800);
  unsigned long long writes=sf_cpu_writes;cfg.pct[0]=55;cfg.strategy=1;caps_patrol_ex(1,0);
  assert(read_num(M6)==2112000 && writes==sf_cpu_writes && sf_down[1].goal==2438400);
  cfg.pct[0]=46;cfg.strategy=0;put(M6,"4396800\n");caps_patrol_ex(1,0);
  sf_down[1].stable-=250;sf_peaks[6].at-=250;caps_patrol_ex(1,0);
  assert(sf_cpu_writes==writes+1 && read_num(M6)==2112000);
  CHECK_VECTOR(1440000,INT_MAX);assert(access(SF_WALT_FILE,F_OK));
  strcpy(g_state,"game");release_owned_caps(0);caps_patrol_ex(1,0);
  assert(!sf_walt_count && !sf_walt_pending && !g_cap_records_n && access(SF_WALT_FILE,F_OK));
  assert(read_num(M6)==4396800 && read_num(R6 "/scaling_min_freq")==883200);
  assert(read_num(R0 "/scaling_max_freq")==3628800 && read_num(R0 "/scaling_min_freq")==787200);
  puts("PASS 6+2 R3: strict 46/55, no raise on target change, drift recapped, Min and WALT free, game handback");

  /* Synthetic Oplus FQM ring. Keep the policy backend at its R3 default
   * (AUTO). Drive the patrol clock directly, including the 60 s boundary. */
#define FQM_DUMP SNAP_FQM "/fqm_dump"
#define FQM_HEADER "cnt, 2\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n"
#define FQM_ROW(id,ts,cap) #id ", 0, " #ts ", 1, 42, 0, 883200, 0, " #cap ", 1, fixture, utc, freq_qos_update_request<-store_scaling_max_freq<-store\n"
#define FQM_GOOD FQM_HEADER FQM_ROW(11,10000,3398400) FQM_ROW(11,9000,2438400)
  strcpy(g_state,"normal");g_cpu_reacquire_at=0;
  g_msm_ok=g_ppm_ok=0;g_gpu.mtk=1;
  assert(cfg.cap_backend==CAP_BE_SYSFS && big->be==CAP_BE_AUTO);
  put(SNAP_FQM "/fqm_enable","enabled=1\n");put(SNAP_FQM "/fqm_dump_enable","1\n");
  put(M6,"3398400\n");put(FQM_DUMP,FQM_GOOD);
  assert(!cpu_snapshot_busy(big,3398400,70000));
  assert(cpu_snapshot_busy(big,3398400,70001)); /* no single-sample exception */
  sf_down[1].goal=2112000;writes=sf_cpu_writes;
  sf_enforce(1,70001);sf_enforce(1,70200);
  assert(!cap_record_find(M6) && read_num(M6)==3398400);
  sf_enforce(1,70201);
  assert(sf_cpu_writes==writes+1 && read_num(M6)==2112000 && big->max_before==3398400);
  strcpy(g_state,"game");release_owned_caps(0);
  assert(!g_cap_records_n && read_num(M6)==3398400 && read_num(R6 "/scaling_min_freq")==883200);
  CHECK_VECTOR(1440000,INT_MAX);

  /* Changing any evidence must restart the observation window. */
  strcpy(g_state,"normal");g_cpu_reacquire_at=0;sf_down[1].goal=2112000;
  sf_enforce(1,71000);sf_enforce(1,77501); /* expired stability window */
  put(FQM_DUMP,FQM_HEADER FQM_ROW(11,11000,3398400));sf_enforce(1,77801);
  put(FQM_DUMP,FQM_HEADER FQM_ROW(12,11000,3398400));sf_enforce(1,78101);
  put(R6 "/related_cpus","6\n");sf_enforce(1,78401);
  assert(!rename(M6,TMP_RUN "/old-fqm-max"));put(M6,"3398400\n");sf_enforce(1,78701);
  assert(!cap_record_find(M6) && read_num(M6)==3398400 && sf_cpu_writes==writes+1);
  put(R6 "/related_cpus","6 7\n");
  put(FQM_DUMP,FQM_HEADER FQM_ROW(11,10000,3398400) FQM_ROW(11,10000,2438400));
  sf_enforce(1,79001);sf_enforce(1,80001);
  put(FQM_DUMP,FQM_GOOD "broken store_scaling_max_freq\n");sf_enforce(1,81001);
  put(FQM_DUMP,FQM_GOOD);g_gpu.mtk=0;sf_enforce(1,82001);sf_enforce(1,83001);
  g_gpu.mtk=1;g_ppm_ok=1;sf_enforce(1,84001);sf_enforce(1,85001);
  g_ppm_ok=0;put(M6,"1977600\n");sf_enforce(1,86001);sf_enforce(1,87001);
  assert(read_num(M6)==1977600 && !g_cap_records_n && sf_cpu_writes==writes+1);
  puts("PASS R3 MTK FQM: stable stale request, handback, identity changes, conflicts and lower QoS");
#undef FQM_GOOD
#undef FQM_ROW
#undef FQM_HEADER
#undef FQM_DUMP
}
