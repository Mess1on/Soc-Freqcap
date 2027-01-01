// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! One private snapshot per discharge/daemon session. No periodic wakeups.
use crate::{lifecycle,read_small,Paths};
use std::{fs,io,io::Write,os::unix::fs::{DirBuilderExt,MetadataExt,OpenOptionsExt},path::{Path,PathBuf},time::{SystemTime,UNIX_EPOCH}};
const LIMIT:usize=48_256;
const KEEP:usize=20;
fn invalid()->io::Error { io::ErrorKind::InvalidData.into() }
fn wall()->u64 {SystemTime::now().duration_since(UNIX_EPOCH).map_or(0,|d|d.as_millis() as u64)}
fn valid(id:&str)->bool {id.len()==32 && id.bytes().all(|b|b.is_ascii_hexdigit() && !b.is_ascii_uppercase())}
fn dir(p:&Paths,create:bool)->io::Result<PathBuf>{
    lifecycle::runtime_identity(&p.data)?;
    let d=p.data.join("power-sessions");
    if create && !d.try_exists()? { fs::DirBuilder::new().mode(0o700).create(&d)?; }
    lifecycle::runtime_identity(&d)?;
    if d.symlink_metadata()?.mode()&0o077!=0{return Err(invalid());} Ok(d)
}
fn entries(d:&Path)->io::Result<Vec<String>>{
    let mut ids=Vec::new();
    for e in fs::read_dir(d)?.take(128){let name=e?.file_name();if let Some(s)=name.to_str().filter(|s|valid(s)){ids.push(s.to_owned());}}
    ids.sort_unstable_by(|a,b|b.cmp(a));Ok(ids)
}
fn read(d:&Path,id:&str)->io::Result<String>{
    if !valid(id){return Err(invalid());}
    let f=d.join(id);let meta=f.symlink_metadata()?;
    if !meta.is_file() || meta.nlink()!=1 || meta.uid()!=d.metadata()?.uid() || meta.mode()&0o077!=0{return Err(invalid());}
    let text=String::from_utf8(read_small(&f,LIMIT)?).map_err(|_|invalid())?;
    let header=format!("usage_id={id}");
    if !text.ends_with('\n') || !text.lines().any(|line|line==header) || text.contains('\0') || !text.lines().all(|l|l.starts_with("usage_")){return Err(invalid());}
    Ok(text)
}
// Bounded, best-effort checkpoint, without a storage sync on the patrol thread.
fn store(p:&Paths,id:&str,body:&str)->io::Result<()> {
    if !valid(id)||body.len()>LIMIT{return Err(invalid());}
    let d=dir(p,true)?;let file=d.join(id);let tmp=d.join(format!(".pending-{}",std::process::id()));
    let mut f=fs::OpenOptions::new().create_new(true).mode(0o600).write(true).custom_flags(libc::O_CLOEXEC|libc::O_NOFOLLOW).open(&tmp)?;
    if let Err(e)=f.write_all(body.as_bytes()).and_then(|_|fs::rename(&tmp,&file)){let _=fs::remove_file(tmp);return Err(e);}
    for key in entries(&d)?.into_iter().filter(|v|v!=id).skip(KEEP-1){ if read(&d,&key).is_ok(){let _=fs::remove_file(d.join(key));} }
    Ok(())
}
fn value<'a>(s:&'a str,key:&str)->Option<&'a str>{s.lines().find_map(|l|l.strip_prefix(key))}
fn current(p:&Paths)->Option<String>{
    let text=String::from_utf8(crate::api_status::usage_report(p)?).ok()?;
    Some(value(&text,"usage_id=")?.to_owned())
}
pub(crate) fn command(p:&Paths,verb:&str,key:&str)->io::Result<String>{
    if lifecycle::blocked(p)||lifecycle::upgrade_pending(p){return Err(invalid());}
    let live=current(p);
    if live.is_none() && crate::current_owner(p).is_some(){return Err(invalid());}
    if verb=="reset" {
        if !valid(key)||live.as_deref()!=Some(key){return Err(invalid());}
        lifecycle::runtime_identity(&p.runtime)?;
        let request=format!("{key}:{}",crate::service::elapsed_ms());
        lifecycle::write_atomic(&p.runtime,"usage.reset",request.as_bytes())?;
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if !p.runtime.join("usage.reset").try_exists()? && read_small(&p.runtime.join("usage.ack"),64).is_ok_and(|a|a==request.as_bytes()) && current(p).is_some_and(|id|id!=key){return Ok("ok\n".into());}
        }
        return Err(io::ErrorKind::TimedOut.into());
    }
    let d=match dir(p,false){Err(e) if e.kind()==io::ErrorKind::NotFound && verb=="list"=>return Ok(String::new()),r=>r?};
    if verb=="list" && key=="-" {
        let mut text=String::new();
        for id in entries(&d)?.into_iter().take(KEEP){
            if live.as_ref()==Some(&id){continue;}
            if let Ok(frame)=read(&d,&id){if let Some(ms)=value(&frame,"usage_span=").and_then(|s|s.parse::<u64>().ok()){
                text.push_str(&format!("{id},{ms}\n"));
            }}
        }
        return Ok(text);
    }
    if live.as_deref()==Some(key){return Err(invalid());}
    let text=read(&d,key)?;
    match verb {
        "get"=>Ok(text),
        "delete"=>{
            // A checkpoint of a live owner must never be removed as history.
            if let Some(pid)=crate::current_owner(p){
                if live.is_none() || current(p).as_deref()==Some(key) || crate::current_owner(p)!=Some(pid){return Err(invalid());}
            }
            fs::remove_file(d.join(key))?;Ok("ok\n".into())
        }
        _=>Err(invalid())
    }
}

