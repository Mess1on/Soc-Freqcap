// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Android arm64: cpufreq in kHz, GPU in Hz. Table indices are not clocks.
use std::ffi::{c_char, CStr};

fn frequencies(bytes: &[u8]) -> impl Iterator<Item = i64> + '_ {
    // The original snprintf copies at most 4095 bytes. Only three delimiters;
    // strtol accepts a *prefix* and saturates positive overflow to LONG_MAX.
    bytes[..bytes.len().min(4095)]
        .split(|b| matches!(b, b' ' | b'\t' | b'\n'))
        .map(|t| t.iter().take_while(|b| b.is_ascii_digit()).fold(0_i64, |n, &b| {
            n.saturating_mul(10).saturating_add(i64::from(b-b'0'))
        }))
        .filter(|&v| v > 0)
}

#[no_mangle]
unsafe extern "C" fn rs_table(text:*const c_char,want:i64,prior:i64,nearest:i32)->i64 {
    if text.is_null(){return prior;}
    // SAFETY: read_file guarantees a terminator in the caller's live local buffer.
    let input=unsafe {CStr::from_ptr(text)}.to_bytes();
    let mut best=prior;
    for v in frequencies(input){
        if nearest==0 {
            if v<=want && v>best {best=v;}
        } else if best==0 || (v.abs_diff(want),v)<(best.abs_diff(want),best) {best=v;}
    }
    best
}

#[no_mangle]
unsafe extern "C" fn rs_gap(text:*const c_char,from:i64,gap:i32)->i64 {
    if text.is_null() || !(1..=96).contains(&gap) || from<=0 {return 0;}
    // SAFETY: read_file terminates the 4 KiB buffer before passing it here.
    let input=unsafe {CStr::from_ptr(text)}.to_bytes();
    let mut slots=[0;96];
    let mut n=0;
    for v in frequencies(input){
        if v<from && !slots[..n].contains(&v){
            slots[n]=v; n+=1;
            if n==slots.len(){break;}
        }
    }
    slots[..n].sort_unstable_by(|a,b| b.cmp(a));
    slots[(gap-1) as usize]
}

#[no_mangle]
unsafe extern "C" fn rs_gpu(table:*const i64,ids:*const i32,count:i32,top:i64,low:i64,query:i64,op:i32)->i64 {
    let n=count.clamp(0,64) as usize;
    if n==0 || table.is_null() || ids.is_null() {return match op {0=>low,1=>0,_=>-1};}
    // SAFETY: g_gpu contains two inline MAX_NODE arrays. No mutation occurs
    // during this call; caller checks the capacity at compile time.
    let (hz,idx)=unsafe {(std::slice::from_raw_parts(table,n),std::slice::from_raw_parts(ids,n))};
    match op {
        0=>{
            let want=top.wrapping_mul(query.clamp(1,100))/100;
            hz.iter().copied().filter(|&v| v>0 && v<=want).max().unwrap_or(low)
        },
        1=>hz.iter().position(|&v| v<=query).unwrap_or(n-1) as i64,
        2=>hz.iter().position(|&v| v<=query).map_or(-1,|i| i64::from(idx[i])),
        _=>idx.iter().position(|&id| i64::from(id)==query).map_or(-1,|i| hz[i]),
    }
}

#[repr(C)]
struct GpuInput {
    app:i32, strategy:i32, fixed:i32, global:i32, screen_off:i32, category:i32,
    fsm:i32,steps:i32,step:i32,auto_battery:i32,cut:i32,high:i32,temp:i32,protect:i32,
    charging:i32,charge_floor:i32,
}

impl GpuInput {
    fn policy(&self)->(i32,i32) {
        let smart=self.strategy==1;
        let manual=self.app>0;
        let mut base=if manual {self.app} else if self.strategy==0 && self.fixed>0 {self.fixed} else {self.global};
        if !manual && self.screen_off==0 && self.category>0 {base=base.min(self.category);}
        if smart && self.fsm>0 {base=base.min(self.fsm);}
        let mut delta=if self.auto_battery!=0 && !manual {-self.cut} else {0};
        if !smart {
            delta-=self.steps*self.step;
            if self.protect>0 && self.temp>=self.protect*1000 {delta-=self.step*2;}
            else if self.high>0 && self.temp>=self.high*1000 {delta-=self.step;}
            if !manual && self.screen_off==0 && self.charging!=0 && delta>=0 {base=base.max(self.charge_floor);}
        }
        (base,delta)
    }
}

#[repr(C)]
struct GpuDecision { base:i32, delta:i32 }
#[no_mangle]
extern "C" fn rs_gpu_target(input:GpuInput)->GpuDecision {
    let (base,delta)=input.policy(); GpuDecision{base,delta}
}

#[cfg(test)]
mod tests {
    use super::*;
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
