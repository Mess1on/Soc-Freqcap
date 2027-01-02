// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Bounded config snapshots. Validate the complete file before replacing the
//! live configuration. Disabled R3 tuning options are not control inputs.
use super::{open_read, stamp, Paths};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::Path;

pub const KEYS: [&str; 4] = ["CPU_PCT_BIG", "CPU_PCT_MID2", "CPU_PCT_MID", "CPU_PCT_LITTLE"];
const DEFAULTS: [i32; 4] = [62,67,70,80];
pub const GROUPS: [&str; 6] = ["video", "social", "reading", "tool", "news", "audio"];
const PROFILE_IDS: [&str; 8] = ["balance","performance","powersave","fast","video","social","reading","music"];
pub(crate) const LIMIT: usize = 256*1024;

fn invalid(s:&str)->io::Error {io::Error::new(io::ErrorKind::InvalidData,s)}
fn snapshot(path:&Path, strict:bool)->io::Result<String> {
    let before=stamp(path);
    let f=match open_read(path) {
        Ok(f)=>f, Err(e) if e.kind()==io::ErrorKind::NotFound && before==0=>return Ok(String::new()), Err(e)=>return Err(e),
    };
    let info=f.metadata()?;
    if !info.is_file() || info.len()>LIMIT as u64{return Err(invalid("configuration size or type"));}
    let mut text=Vec::with_capacity(info.len() as usize+1);
    f.take(info.len()+1).read_to_end(&mut text)?;
    if text.len()!=info.len() as usize || stamp(path)!=before {return Err(invalid("configuration changed during read"));}
    if !strict {
        text.iter_mut().filter(|c| **c == 0).for_each(|c| *c = b'?');
        return Ok(String::from_utf8_lossy(&text).into_owned());
    }
    if text.contains(&0) {return Err(invalid("NUL in configuration"));}
    String::from_utf8(text).map_err(|_|invalid("invalid configuration encoding"))
}
fn atoi(s:&str)->i32 {
    let text=s.trim_start_matches(|c:char|c.is_ascii_whitespace());
    let digits=text.trim_start_matches(['+','-']);
    if text.len()-digits.len()>1 {return 0;}
    let len=digits.bytes().take_while(u8::is_ascii_digit).count();
    text.get(..text.len()-digits.len()+len).and_then(|s|s.parse().ok()).unwrap_or(0)
}
fn pct(s:&str)->Option<i32>{
    if !s.is_empty() && s.as_bytes().iter().all(u8::is_ascii_digit) {
        s.parse::<i32>().ok().filter(|n| (1..=100).contains(n))
    } else {None}
}
#[derive(Debug,Clone,Default)]
pub struct Fields(BTreeMap<Box<str>,Option<Box<str>>>);
impl Fields {
    pub fn parse(raw:&str)->Self {
        let Self(mut fields)=Self::default();
        for l in raw.split('\n') {
            let line=l.trim_start_matches(|c:char|c.is_ascii_whitespace());
            if line.is_empty() || line.starts_with('#'){continue;}
            let Some((key,val))=line.split_once('=') else {continue;};
            // Safety switches require a unique, exact value. No truthy aliases.
            let name=key.trim_ascii_end();
            if matches!(name,"CPUMAX_RANDOM_EVIDENCE"|"DEEP_SLEEP_FREQ"|"PROBE_CADENCE"|"ECO_AUDIT"|"LIMITER"|"LIMITER_APPS"|"R4_OPT_LIMITER"|"R4_OPT_DYNAMIC") {
                let valid=key==name && matches!(val,"0"|"1") && !fields.contains_key(name);
                fields.insert(name.into(),valid.then(||val.into()));
                continue;
            }
            let auth=key.starts_with("KIN_PROFILE_") || key.starts_with("R4_OPT_") || key.starts_with("KT_") ||
                key.starts_with("THREAD_") || key.starts_with("FAS_") || matches!(key,"STRATEGY"|"KERNEL_TUNE"|"LIMITER"|"LIMITER_APPS"|"BIG_MIN"|"BIG_OFFLINE"|"GPU_BOOST_OFF");
            if key.trim_end()=="FAS_OBSERVE" && key!="FAS_OBSERVE" {fields.insert("FAS_OBSERVE".into(),None);continue;}
            let duplicate=fields.contains_key(key);
            if !auth && (val.is_empty() || duplicate) {continue;}
            fields.insert(key.into(),(val.len()<512 && !duplicate).then(||val.into()));
        }
        Self(fields)
    }
    pub fn get(&self,k:&str)->Option<&str> {self.0.get(k).and_then(Option::as_deref)}
    pub fn contains(&self,k:&str)->bool {self.0.contains_key(k)}
    pub fn number(&self,k:&str,low:i32,high:i32,default:i32)->i32 {
        self.get(k).map(atoi).filter(|n|(low..=high).contains(n)).unwrap_or(default)
    }
    pub fn on(&self,k:&str,default:bool)->bool {
        self.get(k).map(|s|if default {s!="0" && !s.eq_ignore_ascii_case("false")} else {s=="1" || s.eq_ignore_ascii_case("true")}).unwrap_or(default)
    }
    pub fn fixed(&self,k:&str,manual:i32,low:i32)->i32 {
        let Some((base,n))=self.get(k).and_then(|s|s.split_once(':')) else {return 0};
        if base.trim_start().parse::<i32>().ok()!=Some(manual) {return 0;}
        n.trim_start().parse::<i32>().ok().filter(|v|(low..=100).contains(v)).unwrap_or(0)
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Mode {
    #[default] Global, Full, Keep, Soff,
    Target { uniform:i32,big:i32,little:i32,gpu:i32 },
}
impl Mode {
    pub fn parse(s:&str)->Option<Self> {
        let s=s.split('#').next()?.trim();
        match s {"full"|"FULL"=>return Some(Self::Full),"soff"|"SOFF"=>return Some(Self::Soff),"keep"|"KEEP"=>return Some(Self::Keep),_=>{}}
        let (cpu,gpu)=s.split_once(':').unwrap_or((s,""));
        let gpu=if gpu.trim().is_empty(){0}else{pct(gpu.trim())?};
        let (uniform,big,little)=match cpu.trim().split_once('/') {
            Some((a,b))=>(0,pct(a.trim())?,pct(b.trim())?),
            None if cpu.trim().is_empty() && gpu>0=>(0,0,0),
            None=>(pct(cpu.trim())?,0,0),
        };
        Some(Self::Target{uniform,big,little,gpu})
    }
}
pub fn valid_package(s:&str)->bool {s.len()<256 && s.contains('.') && s.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'.'|b'_'))}
pub fn package(s:&str)->&str {s.split(':').next().unwrap_or_default()}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RandomEvidence { TimerOnly, Required, Invalid }

