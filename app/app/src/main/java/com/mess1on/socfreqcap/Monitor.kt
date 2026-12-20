// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import java.util.Locale
import kotlin.math.roundToInt

internal fun Fields.powerMw():Int? {
    val time=number("stat_on_ms");val e=number("energy_mj")
    return if(running() && !get("stat_power").isNullOrEmpty() && time>0 && e>0)(e*1000.0/time).roundToInt() else null
}
internal fun Fields.standby(key:String):Double? {
    val ms=number("stat_${key}_ms"); val uah=number("stat_${key}_uah")
    return if(running() && get("stat_meter")!="0" && ms>=600000 && uah>0)uah*3600.0/ms else null
}
internal fun MainActivity.drawMonitor(){
    val s=status
    if(route=="energy"){
        fun elapsed(key:String):String{
            val sec=s.number("stat_${key}_ms")/1000
            return if(sec<=0)"暂无样本" else if(sec<60)"$sec 秒" else "${sec/60} 分 ${sec%60} 秒"
        }
        val rate=s.powerMw();val live=s.running()
        section("亮屏日用",if(live)"本次运行" else "守护未运行")
        card {
            bodyText(this,rate?.let{"$it mW"}?:"暂无有效样本",28,accent)
            row(this,"累计耗电",if(live)elapsed("on") else "—",if(rate!=null)String.format(Locale.ROOT,"%.3f Wh",s.number("energy_mj")/3600000.0) else "—")
        }
        section("待机耗电","电量计")
        card {
            for((k,name) in listOf("off" to "普通熄屏","idle" to "确认深睡")){
                row(this,name,if(live)elapsed(k) else "—",s.standby(k)?.let{String.format(Locale.ROOT,"%.1f mAh/h",it)}?:"样本不足")
            }
        }
        note("两种状态各需至少 10 分钟有效放电。网络和后台负载不同，差值不代表模块净节电量。")
        section("调控记录")
        card {for((key,title) in listOf("trials" to "按簇试降","releases" to "提前撤回","sleep_caps" to "深睡降频","gpu_yields" to "GPU Boost 让位")){
            if(!restrictedCpu || key=="gpu_yields")row(this,title,value=if(live)s.unitValue("stat_$key"," 次") else "—")
        }}
        return
    }
    if(route=="readback"){
        if(restrictedCpu)restrictedCpuCard()
        if(downOnlyCpu){
            section("上限事件",s.capEventBackend())
            card {
                row(this,"事件数",value=s.capEventValue("count"))
                row(this,"丢失数",value=s.capEventValue("lost"))
                row(this,"唤醒次数",value=s.capEventValue("wakes"))
                row(this,"检查次数",value=s.capEventValue("checks"))
                row(this,"CPU 写入次数",value=s.capEventValue("cpu_writes"))
                row(this,"GPU 写入次数",value=s.capEventValue("gpu_writes"))
                row(this,"错误码 errno",value=s.capEventValue("errno"))
            }
        }
        section(if(restrictedCpu)"GPU 上限" else "频率上限",s.summary())
        val rows=s.filterKeys{!restrictedCpu && it.matches(Regex("cpu_cap[0-9]+"))}.toSortedMap()
        val sources=mapOf("base" to "策略","app" to "应用","sleep" to "深睡","category" to "分类","aux" to "辅助调速","handback" to "交权核对","fas" to if(s.inFas())"FAS 调频中" else "FAS 待复核")
        if(!restrictedCpu && (!s.running() || rows.isEmpty()))note("当前没有有效的 CPU 上限读回。")
        else {
            for((_,raw) in rows){
                val v=raw.split(',');if(v.size<6)continue
                val name=listOf("超大核","次大核","中核","小核").getOrNull(v[0].toIntOrNull()?:-1)?:"CPU"
                fun mhz(i:Int)=v.getOrNull(i)?.toLongOrNull()?.takeIf{it>0}?.let{String.format(Locale.ROOT,"%.1f MHz",it/1000.0)}?:"—"
                card{
                    row(this,name,sources[v[4]]?:"来源未确认",mhz(3),"cpu")
                    if(v[4]=="handback")row(this,"硬件峰值",value=mhz(6))
                    else row(this,"请求 → 目标",value=mhz(1)+" → "+mhz(2))
                    if(v[5]!="0")bodyText(this,if(v[5]=="2")"系统上限更低，等待复核" else "未确认恢复或写入",13,danger)
                }
            }
        }
        val read=s.gpuReadback()
        val liveGpu=read.result!="inactive"
        if(restrictedCpu || (liveGpu && s["gpu_cap"]?.contains(',')==true))card {
            fun mhz(value:Long?)=value?.let{formatFrequencyMHz(it,FrequencyKind.GPU)+" MHz"}?:"—"
            row(this,"GPU",if(liveGpu)gpuResultLabel(read.result) else s.summary(),if(liveGpu)mhz(read.actualHz) else "—","gpu")
            if(liveGpu){
                if(read.mismatch)bodyText(this,"目标与实际读回不同，不能视为已按指定频率生效。",13,danger)
                row(this,"请求 → 目标",value=mhz(read.requestedHz)+" → "+mhz(read.targetHz))
            }
            if(read.competitor)bodyText(this,"检测到 powerd_freqcap 正在运行，请检查是否同时接管 GPU。",13,muted)
            if(restrictedCpu)row(this,"设置 GPU 上限","游戏与满血应用交还系统",icon="sliders", link = true){go("cfg_freq",frequencyTitle,"GPU")}
        }
        if (capOnly && !restrictedCpu) card {
            row(this, "WALT CAP", "不切换调速器，不改变节点权限", s.waltSummary(), "cpu")
            row(this, "游戏与满血应用", value = "交还系统", icon = "game")
        }
        note(when {
            downOnlyCpu -> "目标由守护上报。Max / Min 为实际上下限，Cur 是当前频率。Max 已相等或更低时不回升；游戏和满血仅撤回模块持有的限制。"
            restrictedCpu -> "Max 和 Min 是系统上下限，Cur 是当前频率。GPU 显示上限读回，不是瞬时频率。"
            else -> "上限不是实时频率。温控和系统策略都可能影响读回。"
        })
        button("查看状态原文",connected||demo,true){showText("模块状态",status.entries.joinToString("\n"){"${it.key}=${it.value}"})}
        return
    }
    val live=s.running() && s["strat"]=="1" && s["state"]=="normal"
    val names=listOf("空闲","低负载","中负载","重负载","持续高负载","高 GPU 负载")
    section("调度状态",s.summary())
    card{
        val peak=if(restrictedCpu)s.peak() else if(s.running())corePeak else "—"
        row(this,"实时最高频率",value=if(peak!="—")peak+" GHz" else "—",icon="gauge")
        row(this,"前台应用",s["fg"]?.takeUnless{it=="-"}?:"暂无识别结果",icon="app")
        row(this,"六态判定",value=if(live)names.getOrNull(s.number("fsm").toInt())?:"待确认" else "未生效",icon="layers")
        row(this,"上限明细",icon="sliders", link = true){go("readback","上限明细")}
    }
    section("传感器")
    card {
        row(this,"SoC 温度",value=s.unitValue("temp"," °C"),icon=if(coui)"temp" else "")
        row(this,"电量",value=s.unitValue("batt","%"),icon=if(coui)"battery" else "")
        row(this,"电流",value=s["cur"]?.takeUnless{it=="-1"}?.plus(" mA")?:"—")
        if(live)for((k,t,u) in listOf(Triple("smart_cpu","CPU 占用","%"),Triple("smart_gpu","GPU 占用","%"),Triple("smart_temp","决策温度"," °C"),Triple("alpha","省电倾向"," / 1000"),Triple("acnf","学习置信度","")))row(this,t,value=s.unitValue(k,u))
    }
    section("游戏与帧率")
    card {
        row(this,"FAS",value=if(capOnly) (if(s["fas_mode"]=="1") "仅观察" else "已关闭") else if(s.inFas())"调频中" else if(s["fas_pending"]=="1")"待恢复" else "未确认接管",icon="game", link = true){go("fas",if(capOnly)"FAS 帧率观察" else "FAS 帧感调频")}
        row(this,"帧提交采样",icon="pulse", link = true){go("fps","帧提交采样")}
    }
}
