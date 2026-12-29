// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::{mono_ms, read_small, single, Paths};
use std::fmt::Write as _;
use std::fs::{self,File,OpenOptions};
use std::io::{self,Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const MAX:usize=16;
#[derive(Default, Clone, Copy, Debug)]
pub struct Topology {
    pub cpu:usize, pub policy:i32,pub tier:usize,pub max:i64,pub min:i64,
}
fn read(p:&Path,cap:usize)->String {
    String::from_utf8_lossy(&read_small(p,cap).unwrap_or_default()).into_owned()
}
fn num(base:&Path,leaf:&str)->i64 {
    let b=single(&base.join(leaf),63);
    let n=b.iter().take_while(|v|v.is_ascii_digit()).count();
    std::str::from_utf8(&b[..n]).ok().and_then(|s|s.parse().ok()).unwrap_or(-1)
}
fn policy(p:&Path)->i32 {
    fs::read_link(p).ok().and_then(|s|s.file_name()?.to_str()?.strip_prefix("policy")?.parse().ok()).unwrap_or(-1)
}
pub fn topology(paths:&Paths)->Vec<Topology>{
    let list=read(&paths.data.join("run/topology.saved"),4096);
    list.lines().filter_map(|s|{
        let mut f=s.split_ascii_whitespace();if f.next()? != "c" {return None;}
        let cpu=f.next()?.parse().ok()?;
        let policy=f.next()?.parse().ok()?;
        let tier=f.next()?.parse().ok()?;
        let max=f.next()?.parse().ok()?;
        let min=f.next()?.parse().ok()?;
        (cpu<MAX && tier<4).then_some(Topology{cpu,policy,tier,max,min})
    }).take(MAX).collect()
}
#[derive(Default,Clone,Copy,Debug,PartialEq,Eq)]
struct Hist { prev:Option<(i64,i64)>, n:usize, freq:[i64;5], load:[i64;5] }
pub type Load = fn(i64,i64,i64,i64)->i32;
#[cfg(test)]
fn percentage((total,idle):(i64,i64),(pt,pi):(i64,i64))->i64 {
    i64::from(crate::load::core_load_pct(total,idle,pt,pi))
}
impl Hist {
    fn push(&mut self,hz:i64,load:i64){
        if self.n==0{self.freq.fill(hz);self.load.fill(load);self.n=5;return;}
        let n=self.n.min(4);self.freq.copy_within(1..=n,0);self.load.copy_within(1..=n,0);
        self.freq[n]=hz;self.load[n]=load;self.n=(self.n+1).min(5);
    }
    fn range(&self,current:i64)->(i64,i64){
        let stream=self.freq[..self.n].iter().copied().filter(|n|*n>0);
        let fallback=current.max(0);
        (stream.clone().min().unwrap_or(fallback),stream.max().unwrap_or(fallback))
    }
}
fn ticks(raw:&str)->[Option<(i64,i64)>;MAX]{
    let mut rows=[None;MAX];
    for line in raw.lines(){
        let Some(v)=line.strip_prefix("cpu") else {continue;};
        if !v.as_bytes().first().is_some_and(u8::is_ascii_digit){continue;}
        let mut parts=v.split_ascii_whitespace();
        let Some(id)=parts.next().and_then(|s|s.parse::<usize>().ok()).filter(|v|*v<MAX) else {continue;};
        let fields=parts.take(8).map_while(|s|s.parse::<i64>().ok()).collect::<Vec<_>>();
        if fields.len()<4{continue;}
        if let Some(total)=fields.iter().try_fold(0_i64, |v,f|v.checked_add(*f)){
            rows[id]=Some((total,fields[3].saturating_add(fields.get(4).copied().unwrap_or(0))));
        }
    }
    rows
}
fn five(line:&str,key:&str)->Option<[i64;5]> {
    let fields=line.strip_prefix(key)?.split_ascii_whitespace().take(5)
        .map(str::parse::<i64>).collect::<Result<Vec<_>,_>>().ok()?;
    fields.try_into().ok()
}
fn decode(raw:&str,now:i64)->[Hist;MAX] {
    let mut rows=[Hist::default();MAX];let mut lines=raw.lines();
    let Some(ts)=lines.next().and_then(|v|v.strip_prefix("v3 ")?.parse::<i64>().ok())else{return rows};
    if ts<=0 || now<ts || now-ts>10000 {return rows;}
    while let Some(line)=lines.next(){
        let Some(line)=line.strip_prefix("C ")else{continue;};
        let v:Vec<_>=line.split_ascii_whitespace().take(5).map_while(|s|s.parse::<i64>().ok()).collect();
        if v.len()!=5 || !(0..MAX as i64).contains(&v[0]){continue;}
        let h=&mut rows[v[0] as usize];*h=Hist{prev:(v[1]!=0).then_some((v[2],v[3])),..Hist::default()};
        let Some(freq)=lines.next().and_then(|s|five(s,"F "))else{continue;};
        let Some(load)=lines.next().and_then(|s|five(s,"L "))else{continue;};
        h.freq=freq;h.load=load;h.n=v[4].clamp(0,5) as usize;
    }
    rows
}
fn csv(s:&[i64])->String {s.iter().map(i64::to_string).collect::<Vec<_>>().join(",")}
fn encode(rows:&[Hist;MAX],now:i64)->String {
    let mut b=format!("v3 {now}\n");
    for (cpu,h) in rows.iter().enumerate(){
        if h.n==0 && h.prev.is_none(){continue;}
        let (t,i)=h.prev.unwrap_or_default();
        let _=writeln!(b,"C {cpu} {} {t} {i} {}",u8::from(h.prev.is_some()),h.n);
        for (tag,row) in [("F",h.freq),("L",h.load)] {
            let _=writeln!(b,"{tag} {} {} {} {} {}",row[0],row[1],row[2],row[3],row[4]);
        }
    }
    b
}
fn locked(p:&Paths)->Option<File>{
    let file=OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .mode(0o644).custom_flags(libc::O_CLOEXEC|libc::O_NOFOLLOW|libc::O_NONBLOCK)
        .open(p.runtime.join("cores.lock")).ok()?;
    if !file.metadata().ok()?.is_file() {return None;}
    file.lock().ok()?;
    Some(file)
}
fn write_state(p:&Paths,rows:&[Hist;MAX])->io::Result<()> {
    let temp=p.runtime.join(format!("cores.state.tmp.{}",std::process::id()));
    let mut f=OpenOptions::new().write(true).create_new(true).mode(0o644).open(&temp)?;
    let result=f.write_all(encode(rows,mono_ms()).as_bytes()).and_then(|_|fs::rename(&temp,p.runtime.join("cores.state")));
    if result.is_err(){let _=fs::remove_file(&temp);}
    result
}
/// A plain `export` reads the existing window; only `cores` advances it.
pub fn report(p:&Paths, update:bool)->String {
    report_with(p, update, crate::load::core_load_pct)
}
pub fn report_with(p:&Paths, update:bool, load_fn:Load)->String {
    render(p, update, load_fn, locked(p))
}
/// App status only observes the atomically published window. Do not create
/// cores.lock or wait for a writer. The standalone CLI keeps its old locking.
pub(crate) fn snapshot(p:&Paths)->String {
    render(p, false, crate::load::core_load_pct, None)
}
fn render(p:&Paths, update:bool, load_fn:Load, lock:Option<File>)->String {
    let mut rows=decode(&read(&p.runtime.join("cores.state"),65536),mono_ms());
    let mut list=topology(p);let cached=!list.is_empty();
    if !cached {
        for cpu in 0..MAX {
            let dir=p.cpus().join(format!("cpu{cpu}/cpufreq"));
            if num(&dir,"cpuinfo_max_freq")>0 {list.push(Topology{cpu,policy:-1,..Topology::default()});}
        }
    }
    let samples=if update { ticks(&read(&p.root.join("proc/stat"),1024*1024)) } else {[None;MAX]};
    let have=samples.iter().any(Option::is_some);
    let mut b=format!("ncores={}\n",list.len());
    let mut ids=Vec::with_capacity(list.len());
    for entry in &list {
        let id=entry.cpu;ids.push(id as i64);
        let base=p.cpus().join(format!("cpu{id}"));let dir=base.join("cpufreq");
        let mut max=num(&dir,"cpuinfo_max_freq");let live=max>0;
        let mut cur=if live {num(&dir,"scaling_cur_freq")}else{-1};
        if live && cur<=0{cur=num(&dir,"cpuinfo_cur_freq");}
        if max<=0 && cached{max=entry.max;}
        let mut min=if live{num(&dir,"cpuinfo_min_freq")}else{-1};
        if min<=0 && cached{min=entry.min;}
        let mut target=if live{num(&dir,"scaling_max_freq")}else{-1};
        if target<=0{target=max;}
        let mut pol=policy(&dir);if pol<0 {pol=entry.policy;}
        let online=if base.join("online").exists(){num(&base,"online")==1}else{live || !cached};
        let _=writeln!(b,"corehz_{id}={}\ncoremax_{id}={}\ncoremin_{id}={}\ncoretgt_{id}={}\ncorepol_{id}={pol}\ncoreonline_{id}={}",cur.max(0),max.max(0),min.max(0),target.max(0),u8::from(online));
        let h=&mut rows[id];
        let load=if update {
            let sample=samples[id].unwrap_or_default();
            let v=h.prev.filter(|_|have).map_or(0,|old|i64::from(load_fn(sample.0,sample.1,old.0,old.1)));
            h.push(cur,v);if have {h.prev=Some(sample);}v
        }else{h.load[..h.n].last().copied().unwrap_or_default()};
        let (lo,hi)=h.range(cur);
        let _=writeln!(b,"coreload_{id}={load}\ncorefreqs_{id}={}\ncoreloads_{id}={}\ncoreobsmin_{id}={lo}\ncoreobsmax_{id}={hi}",csv(&h.freq[..h.n]),csv(&h.load[..h.n]));
    }
    let _=writeln!(b,"coredet={}",csv(&ids));
    if update && !list.is_empty() && lock.is_some(){let _=write_state(p,&rows);}
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_and_expiration(){
        let mut a=[Hist::default();MAX];let h=&mut a[6];h.push(800,22);
        assert_eq!(h.freq,[800;5]);h.push(1200,44);assert_eq!(h.range(500),(800,1200));
        h.prev=Some((1800,1400));let t=encode(&a,1000);
        assert_eq!(decode(&t,11000),a);assert_eq!(decode(&t,11001),[Hist::default();MAX]);
        assert_eq!(decode(&t,900),[Hist::default();MAX]);
    }
    #[test]
    fn stat_counts_and_invalid_samples(){
        let r=ticks("cpu 1 2 3 4 5\ncpu6 30 10 10 45 5 1 2 3 12 13\ncpu17 1 2 3 4\n");
        assert_eq!(r[6],Some((106,50)));assert_eq!(percentage((106,50),(6,10)),60);
        assert_eq!(percentage((1,0),(1,0)),0);assert_eq!(percentage((25,9),(10,10)),0);
    }
}