#[derive(Debug,Clone)]
pub struct Config {
    pub(crate) fas:sf_fas::Prepared,
    pub fields:Fields,
    pub strength:i32,
    pub smart:bool,
    pub cpu:[i32;4],
    pub fixed:[i32;4],
    pub gpu:i32,
    pub fixed_gpu:i32,
    pub interval:i32,
    pub grace:i32,
    pub boot:i32,
    /// One half-gap step per patrol. Zero restores the direct limiter.
    pub cpumax_half_step:bool,
    /// Optional quiet-load evidence before arming or firing a random drop.
    pub cpumax_random_evidence:RandomEvidence,
    /// Optional extra drop after continuous equality, independent of stepping.
    pub cpumax_random_drop_pct:i32,
    pub cpumax_random_wait_min_s:i32,
    pub cpumax_random_wait_max_s:i32,
    pub soff_interval:i32,
    pub idle_interval:i32,
    pub idle_current_ma:i32,
    pub idle_hold:i32,
    pub quiet_night:bool,
    pub quiet_night_s:i32,
    pub quiet_start:i32,
    pub quiet_end:i32,
    pub profile:[i64;3],
    pub profile_id:String,
    pub app_profile:bool,
    pub games:Box<[Box<str>]>,
    pub modes:BTreeMap<String,Mode>,
    pub cat:[([i32;4],i32);6],
    pub members:BTreeMap<String,usize>,
    pub(crate) scenes:crate::scenes::Rules,
    pub stamp:u64,
}
pub(crate) fn kin_stamp(id: [u64; 9], balanced: bool) -> String {
    let cat = if id[3] == 0 { id[7] } else { id[3] };
    let defs = if balanced && id[5] != 0 { id[5] } else { id[4] };
    format!("{:x}:{cat:x}:{defs:x}:{:x}:{:x}", id[0], id[1], id[2])
}
impl Config {
    pub fn parse(fields:Fields)->Self {
        let f=&fields;
        let strength=f.number("PERF_STRENGTH",0,100,0);
        let smart=f.get("STRATEGY").is_some_and(|s|s.eq_ignore_ascii_case("smart"));
        let cpu=std::array::from_fn(|i|f.number(KEYS[i],1,100,DEFAULTS[i]));
        let gpu=f.number("GPU_PCT",1,100,49);
        let fixed=std::array::from_fn(|i|if smart{0}else{f.fixed(&format!("AI_CAP_{}",KEYS[i]),cpu[i],35)});
        let fixed_gpu=if smart{0}else{f.fixed("AI_CAP_GPU_PCT",gpu,30)};
        let interval=f.number("INTERVAL",2,60,5);
        let grace=f.number("GAME_GRACE_SEC",interval,300,30);
        let boot=f.number("BOOT_FULL_S",0,600,60);
        // Existing installs need no migration. Direct caps are the default;
        // an explicit 1 opts into half-gap stepping.
        let cpumax_half_step=f.on("CPUMAX_HALF_STEP",false);
        let cpumax_random_evidence=match f.get("CPUMAX_RANDOM_EVIDENCE") {
            Some("1") => RandomEvidence::Required,
            Some("0") => RandomEvidence::TimerOnly,
            None if !f.contains("CPUMAX_RANDOM_EVIDENCE") => RandomEvidence::TimerOnly,
            _ => RandomEvidence::Invalid,
        };
        // Randomization is opt-in for old configs. Its timer does not pace the ramp.
        let cpumax_random_drop_pct=f.number("CPUMAX_RANDOM_DROP_PCT",0,10,0);
        let cpumax_random_wait_min_s=f.number("CPUMAX_RANDOM_WAIT_MIN_S",10,60,10);
        let cpumax_random_wait_max_s=f.number("CPUMAX_RANDOM_WAIT_MAX_S",10,60,60);
        let (cpumax_random_wait_min_s,cpumax_random_wait_max_s)=if cpumax_random_wait_min_s<=cpumax_random_wait_max_s {
            (cpumax_random_wait_min_s,cpumax_random_wait_max_s)
        } else {(10,60)};
        let soff_interval=f.number("SOFF_INTERVAL",5,300,15);
        let idle_interval=f.number("IDLE_INTERVAL",10,300,30);
        let idle_current_ma=f.number("IDLE_CURRENT_MA",20,2000,250);
        let idle_hold=f.number("IDLE_HOLD_CYCLE",1,10,2);
        let quiet_night=f.on("QUIET_NIGHT",true);
        let quiet_night_s=f.number("QUIET_NIGHT_S",60,1800,300);
        let quiet_start=f.number("QUIET_NIGHT_START",0,23,0);
        let quiet_end=f.number("QUIET_NIGHT_END",0,23,7);
        let app_profile=f.on("APP_PROFILE",true);
        let (profile_id,profile)=profile(f,app_profile).unwrap_or_default();
        let scenes=crate::scenes::Rules::parse(f);
        Self {fas:sf_fas::Prepared::default(),fields,strength,smart,cpu,fixed,gpu,fixed_gpu,interval,grace,boot,
              cpumax_half_step,cpumax_random_evidence,cpumax_random_drop_pct,cpumax_random_wait_min_s,cpumax_random_wait_max_s,
              soff_interval,idle_interval,idle_current_ma,idle_hold,quiet_night,quiet_night_s,quiet_start,quiet_end,app_profile,
              games:Box::default(),modes:BTreeMap::new(),profile,profile_id,scenes,
              cat:[44,55,50,0,100,100].map(|n|([n;4],0)),members:BTreeMap::new(),stamp:0}
    }
    pub fn raw(&self)->&str { self.fas.raw() }
    // These settings existed (often enabled by default) before R4 could
    // execute them. Only a new, explicit control transaction grants access.
    pub(crate) fn opted(&self,key:&str)->bool {
        if key == "FAS_ENABLED" { return self.fields.get("STRATEGY")==Some("cap"); }
        if key == "GPU_BOOST_OFF" {
            return matches!(self.fields.get("STRATEGY"),Some("cap"|"smart"))
                && self.fields.get("R4_OPT_GPU_BOOST_OFF")==Some("1")
                && self.fields.get("R4_OPT_GPU_FLOORS")==Some("1");
        }
        if self.fields.get("STRATEGY")!=Some("cap"){return false;}
        // Keep exact grants; do not allocate a key on every axis and tick.
        let name=match key {
            "LIMITER"=>return self.fields.get("R4_OPT_LIMITER")==Some("1")
                && self.fields.get("R4_OPT_DYNAMIC")==Some("1")
                && (!self.fields.contains("LIMITER_APPS") || self.fields.get("LIMITER_APPS")==Some("1")), "THREAD_ALLOC"=>"R4_OPT_THREAD_ALLOC",
            "THREAD_ALLOC_GAME"=>"R4_OPT_THREAD_ALLOC_GAME", "BIG_MIN"=>"R4_OPT_BIG_MIN",
            "BIG_OFFLINE"=>"R4_OPT_BIG_OFFLINE", "KERNEL_TUNE"=>"R4_OPT_KERNEL_TUNE",
            "KT_CPUSET"=>"R4_OPT_KT_CPUSET", "KT_PRESETS"=>"R4_OPT_KT_PRESETS",
            "FAS_OBSERVE"=>"R4_OPT_FAS_OBSERVE",
            _=>return self.fields.get(&format!("R4_OPT_{key}"))==Some("1"),
        };
        self.fields.get(name)==Some("1")
    }
    pub(crate) fn enabled(&self,key:&str)->bool {self.fields.get(key)==Some("1") && self.opted(key)}
    pub(crate) fn valid_strategy(&self)->bool {
        !self.fields.contains("STRATEGY") || matches!(self.fields.get("STRATEGY"),Some("cap"|"smart"))
    }
    pub(crate) fn identity(p:&Paths)->[u64;9] {
        let mut path=std::path::PathBuf::with_capacity(p.data.as_os_str().len().max(p.module.as_os_str().len())+40);
        let d=&p.data;
        let mut ids=[(d,"socfreq.conf"),(d,"games.txt"),(d,"app_modes.conf"),(d,"app_categories.conf"),
            (d,"defaults/app_categories.conf"),(d,"defaults/app_categories_bal.conf"),(d,"ai_app_caps.conf"),
            (&p.module,"app_categories.conf"),(d,"ai_app_caps_cap.conf")].map(|(dir,name)| {
                path.clear();path.push(dir);path.push(name);stamp(&path)
            });
        for marker in [".scene.pending", ".reset.pending"] {
            path.clear();path.push(d);path.push(marker);
            if !matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {ids[0]=0;}
        }
        ids
    }
    /// Format only an identity that was actually committed. In particular,
    /// the status writer must not stat a replacement and call it loaded.
    pub(crate) fn kin_loaded(&self, id: [u64;9]) -> Option<String> {
        if self.stamp == 0 || self.stamp != id[0] || !self.valid_strategy() { return None; }
        Some(kin_stamp(id, !self.smart && self.strength > 40))
    }
    pub(crate) fn learning_fields(&self) -> bool {
        ["FSM_BATTERY_BIAS", "FSM_LEARN_PROGRESS", "FSM_LEARN_RATE"].iter()
            .all(|k| self.fields.get(k).is_some())
    }
    pub(crate) fn overlay_stamp(&self, id: [u64;9]) -> u64 {
        id[if self.smart {6} else {8}]
    }
    /// `export`, `probe` and the legacy active-mode query keep the frozen
    /// lossy decoder. Neither their result nor a fresh stat proves a load.
    pub(crate) fn cli_snapshot(p:&Paths)->io::Result<Self> { Self::read(p, false) }
    pub fn load(p:&Paths)->io::Result<Self> { Self::read(p, true) }
    fn read(p:&Paths, strict:bool)->io::Result<Self> {
        let snapshot = |path:&Path| snapshot(path, strict);
        let ids=Self::identity(p);
        let start=ids[0];
        if [".scene.pending", ".reset.pending"].iter().any(|name|
            !matches!(p.data.join(name).symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound)) {
            return Err(invalid("configuration transaction in progress"));
        }
        let bytes=snapshot(&p.config())?;
        let mut cfg=Self::parse(Fields::parse(&bytes));
        cfg.fas=sf_fas::Prepared::new(bytes);
        cfg.stamp=start;
        cfg.games(&snapshot(&p.data.join("games.txt"))?);
        cfg.modes(&snapshot(&p.data.join("app_modes.conf"))?);
        let balanced=p.data.join("defaults/app_categories_bal.conf");
        let defs=if !cfg.smart && cfg.strength>40 && balanced.exists(){balanced}else{p.data.join("defaults/app_categories.conf")};
        let mut user=p.data.join("app_categories.conf");
        if !user.exists(){user=p.module.join("app_categories.conf");}
        cfg.categories(&snapshot(&defs)?,false);cfg.categories(&snapshot(&user)?,true);
        // CLI readers also span all three lists. A transaction may have both
        // started and retired while the reader was collecting the snapshot.
        if ids != Self::identity(p) {return Err(invalid("configuration changed"));}
        Ok(cfg)
    }
    fn games(&mut self,raw:&str) {
        // Count distinct full entries (including :process) as before. Sort the
        // immutable table by package once so queries need no temporary key.
        let mut names=BTreeSet::new();
        for s in raw.lines().map(str::trim) {
            if names.len()>=512 {break;}
            if !s.starts_with('#') && s.len()<256 && s.contains('.') {names.insert(s);}
        }
        let mut names:Vec<_>=names.into_iter().collect();
        names.sort_unstable_by(|a,b|package(a).cmp(package(b)));
        self.games=names.into_iter().map(Box::from).collect();
    }
    fn modes(&mut self,raw:&str){
        for s in raw.lines() {
            if self.modes.len()>=512 {break;}
            let Some((k,v))=s.split_once('=') else {continue;};
            if valid_package(k.trim()) {if let Some(m)=Mode::parse(v){self.modes.insert(k.trim().into(),m);}}
        }
    }
    fn categories(&mut self,raw:&str,packages:bool){
        for l in raw.lines(){
            let Some((key,value))=l.split_once('=') else {continue;};
            let (group,axis)=key.trim().split_once('_').unwrap_or((key.trim(),""));
            let Some(id)=GROUPS.iter().position(|g|g.eq_ignore_ascii_case(group)) else {continue;};
            let v=value.trim();let n=atoi(v);let row=&mut self.cat[id];
            match axis {
                "" if packages && v.len()<256 && v.contains('.') && self.members.len()<512 => {self.members.entry(package(v).into()).or_insert(id);}
                "gpu"=>row.1=if (0..=100).contains(&n){n}else{0},
                "cpu"=>row.0=[if (0..=100).contains(&n){n}else{row.0[0]};4],
                _=>if let Some(i)=["cpu_big","cpu_mid2","cpu_mid","cpu_little"].iter().position(|&a|a==axis) {
                    if (0..=100).contains(&n){row.0[i]=n;}
                }
            }
        }
    }
    pub fn mode(&self,name:&str)->Mode {self.modes.get(package(name)).copied().unwrap_or_default()}
    pub fn has_app_mode(&self,name:&str)->bool {self.modes.contains_key(package(name))}
    pub fn is_game(&self,name:&str)->bool {
        let pkg=package(name);
        self.games.binary_search_by(|entry|package(entry).cmp(pkg)).is_ok()
    }
    pub fn category(&self,name:&str)->Option<usize>{
        self.members.get(package(name)).copied().or_else(||(self.app_profile && !name.is_empty()).then_some(3))
    }
}
fn profile(f:&Fields,app_profile:bool)->Option<(String,[i64;3])> {
    let id=f.get("KIN_PROFILE_active")?;
    let j=PROFILE_IDS.iter().position(|&s|s==id)?;
    if j>=4 && !app_profile {return None;}
    let mut row=[0;3];
    for (i,axis) in ["little","big","gpu"].iter().enumerate() {
        let k=format!("KIN_PROFILE_{id}_{axis}");if !f.contains(&k){continue;}
        let text=f.get(&k)?;
        if text.starts_with('0') || text.len()>7 || !text.bytes().all(|b|b.is_ascii_digit()) {return None;}
        let n=text.parse::<i64>().ok()?;
        if !(if i==2 {1..=4000} else {100000..=8000000}).contains(&n){return None;}
        row[i]=n;
    }
    Some((id.to_owned(),row))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_ownership_and_saved_percentages() {
        let f=Fields::parse("STRATEGY=smart\nSTRATEGY=cap\nCPU_PCT_BIG=46\nCPU_PCT_BIG=90\nAI_CAP_CPU_PCT_BIG=46:38\nGPU_PCT=40\nAI_CAP_GPU_PCT=39:32\n");
        assert_eq!(f.get("STRATEGY"),None);
        let c=Config::parse(f);assert!(!c.smart);assert_eq!(c.cpu,[46,67,70,80]);
        assert_eq!(c.fixed,[38,0,0,0]);assert_eq!(c.fixed_gpu,0);
    }
    #[test]
    fn layered_categories_and_modes(){
        let mut c=Config::parse(Fields::default());
        c.games("#test\ncom.game:x\ncom.game:x\n");assert!(c.is_game("com.game:other"));assert!(!c.is_game("com.gam"));
        c.modes("org.video=full\norg.video=55/65:42 # valid overwrite\norg.video=200:10\norg.test=soff\n");
        assert_eq!(c.mode("org.video:main"),Mode::Target{uniform:0,big:55,little:65,gpu:42});
        assert_eq!(c.mode("org.test"),Mode::Soff);
        c.categories("video=bad.entry\nvideo_cpu=50\nvideo_gpu=48\n",false);
        c.categories("video=org.video\nvideo_cpu_big=39\nvideo_gpu=41\n",true);
        assert_eq!(c.cat[0],([39,50,50,50],41));assert_eq!(c.category("org.video"),Some(0));
        assert_eq!(c.category("bad.entry"),Some(3));
    }
    #[test]
    fn half_step_is_opt_in(){
        assert!(!Config::parse(Fields::default()).cpumax_half_step);
        assert!(!Config::parse(Fields::parse("CPUMAX_HALF_STEP=0\n")).cpumax_half_step);
        assert!(Config::parse(Fields::parse("CPUMAX_HALF_STEP=1\n")).cpumax_half_step);
    }
    #[test]
    fn random_cpumax_window_is_bounded(){
        let c=Config::parse(Fields::parse("CPUMAX_RANDOM_DROP_PCT=10\nCPUMAX_RANDOM_WAIT_MIN_S=10\nCPUMAX_RANDOM_WAIT_MAX_S=60\n"));
        assert_eq!((c.cpumax_random_drop_pct,c.cpumax_random_wait_min_s,c.cpumax_random_wait_max_s),(10,10,60));
        assert_eq!(c.cpumax_random_evidence,RandomEvidence::TimerOnly);
        let gate=|v:&str| Config::parse(Fields::parse(&format!("CPUMAX_RANDOM_EVIDENCE={v}\n"))).cpumax_random_evidence;
        assert_eq!(gate("1"),RandomEvidence::Required);
        assert_eq!(gate("0"),RandomEvidence::TimerOnly);
        for bad in ["", "2", "true", "1 ", "01", "0\nCPUMAX_RANDOM_EVIDENCE=1", "1\nCPUMAX_RANDOM_EVIDENCE =0"] {
            assert_eq!(gate(bad),RandomEvidence::Invalid);
        }
        let c=Config::parse(Fields::parse("CPUMAX_RANDOM_DROP_PCT=90\nCPUMAX_RANDOM_WAIT_MIN_S=60\nCPUMAX_RANDOM_WAIT_MAX_S=10\n"));
        assert_eq!((c.cpumax_random_drop_pct,c.cpumax_random_wait_min_s,c.cpumax_random_wait_max_s),(0,10,60));
    }
    #[test]
    fn profile_needs_all_specified_axes_valid(){
        let s="KIN_PROFILE_active=fast\nKIN_PROFILE_fast_gpu=400\nKIN_PROFILE_fast_big=2112000\n";
        assert_eq!(Config::parse(Fields::parse(s)).profile,[0,2112000,400]);
        let dup=format!("{s}KIN_PROFILE_fast_big=1800000\n");
        assert!(Config::parse(Fields::parse(&dup)).profile_id.is_empty());
        assert_eq!(Config::parse(Fields::parse("CPU_PCT_BIG=0\nGPU_PCT=105")).gpu,49);
    }
}
