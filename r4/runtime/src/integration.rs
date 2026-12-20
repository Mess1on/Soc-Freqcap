// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Run the actual coordinator on per-test synthetic policies. No live root.
use crate::{daemon::{Daemon, Input, Scene},lifecycle,mono_ms,Paths};
use std::{fs,io,path::PathBuf,sync::atomic::{AtomicU64,Ordering},os::unix::fs::DirBuilderExt};
const C:&str="sys/devices/system/cpu/cpufreq";
const G:&str="sys/class/kgsl/kgsl-3d0/max_gpuclk";
const CONF:&str="STRATEGY=cap\nCPU_PCT_BIG=46\nCPU_PCT_LITTLE=55\nGPU_PCT=70\nBOOT_FULL_S=0\nCPU_MIN_LOCK=1\nGOV_WALT_FOLLOW=1\nAPP_PROFILE=0\nFAS_ENABLED=0\n";
struct Mirror(Paths);
impl Drop for Mirror {fn drop(&mut self){let _=fs::remove_dir_all(&self.0.root);}}
impl Mirror {
    fn new()->io::Result<Self>{
        static N:AtomicU64=AtomicU64::new(0);
        let root=std::env::temp_dir().join(format!("soc-r4-run-{}-{}",std::process::id(),N.fetch_add(1,Ordering::Relaxed)));
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let m=Self(Paths::at(&root.canonicalize()?));
        for (id,mask,min,max,table) in [(0,"0-5",787200,3628800,"384000 787200 1536000 1900800 1996800 2112000 3628800"),(6,"6 7",883200,4608000,"768000 883200 1632000 2112000 2438400 4396800 4608000")] {
            for (file,value) in [("scaling_min_freq",min),("scaling_max_freq",max),("cpuinfo_max_freq",max),("cpuinfo_min_freq",if id==0{384000}else{768000}),("cpuinfo_cur_freq",1497600)] {
                m.put(&format!("{C}/policy{id}/{file}"),&value.to_string())?;
            }
            for (k,v) in [("related_cpus",mask),("scaling_available_frequencies",table),("scaling_governor","walt")] {m.put(&format!("{C}/policy{id}/{k}"),v)?;}
        }
        m.put(G,"900000000")?;
        m.put(&G.replace("max_gpuclk","gpu_available_frequencies"),"900000000 600000000 300000000")?;
        m.put(&G.replace("max_gpuclk","min_gpuclk"),"300000000")?;
        m.put("data/adb/soc_freqcap/socfreq.conf",CONF)?;
        m.put("data/adb/soc_freqcap/games.txt","dev.game\n")?;
        m.put("data/adb/soc_freqcap/app_modes.conf","dev.full=full\n")?;
        m.put("proc/sys/walt/sched_high_perf_cluster_freq_cap","1234567 2147483647\n")?;
        fs::create_dir_all(m.0.runtime.parent().unwrap())?;
        Ok(m)
    }
    fn put(&self,relative:&str,v:&str)->io::Result<()>{
        let path:PathBuf=self.0.root.join(relative);
        fs::DirBuilder::new().mode(0o700).recursive(true).create(path.parent().unwrap())?;
        fs::write(path,v)
    }
    fn check(&self,l:&str,b:&str,g:&str){
        let value=|p:&str|fs::read_to_string(self.0.root.join(p)).unwrap().trim().to_owned();
        for (id,max,min) in [(0,l,"787200"),(6,b,"883200")] {
            assert_eq!(value(&format!("{C}/policy{id}/scaling_max_freq")),max);
            assert_eq!(value(&format!("{C}/policy{id}/scaling_min_freq")),min);
            assert_eq!(value(&format!("{C}/policy{id}/scaling_governor")),"walt");
        }
        assert_eq!(value(G),g);
        assert_eq!(value(&G.replace("max_gpuclk","min_gpuclk")),"300000000");
        assert_eq!(value("proc/sys/walt/sched_high_perf_cluster_freq_cap"),"1234567 2147483647");
        assert!(!self.0.runtime.join("soc-walt.saved").exists());
    }
    fn tick(&self,d:&mut Daemon,name:&str,delta:i64)->io::Result<String>{
        let ok=d.prepare(&self.0).is_some();
        let input=Input{now:mono_ms()+delta,screen:Some(true),package:Some(name.into()),confirmed:true,source:"window".into(),..Input::default()};
        d.sampled(&self.0,&input,ok)
    }
}

#[test]
fn r3_downonly_then_game_and_full()->io::Result<()>{
    for scene in ["dev.game","dev.full"] {
        let m=Mirror::new()?;let mut d=Daemon::claim(&m.0)?;
        assert!(Daemon::claim(&m.0).is_err());
        let first=m.tick(&mut d,"dev.daily",50)?;
        for line in ["state=normal","cap_cpu_writes=2","cap_gpu_writes=1","cpu_goal_6=2112000","cpu_goal_0=1900800","cpu_min_khz_6=883200","gpu_result=matched","fas_api=2","cminw=0"] {
            assert!(first.lines().any(|s|s==line),"missing {line}: {first}");
        }
        m.check("1900800","2112000","600000000");
        fs::write(m.0.config(),CONF.replace("=46","=54").replace("=55","=56").replace("=70","=100"))?;
        // Include the interval between wake and sampling: `permitted` must be
        // false during a config change, but Max must remain at the lower cap.
        d.idle_once(&m.0,0)?;
        m.check("1900800","2112000","600000000");
        let status=m.tick(&mut d,"dev.daily",500)?;
        for line in ["cap_cpu_writes=2","cap_gpu_writes=1","cpu_result_6=lower","cpu_goal_6=2438400"] {
            assert!(status.lines().any(|s|s==line),"missing {line}: {status}");
        }
        m.check("1900800","2112000","600000000");
        m.put(&format!("{C}/policy0/scaling_max_freq"),"1536000")?;
        let off=m.tick(&mut d,scene,900)?;
        assert!(off.contains("state=game\n") && off.contains("cap_events=off\n"));
        m.check("1536000","4608000","900000000");
        m.put(&format!("{C}/policy0/scaling_max_freq"),"1900800")?;
        assert!(d.finish()?.is_empty());
        m.check("3628800","4608000","900000000");
    } Ok(())
}
#[test]
fn interrupted_then_recover_and_pause()->io::Result<()>{
    let m=Mirror::new()?;
    {let mut d=Daemon::claim(&m.0)?;m.tick(&mut d,"dev.daily",0)?;}
    m.check("1900800","2112000","600000000");
    assert!(m.0.runtime.join("caps.saved").is_file());
    let d=Daemon::claim(&m.0)?;m.check("3628800","4608000","900000000");d.finish()?;
    lifecycle::request_stop(&m.0,false)?;
    assert!(lifecycle::paused(&m.0));
    assert_eq!(crate::dispatch(&m.0,&["start".into()]),Some(0));
    assert_eq!(crate::dispatch(&m.0,&["uninstall".into()]),Some(0));
    assert!(!lifecycle::paused(&m.0));Ok(())
}
#[test]
fn config_fault_does_not_authorize_stale_targets()->io::Result<()>{
    let m=Mirror::new()?;let mut d=Daemon::claim(&m.0)?;m.tick(&mut d,"dev.daily",0)?;
    fs::write(m.0.config(),"STRATEGY=cap\nSTRATEGY=smart\n")?;
    for i in 1..=3 {m.tick(&mut d,"dev.daily",i*500)?;assert_eq!(d.current_scene(),Scene::Recovery);}
    m.check("3628800","4608000","900000000");assert!(d.finish()?.is_empty());Ok(())
}
