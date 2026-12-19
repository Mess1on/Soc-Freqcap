// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Stateless LP64 policy extracted from the original daemon by ci/decisions.py.
#![forbid(unsafe_code)]
use std::ffi::{c_int as I, c_long as L, c_longlong as LL};

pub fn sf_energy_demand(avg: I, weighted: I, peak: I, _psi: I) -> I {
    if avg < 0 { return -1; }
    avg.max(weighted).max(if peak >= 85 { 60 } else { 0 })
}

pub fn sf_energy_sample_gap(previous: L, now: L) -> I {
    I::from(previous > 0 && (now <= previous || now - previous > 8000))
}

pub fn sf_energy_learn_delta(thermal: I, pressure_pct: I, trusted_cool: I) -> I {
    match (pressure_pct >= 20, thermal > 0, trusted_cool != 0) {
        (true, true, _) => 0,
        (true, false, _) => -24,
        (false, true, _) => thermal,
        (false, false, true) => -12,
        _ => 0,
    }
}

pub fn sf_energy_allow_relief(active:I,smart:I,screen_on:I,charging:I,hot:I,low:I,pressure:I)->I {
    I::from(active!=0 && smart!=0 && screen_on!=0 && charging==0 && hot==0 && low==0 && pressure!=0)
}

pub fn sf_energy_relief_target(soft:L,hard:L,safe:I)->L {
    if safe!=0 && soft>0 { soft.max(hard) } else {soft}
}

pub fn sf_energy_policy_pressure(peak:I,psi:I,threshold:I)->I {
    I::from(peak>=90 || (peak>=65 && threshold>0 && psi>=threshold))
}

pub fn sf_energy_wait_pct(before_us:LL,after_us:LL,elapsed_ms:L)->I {
    if before_us < 0 || after_us < before_us || !(100..=2500).contains(&elapsed_ms) {return -1;}
    let wait = after_us-before_us;
    if wait>elapsed_ms*1100 {return -1;}
    (wait*100/(elapsed_ms*1000)).min(100) as I
}

pub fn sf_meter_sane(uah:L,full:L)->I {
    I::from((300_000..=30_000_000).contains(&full) && uah>0 && uah<=full*11/10)
}

pub fn sf_sleep_opp_safe(base:L,opp:L,floor:L,hw_max:L)->I {
    I::from(base>0 && hw_max>=base && floor>0 && opp>floor && opp<base
      && opp.wrapping_mul(100)>=base.wrapping_mul(85) && base-opp<=300_000
      && opp.wrapping_mul(3)>=hw_max && (opp-floor).wrapping_mul(2)>=base-opp)
}

pub fn sf_ai_app_min_target(base:L,opp:L,floor:L)->L {
    if floor>0 && opp>floor && opp<base {opp} else {base}
}

pub fn sf_profile_limit(want:L,limit:L,floor:L,peak:L)->L {
    if limit>floor && limit<=peak && limit<want {limit} else {want}
}

pub fn sf_smart_target(cur:I,busy:I)->I {
    let want = match busy { ..0=>return cur, 0..8=>0, 8..30=>1, 30..60=>2, _=>3 };
    let exit=match cur {3=>55,2=>25,_=>4};
    if want<cur && busy>exit {cur} else {want}
}

pub fn sf_smart_prime_state_step(prev:I,busy:I)->I {
    sf_smart_target(if prev<0 && busy>=0 {3} else {prev},busy)
}

pub fn sf_smart_pct_of(state:I,ceil:I)->I {
    let pct=match state {1=>65,2=>85,3|5=>100,4=>80,_=>45};
    (ceil.clamp(1,100)*pct/100).max(1)
}

pub fn sf_smart_thermal_c(junction:I,skin:I)->I {
    if junction<80 && (6..70).contains(&skin) {skin+13} else {junction}
}

pub fn sf_thermal_decision(junction:I,skin:I)->I {
    if !(6..70).contains(&skin) { return junction; }
    if junction>=100 {(skin+13).max(60)} else {skin+13}
}

pub fn sf_thermal_disputed(junction:I,skin:I)->I {
    I::from(junction>=100 && (6..47).contains(&skin))
}

pub fn sf_trend_bump_calc(c:I,slope:I,hot_app:I)->I {
    let (start,rate)=match hot_app {2..=I::MAX=>(38,1500),1=>(40,2000),_=>(45,3000)};
    if c<start || slope<=rate {return 0;}
    120*(slope.min(12_000)-rate)/(12_000-rate)
}

pub fn sf_smart_weight(conf:I,progress:I)->I {
    if progress>=0 {return progress.min(1000);}
    match conf {..350=>250,350..650=>250+350*(conf-350)/300,650..1000=>600+400*(conf-650)/350,_=>1000}
}

pub fn sf_smart_tuned_alpha(raw:I,conf:I,progress:I,bias:I)->I {
    let offset=raw.wrapping_sub(500).wrapping_mul(sf_smart_weight(conf,progress))/1000;
    (500+offset).wrapping_add(bias)
}