#[derive(Default)]
pub(super) struct Session {
    id:String, next:i64, check:i64, plug:Option<i64>,
    pub(super) idle_base:Option<(i64,i64)>,
}
impl Session {
    pub(super) fn id(&self)->&str { &self.id }
    fn begin(&mut self,p:&Paths,now:i64){
        let seed=crate::stamp(&p.lock()).wrapping_add(now as u64).wrapping_add(u64::from(std::process::id()));
        self.id=format!("{:016x}{seed:016x}",wall());
        self.next=now.saturating_add(300_000);self.plug=None;self.idle_base=None;
    }
    pub(super) fn update(&mut self,p:&Paths,now:i64,plugged:bool,discharge:bool,lit:bool)->bool {
        if !plugged && !discharge {self.plug=None;}
        if self.id.is_empty(){self.begin(p,now);}
        if lit && now>=self.check {
            self.check=now.saturating_add(800);
            let request=p.runtime.join("usage.reset");
            if let Ok(bytes)=read_small(&request,64) {
                let reset=std::str::from_utf8(&bytes).ok().and_then(|s|s.split_once(':'))
                    .is_some_and(|(id,t)|id==self.id && t.parse::<i64>().is_ok_and(|ts|ts>0 && (0..=2400).contains(&now.saturating_sub(ts))));
                if reset {
                    match dir(p,false).and_then(|d|fs::remove_file(d.join(&self.id))){
                        Ok(())=>{},Err(e) if e.kind()==io::ErrorKind::NotFound=>{},Err(_)=>return false,
                    }
                    self.begin(p,now);
                    let _=lifecycle::write_atomic(&p.runtime,"usage.ack",&bytes);
                }
                let _=fs::remove_file(request);
                if reset{return true;}
            }
        }
        if plugged {self.plug.get_or_insert(now);}
        if discharge {
            if let Some(start)=self.plug.take(){if now.saturating_sub(start)>=60_000 {
                self.checkpoint(p);self.begin(p,now);return true;
            }}
        }
        false
    }
    pub(super) fn due(&mut self,now:i64,lit:bool)->bool{
        if !lit || now<self.next {return false;}
        self.next=now.saturating_add(300_000);true
    }
    pub(super) fn checkpoint(&self,p:&Paths){
        if !valid(&self.id){return;}
        let Ok(bytes)=read_small(&p.runtime.join("usage.frame"),LIMIT) else{return;};
        let Ok(s)=std::str::from_utf8(&bytes) else{return;};
        if value(s,"usage_id=")!=Some(self.id.as_str()) || !s.lines().all(|l|l.starts_with("usage_")){return;}
        let used=|key|value(s,key).and_then(|v|v.split(',').next()?.parse::<u64>().ok()).unwrap_or(0);
        if used("usage_daily=").saturating_add(used("usage_game="))>=1000 {let _=store(p,&self.id,s);}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_private_history_and_no_path_or_link_escape()->io::Result<()> {
        use std::os::unix::fs::symlink;
        let root=std::env::temp_dir().join(format!("sf-history-meter-{}",std::process::id()));
        let p=Paths::at(&root);fs::create_dir_all(&p.data)?;fs::create_dir_all(&p.runtime)?;
        for n in 0..22 {let id=format!("{n:032x}");store(&p,&id,&format!("usage_id={id}\nusage_span=30000\n"))?;}
        assert_eq!(command(&p,"list","-")?.lines().count(),20);
        let id=format!("{:032x}",20);assert!(command(&p,"get",&id)?.contains("usage_span=30000"));
        command(&p,"delete",&id)?;assert!(command(&p,"get",&id).is_err());
        assert!(command(&p,"delete","../games.txt").is_err());
        let mark=p.data.join("games.txt");fs::write(&mark,"sentinel")?;
        symlink(&mark,dir(&p,false)?.join(&id))?;
        assert!(command(&p,"delete",&id).is_err());assert_eq!(fs::read_to_string(mark)?,"sentinel");
        let mut s=Session::default();assert!(!s.update(&p,1000,false,true,true));
        assert!(!s.update(&p,2000,true,false,true));assert!(!s.update(&p,3000,false,true,true));
        assert!(!s.update(&p,4000,true,false,true));assert!(s.update(&p,64000,false,true,true));
        let prior=s.id.clone();lifecycle::write_atomic(&p.runtime,"usage.reset",format!("{prior}:65000").as_bytes())?;
        assert!(s.update(&p,65000,false,true,true));assert_ne!(s.id,prior);
        lifecycle::write_atomic(&p.runtime,"usage.reset",format!("{prior}:66000").as_bytes())?;
        assert!(!s.update(&p,66000,false,true,true));
        lifecycle::write_atomic(&p.runtime,"usage.reset",format!("{}:66000",s.id).as_bytes())?;
        assert!(!s.update(&p,70000,false,true,true));
        let active=s.id.clone();let frame=format!("usage_id={active}\nusage_daily=1234,2000,530000,0,0,-1\nusage_span=1234\n");
        lifecycle::write_atomic(&p.runtime,"usage.frame",frame.as_bytes())?;
        s.checkpoint(&p);assert_eq!(command(&p,"get",&active)?,frame);
        lifecycle::write_atomic(&p.runtime,"usage.reset",format!("{active}:71000").as_bytes())?;
        assert!(s.update(&p,71000,false,true,true));s.checkpoint(&p);
        assert!(command(&p,"get",&active).is_err(),"deleted snapshot must not reappear");
        assert!(!s.update(&p,73000,true,false,true));assert!(!s.update(&p,75000,false,false,false));
        assert!(!s.update(&p,150000,false,true,true));
        fs::remove_dir_all(root)
    }
}
