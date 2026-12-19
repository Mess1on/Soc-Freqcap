// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Post-parity R3. The manual ratio is an absolute upper bound, not a
//! starting point for positive boosts. Only the handback path may relax it.
use std::ffi::{c_char, CStr};

fn ceiling(opps: &[u8], hw: i64, pct: i32, dynamic: i64, category: i64) -> i64 {
    if !(1..=100).contains(&pct) || !(1..=10_000_000).contains(&hw) || opps.len() >= 4095 {
        return 0;
    }
    let mut limit = hw * i64::from(pct) / 100;
    for value in [dynamic,category] {
        if value > 0 {limit = limit.min(value);}
    }
    let mut best = 0;
    for token in opps.split(u8::is_ascii_whitespace).filter(|v|!v.is_empty()) {
        if token.len()>8 || !token.iter().all(u8::is_ascii_digit) {return 0;}
        let freq = token.iter().fold(0_i64, |n, b| n * 10 + i64::from(b - b'0'));
        if !(1..=10_000_000).contains(&freq) {return 0;}
        if freq<=limit {best=best.max(freq);}
    }
    best
}

#[no_mangle]
unsafe extern "C" fn rs_down_goal(opps:*const c_char, hw:i64, pct:i32, dynamic:i64, category:i64)->i64 {
    if opps.is_null(){return 0;}
    // SAFETY: the synchronous C caller owns this terminated, bounded table.
    ceiling(unsafe{CStr::from_ptr(opps)}.to_bytes(),hw,pct,dynamic,category)
}

/// 1=acquire only downwards; 0=already at/below target; -1=unsafe floor or invalid.
#[no_mangle]
extern "C" fn rs_down_action(current:i64, floor:i64, target:i64, low:i64, high:i64)->i32 {
    if low<=0 || high<=low || high>10_000_000 || current<low || current>high ||
        floor<low || floor>current || target<=low || target>high {return -1;}
    if current<=target {return 0;}
    if floor>=target {return -1;}
    1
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
