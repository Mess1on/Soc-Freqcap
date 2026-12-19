/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
#define main original_entry
#define adapt_snapshot test_snapshot_only
#include "socfreqd.c"
#undef main
#undef adapt_snapshot
static struct adapt sample_state;
void test_snapshot_only(struct adapt *a) { *a=sample_state; }
static void adapt_tick_fixture(int now,int charge,int battery,int temperature){
    adapt_apply_cap(&sample_state,&cfg.ad,0,temperature,charge,battery,now,1,0);
}
int main(void) {
    if(strncmp(TMP_RUN,"/data/local/tmp/",16)!=0) return 2;
    struct policy p={.hw_min=384000,.hw_max=4608000,.vendor_max=4396800};
    strcpy(p.dir,TMP_RUN);
    const char *tables[]={"", "99999999999999999999999 2400000x\t-1 0 900000\n",
        "384000 1344000 1728000 2227200 2457600 3264000 4396800\n",
        "2500000 2300000 2500000 1200000 400000 3600000"};
    for(int k=0;k<4;k++) {
        if(write_text_file(TMP_RUN "/scaling_available_frequencies",tables[k]) ||
            write_text_file(TMP_RUN "/scaling_boost_frequencies", k%2 ? "4512000 4608000\n":"")) return 3;
        for(int pct=-1;pct<=101;pct++) {
            long want=cap_from_pct(&p,pct);
            printf("%ld %ld %ld %ld %ld\n",want,snap_best_from_list(tables[k],want),
                snap_freq_near(&p,want),snap_freq(&p,want),freq_gap_down(&p,want,pct%9));
        }
    }
    g_gpu=(struct gpu){.ok=1,.min_hz=160000000,.max_hz=1200000000,
        .tbl={1200000000,800000000,660000000,578000000,422000000,382000000,160000000},
        .opidx={0,2,4,5,6,9,10}};
    for(int n=0;n<=7;n++) {
        g_gpu.ntbl=n;
        for(int j=-1;j<103;j++) {
            long hz=j*12000000L;
            printf("%ld %d %d %ld\n",gpu_snap(j),gpu_pwr_for(hz),gpu_ged_idx_for(hz),gpu_ged_freq_of(j));
        }
    }
    cfg.ad=(struct adapt_cfg){.th=1,.th_step=5,.th_high=55,.th_low=48,.th_max=25,
        .chg=1,.chg_pct=92,.batt=1,.batt_low=20,.batt_low_cut=7,.batt_crit=10,.batt_crit_cut=9,
        .up_max=20,.down_max=30};
    for(int j=0;j<65536;j++) {
        cfg.strategy=j&1;g_screen_off=(j>>1)&1;cfg.auto_batt=(j>>2)&1;
        cfg.ai_fixed_gpu=(j&8)?76:0;cfg.gpu_pct=20+(j*13)%81;
        g_app_gpu=(j&16)?82:0;g_cat_gpu_cur=(j&32)?51:0;g_sm.fsm=(j>>6)%6;
        cfg.th_protect=j&512?65:0;cfg.fsm_gpu[g_sm.fsm]=j&1024?88:0;
        adapt_tick_fixture(j,(j&128)!=0,j&256?8:95,(int[]){-1,0,47000,55000,64000,65000,70000,88000}[(j>>11)&7]);
        long target=gpu_target();printf("%ld %ld\n",target,g_gpu.requested);
    }
    return 0;
}