pub fn sf_freq_below_half(cur:L,cap:L)->I {
    I::from(cur>0 && cap>0 && cur.wrapping_mul(2)<=cap)
}

pub fn sf_lim_headroom(load:I,peak:I,psi:I)->I {
    let cutoff=if psi<0 {55} else {70};
    if load>=0 && (0..cutoff).contains(&peak) && psi<5 {load} else {-1}
}

pub fn sf_lim_demand(cap:L,cur:L,busy:I,peak:I,cycles:I)->L {
    if cap<=0 || cur<=0 || busy<0 || !(0..70).contains(&peak) {return cap;}
    let mut demand=cur.wrapping_mul(L::from(busy))/100;
    if cycles>=0 {demand=demand.max(cap.wrapping_mul(L::from(cycles))/100);}
    let mut burst=cap.wrapping_mul(L::from(peak))/100;
    if peak>35 {burst=burst.wrapping_add(cap.wrapping_mul(L::from(peak-35))/80);}
    demand=demand.max(burst);
    demand.wrapping_add(match demand {..1_200_000=>250_000,1_200_000..1_900_000=>180_000,_=>130_000})
}

pub fn sf_screen_value_on(v:L,invert:I)->I {
    if v<0 {-1} else {I::from((v==0)==(invert!=0))}
}

pub fn sf_cap_from_pct(hw_max:L,vendor_max:L,pct:I)->L {
    let want=hw_max.wrapping_mul(L::from(pct))/100;
    if vendor_max>0 {want.min(vendor_max)} else {want}
}

pub fn sf_freq_sane(hw_min:L,hw_max:L,v:L)->I {
    I::from(v>0 && v>=hw_min && (hw_max<=0 || v<=hw_max))
}

pub fn sf_cpu_cap_owned(max_owned:L,current:L)->I {
    I::from(current>0 && current==max_owned)
}

pub fn sf_cpu_cap_limit_raise(max_owned:L,max_before:L,current:L,want:L)->L {
    if sf_cpu_cap_owned(max_owned,current)!=0 && max_before>0 {want.min(max_before)} else {want}
}

pub fn sf_cpu_cap_handoff_target(max_owned:L,max_before:L,current:L)->L {
    if sf_cpu_cap_owned(max_owned,current)!=0 && max_before>current {max_before} else {0}
}

#[expect(clippy::too_many_arguments, reason="projects two members of the C policy without exposing the struct")]
pub fn sf_lim_opp_safe(hw_min:L,hw_max:L,cap:L,opp:L,min:L,demand:L,peak:I,psi:I)->I {
    if cap<=0 || min<=0 || opp<=min || sf_freq_sane(hw_min,hw_max,opp)==0 || opp>=cap
        || demand<=0 || demand>opp || !(0..70).contains(&peak) || psi>=5 {return 0;}
    let retain=if peak<30 && (0..3).contains(&psi) && demand.wrapping_mul(2)<=opp {84}
    else if peak<35 && (0..2).contains(&psi) && demand.wrapping_mul(10)<=opp.wrapping_mul(6) {88}
    else {90};
    I::from(opp.wrapping_mul(100)>=cap.wrapping_mul(retain) && opp>=cap-400_000 && opp>=hw_max.wrapping_mul(36)/100)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ownership_is_exact() {
        assert_eq!(sf_cpu_cap_handoff_target(1500,2400,1500),2400);
        assert_eq!(sf_cpu_cap_handoff_target(1500,2400,1400),0);
        assert_eq!(sf_cpu_cap_limit_raise(1400,1800,1400,2500),1800);
        assert_eq!(sf_profile_limit(1500,1700,800,2200),1500);
        assert_eq!(sf_ai_app_min_target(1500,800,800),1500);
    }
    #[test]
    fn hot_or_unmeasured() {
        assert_eq!(sf_thermal_decision(100,30),60);
        assert_eq!(sf_thermal_disputed(100,47),0);
        assert_eq!(sf_smart_prime_state_step(-1,-1),-1);
        assert_eq!(sf_smart_target(3,56),3);
        assert_eq!(sf_smart_target(3,55),2);
        assert_eq!(sf_lim_headroom(5,55,-1),-1);
        assert_eq!(sf_energy_wait_pct(3,110_003,100),100);
        assert_eq!(sf_energy_wait_pct(3,110_004,100),-1);
    }
    #[test]
    fn protect_single_busy_thread() {
        assert_eq!(sf_energy_demand(8,15,85,0),60);
        assert_eq!(sf_lim_demand(2_000_000,1_000_000,10,70,0),2_000_000);
        assert_eq!(sf_lim_opp_safe(300_000,4_000_000,2_000_000,1_680_000,500_000,800_000,29,1),1);
        assert_eq!(sf_lim_opp_safe(300_000,4_000_000,2_000_000,1_680_000,500_000,800_000,30,1),0);
    }
}
