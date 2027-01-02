// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Suppress floor boosts only. No permission, governor, thermal, Max or power writes.
use super::{Key,Node,Paths,Path,BOOST,Controls};
use std::io;

// 0..2 remain reserved exclusively for recovering the old boolean switches.
pub(super) const LEVEL:usize=3;
const DEFAULT:usize=4;
const MHZ:usize=5;
const HZ:usize=6;
const BOTTOM:usize=7;
pub(super) const GED:usize=8;
const CORE:usize=9;
const FREQ:usize=10;

pub(super) fn valid_path(i:usize,path:&Path)->bool {
    if !path.starts_with("/sys/devices") || path.starts_with("/sys/devices/system/cpu") {return false;}
    let Some(parent)=path.parent() else{return false;};
    match i {
        0|LEVEL|DEFAULT|MHZ=>path.ends_with(&BOOST[i]["sys/class/".len()..]),
        HZ=>path.ends_with("kgsl/kgsl-3d0/devfreq/min_freq") || (path.ends_with("min_freq")
            && parent.file_name().and_then(|x|x.to_str()).is_some_and(|n|n=="kgsl-3d0" || n.ends_with(".qcom,kgsl-3d0"))
            && parent.parent().is_some_and(|v|v.ends_with("devfreq"))),
        CORE|FREQ=>path.ends_with(&BOOST[i]["sys/class/".len()..]),
        _=>false,
    }
}
fn text(p:&Paths,name:&str)->Option<String>{
    let path=p.root.join(name);
    let real=path.canonicalize().ok()?;
    if path!=real && !(p.root==Path::new("/") && real.starts_with("/sys/devices") && name.starts_with("sys/class/") && path.file_name()==real.file_name()) {return None;}
    String::from_utf8(crate::read_small(&real,32766).ok()?).ok()
}
fn num(s:&str)->Option<u32>{let s=s.trim();s.bytes().all(|b|b.is_ascii_digit()).then(||s.parse().ok()).flatten()}
fn table(p:&Paths,name:&str)->Option<Vec<u32>>{
    let raw=text(p,name)?;
    let v:Vec<_>=raw.split_ascii_whitespace().map(num).collect::<Option<_>>()?;
    if !(2..=256).contains(&v.len()) || v.iter().any(|n|!(10_000_000..=4_000_000_000).contains(n)){return None;}
    Some(v)
}
// GED's custom_boost_gpu_freq is a *descending* index. Never use the
// signed table's row count (virtual OPPs), an upper limit or a GED clock ID.
fn ged(p:&Paths)->Option<(u32,u32,Vec<u32>)>{
    let path=["proc/gpufreqv2/stack_working_opp_table","proc/gpufreqv2/gpu_working_opp_table","proc/gpufreq/gpufreq_opp_dump"]
        .into_iter().find(|s|p.root.join(s).exists())?;
    let mut values=Vec::new();
    for l in text(p,path)?.lines().filter(|s|s.contains("freq")) {
        let (i,rest)=l.trim().strip_prefix('[')?.split_once(']')?;
        if num(i)?!=values.len() as u32 || values.len()>=256 {return None;}
        let n=num(rest.trim().strip_prefix("freq")?.trim().strip_prefix([':', '='])?.split(',').next()?)?;
        if !(10_000..=4_000_000).contains(&n) || values.last().is_some_and(|v|*v<n){return None;}
        values.push(n);
    }
    let low=*values.last()?;
    if low>=values[0] {return None;}
    let id=values.len() as u32-1;
    let count="sys/kernel/ged/hal/total_gpu_freq_level_count";
    if p.root.join(count).try_exists().ok()? && num(&text(p,count)?)?!=id+1{return None;}
    let policy="sys/kernel/ged/hal/eb_dvfs_policy";
    if p.root.join(policy).try_exists().ok()? {
        let policy=text(p,policy)?;
        if let Some((_,s))=policy.split_once("OPP-- Real min:") {
            let (a,b)=s.lines().next()?.split_once("Virtual min:")?;
            if num(a)?!=id || num(b)?<id{return None;}
        }
    }
    Some((id,low,values))
}
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub(super) struct Plan {
    pub source:&'static str,
    pub entries:Vec<(Key,u32)>,
    levels:Vec<u32>,
}
impl Plan {
    fn add(&mut self,p:&Paths,i:usize,want:u32) {
        let k=Key::Boost(i);
        if k.read(p).is_ok(){self.entries.push((k,want));}
    }
    fn present(&self,k:Key,raw:u32)->bool {
        let Key::Boost(i)=k else{return false};
        match i {
            LEVEL|DEFAULT|GED=>raw<self.levels.len() as u32,
            MHZ=>raw==0 || raw.checked_mul(1_000_000).is_some_and(|v|self.levels.contains(&v)),
            HZ|CORE|FREQ|BOTTOM=>raw==0 || self.levels.contains(&raw),
            _=>false,
        }
    }
    pub fn valid(&self,k:Key,base:u32,want:u32)->bool {
        self.entries.contains(&(k,want)) && self.present(k,base) && match k {
            Key::Boost(LEVEL|DEFAULT|GED)=>want>=base,
            _=>base==0 || want<=base,
        }
    }
}
pub(super) fn discover(p:&Paths)->Plan {
    let mut plan=Plan::default();
    // A dedicated gpufreq devfreq driver supersedes GED when both exist.
    for i in [CORE,FREQ] {
        let path=BOOST[i].replace("min_freq","available_frequencies");
        if !p.root.join(BOOST[i]).exists(){continue;}
        let Some(v)=table(p,&path) else{return plan;};
        let min=*v.iter().min().unwrap();
        if v.iter().all(|n|*n==min){return plan;}
        plan.source="devfreq";
        plan.add(p,i,min);plan.levels=v;return plan;
    }
    if p.root.join("proc/gpufreqv2").exists() || p.root.join("proc/gpufreq").exists(){
        if let Some((id,khz,values))=ged(p){
            plan.source="ged";
            plan.levels=values;
            plan.add(p,BOTTOM,khz);
            plan.add(p,GED,id);
            // The module parameter alone can be telemetry rather than a floor vote.
            if !plan.entries.iter().any(|(k,_)|*k==Key::Boost(GED)){return Plan::default();}
        }
        return plan;
    }
    let kg="sys/class/kgsl/kgsl-3d0";
    let Some(v)=table(p,&format!("{kg}/gpu_available_frequencies")) else {return plan};
    if !v.windows(2).all(|pair|pair[0]>pair[1]) || text(p,&format!("{kg}/num_pwrlevels")).as_deref().and_then(num)!=Some(v.len() as u32){return plan;}
    plan.source="kgsl";
    let low=*v.last().unwrap();let level=v.len() as u32-1;
    plan.levels=v;
    plan.add(p,LEVEL,level);
    if p.root.join(kg).join("devfreq").is_dir(){plan.add(p,DEFAULT,level);}
    // Use one verified KGSL level/clock alias only. A devfreq floor is a
    // separate request. Express zero/automatic in the driver's actual OPPs.
    if !plan.entries.iter().any(|(k,_)|*k==Key::Boost(LEVEL)) && low%1_000_000==0 {
        let kalama=p.root==Path::new("/") && crate::export::prop("ro.board.platform")=="kalama";
        let mhz=if kalama {220} else {low/1_000_000};
        if plan.levels.contains(&(mhz*1_000_000)){plan.add(p,MHZ,mhz);}
    }
    if let Some(mut df)=table(p,&format!("{kg}/devfreq/available_frequencies")) {
        df.sort_unstable_by(|a,b|b.cmp(a));df.dedup();
        if df==plan.levels {plan.add(p,HZ,low);}
    }
    if plan.entries.iter().all(|(k,_)|*k==Key::Boost(DEFAULT)){return Plan::default();}
    plan
}

