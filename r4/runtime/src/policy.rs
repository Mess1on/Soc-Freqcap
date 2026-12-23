// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Policy sampler. No I/O, no frequency writes and no Android globals.
use crate::config::{Config,Mode};
use policy_core::{cpu_goal,gpu_frequency,gpu_plan,gpu_policy,CpuInput,GpuPlan,GpuPolicyInput};
use sf_device::{Policy,GpuSnapshot};

#[derive(Clone,Debug,Default)]
pub struct Frame {
    pub screen_off:bool,
    pub camera:bool,
    pub profile_ok:bool,
    pub mode:Mode,
    pub category:Option<usize>,
    pub temp_m:i32,
    pub thermal_steps:i32,
    pub battery_cut:i32,
    pub smart_gpu:i32,
    pub smart_cpu:[i32;4],
    pub exact_khz:[i64;16],
    pub dynamic_delta:i32,
    pub ai:[i32;3],
}
impl Frame {
    /// Return zero when there is no independently validated OPP.
    pub fn cpu(&self,c:&Config,p:&Policy,min:i64)->i64 {
        let tier=p.tier&3;
        let Mode::Target{uniform,big,little,..}=self.mode else{return self.cpu_target(c,p,min,[0,0,0]);};
        let mut app=[uniform,big,little];
        if tier==0 && big>0 {app[0]=big;}
        if tier==3 && little>0 {app[0]=little;}
        self.cpu_target(c,p,min,app)
    }
    fn cpu_target(&self,c:&Config,p:&Policy,min:i64,app:[i32;3])->i64 {
        let t=p.tier&3;
        let scale=|n:i32|p.hw_max*i64::from(n)/100;
        let manual=app[0]>0 && !self.screen_off;
        let base=if manual {app[0]} else if c.smart && self.smart_cpu[t]>0 {self.smart_cpu[t]} else if !c.smart && c.fixed[t]>0 {c.fixed[t]} else {c.cpu[t]};
        let precise=self.exact_khz.get(p.id as usize).copied().unwrap_or(0);
        let mut raw=if manual {scale(base)} else if c.smart && precise>0 {precise.min(p.hw_max)} else {scale(base.saturating_add(self.dynamic_delta.min(0)).clamp(1,100))};
        if self.camera && !manual && !self.screen_off && c.fields.contains("CAMERA_HOLD_PCT") {
            let pct=c.fields.number("CAMERA_HOLD_PCT",40,100,80);
            raw=raw.min(scale(pct));
        }
        if !manual && self.profile_ok && !self.screen_off && !self.camera {
            let v=match t {0=>c.profile[1],3=>c.profile[0],_=>0};
            if v>p.hw_min && v<=p.hw_max && p.frequencies.contains(&v){raw=raw.min(v);}
        }
        let cat=self.category.and_then(|id|c.cat.get(id)).map_or(0,|v|v.0[t]);
        if !manual && !self.screen_off {
            let v=self.ai[usize::from(t!=0)];
            if let Some(opp)=p.snap(scale(v)).filter(|&v|v>min && min>0){raw=raw.min(opp);}
        }
        cpu_goal(p.opps.as_bytes(),CpuInput{hw:p.hw_max,dynamic:raw,raw:0,cat_cap:i64::from(cat),cat_raw:scale(cat),pct:c.cpu[t],tier:t as i32,app_big:app[1],app_little:app[2],app_pct:app[0],screen_off:self.screen_off,strategy:i32::from(c.smart),ai_fixed:c.fixed[t]})
    }
    /// `scene_pct` 仅能进一步下压，0 表示跟随常规目标。
    pub fn gpu(&self,c:&Config,g:&GpuSnapshot,scene_pct:i32)->GpuPlan {
        let f=&c.fields;
        let app=match self.mode {Mode::Target{gpu,..} if !self.screen_off=>gpu,_=>0};
        let cat=self.category.and_then(|id|c.cat.get(id)).map_or(0,|v|v.1);
        let p=gpu_policy(GpuPolicyInput {app_pct:app,strategy:i32::from(c.smart),fixed_pct:c.fixed_gpu,global_pct:c.gpu,screen_off:self.screen_off,category_pct:cat,smart_pct:self.smart_gpu,
            thermal_steps:self.thermal_steps,thermal_step:f.number("TH_STEP",1,10,5),battery_enabled:f.on("AUTO_BATT",true),battery_cut:self.battery_cut,thermal_high:f.number("TH_HIGH",35,110,75),temperature_milli:self.temp_m,thermal_protect:f.number("TH_PROTECT",0,110,0),charging:false,charge_floor:0});
        let pct=(p.base_pct+p.delta_pct).clamp(1,100);
        let requested=g.hw_max*i64::from(pct)/100;
        let mut hz=gpu_frequency(&g.frequencies,g.hw_max,g.hw_min,pct);
        if self.profile_ok && !self.screen_off && !self.camera && app==0 {
            let v=c.profile[2]*1_000_000;
            if v>g.hw_min && v<=g.hw_max && g.frequencies.contains(&v){hz=hz.min(v);}
        }
        if !self.screen_off && self.ai[2]>0 {
            if let Some(opp)=g.snap(g.hw_max*i64::from(self.ai[2])/100).filter(|&o|o>g.min_hz.unwrap_or(g.hw_min).max(g.hw_min)) {hz=hz.min(opp);}
        }
        let (scene_hz,requested)=if !self.screen_off && (1..=100).contains(&scene_pct) {
            let max=g.hw_max*i64::from(scene_pct)/100;
            (gpu_frequency(&g.frequencies,g.hw_max,g.hw_min,scene_pct).min(hz),requested.min(max))
        } else {(hz,requested)};
        gpu_plan(&g.frequencies,g.hw_max,g.hw_min,c.gpu,requested,scene_hz)
    }
}
