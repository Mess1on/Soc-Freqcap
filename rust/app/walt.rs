// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Soc-specific WALT CAP controller. No governor changes, chmod or per-slot sysctl writes.
use std::{ffi::{CStr,c_char},fs::{self,OpenOptions},io::{self,Read,Write},
    os::unix::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt}},path::Path};
const NOFOLLOW:i32=0x20000;
const LIMIT:usize=4;
// Only the CI static test library can access fixture paths. No environment
// override in either daemon (Android or Linux replay).
#[cfg(all(target_os="linux",not(feature="daemon")))]
const PATHS:(&str,&str,&str)=("/data/local/tmp/sf-cap-test/walt-vector",
    "/data/local/tmp/sf-cap-test/ta-cpu","/data/local/tmp/sf-cap-test/boot-id");
#[cfg(not(all(target_os="linux",not(feature="daemon"))))]
const PATHS:(&str,&str,&str)=("/proc/sys/walt/sched_high_perf_cluster_freq_cap",
    "/sys/devices/system/cpu","/proc/sys/kernel/random/boot_id");
#[derive(Clone,Copy,Default,PartialEq,Debug)]
#[repr(C)]
struct Cluster {id:i32, target:i32, dev:u64, ino:u64}
fn invalid()->io::Error {io::ErrorKind::InvalidData.into()}
fn text(path:&Path,limit:u64)->io::Result<String>{
    let mut input=String::new();
    let f=OpenOptions::new().read(true).custom_flags(NOFOLLOW).open(path)?;
    f.take(limit).read_to_string(&mut input)?;
    if input.len() as u64==limit || input.contains('\0'){return Err(invalid());}
    Ok(input)
}
fn number(s:&str)->io::Result<i32>{
    if s.is_empty() || !s.bytes().all(|b|b.is_ascii_digit()){return Err(invalid());}
    s.parse().map_err(|_|invalid())
}
fn one(path:&Path)->io::Result<i32>{number(text(path,64)?.trim_ascii())}
fn vector(node:&Path)->io::Result<Vec<i32>>{
    let v=text(node,256)?.split_ascii_whitespace().map(number).collect::<io::Result<Vec<_>>>()?;
    if !(1..=LIMIT).contains(&v.len()){return Err(invalid());}
    Ok(v)
}
fn mask(s:&str)->io::Result<u64>{
    let mut bits=0_u64;
    for group in s.split(','){
        if group.trim_ascii().is_empty(){return Err(invalid());}
        for range in group.split_ascii_whitespace(){
            let (lo,hi)=range.split_once('-').unwrap_or((range,range));
            let (lo,hi)=(number(lo)?,number(hi)?);
            if lo>hi || hi>=64{return Err(invalid());}
            for i in lo..=hi {let bit=1_u64<<i;if bits&bit!=0{return Err(invalid());}bits|=bit;}
        }
    }
    if bits==0 {return Err(invalid());}Ok(bits)
}
fn ordered(cpu:&Path,rows:&[Cluster])->io::Result<Vec<Cluster>>{
    let possible=mask(&text(&cpu.join("possible"),512)?)?;
    let mut seen=0;
    let mut order=Vec::new();let mut ids=Vec::new();
    for &row in rows {
        if row.id<0 || row.id>=64 {return Err(invalid());}
        let pol=cpu.join(format!("cpufreq/policy{}",row.id));
        let members=mask(&text(&pol.join("related_cpus"),512)?)?;
        if members&seen!=0 || members&!possible!=0 {return Err(invalid());}
        seen|=members;
        let first=members.trailing_zeros();
        let cluster=|i|one(&cpu.join(format!("cpu{i}/topology/cluster_id")));
        let id=cluster(first)?;
        if ids.contains(&id){return Err(invalid());}ids.push(id);
        for i in first+1..64 {if members&(1_u64<<i)!=0 && cluster(i)?!=id{return Err(invalid());}}
        let capacity=one(&cpu.join(format!("cpu{first}/cpu_capacity")))?;
        if capacity==0{return Err(invalid());}
        order.push((capacity,first,row));
    }
    if seen!=possible{return Err(invalid());}
    order.sort_unstable_by_key(|&(capacity,first,_)|(capacity,first));
    // Four distinct capacity tiers on Qualcomm use the second-highest internal slot first.
    if order.len()==4 && order[1].0!=order[2].0 {order.swap(1,2);}
    Ok(order.into_iter().map(|(_,_,row)|row).collect())
}
fn verified(cpu:&Path,c:Cluster)->bool {
    if c.target<=0 || c.target>10_000_000 || c.ino==0{return false;}
    let p=cpu.join(format!("cpufreq/policy{}",c.id));
    let max=p.join("scaling_max_freq");
    let Ok(m)=fs::symlink_metadata(&max) else{return false;};
    m.is_file() && m.mode()&0o222!=0 && m.dev()==c.dev && m.ino()==c.ino &&
    text(&p.join("scaling_governor"),64).is_ok_and(|s|s.trim_ascii()=="walt") &&
    one(&p.join("cpuinfo_min_freq")).is_ok_and(|v|v>0 && v<c.target) &&
    one(&p.join("scaling_min_freq")).is_ok_and(|v|v>0 && v<c.target) &&
    one(&max).ok()==Some(c.target)
}

