// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use socfreqd_r4_policy_core::*;
const BIG: &[u8] = b"768000 883200 1017600 1132800 1382400 1497600 1632000 1747200 1862400 1977600 2112000 2227200 2438400 2668800 2880000 3129600 3398400 3648000 3763200 3859200 3974400 4070400 4185600 4339200 4396800\n";
const LITTLE: &[u8] = b"384000 537600 691200 787200 883200 998400 1113600 1228800 1324800 1440000 1555200 1670400 1785600 1900800 1996800 2112000 2227200 2361600 2496000 2611200 2745600 2899200 3033600 3187200 3302400 3513600 3628800";

#[test]
fn real_frequencies_percent_sweep() {
    for (table, hw) in [(BIG, 4_608_000), (LITTLE, 3_628_800)] {
        let mut prev = 0;
        for pct in 1..=100 {
            let goal = cpu_goal(table, CpuInput {hw, pct, ..CpuInput::default()});
            let raw = hw * i64::from(pct) / 100;
            assert!(goal >= prev && goal <= raw);
            assert!(goal == 0 || frequencies(table).any(|v| v==goal));
            assert!(frequencies(table).all(|v| v <= goal || v > raw));
            prev = goal;
        }
    }
    assert_eq!(down_ceiling(LITTLE,3_628_800,0,55,0,0),1_900_800);
    assert_eq!(down_ceiling(LITTLE,3_628_800,0,56,0,0),1_996_800);
    assert_eq!(down_ceiling(BIG,4_608_000,0,46,2_438_400,0),2_112_000);
    assert_eq!(down_ceiling(BIG,4_608_000,0,100,0,0),4_396_800);
}
#[test]
fn malformed_table_rejects_whole_input_not_only_bad_word() {
    for bad in ["0", "1.0", "-1", "12345x", "+1", "000000001", "10000001", "1\0", "12345678901234567890"] {
        assert_eq!(down_ceiling(format!("1 2200 {bad} 2700").as_bytes(),3000,0,99,0,0),0);
    }
    assert_eq!(down_ceiling(&[b'1';4095],3000,0,99,0,0),0);
    assert_eq!(down_ceiling(b"\t1000\r\n2000 \x0c3000",3000,0,99,0,0),2000);
    assert_eq!(select_frequency(b"3000x 1000 2050",2150,0,false),2050);
    assert_eq!(select_frequency(b"5 3 2 5",4,0,true),3);
    assert_eq!(gap_down(b"32 2 7 7 11 3 0",20,2),7);
}
#[test]
fn tier_precedence_and_observed_lower_cap() {
    let cpu = CpuInput {hw:4_608_000,pct:46,app_pct:37,app_big:41,app_little:30,..CpuInput::default()};
    assert_eq!(cpu_goal(BIG,cpu),1_862_400);
    assert_eq!(cpu_goal(BIG,CpuInput {tier:1,..cpu}),1_632_000);
    assert_eq!(cpu_goal(BIG,CpuInput {tier:3,..cpu}),1_382_400);
    assert_eq!(cpu_goal(BIG,CpuInput {ai_fixed:25,..cpu}),1_132_800);
    assert_eq!(cpu_goal(BIG,CpuInput {ai_fixed:25,strategy:1,..cpu}),1_862_400);
    assert_eq!(cpu_goal(BIG,CpuInput {screen_off:true,cat_cap:768000,cat_raw:768000,..cpu}),2_112_000);
    assert_eq!(cpu_goal(BIG,CpuInput {raw:1_170_000,..cpu}),1_132_800);
    for cur in frequencies(BIG) {
        for goal in frequencies(BIG) {
            for min in [0,768000,883200,cur,goal] {
                let step = down_action(cur,min,goal,768000,cpu.hw);
                assert_eq!(step==DownAction::Lower,min>=768000 && min<goal && goal<cur);
            }
        }
    }
}
#[test]
fn gpu_order_zero_unit_and_invalid_request() {
    let hw=1_200_000_000;let min=160_000_000;
    let hz=[hw,800_000_000,500_000_000,461_000_000,382_000_000,min];
    assert!(!gpu_already_limited(0,500,false));
    assert!(gpu_already_limited(7,4,true));assert!(!gpu_already_limited(0,1,true));
    assert!(gpu_floor_blocks(500,true,min,461_000_000));
    assert!(!gpu_floor_blocks(160,true,min,461_000_000));
    assert!(gpu_floor_blocks(-1,false,min,461_000_000));
    for pct in 1..=100 {
        match gpu_plan(&hz,hw,min,pct,hw,hw) {
            GpuPlan::Cap{requested,target} => {
                assert_eq!(requested,hw*i64::from(pct)/100);
                assert!(target<=requested && hz.contains(&target));
            }
            GpuPlan::Reject{requested} => assert!(requested<min),
            GpuPlan::Invalid => unreachable!("valid percentage"),
        }
    }
    assert_eq!(gpu_plan(&hz,hw,min,40,420_000_000,382_000_000),GpuPlan::Cap{requested:420_000_000,target:382_000_000});
    assert_eq!(gpu_plan(&hz,hw,min,40,300_000_000,800_000_000),GpuPlan::Reject{requested:300_000_000});
}