impl Controls {
    pub(super) fn drop_boost(&mut self,p:&Paths)->io::Result<()> {
        let keys:Vec<_>=self.owned.keys().filter(|k|matches!(k,Key::Boost(_))).copied().collect();
        let mut error=Ok(());
        for k in keys.into_iter().rev(){if let Err(e)=self.undo(p,k){error=Err(e);}}
        self.boost_applied=false;
        error
    }
    fn engage(&mut self,p:&Paths,permit:&impl Fn()->bool)->io::Result<bool> {
        if self.boost.entries.is_empty() || self.boost_blocked{return Ok(false);}
        if self.boost_applied {
            return Ok(self.boost.entries.iter().all(|&(k,want)|k.read(p).is_ok_and(|n|{
                if let Some(r)=self.owned.get(&k){n==Node{value:r.want,..r.base}}
                else {n.value==want || (matches!(k,Key::Boost(HZ|CORE|FREQ|BOTTOM|MHZ)) && n.value==0)}
            })));
        }
        let plan=discover(p);
        if plan!=self.boost{return Ok(false);}
        let mut checks=Vec::new();
        for &(k,want) in &plan.entries {
            let Ok(n)=k.read(p) else{return Ok(false)};
            if !plan.valid(k,n.value,want) || self.blocked.contains(&k) {return Ok(false);}
            if !self.boost_window.baseline.is_empty() && !self.boost_window.baseline.contains(&(k,n)) {return Ok(false);}
            let goal=if n.value==0 && matches!(k,Key::Boost(HZ|CORE|FREQ|BOTTOM|MHZ)){0}else{want};
            checks.push((k,n,goal));
        }
        // Before the first change also recheck timer/power constraints and
        // the complete baseline. Later checks must not reject our own changes.
        let baseline=self.boost_window.baseline.clone();
        let mut first=true;
        for &(k,n,goal) in &checks {
            if k.read(p).ok()!=Some(n) {return Ok(false);}
            if n.value==goal {continue;}
            if !self.set(p,k,goal,&||permit() && k.read(p).ok()==Some(n) && discover(p)==plan
                && (!first || baseline.is_empty() || (plan.snapshot(p).as_ref()==Some(&baseline)
                    && !plan.pulse(p,&baseline))) && (first || plan.source!="ged" || !plan.pulse(p,&[])))? {return Ok(false);}
            first=false;
        }
        self.boost_applied=checks.iter().all(|&(k,n,value)|k.read(p).ok()==Some(Node{value,..n}));
        Ok(self.boost_applied)
    }
    pub(super) fn step_boost(&mut self,p:&Paths,enabled:bool,permit:&impl Fn()->bool)->io::Result<()> {
        if !enabled {
            if self.boost_applied || self.gpu_state=="active" {self.drop_boost(p)?;}
            self.gpu_state="off";return Ok(());
        }
        if self.engage(p,permit)? {self.gpu_state="active";} else {
            self.boost_blocked=true;self.gpu_state="blocked";self.drop_boost(p)?;
        }
        Ok(())
    }
}

