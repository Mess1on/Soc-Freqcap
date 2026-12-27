// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 场景规则在配置载入时解析。采样路径只读定长数值，不解析用户文本或写节点。
use crate::{config::{Config,Fields,Mode},daemon::Input};

pub(crate) const NAMES: [&str; 11] = ["VIDEO","SOCIAL","READING","NEWS","AUDIO","DEEP","LIGHT","MOD","HEAVY","SUSTAIN","GAME"];
pub(crate) const AXES: [&str; 6] = ["BIG","MID2","MID","LITTLE","GPU","CORE"];
const LABELS: [&str; 11] = ["video","social","reading","news","audio","deep","light","mod","heavy","sustain","game"];

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) struct Limits {
    /// 0 跟随当前策略或全局核心设置；1..=100 为该轴额外下压上限。
    pub pct: [u8;5],
    /// 0 跟随；1 超大核保持在线；2 超大核离线；3 最低可用频点。
    pub core: u8,
    pub id: usize,
}
impl Limits {
    pub fn label(self,smart:bool) -> &'static str {
        if (self.id>=5)==smart {LABELS[self.id]} else {"-"}
    }
    pub fn ceiling(self,axis:usize,peak:i64,goal:i64)->i64 {
        match self.pct.get(axis) {
            Some(&pct) if pct>0 => goal.min(peak.saturating_mul(i64::from(pct))/100),
            _ => goal,
        }
    }
}
#[derive(Debug,Clone,Default)]
pub(crate) struct Rules([Limits;11]);
impl Rules {
    pub fn parse(f:&Fields)->Self {
        let mut rules=Self::default();
        for i in 0..NAMES.len() {
            let row=&mut rules.0[i];
            row.id=i;
            for (a,name) in AXES.iter().enumerate() {
                let k=format!("SCENE_{}_{name}",NAMES[i]);
                if f.get(&format!("R4_OPT_{k}"))!=Some("1") {continue;}
                let Some(text)=f.get(&k) else {continue};
                if text.is_empty() || text.len()>3 || text.starts_with('0') && text.len()>1 {continue;}
                let Ok(n)=text.parse::<u8>() else {continue};
                if a==5 {
                    if n<=3 {row.core=n;}
                } else if n<=100 {row.pct[a]=n;}
            }
        }
        rules
    }
}
impl Config {
    /// 只有已校验、正常前台、非游戏/相机/满血、宿主无覆盖时才应用场景规则。
    /// 返回值是用户选择的场景编号与规则；cap/智能分别使用 0..5 与 5..10。
    pub(crate) fn scene_limits(&self,input:&Input)->Option<Limits> {
        if !input.confirmed || input.screen!=Some(true) || input.camera || input.frame.camera || input.boot ||
            input.frame.screen_off || input.frame.mode!=Mode::Global || input.source=="underlay" ||
            self.fields.get("STRATEGY")!=Some(if self.smart {"smart"} else {"cap"}) {return None;}
        let pkg=input.package.as_deref()?;
        if self.is_game(pkg) || self.mode(pkg)!=Mode::Global {return None;}
        let idx=if self.smart {
            if input.sample.measured_ms.is_none() || !(0..=5).contains(&input.sample.fsm) {return None;}
            5+input.sample.fsm as usize
        } else {
            match input.frame.category {Some(i @ 0..=2)=>i,Some(4)=>3,Some(5)=>4,_=>return None}
        };
        let row=self.scenes.0[idx];
        if row.pct.iter().all(|&v|v==0) && row.core==0 {return None;}
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_zero_follow_and_bounds_are_strict() {
        let f = Fields::parse("STRATEGY=smart\nSCENE_VIDEO_BIG=60\nR4_OPT_SCENE_VIDEO_BIG=1\nSCENE_VIDEO_GPU=0\nR4_OPT_SCENE_VIDEO_GPU=1\nSCENE_DEEP_CORE=3\nR4_OPT_SCENE_DEEP_CORE=1\nSCENE_LIGHT_BIG=101\nR4_OPT_SCENE_LIGHT_BIG=1\nSCENE_HEAVY_BIG=70\n");
        let r = Rules::parse(&f);
        assert_eq!(r.0[0].pct[0], 60);
        assert_eq!(r.0[0].pct[4], 0);
        assert_eq!(r.0[5].core, 3);
        assert_eq!(r.0[6].pct[0], 0);
        assert_eq!(r.0[8].pct[0], 0);
        assert_eq!(r.0[10].pct[0], 0);
    }
    #[test]
    fn ceiling_never_raises_goal_or_peak_and_ignores_follow() {
        let a = Limits { id: 0, pct: [44, 0, 0, 0, 38], core: 0 };
        assert_eq!(a.ceiling(0, 4_000_000, 2_500_000), 1_760_000);
        assert_eq!(a.ceiling(0, 4_000_000, 1_000_000), 1_000_000);
        assert_eq!(a.ceiling(1, 4_000_000, 1_000_000), 1_000_000);
        assert_eq!(a.ceiling(4, 1_200_000_000, 900_000_000), 456_000_000);
        assert_eq!(a.label(false), "video");
        assert_eq!(a.label(true), "-");
        assert!(Rules::parse(&Fields::default()).0.iter().all(|x|x.pct==[0;5] && x.core==0));
    }
}
