// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Plan affinity only. The OS adapter checks identity and authorization separately.
use std::ffi::{c_char,CStr};

fn unsigned(s:&[u8])->Option<u64> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {return None;}
    std::str::from_utf8(s).ok()?.parse().ok()
}
fn list(s:&[u8])->Option<u64>{
    let mut bits=0;
    for range in s.split(|&b|b==b',') {
        let mut parts=range.split(|&b|b==b'-');
        let a=unsigned(parts.next()?)?;
        let b=if let Some(span)=parts.next(){unsigned(span)?}else{a};
        if a>b || b>=64 || parts.next().is_some(){return None;}
        for i in a..=b {
            let bit=1<<i;
            if bits&bit!=0 {return None;}
            bits|=bit;
        }
    }
    Some(bits)
}
#[no_mangle]
unsafe extern "C" fn rs_cpulist(p:*const c_char)->u64 {
    if p.is_null(){return 0;}
    // SAFETY: the caller passes a terminated read_file buffer.
    list(unsafe{CStr::from_ptr(p)}.to_bytes()).unwrap_or(0)
}
#[repr(C)]
#[derive(Default,Clone,Copy)]
struct Plan { online:u64, maint:u64, io:u64, game:u64, low:u64, mid:u64, peak:u64 }
fn pool(m:u64)->u64 {if m.count_ones()>=2 {m} else {0}}
fn choose(online:u64,scores:impl Fn(usize)->i64)->Plan {
    let mut p=Plan{online,..Plan::default()};
    let cores=|| (0..64).filter(|&i|online & (1<<i)!=0);
    let (mut lo,mut hi)=(i64::MAX,0);
    for i in cores(){
        let v=scores(i);
        if !(1..=10_000_000).contains(&v){return p;}
        lo=lo.min(v);hi=hi.max(v);
    }
    if hi==0 || lo*100>=hi*95{return p;}
    let mut second=0;
    for i in cores(){
        let v=scores(i);
        if v<hi {second=second.max(v);}
        if (v-lo)*5>=(hi-lo)*2 {p.game|=1<<i;}
        if v*100<hi*95 {
            p.io|=1<<i;
            if v<=lo+(hi-lo)/4 {p.maint|=1<<i;}
        }
    }
    if p.game.count_ones()==1 && second*95>lo*100 {
        for i in cores().filter(|&i|scores(i)==second){p.game|=1<<i;}
    }
    p.low=p.maint;
    p.peak=online&!p.io;
    p.mid=p.game&p.io;
    p.game=pool(p.game);
    p.io=pool(p.io);
    if pool(p.maint)==0 {p.maint=p.io;}
    p
}
#[no_mangle]
unsafe extern "C" fn rs_choose(online:u64,scores:*const i64)->Plan {
    // SAFETY: current C callers supply a TA_CPUS array. Only initialized,
    // online entries are ever read; no reference to offline storage is formed.
    choose(online,|i| unsafe {scores.add(i).read()})
}
#[no_mangle]
extern "C" fn rs_zone(p:Plan,role:i32,mode:i32)->u64 {
    pool(match (role,mode) {
        (1,0)=>p.maint, (1,1)|(2,0)|(4,0)=>p.io, (2,1)=>p.low,
        (3,0)=>p.game, (3,1)=>p.peak, (4,1)=>p.mid, _=>0,
    })
}
#[no_mangle]
extern "C" fn rs_target(p:Plan,zone:u64,allowed:u64,before:u64)->u64 {
    if before!=allowed&p.online || before&zone==before {0} else {pool(before&zone)}
}

#[no_mangle]
extern "C" fn rs_load_ok(role:i32,owned:i32,run:u64,wait:u64,span:u64)->i32 {
    if span==0 || run>span || wait>span-run {return 0;}
    let (low,high)=match (role,owned!=0){
        (1,false)=>(0,4),(1,true)=>(0,9),(2,false)=>(0,7),(2,true)=>(0,15),
        (3,false)=>(8,65),(3,true)=>(4,80),(4,false)=>(0,3),(4,true)=>(0,8),_=>return 0,
    };
    i32::from(run.wrapping_mul(100)>=span.wrapping_mul(low) && (run+wait).wrapping_mul(100)<=span.wrapping_mul(high))
}
#[no_mangle]
extern "C" fn rs_light(role:i32,owned:i32,old:u64,new:u64,ms:i64,hz:i64)->i32 {
    if !(800..=15000).contains(&ms) || !(1..=100000).contains(&hz) || new<old {return 0;}
    let span=(ms*hz) as u64;
    if new-old>span/1000 {return 0;}
    rs_load_ok(role,owned,(new-old)*1000,0,span)
}
#[repr(C)]
#[derive(Default,Clone,Copy)]
struct Sample {run:u64,wait:u64,valid:i32}
fn parse(s:&[u8])->Option<Sample>{
    let mut fields=s.split(|c|matches!(c,b' '|b'\t')).filter(|s|!s.is_empty());
    let run=unsigned(fields.next()?)?;
    let wait=unsigned(fields.next()?)?;
    let count=unsigned(fields.next()?)?;
    (fields.next().is_none() && count!=0 && run!=0).then_some(Sample{run,wait,valid:1})
}
#[no_mangle]
unsafe extern "C" fn rs_runtime(s:*const c_char)->Sample {
    // SAFETY: C supplies a terminated schedstat line. Original invalid tuple is all zero.
    parse(unsafe{CStr::from_ptr(s)}.to_bytes()).unwrap_or_default()
}
#[no_mangle]
extern "C" fn rs_runtime_ok(role:i32,owned:i32,old:Sample,cur:Sample,start:u64,end:u64,dt:i64,hz:i64)->i32 {
    if !(800..=15000).contains(&dt) || end<start {return 0;}
    if old.valid==0 || cur.valid==0 {return rs_light(role,owned,start,end,dt,hz);}
    if cur.run<old.run || cur.wait<old.wait {return 0;}
    if cur.run==old.run && start!=end {return rs_light(role,owned,start,end,dt,hz);}
    rs_load_ok(role,owned,cur.run-old.run,cur.wait-old.wait,dt as u64*1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_and_shared() {
        assert_eq!(list(b"0-1,3,63"),Some((1<<63)|11));
        assert_eq!(list(b"1,1"),None);
        assert_eq!(list(b"63-64"),None);
        let p=choose(255,|i|[400,400,400,400,560,560,560,1024][i]);
        assert_eq!((p.game,p.mid,p.peak),(240,112,128));
        assert_eq!(rs_zone(p,3,1),0);
        assert_eq!(rs_target(p,240,255,63),0);
        assert_eq!(rs_target(p,240,255,255),240);
    }
    #[test]
    fn time_and_continuity() {
        assert!(parse(b"1234 56 78").is_some());
        assert!(parse(b"1 0 0").is_none());
        assert!(parse(b"1 0 2\n").is_none());
        assert_eq!(rs_light(3,0,4,12,1000,100),1);
        assert_eq!(rs_light(3,0,4,11,1000,100),0);
        assert_eq!(rs_load_ok(3,0,7,20,100),0);
    }
}
