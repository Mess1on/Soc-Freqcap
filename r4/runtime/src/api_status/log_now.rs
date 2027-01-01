// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Local, read-only diagnostic. No package names, no file mutations or periodic work.
use super::{owner,wire::Rows};
use crate::{export,read_small,Paths};
use std::fmt::Write as _;

pub(crate) fn summary(p:&Paths)->String {
    let before=owner(p);
    let status=read_small(&p.status(),8191).unwrap_or_default();
    let beat=read_small(&p.runtime.join("heartbeat"),32).unwrap_or_default();
    let raw=std::str::from_utf8(&status).unwrap_or("");
    let (health,age)=export::health(before.map(|o|o.0),raw,std::str::from_utf8(&beat).unwrap_or(""),crate::mono_ms());
    let mut out=format!("===== 当前守护 · {} =====\n",crate::VERSION);
    if crate::lifecycle::paused(p){out.push_str("已暂停，不使用历史记录推断恢复结果。\n");return out;}
    if before.is_none()||before!=owner(p){out.push_str("未确认运行实例，请检查模块状态。\n");return out;}
    if health!="fresh" {let _=writeln!(out,"状态帧不可用或已过期（{health}），恢复状态未知。请亮屏后刷新。");return out;}
    let _=writeln!(out,"状态帧距今 {age} 秒");
    match describe(raw) {Some(s)=>out.push_str(&s),None=>out.push_str("状态帧不完整，恢复状态未知。\n")}
    out
}
fn describe(raw:&str)->Option<String>{
    let f=Rows::parse(raw,false)?;
    if f.get("ver")!=crate::VERSION{return None;}
    let n=|key:&str|f.get(key).parse::<u64>().ok();
    let tag=|k:&str|{let s=f.get(k);if s.len()<=32 && !s.is_empty() && s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-'){s}else{"—"}};
    let pending=[n("handoff_pending")?,n("cap_pending")?,n("walt_cap_pending")?,n("ta_pending")?,n("fas_pending")?];
    let mut out=format!("巡检 {} · 屏幕 {} · 场景 {} · 动作 {}\n",n("tick")?,tag("screen"),tag("state"),tag("control_action"));
    for id in 0..16 {
        let Some(goal)=n(&format!("cpu_goal_{id}")) else {continue;};
        let actual=n(&format!("cpu_max_khz_{id}")).filter(|v|*v>0).map_or_else(||"—".to_owned(),|v|v.to_string());
        let _=writeln!(out,"CPU policy{id} · 目标 {goal} / 读回 {actual} kHz · {} · {}",tag(&format!("cpu_result_{id}")),tag(&format!("cpu_gate_{id}")));
    }
    if let Some(count)=n("cap_cpu_writes"){let _=writeln!(out,"本次运行 CPU 上限提交 {count} 次（不等于持有）");}
    let _=writeln!(out,"超大核离线 · 能力 {} · 状态 {}",tag("r4_offline"),tag("r4_offline_state"));
    match tag("r4_offline_state") {
        "blocked"=>out.push_str("未通过离线保护检查，不强制关核。\n"),
        "offline"=>out.push_str("已离线的频域可能不出现在本帧。\n"), _=>{}
    }
    if (0..16).any(|i|f.get(&format!("cpu_gate_{i}"))=="cpu_external") {
        out.push_str("外部上限变化，当前场景让步，不重复抢写。\n");
    }
    let [h,c,w,t,a]=pending;
    let _=writeln!(out,"待处理：交权 {h} · 频率 {c} · WALT {w} · 线程 {t} · FAS {a}");
    out.push_str(if pending==[0;5]{"本帧五项均无待处理项。\n"}else{"存在待处理项，请保留账本并复查。\n"});Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_is_from_a_complete_frame_not_journal_presence(){
        let raw=format!("ver={}\npid=10\ntick=5\nfg=private.app\nstate=normal\ncap_pending=0\nhandoff_pending=0\nwalt_cap_pending=0\nta_pending=0\nfas_pending=0\ncpu_goal_6=1689600\ncpu_max_khz_6=2246400\ncpu_gate_6=fqm_expired\n",crate::VERSION);
        let s=describe(&raw).unwrap();assert!(s.contains("均无")&&s.contains("2246400")&&!s.contains("private.app"));
        assert!(describe(&raw.replace("cap_pending=0","cap_pending=1")).unwrap().contains("请保留"));
        assert!(describe(&raw.replace("ta_pending=0\n","")).is_none());
        assert!(describe(&format!("{raw}tick=8\n")).is_none());
        assert!(describe(&raw.replace(crate::VERSION,"earlier")).is_none());
        let blocked=describe(&format!("{}r4_offline_state=blocked\n",raw.replace("fqm_expired","cpu_external"))).unwrap();
        assert!(blocked.contains("不强制关核") && blocked.contains("让步"));
    }
}
