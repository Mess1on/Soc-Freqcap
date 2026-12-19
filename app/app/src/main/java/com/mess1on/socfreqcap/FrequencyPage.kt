// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

internal fun FrequencyDomain.project(pct:Int):Long? = when(kind){
    FrequencyKind.CPU -> cpuFrequencyForPercent(maxNative,points,pct)
    FrequencyKind.GPU -> gpuFrequencyForPercent(maxNative,points,pct)
}
private fun FrequencyDomain.mhz(n:Long?) = if(n==null || n<=0) "—" else formatFrequencyMHz(n,kind)+" MHz"
private val FrequencyDomain.routeName get() = if(kind==FrequencyKind.CPU) "policy$id" else "GPU"

internal fun MainActivity.frequencyPage(){
    val st=status
    val smart=conf["STRATEGY"]=="smart"
    val options=frequencyCatalog.get(st)
    val domains=options.map{it.domain}.sortedByDescending { it.routeName==args }
    val supported=domains.map{it.configKey}.toSet()
    val linked=!systemCpu && policyData.drafts["cap"]?.isNotEmpty()==true
    val matching=st["strat"]==(if(smart)"1" else "0") || (systemCpu && !st.running())
    val f=PolicyForm(this,matching && !linked)
    val gpu=st.gpuReadback()
    section("全局上限",if(smart)"智能调度" else "固定限频")
    if(!ready||demo)note("当前只读，连接已安装的模块后可选择频点。")
    else if(linked)card { row(this,"先处理固定策略草稿","保存或撤销后再回来选择频点",icon="sliders"){go("cap","限频策略")} }
    else if(!matching)note("模式尚未载入，请刷新。")
    if(systemCpu)note(when {
        !st.running() -> "CPU 与 WALT 只读。守护未运行，保存的 GPU 上限待启动后加载。"
        st["handoff_pending"]=="1" || st["state"] in listOf("game","full") -> "仅设置日常 GPU 上限。游戏与满血应用交还系统，当前不展示旧读回。"
        else -> "仅设置 GPU 上限。CPU 只读，游戏与满血应用交还系统。"
    }) else if(smart)note("这里设置的是天花板。要单独调整某一档，进入下方的智能目标。")
    if(gpu.competitor)note("检测到 powerd_freqcap 也在运行。多控制器可能相互覆盖，本应用不会自动停用它。")
    if(domains.isEmpty())note("未读到频率域，请核对模块版本和运行状态。")
    for(d in domains){
        val key=d.configKey
        val isGpu=d.kind==FrequencyKind.GPU
        val pct=f.n(key,100).coerceIn(1,100)
        val picks=options.first { it.domain === d }.choices
        val current=d.project(pct)
        val canEdit=f.canEdit && key in conf
        val meta=if(isGpu) st["gpu_kind"].orEmpty() else d.routeName+if(d.sharedCores.isEmpty())"" else " · 核心 "+d.sharedCores.joinToString(", ")
        val source=if(isGpu)gpu.actualHz else st.number("cpucur_${d.id}")
        val actual=if(st.running() && st["state"]=="normal" && st["handoff_pending"]!="1")d.mhz(source) else "—"
        section(d.title,meta)
        card {
            row(this,"选择频点",if(picks.isEmpty())"缺少有效频表，可用百分比" else "${picks.size} 档 · 写入 $pct%", d.mhz(current),if(isGpu)"gpu" else "cpu", enabled=canEdit && picks.isNotEmpty()){
                val list=picks.reversed()
                choose(d.title+" · 上限",list.map{d.mhz(it.native)+" · ${it.percent}%"+if(!it.fromTable)"（硬件峰值）" else ""},list.indexOfFirst{it.native==current}){index->
                    if(f.canEdit && index in list.indices)f.stage(key,list[index].percent,100)
                }
            }
            f.bar(this,key,"百分比",1..100,100,"%",if(isGpu)"向下取硬件档" else "同一簇的核心共享上限")
            row(this,"节点读回",if(systemCpu && gpu.result=="inactive") st.summary() else if(isGpu)gpu.displaySummary() else "实际可用上限，不是瞬时运行频率",actual,
                tint=if(isGpu && (gpu.mismatch||gpu.result in setOf("locked","rejected")))danger else ink)
        }
        if(isGpu && gpu.result in setOf("locked","rejected"))note("GPU 节点被锁或拒写。可以保存目标，但不代表硬件已限频。")
    }
    if(f.pending){
        val msg=f.patch.entries.joinToString("\n"){(k,v)->"${domains.firstOrNull{it.configKey==k}?.title?:k}：${conf[k]}% → $v%"}
        f.finish(if(f.patch.keys.all{it in supported}) null else "硬件映射已变化，请撤销后重读。",
            msg+"\n手动调节会取消强度联动，覆盖相应的固定 AI 上限。仍受应用、温控与系统限制。",after={policyData.clearCategories()})
    }
    note("保存后核对配置，再用右上角刷新查看守护读回。具体档位受实际频表、下限和其它策略影响。")
    if(systemCpu)systemCpuCard()
    card {
        if(systemCpu)row(this,"游戏与满血应用","交还系统调度 · 管理场景",icon="game"){go("apps","应用")}
        row(this,"智能目标",if(systemCpu)"按非游戏状态或分类调整 GPU" else "按非游戏状态或分类调整",icon="spark"){go("ai_kin","智能目标")}
        row(this,"性能画像","独立保存精确频点",icon="layers"){go("ai_profiles","性能画像")}
        row(this,"读回明细",icon="chart"){go("readback","上限明细")}
    }
}
