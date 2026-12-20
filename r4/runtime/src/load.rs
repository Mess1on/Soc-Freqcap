// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! CPU load between two /proc/stat samples. R3 uses signed long on LP64.
#![forbid(unsafe_code)]
use std::ffi::{c_int, c_long};

pub fn core_load_pct(total:c_long, idle:c_long, pt:c_long, pi:c_long)->c_int {
    let dt=total.wrapping_sub(pt);
    let di=idle.wrapping_sub(pi);
    if dt<=0 || di<0 {return 0;}
    (dt.wrapping_sub(di).wrapping_mul(100)/dt).clamp(0,100) as c_int
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_and_iowait(){
        assert_eq!(core_load_pct(100,20,0,0),80);
        assert_eq!(core_load_pct(100,20,100,10),0);
        assert_eq!(core_load_pct(155,5,80,10),0);
        assert_eq!(core_load_pct(3,1,0,0),66);
        assert_eq!(core_load_pct(125,55,120,45),0);
    }
}
