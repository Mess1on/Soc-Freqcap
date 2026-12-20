// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only camera activity evidence. Never read images, titles or transactions.
use crate::{query::Query, root::Root};
use std::path::Path;

const WX: &str = "com.tencent.mm";
const ALI: &str = "com.eg.android.AlipayGphone";
const HINT: &str = "data/user/0/com.mess1on.socfreqcap/files/fg_camera";

fn hint(s: &str, pkg: &str, now: i64, last: i64) -> Option<(bool,i64)> {
    let mut parts=s.split_ascii_whitespace();
    if parts.next()? != pkg {return None;}
    let scan=match parts.next()? {"scan"=>true,"probe"=>false,_=>return None};
    let stamp=parts.next()?.parse().ok()?;
    (parts.next().is_none() && stamp>last && stamp<=now && now-stamp<=1800).then_some((scan,stamp))
}
fn active(root: &Root, query: Query)->Option<bool> {
    let mut running=None;
    let completed=query.run(root, |line| {
        if line.starts_with("CAMERA:") || line.starts_with("android:camera:") {
            running=Some(running.unwrap_or(false) || ["(running)","(running,"," running=true"," running=1;"].iter().any(|&v|line.contains(v)));
        }
    });
    running.filter(|_|completed)
}

#[derive(Default)]
pub struct Scan {
    app:u8,
    consumed:i64,
    until:i64,
    next:i64,
    denied_until:i64,
}
impl Scan {
    /// `pkg` must be the *verified*, eligible, lit foreground, never the last seen name.
    pub fn protected(&mut self,root:&Path,pkg:Option<&str>,now:i64,listen:bool,assisted:bool)->bool {
        let (app,query)=match pkg {
            Some(WX)=>(1,Query::WeChatCamera),Some(ALI)=>(2,Query::AlipayCamera),_=>{self.app=0;return false;}
        };
        if self.app!=app {*self=Self{app,consumed:self.consumed,..Self::default()};}
        if now<=0 {self.app=0;return false;}
        let Ok(fs)=Root::new(root)else{return false;};
        let message=if listen {
            fs.text(HINT,111).ok().and_then(|s|hint(&s,pkg.unwrap_or_default(),now,self.consumed))
        }else{None};
        if let Some((strong,t))=message {
            self.consumed=t;
            if strong {self.until=now.saturating_add(3000);self.next=now.saturating_add(1100);self.denied_until=0;return true;}
        }
        if message.is_some() || now>=self.next.max(self.denied_until) {
            match active(&fs,query) {
                Some(true)=>{self.until=now.saturating_add(3000);self.next=now.saturating_add(1500);self.denied_until=0;}
                res=>{
                    self.denied_until=if res.is_none(){now.saturating_add(15000)}else{0};
                    self.next=now.saturating_add(if message.is_some(){350}else if now<self.until{900}else if assisted{8000}else{1500});
                }
            }
        }
        now<self.until
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grant_is_not_a_camera_session(){
        let root=std::env::temp_dir().join(format!("r4-scan-{}",std::process::id()));
        let f=root.join("dev/soc_freqcap/camera_wx");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let mut scan=Scan::default();
        std::fs::write(&f,"CAMERA: allow; lastAccess=23 seconds ago\n").unwrap();
        assert!(!scan.protected(&root,Some(WX),100,false,false));
        std::fs::write(&f,"android:camera: allow (running)\n").unwrap();
        assert!(scan.protected(&root,Some(WX),1700,false,false));
        std::fs::write(&f,"CAMERA: foreground\n").unwrap();
        assert!(scan.protected(&root,Some(WX),3400,false,false));
        assert!(!scan.protected(&root,Some(WX),4700,false,false));
        let h=root.join(HINT);std::fs::create_dir_all(h.parent().unwrap()).unwrap();
        std::fs::write(h,"com.tencent.mm scan 5000\n").unwrap();
        assert!(scan.protected(&root,Some(WX),5500,true,false));
        assert!(!scan.protected(&root,Some(ALI),5501,true,false));
        assert!(!scan.protected(&root,Some(WX),5502,true,false));
        assert!(!scan.protected(&root,None,5503,true,false));
        std::fs::remove_dir_all(root).unwrap();
    }
}
