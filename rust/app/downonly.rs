// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Post-parity R3. The manual ratio is an absolute upper bound, not a
//! starting point for positive boosts. Only the handback path may relax it.
use std::ffi::{c_char, CStr};

use policy_core::{cpu_goal, down_action, CpuInput, DownAction};

#[cfg(test)]
fn ceiling(opps: &[u8], hw: i64, pct: i32, dynamic: i64, category: i64) -> i64 {
    policy_core::down_ceiling(opps, hw, 0, pct, dynamic, category)
}

#[repr(C)]
struct Goal {
    hw: i64, dynamic: i64, raw: i64, cat_cap: i64, cat_raw: i64,
    pct: i32, tier: i32, app_big: i32, app_little: i32, app_pct: i32,
    screen_off: i32, strategy: i32, ai_fixed: i32,
}
const _: () = assert!(std::mem::size_of::<Goal>()==72 && std::mem::offset_of!(Goal,pct)==40);

#[no_mangle]
unsafe extern "C" fn rs_down_goal(opps: *const c_char, g: Goal) -> i64 {
    if opps.is_null() { return 0; }
    // SAFETY: sf_peak_read terminates this bounded buffer before calling us.
    let table = unsafe { CStr::from_ptr(opps) }.to_bytes();
    cpu_goal(table, CpuInput {
        hw:g.hw, dynamic:g.dynamic, raw:g.raw, cat_cap:g.cat_cap, cat_raw:g.cat_raw,
        pct:g.pct, tier:g.tier, app_big:g.app_big, app_little:g.app_little,
        app_pct:g.app_pct, screen_off:g.screen_off!=0, strategy:g.strategy, ai_fixed:g.ai_fixed,
    })
}

/// 1=acquire only downwards; 0=already at/below target; -1=unsafe floor or invalid.
#[no_mangle]
extern "C" fn rs_down_action(current:i64, floor:i64, target:i64, low:i64, high:i64)->i32 {
    match down_action(current,floor,target,low,high) {
        DownAction::Lower => 1,
        DownAction::KeepLower | DownAction::KeepEqual => 0,
        DownAction::Invalid | DownAction::BlockedByFloor => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BIG: &[u8]=b"768000 883200 1862400 1977600 2112000 2227200 2438400 4396800\n";
    #[test]
    fn manual_ratio_is_hard_even_with_psi_and_old_app_preset(){
        assert_eq!(ceiling(BIG,4608000,46,2438400,0),2112000);
        assert_eq!(ceiling(BIG,4608000,46,1990000,0),1977600);
        assert_eq!(ceiling(BIG,4608000,46,0,1889280),1862400);
        assert_eq!(ceiling(BIG,4608000,1,0,0),0);
        assert_eq!(ceiling(b"768000 2112000x",4608000,46,0,0),0);
        assert_eq!(ceiling(b"",4608000,46,0,0),0);
    }
    #[test]
    fn same_or_lower_never_promoted_and_floor_never_touched(){
        for current in [883200,1862400,2112000] {
            assert_eq!(rs_down_action(current,883200,2112000,768000,4608000),0);
        }
        assert_eq!(rs_down_action(4396800,883200,2112000,768000,4608000),1);
        assert_eq!(rs_down_action(4396800,2112000,2112000,768000,4608000),-1);
        assert_eq!(rs_down_action(4396800,0,2112000,768000,4608000),-1);
        for pct in 1..=100 {
            let target=ceiling(BIG,4608000,pct,0,0);
            assert!(target<=4608000*i64::from(pct)/100);
        }
    }
}