#[derive(Clone,Copy,Default,Debug,PartialEq)]
struct Slot {before:i32, held:i32, intent:i32, yielded:i32}
fn save(path:&Path,boot:&str,node_dev:u64,rows:&[Slot])->io::Result<()> {
    if rows.iter().all(|r|*r==Slot::default()) {
        return match fs::remove_file(path){Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(()),r=>r};
    }
    let tmp=path.with_extension(format!("next.{}",std::process::id()));
    let mut out=OpenOptions::new().create_new(true).mode(0o600).write(true).open(&tmp)?;
    let result=(|| {
        // procfs/sysctl inode numbers are recreated while the path remains the
        // same.  Boot, filesystem device and vector length are the durable
        // identity; the opened node is still checked before every transaction.
        writeln!(out,"soc-walt-2 {boot} {node_dev} {}",rows.len())?;
        for s in rows {writeln!(out,"{} {} {} {}",s.before,s.held,s.intent,s.yielded)?;}
        out.sync_all()?;fs::rename(&tmp,path)
    })();
    if result.is_err(){let _=fs::remove_file(tmp);}result
}

fn load(path:&Path,boot:&str,node_dev:u64,n:usize)->io::Result<Vec<Slot>> {
    let raw=match text(path,1024) {
        Ok(s)=>s,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(vec![Slot::default();n]),Err(e)=>return Err(e),
    };
    let mut lines=raw.strip_suffix('\n').ok_or_else(invalid)?.split('\n');
    let header=lines.next().ok_or_else(invalid)?;
    // For a v1 journal validate the old inode syntax, but not its value.
    // Slot::observe still has to corroborate ownership against live values.
    if header!=format!("soc-walt-2 {boot} {node_dev} {n}") {
        let ino=header.strip_prefix(&format!("soc-walt-1 {boot} {node_dev} "))
            .and_then(|s|s.strip_suffix(&format!(" {n}"))).ok_or_else(invalid)?;
        if !ino.bytes().all(|c|c.is_ascii_digit()) || !ino.parse::<u64>().is_ok_and(|v|v>0) {
            return Err(invalid());
        }
    }
    let mut rows=Vec::new();
    for line in lines {
        let v=line.split(' ').map(number).collect::<io::Result<Vec<_>>>()?;
        if v.len()!=4 || (v[1]!=0 && v[1]>=v[0]) || v[2]>v[0] || v[3]>1 || (v[3]==1 && (v[0]!=0||v[1]!=0||v[2]!=0)) {return Err(invalid());}
        rows.push(Slot{before:v[0],held:v[1],intent:v[2],yielded:v[3]});
    }
    if rows.len()!=n{return Err(invalid());} Ok(rows)
}
impl Slot {
    fn observe(&mut self,actual:i32){
        if self.intent!=0 && actual==self.intent {
            self.held=if actual==self.before {0} else {actual};
        } else if self.held!=0 && actual!=self.held || self.held==0 && self.intent!=0 && actual!=self.before {
            *self=Self{yielded:1,..Self::default()};
        }
        self.intent=0;
        if self.held==0{self.before=0;}
    }
    fn request(&mut self,actual:i32,target:i32)->i32 {
        if self.yielded!=0 || actual==0 {return actual;}
        let original=if self.held!=0{self.before}else{actual};
        let goal=if target>0{original.min(target)}else{original};
        if goal!=actual {self.before=original;self.intent=goal;}
        goal
    }
}
struct Controller<'a>{node:&'a Path,cpu:&'a Path,journal:&'a Path,boot:&'a str}
impl Controller<'_>{
    fn sync(&self,input:&[Cluster])->io::Result<i32>{
        let release=input.is_empty();
        if release && !self.journal.try_exists()? {return Ok(0);}
        // Pin this instance across reads and pre-write checks, not across ticks.
        let pin=OpenOptions::new().read(true).custom_flags(NOFOLLOW).open(self.node)?;
        let meta=pin.metadata()?;
        if !meta.is_file() || meta.ino()==0 || meta.mode()&0o222==0 {return Err(invalid());}
        if self.node.starts_with("/proc") && (meta.uid()!=0 || meta.dev()!=fs::metadata("/proc")?.dev()) {
            return Err(invalid());
        }
        let id=(meta.dev(),meta.ino());
        let current=vector(self.node)?;
        let mut slots=load(self.journal,self.boot,id.0,current.len())?;
        let original=slots.clone();
        let targets=if release {vec![Cluster::default();current.len()]} else {
            if current.len()!=input.len(){return Err(invalid());}
            ordered(self.cpu,input)?
        };
        let mut next=current.clone();
        for (i,s) in slots.iter_mut().enumerate(){
            s.observe(current[i]);
            if release {s.yielded=0;}
            let target=if verified(self.cpu,targets[i]){targets[i].target}else{0};
            next[i]=s.request(current[i],target);
        }
        if next!=current {
            let mut fd=OpenOptions::new().write(true).custom_flags(NOFOLLOW).open(self.node)?;
            let info=fd.metadata()?;
            if (info.dev(),info.ino())!=id || info.mode()&0o222==0{return Err(invalid());}
            let prior=slots.clone();
            save(self.journal,self.boot,id.0,&slots)?;
            let matches=||->io::Result<bool>{
                let live=fs::symlink_metadata(self.node)?;
                if !live.is_file() || (live.dev(),live.ino())!=id || live.mode()!=info.mode() || live.uid()!=info.uid() || live.gid()!=info.gid(){return Ok(false);}
                for (i,&row) in targets.iter().enumerate(){
                    if next[i]!=current[i] && slots[i].intent!=slots[i].before && !verified(self.cpu,row){return Ok(false);}
                }
                Ok(vector(self.node)?==current)
            };
            if !matches().unwrap_or(false){
                slots=prior;
                for (s,&v) in slots.iter_mut().zip(&current){s.observe(v);}
                save(self.journal,self.boot,id.0,&slots)?;return Err(invalid());
            }
            let mut data=String::new();
            for v in &next {data.push_str(&format!("{v:10} "));}
            data.pop(); data.push('\n');
            let wrote=fd.write(data.as_bytes());drop(fd);
            if !matches!(wrote,Ok(n) if n==data.len()){
                // A failed write cannot confer ownership of an identical outside value.
                save(self.journal,self.boot,id.0,&original)?;return Err(invalid());
            }
            let after=vector(self.node)?;
            if after.len()!=current.len(){return Err(invalid());}
            for (s,&v) in slots.iter_mut().zip(&after){s.observe(v);}
            save(self.journal,self.boot,id.0,&slots)?;
            if after!=next {return Err(invalid());}
        } else if original!=slots {save(self.journal,self.boot,id.0,&slots)?;}
        Ok(slots.iter().filter(|s|s.held!=0).count() as i32)
    }
}

