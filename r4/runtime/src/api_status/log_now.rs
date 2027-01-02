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
        let _=writeln!(out,"CPU policy{id} · 上限目标 {goal} / 读回 {actual} kHz · {} · {}",tag(&format!("cpu_result_{id}")),tag(&format!("cpu_gate_{id}")));
        let bound=|k:&str|n(&format!("{k}_{id}")).filter(|x|(1..=10_000_000).contains(x));
        if let (Some(hw),Some(lo))=(bound("cpu_hw_min_khz"),bound("cpu_min_khz")) {
            let note=if lo<hw || bound("cpu_max_khz").is_some_and(|v|v<lo){"读数不一致"}
                else if lo>hw {"系统当前下限较高，来源待核查"} else {"与硬件最低相同"};
            let _=writeln!(out,"  硬件最低 {hw} / 系统下限 {lo} kHz · {note}（本模块不写 CPU 下限）");
        }
    }
    if let Ok(v)=f.get("dc_counts").split(',').map(str::parse::<u64>).collect::<Result<Vec<_>,_>>() {
        if let [sub,matched,exits,rejected,_,_,_,ms,_,_,_]=v.as_slice() {
            if matched<=sub && exits<=matched && *ms<=exits.saturating_mul(1200) {
                let _=writeln!(out,"动态封顶 · 提交 {sub} 次 · 确认 {matched} 次 · 结束 {exits} 次 · 否决 {rejected} 次 · 累计试验 {ms} ms");
            }
        }
    }
    if let Some((a,b))=f.get("eff_pace").split_once(',').and_then(|(a,b)|Some((a.parse::<u64>().ok()?,b.parse::<u64>().ok()?))){
        let _=writeln!(out,"窗口巡检 · 延长等待 {a} 次 · 恢复常规复查 {b} 次");
    }
    let mut restore=f.get("eff_restore").split(',').map(|v|v.parse::<u64>().ok());
    if let (Some(Some(writes)),Some(Some(skips)),Some(Some(checks)),Some(Some(armed)),None)=
        (restore.next(),restore.next(),restore.next(),restore.next(),restore.next()) {
        if armed<=1 {
            let _=writeln!(out,"CPU 交权 · 恢复提交 {writes} 次 · 延后重写 {skips} 次 · 只读复查 {checks} 次");
            if armed==1 && pending[0]>0 {out.push_str("熄屏同值限制仍待确认，保留恢复记录；未计为成功。\n");}
        }
    }
    if (0..16).any(|i|f.get(&format!("cpu_gate_{i}"))=="system_lower") {
        out.push_str("系统上限低于模块目标，跟随系统，不主动抬高。\n");
    }
    if (0..16).any(|i|f.get(&format!("cpu_gate_{i}"))=="system_equal") {
        out.push_str("系统上限已等于目标，未接管该域。\n");
    }
    if (0..16).any(|i|f.get(&format!("cpu_gate_{i}"))=="recap") {
        out.push_str("检测到上限再次超标，已向下回压，最终结果以各域读回为准。\n");
    }
    if (0..16).any(|i|f.get(&format!("cpu_gate_{i}"))=="ramp") {
        out.push_str("半差阶梯已提交中间档，仍在向目标靠近。\n");
    }
    if let Some(count)=n("cap_cpu_writes"){let _=writeln!(out,"本次运行 CPU 上限提交 {count} 次（不等于持有）");}
    let _=writeln!(out,"超大核离线 · 能力 {} · 状态 {}",tag("r4_offline"),tag("r4_offline_state"));
    match tag("r4_offline_state") {
        "blocked"=>out.push_str("未通过离线保护检查，不强制关核。\n"),
        "offline"=>out.push_str("已离线的频域可能不出现在本帧。\n"), _=>{}
    }
    if (0..16).any(|i|f.get(&format!("cpu_gate_{i}"))=="cpu_external") {
        out.push_str("最低档或节点变化保护中，暂时让步，重新核实后再评估。\n");
    }
    let _=writeln!(out,"GPU Boost 抑制 · {} · {} · {}",tag("gbo_src"),tag("gbo"),tag("gbo_detail"));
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
        assert!(describe(&format!("{raw}dc_counts=3,2,2,1,0,1,0,2031,0,1996800,1785600\n")).unwrap().contains("累计试验 2031 ms"));
        assert!(!describe(&format!("{raw}dc_counts=1,3,2,1,0,1,0,2031,0,1996800,1785600\n")).unwrap().contains("累计试验"));
        let raised=describe(&format!("{raw}cpu_hw_min_khz_6=300000\ncpu_min_khz_6=633600\neff_pace=42,2\n")).unwrap();
        assert!(raised.contains("硬件最低 300000 / 系统下限 633600") && raised.contains("来源待核查") && raised.contains("延长等待 42 次"));
        let waiting=describe(&format!("{}eff_restore=2,1,7,1\n",raw.replace("handoff_pending=0","handoff_pending=1"))).unwrap();
        assert!(waiting.contains("只读复查 7 次") && waiting.contains("保留恢复记录"));
        assert!(!describe(&format!("{raw}eff_restore=2,1,7,1,999\n")).unwrap().contains("只读复查"));
        let blocked=describe(&format!("{}r4_offline_state=blocked\n",raw.replace("fqm_expired","cpu_external"))).unwrap();
        assert!(blocked.contains("不强制关核") && blocked.contains("让步"));
        for (kind,expected) in [("system_lower","跟随系统"),("system_equal","未接管"),("recap","向下回压"),("ramp","中间档")] {
            let desc=describe(&raw.replace("fqm_expired",kind)).unwrap();
            assert!(desc.contains(expected));assert!(!desc.contains("同一场景"));
        }
    }
}
