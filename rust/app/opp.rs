// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Temporary FFI boundary. Pure calculations live in `r4/core-crate`.
use policy_core::{GpuPlan, GpuPolicyInput};
use std::ffi::{c_char, CStr};

#[no_mangle]
unsafe extern "C" fn rs_table(text:*const c_char,want:i64,prior:i64,nearest:i32)->i64 {
    if text.is_null(){return prior;}
    // SAFETY: read_file guarantees a terminator in the caller's live local buffer.
    let input=unsafe {CStr::from_ptr(text)}.to_bytes();
    policy_core::select_frequency(input,want,prior,nearest!=0)
}

#[no_mangle]
unsafe extern "C" fn rs_gap(text:*const c_char,from:i64,gap:i32)->i64 {
    if text.is_null(){return 0;}
    // SAFETY: the source buffer is terminated by read_file.
    let input=unsafe {CStr::from_ptr(text)}.to_bytes();
    policy_core::gap_down(input,from,gap)
}

#[no_mangle]
unsafe extern "C" fn rs_gpu(table:*const i64,ids:*const i32,count:i32,top:i64,low:i64,query:i64,op:i32)->i64 {
    let n=count.clamp(0,64) as usize;
    if n==0 || table.is_null() || ids.is_null() {return match op {0=>low,1=>0,_=>-1};}
    // SAFETY: g_gpu's two inline arrays have MAX_NODE slots, checked in C.
    let (hz,idx)=unsafe {(std::slice::from_raw_parts(table,n),std::slice::from_raw_parts(ids,n))};
    if op==0 {policy_core::gpu_frequency(hz,top,low,query.clamp(1,100) as i32)}
    else {policy_core::gpu_index(hz,idx,query,op)}
}

#[repr(C)]
struct GpuInput {
    app:i32, strategy:i32, fixed:i32, global:i32, screen_off:i32, category:i32,
    fsm:i32,steps:i32,step:i32,auto_battery:i32,cut:i32,high:i32,temp:i32,protect:i32,
    charging:i32,charge_floor:i32,
}

impl GpuInput {
    fn policy(&self)->(i32,i32) {
        let p=policy_core::gpu_policy(GpuPolicyInput {
            app_pct:self.app, strategy:self.strategy, fixed_pct:self.fixed, global_pct:self.global,
            screen_off:self.screen_off!=0, category_pct:self.category, smart_pct:self.fsm,
            thermal_steps:self.steps, thermal_step:self.step, battery_enabled:self.auto_battery!=0,
            battery_cut:self.cut, thermal_high:self.high, temperature_milli:self.temp,
            thermal_protect:self.protect, charging:self.charging!=0, charge_floor:self.charge_floor,
        });
        (p.base_pct,p.delta_pct)
    }
}

#[repr(C)]
struct GpuDecision { base:i32, delta:i32 }
#[no_mangle]
extern "C" fn rs_gpu_target(input:GpuInput)->GpuDecision {
    let (base,delta)=input.policy(); GpuDecision{base,delta}
}

#[repr(C)]
struct Plan { requested:i64, target:i64 }
#[no_mangle]
unsafe extern "C" fn rs_gpu_plan(table:*const i64,count:i32,top:i64,low:i64,pct:i32,request:i64,t:i64)->Plan {
    if table.is_null() || !(0..=64).contains(&count) { return Plan{requested:request,target:-1}; }
    // SAFETY: count fits the live inline g_gpu.tbl array; no pointers are retained.
    let hz=unsafe {std::slice::from_raw_parts(table,count as usize)};
    match policy_core::gpu_plan(hz,top,low,pct,request,t) {
        GpuPlan::Invalid => Plan{requested:request,target:-1},
        GpuPlan::Reject{requested} => Plan{requested,target:0},
        GpuPlan::Cap{requested,target} => Plan{requested,target},
    }
}
#[no_mangle]
extern "C" fn rs_gpu_held(current:i64,want:i64,index:i32)->i32 {
    i32::from(policy_core::gpu_already_limited(current,want,index!=0))
}
#[no_mangle]
extern "C" fn rs_gpu_floor_blocks(live:i64,mhz:i32,low:i64,t:i64)->i32 {
    i32::from(policy_core::gpu_floor_blocks(live,mhz!=0,low,t))
}

#[cfg(test)]
mod tests{
    use super::*;
    use policy_core::frequencies;
    #[test]
    fn original_token_rules() {
        assert_eq!(frequencies(b" 0 -1 2200bad\t56\r789\n999999999999999999999").collect::<Vec<_>>(),[2200,56,i64::MAX]);
    }
    #[test]
    fn manual_cap_still_pays_heat_but_not_battery(){
        let mut i=GpuInput{app:85,strategy:0,fixed:80,global:88,screen_off:0,category:70,fsm:50,steps:1,step:5,auto_battery:1,cut:10,high:54,temp:58000,protect:58,charging:1,charge_floor:99};
        assert_eq!(i.policy(),(85,-15));
        i.strategy=1;assert_eq!(i.policy(),(50,0));
        i.app=0;assert_eq!(i.policy(),(50,-10));
    }
}