#[no_mangle]
unsafe extern "C" fn rs_walt_cap(path:*const c_char,rows:*const Cluster,n:i32)->i32 {
    if path.is_null() || !(0..=4).contains(&n) || (rows.is_null() && n!=0){return -1;}
    // SAFETY: journal path is a fixed string from the build adapter. Nonzero n
    // denotes this many initialized, immutable rows on the same calling thread.
    let journal=Path::new(std::ffi::OsStr::from_bytes(unsafe{CStr::from_ptr(path)}.to_bytes()));
    let input=if n==0 {&[]}else{unsafe{std::slice::from_raw_parts(rows,n as usize)}};
    if n==0 && !journal.exists(){return 0;}
    let (node,cpu,id)=PATHS;
    let Ok(boot)=text(Path::new(id),64) else{return -1;};
    let boot=boot.trim_ascii();
    if boot.len()!=36 || !boot.bytes().enumerate().all(|(i,c)|match i {
        8|13|18|23=>c==b'-', _=>c.is_ascii_hexdigit(),
    }){return -1;}
    Controller{node:Path::new(node),cpu:Path::new(cpu),journal,boot}.sync(input).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(root:&Path,id:i32,cap:i32,score:i32)->io::Result<Cluster>{
        let p=root.join(format!("cpufreq/policy{id}"));
        let core=root.join(format!("cpu{id}"));
        fs::create_dir_all(&p)?;fs::create_dir_all(core.join("topology"))?;
        fs::write(p.join("related_cpus"),id.to_string())?;
        fs::write(core.join("cpu_capacity"),score.to_string())?;
        fs::write(core.join("topology/cluster_id"),id.to_string())?;
        fs::write(p.join("scaling_governor"),"walt\n")?;
        fs::write(p.join("cpuinfo_min_freq"),"300000")?;
        fs::write(p.join("scaling_min_freq"),"500000")?;
        let node=p.join("scaling_max_freq");fs::write(&node,cap.to_string())?;
        let m=fs::metadata(node)?;
        Ok(Cluster{id,target:cap,dev:m.dev(),ino:m.ino()})
    }
    #[test]
    fn mirror_only_confirmed_and_handback()->io::Result<()> {
        let root=std::env::temp_dir().join(format!("sf-walt-{}",std::process::id()));
        fs::create_dir(&root)?;
        let n=root.join("cap");let j=root.join("journal");
        let c=Controller{node:&n,cpu:&root,journal:&j,boot:"same-boot"};
        let pair=[fixture(&root,6,2700000,1024)?,fixture(&root,0,1500000,670)?];
        fs::write(root.join("possible"),"0,6")?;
        fs::write(&n,"2147483647 2147483647\n")?;
        let mode=fs::metadata(&n)?.mode();
        assert_eq!(c.sync(&pair)?,2); assert_eq!(vector(&n)?,[1500000,2700000]);
        assert_eq!(c.sync(&pair)?,2);
        // procfs-style node recreation keeps the same boot/device but changes
        // the inode; the durable WALT ledger must remain usable.
        let old_node=root.join("cap.old");
        fs::rename(&n,&old_node)?;
        fs::write(&n,"1500000 2700000\n")?;
        assert_eq!(c.sync(&pair)?,2);
        let mut drift=pair; drift[0].target=2100000;
        // The CPU ceiling transaction has already committed before WALT is
        // mirrored; verified() must therefore see the new policy value.
        fs::write(root.join("cpufreq/policy6/scaling_max_freq"),"2100000")?;
        assert_eq!(c.sync(&drift)?,2);
        // Input order [6,0] is not WALT order [0,6].
        assert_eq!(vector(&n)?,[1500000,2100000]);
        let wrong_boot=Controller{boot:"other",..c};
        assert!(wrong_boot.sync(&[]).is_err());
        fs::write(&n,"    700000    2100000\n")?;
        assert_eq!(c.sync(&drift)?,1);assert_eq!(c.sync(&[])?,0);
        assert_eq!(vector(&n)?,[700000,2147483647]);assert!(!j.exists());
        fs::write(root.join("cpufreq/policy6/scaling_governor"),"schedutil")?;
        assert_eq!(c.sync(&pair)?,0);assert!(!j.exists());
        fs::write(&n,"2147483647 2147483647\n")?;
        let mut missed=pair;missed[1].target-=1;
        assert_eq!(c.sync(&missed)?,0);assert_eq!(c.sync(&pair)?,1);
        assert_eq!(vector(&n)?,[1500000,2147483647]);
        assert_eq!(c.sync(&[])?,0);assert_eq!(fs::metadata(&n)?.mode(),mode);
        fs::write(&n,"1")?;assert!(c.sync(&pair).is_err());assert_eq!(vector(&n)?,[1]);
        fs::write(&n,"1 2x\n")?;assert!(c.sync(&pair).is_err());
        fs::write(root.join("possible"),"0 1 2 6")?;
        let rows=ordered(&root,&[pair[0],fixture(&root,2,1900000,800)?,pair[1],fixture(&root,1,1600000,700)?])?;
        assert_eq!(rows.iter().map(|r|r.id).collect::<Vec<_>>(),[0,2,1,6]);
        assert!(ordered(&root,&pair).is_err());
        fs::remove_dir_all(root)
    }
    #[test]
    fn legacy_handoff_with_external_lower_slot()->io::Result<()> {
        let root=std::env::temp_dir().join(format!("sf-v1-{}",std::process::id()));
        fs::create_dir(&root)?;
        let n=root.join("cap");let j=root.join("journal");
        let c=Controller{node:&n,cpu:&root,journal:&j,boot:"same"};
        fs::write(&n,"1996800\t2438400\n")?;
        let dev=fs::metadata(&n)?.dev();
        let cells="2147483647 2227200 0 0\n2147483647 2438400 0 0\n";
        for hdr in [format!("same {dev} bad 2"),format!("other {dev} 123 2"),
            format!("same {} 123 2",dev+1),format!("same {dev} 123 3")] {
            fs::write(&j,format!("soc-walt-1 {hdr}\n{cells}"))?;
            assert!(c.sync(&[]).is_err());assert_eq!(vector(&n)?,[1996800,2438400]);
        }
        fs::write(&j,format!("soc-walt-1 same {dev} 265397 2\n{cells}"))?;
        assert_eq!(c.sync(&[])?,0);assert_eq!(vector(&n)?,[1996800,i32::MAX]);
        assert!(!j.exists());fs::remove_dir_all(root)
    }
    #[test]
    fn topology_and_pending(){
        assert_eq!(mask("0-3, 6 7\n").ok(),Some(207));
        for broken in ["0,0","1-0","64","0,","-1","0,,1"] { assert!(mask(broken).is_err()); }
        let mut s=Slot{before:3000,held:2000,intent:1900,yielded:0};
        s.observe(1900);assert_eq!(s.held,1900);assert_eq!(s.request(1900,0),3000);
        s.observe(1700);assert_eq!(s.held,0);assert_eq!(s.request(1700,1600),1700);
    }
}
