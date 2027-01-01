// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Additional evidence for a stationary CPUFreq store vote. The ordinary
//! single-row parser still expires at 60 s. Do not treat a matching effective
//! Max, stale dump or truncated request number as an ownership receipt.
use super::{decimal, Evidence, Policy, HEADER};
use std::collections::BTreeMap;

#[derive(Default)]
struct Vote {
    domain: i64,
    count: usize,
    store: bool,
    latest: i64,
    value: i64,
    times: [i64; 25],
    pid: i64,
    max: bool,
}
impl Vote {
    fn newest(&self) -> bool {
        let times=&self.times[..self.count];
        // Reject ambiguous latest timestamps and impossible ring order.
        let n=times.windows(2).filter(|w| w[0]>w[1]).count();
        (n==0 || (n==1 && self.count==25 && times[24]<times[0]))
            && times.iter().filter(|&&t|t==self.latest).count()==1
    }
}

pub(super) fn live(text:&str,p:&Policy,cluster:i64,current:i64,now:i64)->Option<Evidence>{
    if !text.ends_with('\n') || !(0..16).contains(&cluster) || now<=60_000
        || p.frequencies.first()!=Some(&p.hw_min) || p.frequencies.last()!=Some(&p.hw_max)
        || !p.boost.is_empty() || !p.frequencies.contains(&current) || current>=p.hw_max {return None;}
    let mut lines=text.lines();
    let count=decimal(lines.next()?.strip_prefix("cnt, ")?).ok()?;
    if !(2..=256).contains(&count) || lines.next()?!=HEADER{return None;}
    let mut rows=BTreeMap::<i64,Vote>::new();
    let mut last=None;
    for (i,line) in lines.enumerate(){
        if i>=2048 || line.len()>510 {return None;}
        let mut cols=["";13];let mut it=line.splitn(13,',');
        for c in &mut cols{*c=it.next()?.trim();}
        let num=|i:usize|decimal(cols[i]).ok();
        let (key,slot,ts,cid,pid,lo,hi)=(num(0)?,num(1)?,num(2)?,num(3)?,num(4)?,num(7)?,num(8)?);
        if key>=100000 || ts==0 || ts>now || cid>=16 || slot>=25 || cols[10].is_empty()
            || cols[11].is_empty() || cols[12].is_empty() || num(9)?<cid || (lo>0)==(hi>0) {return None;}
        let store=cols[12].starts_with("freq_qos_update_request<-store_scaling_max_freq<-store<-");
        if cols[12].contains("store_scaling_max_freq")!=store || (store && (cols[10]!="init" || pid==0 || hi==0)) {return None;}
        if hi>0 && (num(5)?!=0 || num(6)?==0 || num(6)?>hi) {return None;}
        let row=rows.entry(key).or_default();
        if row.count==0 {row.domain=cid;row.pid=pid;row.store=store;row.max=hi>0;}
        else if last!=Some(key) || row.domain!=cid || row.pid!=pid || row.store!=store || row.max!=(hi>0) {return None;}
        // Some MIN rings skip cleared slots; never take those as MAX evidence.
        if hi>0 && slot!=row.count as i64 {return None;}
        if row.count>=25{return None;}
        row.times[row.count]=ts;row.count+=1;last=Some(key);
        if ts>row.latest {row.latest=ts;row.value=hi;}
        if rows.len()>count as usize{return None;}
    }
    let mut base=None;let mut live_peer=false;
    for (key,row) in rows {
        if row.domain!=cluster || !row.max {continue;}
        if !row.newest(){return None;}
        if row.store {
            if base.is_some() || row.count!=25 || row.value!=current || now-row.latest<=60_000 {return None;}
            base=Some(Evidence::Ring{cluster,request:key,latest:row.latest,pid:row.pid});
        } else {
            if row.value<=current || p.snap(row.value).is_none_or(|v|v<=current){return None;}
            live_peer |= now-row.latest<=5_000 && row.count>1;
        }
    }
    if live_peer {base} else {None}
}

// msm_allows already validated the full format and rejected duplicate CPUs.
pub(super) fn covered(text:&str,p:&Policy,current:i64)->bool {
    let mut seen=0u32;
    for s in text.split_ascii_whitespace() {
        let Some((cpu,v))=s.split_once(':') else {return false};
        let (Ok(cpu),Ok(v))=(decimal(cpu),decimal(v)) else{return false};
        if cpu>=16{return false;}
        let bit=1<<cpu;
        if p.members&bit!=0 {
            if seen&bit!=0 || v<=current || p.snap(v).is_none_or(|x|x<=current){return false;}
            seen|=bit;
        }
    }
    p.members!=0 && seen==p.members
}

#[cfg(test)]
mod tests {
    use super::*;
    fn policy()->Policy {Policy{id:0,members:3,tier:3,hw_min:384000,hw_max:3532800,opps:String::new(),frequencies:vec![384000,1996800,2400000,2745600,3532800],boost:vec![]}}
    fn dump()->String{
        let mut s=format!("cnt, 2\n{HEADER}\n");
        for i in 0..25 {
            let t=1000+(i+10)%25;
            let v=if i%2==0{2400000}else{3532800};
            s+=&format!("42, {i}, {t}, 0, 291, 0, 2400000, 0, {v}, 1, init, utc, freq_qos_update_request<-store_scaling_max_freq<-store<-sysfs_kf_write\n");
        }
        s+"43, 0, 99000, 0, 4, 0, 2100000, 0, 2100000, 1, driver, utc, freq_qos_update_request<-other\n43, 1, 99900, 0, 4, 0, 2100000, 0, 2745600, 1, driver, utc, freq_qos_update_request<-other\n"
    }
    #[test]
    fn active_store_is_not_an_age_extension(){
        let s=dump();let p=policy();
        let ok=|s:&str|live(s,&p,0,2400000,100000).is_some();
        assert!(ok(&s));assert!(live(&s,&p,0,2400000,105001).is_none());
        for bad in [s.replace("43, 1,","42, 1,"),s.replace("43, 1,","43, 2,"),s.replace("2745600","2400000"),s.replace("2745600","2410000"),s.replace("init,","other,"),s.replace("99900","99000"),s.replace("99900","100001"),s.replace("1024, 0, 291","1023, 0, 291"),s.replace("42, 1,","42, 0,"),s.replace("42, 24,","42, 22,"),s.replace("cnt, 2","cnt, 1"),format!("{s}Too many requests, stop printing\n")] {assert!(!ok(&bad));}
        assert!(!ok(s.trim_end()));assert!(live(&s,&p,1,2400000,100000).is_none());
        assert!(live(&s,&p,0,1996800,100000).is_none());
        assert!(covered("0:3532800 1:2745600",&p,2400000));
        for bad in ["0:3532800","0:3532800 1:0","0:2400000 1:3532800","0:2400001 1:3532800"] {assert!(!covered(bad,&p,2400000));}
    }
}