// A gesture may raise a floor without a change to the default level. Never
// capture that pulse as a restoration baseline. Check existing observations
// at ordinary patrols only. This state is never persisted or used to restore.
#[derive(Default)]
pub(super) struct Window {
    last: Vec<(Key,Node)>,
    baseline: Vec<(Key,Node)>,
    since: i64,
    at: i64,
    next: i64,
    yielded: bool,
    changes: u8,
    new_context:bool,
}
impl Window {
    pub(super) fn boundary(&mut self){
        self.last.clear();self.since=0;self.at=0;
    }
    pub(super) fn clear(&mut self) { *self=Self::default(); }
    fn stable(&mut self,now:i64,values:&[(Key,Node)])->bool {
        if now<=0 || self.at<=0 || now<=self.at || now-self.at>5000 || self.last!=values {
            self.since=now;self.at=now;self.last.clear();self.last.extend_from_slice(values);
            return false;
        }
        self.at=now;
        now-self.since>=350
    }
}

impl Plan {
    fn snapshot(&self,p:&Paths)->Option<Vec<(Key,Node)>> {
        self.entries.iter().map(|&(k,want)|{
            let n=k.read(p).ok()?;
            self.valid(k,n.value,want).then_some((k,n))
        }).collect()
    }
    fn pulse(&self,p:&Paths,values:&[(Key,Node)])->bool {
        let value=|i|values.iter().find(|v|v.0==Key::Boost(i)).map(|v|v.1.value);
        if self.source=="kgsl" {
            if let Some(level)=value(LEVEL) {
                // Indices run from fastest to slowest. Do not turn a temporary
                // minimum above default or above Max into a long-lived request.
                if value(DEFAULT).is_some_and(|default|level<default){return true;}
                let expected=self.levels[level as usize];
                if let Some(raw)=text(p,BOOST[MHZ]) {
                    if num(&raw)!=Some(expected/1_000_000) {return true;}
                }
                if let Some(max)=text(p,"sys/class/kgsl/kgsl-3d0/max_gpuclk").as_deref().and_then(num) {
                    if max>0 && expected>max {return true;}
                }
            }
        } else if self.source=="devfreq" {
            if let Some((Key::Boost(i),n))=values.first() {
                let max=BOOST[*i].replace("min_freq","max_freq");
                if text(p,&max).as_deref().and_then(num).is_some_and(|v|v>0 && n.value>v){return true;}
            }
        } else if self.source=="ged" {
            // PowerHAL owns its own temporary lower bound. Observe; do not
            // write its index, change its timer or apply an upbound instead.
            let path="proc/gpufreqv2/gpufreq_status";
            if p.root.join(path).try_exists().unwrap_or(true) {
                let Some(status)=text(p,path) else {return true;};
                let mut rows=status.lines().filter_map(|l|l.trim().strip_prefix("[PPM Floor]"));
                if let Some(line)=rows.next(){
                    if rows.next().is_some(){return true;}
                    let get=|k:&str|{
                        let mut values=line.split(',').filter_map(|s|s.split_once(':')).filter(|(key,_)|key.trim()==k);
                        let v=num(values.next()?.1)?;
                        values.next().is_none().then_some(v)
                    };
                    let Some(idx)=get("LimitIndex") else{return true;};
                    if idx as usize>=self.levels.len(){return true;}
                    if idx as usize+1<self.levels.len() {
                        let Some(id)=get("Limiter") else{return true;};
                        let Some(limits)=text(p,"proc/gpufreqv2/limit_table") else{return true;};
                        let mut names=limits.lines().map(str::split_ascii_whitespace)
                            .filter(|row|row.clone().next().and_then(num)==Some(id));
                        let name=names.next().and_then(|mut row|row.nth(1));
                        if names.next().is_some() || !matches!(name,Some("APIBOOST"|"FPSGO")){return true;}
                    }
                }
            }
        }
        false
    }
}

