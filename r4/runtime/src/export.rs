// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only R3 status protocol. Never treat requested clocks as observed clocks.
use super::{config::{Config,KEYS}, cores, current_owner, single, Paths, VERSION};
use sf_device::{Engine, GpuAxis, GpuSnapshot, Policy};
use std::fmt::Write;

#[cfg(target_os="android")]
pub fn prop(key:&str)->String {
    use std::ffi::{CStr, CString};
    unsafe extern "C" {fn __system_property_get(key: *const libc::c_char, out:*mut libc::c_char)->i32;}
    let Ok(k)=CString::new(key) else {return String::new();};
    let mut b=[0 as libc::c_char;128];
    // SAFETY: Android writes at most PROP_VALUE_MAX=92 bytes, the key is terminated.
    let n=unsafe{__system_property_get(k.as_ptr(),b.as_mut_ptr())};
    if !(1..=91).contains(&n) || b[n as usize]!=0 {return String::new();}
    // SAFETY: termination checked above and the buffer remains live.
    unsafe{CStr::from_ptr(b.as_ptr())}.to_string_lossy().into_owned()
}
#[cfg(not(target_os="android"))]
pub fn prop(key:&str)->String { super::props_fallback::getprop_fallback(key) }

pub fn soc_name()->String {
    for k in ["ro.soc.model","ro.board.platform","ro.chipname","ro.product.model"] {
        let v=prop(k);
        if let Some(word)=v.rsplit([' ',',','\t']).find(|w|!w.is_empty()) {return word.to_ascii_lowercase();}
    }
    "未知".into()
}
pub(crate) fn locked()->bool {
    ["ro.product.brand","ro.product.manufacturer"].iter().any(|key|{
        let v=prop(key).to_ascii_lowercase(); ["honor","huawei","samsung"].iter().any(|s|v.starts_with(s))
    })
}
fn headers(out:&mut String,p:&Paths,c:&Config) {
    let fields=&c.fields;let n=|k,lo,hi,d|fields.number(k,lo,hi,d);
    let _=writeln!(out,"ver={VERSION}\nnmode={}\nalive={}\npaused={}\ninterval={}\ngrace={}",c.modes.len(),u8::from(current_owner(p).is_some()),u8::from(p.data.join("pause").exists()),c.interval,c.grace);
    let [big,mid2,mid,little]=c.cpu;
    let _=writeln!(out,"pct_big={big}\npct_mid2={mid2}\npct_mid={mid}\npct_little={little}\ngpu_pct={}",c.gpu);
    out.push_str("gpu_min_lock=0\ngpu_boost_off=0\nbig_min=0\nbigoffline=0\ncpu_min_lock=0\ncpu_floor_m=0\n");
    let screen=match fields.get("SCREEN_POLICY").unwrap_or_default().to_ascii_lowercase().as_str(){"uncap"=>"uncap","keep"=>"keep",_=>"cap"};
    let _=writeln!(out,"screen_uncap={}\nscreen_policy={screen}\nsoff_interval={}\nidle_interval={}\nidle_current_ma={}\nidle_hold={}\nwake_delta={}",u8::from(fields.on("SCREEN_UNCAP",false)),n("SOFF_INTERVAL",5,300,15),n("IDLE_INTERVAL",10,300,30),n("IDLE_CURRENT_MA",20,2000,250),n("IDLE_HOLD_CYCLE",1,10,2),n("WAKE_DELTA_MA",20,2000,150));
    let unit=if fields.get("BATT_CURRENT_UNIT").is_some_and(|s|s.eq_ignore_ascii_case("ma")){"ma"}else{"ua"};
    let step=n("PSI_STEP",1,10,5);let gain=n("PSI_GAIN",0,30,5);
    let _=writeln!(out,"batt_unit={unit}\nboot_full={}\npsi_adapt={}\npsi_gain={}\npsi_step={step}",c.boot,u8::from(fields.on("PSI_ADAPT",true)),if gain<step{0}else{gain});
    let high=n("TH_HIGH",35,110,75);let low=n("TH_LOW",30,105,68);let step=n("TH_STEP",1,10,5);let m=n("TH_MAX",0,60,25);
    let _=writeln!(out,"th_cap=0\nth_high={high}\nth_low={}\nth_step={step}\nth_max={}\nchg_uncap=0\nchg_pct={}",if low>=high{high-5}else{low},if m<step{0}else{m},n("CHG_PCT",20,100,100));
    let _=writeln!(out,"governor=\ngov_locked={}\nnpkg={}\nsoc={}",u8::from(locked()),c.games.len(),soc_name());
}
fn backend(out:&mut String){out.push_str("cpu_downonly=1\ncapbe_cfg=sysfs\ncapbe=sysfs\n");}
fn cpu_rows(out:&mut String,p:&Paths,c:&Config,eng:&Engine,pols:&[Policy],probe:bool){
    let topo=cores::topology(p);
    for policy in pols {
        let i=policy.id;let Ok(sample)=eng.cpu(i)else{continue;};
        let max=sample.max_khz.unwrap_or(0);
        if !probe {let _=writeln!(out,"cpu_{i}={}\ncpucur_{i}={max}",policy.hw_max);}
        let _=writeln!(out,"cpu_min_khz_{i}={}\ncpu_max_khz_{i}={max}\ncpu_cur_khz_{i}={}",sample.min_khz.unwrap_or(0),sample.cur_khz.unwrap_or(0));
        if probe {continue;}
        let tier=topo.iter().find(|t|t.policy==i as i32).map_or(policy.tier,|t|t.tier);
        let _=writeln!(out,"cpucap_{i}=0\ncpupct_{i}=0\ncpucfg_{i}={}\ncpukey_{i}={}",c.cpu[policy.tier],KEYS[tier]);
        let freq=single(&p.cpus().join(format!("cpufreq/policy{i}/scaling_available_frequencies")),4095);
        if !freq.is_empty(){let _=writeln!(out,"policyfreq_{i}={}",String::from_utf8_lossy(&freq));}
    }
    if probe{return;}
    let mut count=0;
    for (tier,key) in KEYS.iter().enumerate(){
        let mut ids=Vec::new();
        if topo.is_empty(){
            for pol in pols.iter().filter(|a|a.tier==tier){
                for cpu in 0..16 {if pol.members&(1<<cpu)!=0 && p.cpus().join(format!("cpu{cpu}/cpufreq/cpuinfo_max_freq")).exists(){ids.push(cpu.to_string());}}
            }
        }else{ids=topo.iter().filter(|t|t.tier==tier).map(|t|t.cpu.to_string()).collect();}
        if !ids.is_empty() || (topo.is_empty()&&pols.iter().any(|p|p.tier==tier)){count+=1;}
        let _=writeln!(out,"coretier_{key}={}",ids.join(","));
    }
    let _=writeln!(out,"ntier={count}");
}
fn gpu_rows(out:&mut String,p:&Paths,c:&Config,gpu:Option<GpuSnapshot>,probe:bool){
    let Some(g)=gpu else {
        if probe {out.push_str("  node=无 最高=0Hz 封顶=0Hz\n");}
        else {out.push_str("gpu_max=0\ngpu_cap=0\ngpu_dlt=0\ngpu_ok=0\ngpu_unit=Hz\ngpu_kind=\n");}
        return;
    };
    let snap=|pct:i32|policy_core::gpu_frequency(&g.frequencies,g.hw_max,g.hw_min,pct.clamp(1,100));
    let mut goal=snap(c.gpu);
    if probe {
        let _=writeln!(out,"  node={} 最高={}Hz 封顶={goal}Hz",g.path,g.hw_max);return;
    }
    let mut delta=0;
    if let Ok(bytes)=super::read_small(&p.status(),8192){
        let s=String::from_utf8_lossy(&bytes);
        let field=|key:&str|s.lines().rev().find_map(|l|l.strip_prefix(key));
        let number=|key:&str|field(key).and_then(|s|s.parse::<i32>().ok()).unwrap_or_default();
        let app=number("app_gpu=").clamp(0,100);
        delta = -(number("th=").clamp(0,100)*c.fields.number("TH_STEP",1,10,5));
        if app==0 {delta-=number("bcut=").clamp(0,100);}
        if let Some(state)=field("state=") {
            goal=if state.starts_with("normal"){snap((if app>0{app}else{c.gpu})+delta)}else{g.hw_max};
        }
    }
    let _=writeln!(out,"gpu_max={}\ngpu_cap={goal}\ngpu_dlt={delta}",g.hw_max);
    if !g.frequencies.is_empty(){let _=writeln!(out,"gpufreq={}",g.frequencies.iter().map(i64::to_string).collect::<Vec<_>>().join(" "));}
    let kind=if g.axis==GpuAxis::MtkV2 {"MTK"}else if g.path.contains("kgsl"){"KGSL"}else if g.path.contains("mali"){"Mali"}else{""};
    let _=writeln!(out,"gpu_ok=1\ngpu_unit=Hz\ngpu_kind={kind}");
}
pub fn report(p:&Paths,probe:bool)->std::io::Result<String> {
    let mut b=String::with_capacity(4096);
    let cfg=Config::cli_snapshot(p)?;let e=Engine::new(&p.root)?;let topo=e.topology()?;
    if probe{b.push_str("=== CPU: down only (kHz); Min and WALT: system ===\n");}
    else {headers(&mut b,p,&cfg);backend(&mut b);b.push_str(&cores::report(p,false));}
    cpu_rows(&mut b,p,&cfg,&e,&topo,probe);
    if probe {b.push_str("=== cap backend ===\n");backend(&mut b);b.push_str("=== GPU ===\n");}
    // GPU 探测失败不应吞掉 CPU/进程状态；以不可用行降级，写入端仍会拒绝。
    gpu_rows(&mut b,p,&cfg,e.gpu().ok().flatten(),probe);
    Ok(b)
}
