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
  put(M6,"3398400\n");caps_patrol_ex(1,0);assert(read_num(M6)==3398400 && !big->max_owned);
  CHECK_VECTOR(1996800,INT_MAX);assert(sf_walt_count==1);
  put(M6,"1977600\n");caps_patrol_ex(1,0);assert(read_num(M6)==1977600 && !cap_record_find(M6));
  put(M6,"2112000\n");caps_patrol_ex(1,0);assert(!big->max_owned && !cap_record_find(M6));
  put(M6,"4396800\n");put(R6 "/scaling_min_freq","4396800\n");
  caps_patrol_ex(1,0);assert(read_num(M6)==4396800 && !big->max_owned);
  put(R6 "/scaling_min_freq","883200\n");caps_patrol_ex(1,0);assert(!big->max_owned && sf_peaks[6].at);
  sf_peaks[6].at-=250;caps_patrol_ex(1,0);
  assert(big->max_owned==2112000 && big->max_before==4396800 && read_num(M6)==2112000);
  assert(sf_walt_count==2 && !sf_walt_pending);CHECK_VECTOR(1996800,2112000);
  assert(!rename(SF_WALT_NODE,TMP_RUN "/old-vector"));put(SF_WALT_NODE,"1996800\t2112000\n");
  big->cap=2438400;caps_patrol_ex(1,0);CHECK_VECTOR(1996800,2438400);
  assert(read_num(M6)==2438400 && big->max_before==4396800);
  strcpy(g_state,"game");release_owned_caps(0);
  assert(!sf_walt_count && !sf_walt_pending && !g_cap_records_n && access(SF_WALT_FILE,F_OK));
  assert(read_num(M6)==4396800 && read_num(R6 "/scaling_min_freq")==883200);
  CHECK_VECTOR(INT_MAX,INT_MAX);
  puts("PASS 6+2 WALT patrol: 4396800 boost-off, MSM/FQM veto, lower/equal, floor, own 2112000->2438400, inode change, handback");
}