impl Controls {
    pub(crate) fn boost_boundary(&mut self){self.boost_window.boundary();self.boost_window.new_context=true;}
    pub(crate) fn boost_tick(&mut self,p:&Paths,enabled:bool,now:i64,permit:&impl Fn()->bool)->io::Result<()> {
        if !enabled {
            if self.boost_window.at!=0 || self.boost_window.yielded {self.boost_window.clear();}
            return self.step_boost(p,false,permit);
        }
        if self.boost.entries.is_empty() || self.boost_blocked {
            self.gpu_state="blocked";return Ok(());
        }
        if self.boost_applied {
            // Never undo over an external writer. Return peers we still own.
            // A voluntary return to the original state may be re-evaluated;
            // a different floor never becomes the new baseline by timeout.
            if now>=self.boost_check {
                self.boost_check=now.saturating_add(3000);
                if discover(p)!=self.boost {
                    self.boost_blocked=true;self.gpu_state="blocked";self.drop_boost(p)?;return Ok(());
                }
            }
            if self.boost_window.baseline.is_empty() || self.boost_window.baseline.iter().any(|&(k,n)| {
                let expected=self.owned.get(&k).map_or(n.value,|r|r.want);
                k.read(p).ok()!=Some(Node{value:expected,..n})
            }) {
                self.drop_boost(p)?;
                self.boost_window.yielded=true;
                self.boost_window.new_context=false;
                self.boost_window.changes=self.boost_window.changes.saturating_add(1);
                self.boost_window.boundary();
                self.boost_window.next=now.saturating_add(1500);
                self.gpu_state="yielded";return Ok(());
            }
            self.gpu_state="active";
            return Ok(());
        }
        if self.boost_window.yielded && (now<self.boost_window.next || self.boost_window.changes>=2 || !self.boost_window.new_context) {
            self.gpu_state="yielded";return Ok(());
        }
        let Some(values)=self.boost.snapshot(p) else {
            self.boost_window.boundary();self.gpu_state="blocked";return Ok(());
        };
        if self.boost_window.yielded && self.boost_window.baseline!=values {
            self.boost_window.boundary();self.gpu_state="yielded";return Ok(());
        }
        if self.boost.pulse(p,&values) {
            self.boost_window.boundary();self.gpu_state="transient";return Ok(());
        }
        if !self.boost_window.stable(now,&values) {
            self.gpu_state="checking";return Ok(());
        }
        // An external value that reverted to the exact original identity and
        // value may clear only that node's refusal, never other control groups.
        if self.boost_window.yielded {
            for &(k,_) in &values {self.blocked.remove(&k);}
        }
        self.boost_check=now.saturating_add(3000);
        self.boost_window.baseline=values;
        self.boost_window.yielded=false;
        self.boost_window.new_context=false;
        self.step_boost(p,true,permit)
    }
}
