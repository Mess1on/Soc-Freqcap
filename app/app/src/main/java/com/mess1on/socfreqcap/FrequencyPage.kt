// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

private fun FrequencyDomain.mhz(n:Long?) = if(n==null || n<=0) "—" else formatFrequencyMHz(n,kind)+" MHz"
private val FrequencyDomain.routeName get() = if(kind==FrequencyKind.CPU) "policy$id" else "GPU"

internal fun MainActivity.frequencyPage(){
    val st=status
    val smart=conf["STRATEGY"]=="smart"
    val options=frequencyCatalog.get(st)
    val domains=options.map{it.domain}.sortedByDescending { it.routeName==args }
    val supported=domains.map{it.configKey}.toSet()
    val linked=!restrictedCpu && policyData.drafts["cap"]?.isNotEmpty()==true
    val matching=st["strat"]==(if(smart)"1" else "0") || (restrictedCpu && !st.running())
    val f=PolicyForm(this,matching && !linked)
    val gpu=st.gpuReadback()
    section("全局上限",if(smart)"智能调度" else "固定限频")
    if(!ready||demo)note("当前只读，连接已安装的模块后可选择频点。")
    else if(linked)card { row(this,"先处理固定策略草稿","保存或撤销后再回来选择频点",icon="sliders", link = true){go("cap","限频策略")} }
    else if(!matching)note("模式尚未载入，请刷新。")
    if(downOnlyCpu){
        note("CPU 分簇设置 Max，GPU 独立设置。按硬件峰值比例向下选档；当前上限相等或更低时不抬升，即使之前由模块压低。Min、WALT 和调速器归系统。")
        if(!st.running())note("守护未运行，保存的上限待启动后加载。")
        else if(st["state"] in listOf("game","full") || st["handoff_pending"]=="1")note("${st.summary()}。只撤回模块持有的上限，这里保存的是日常设置。")
    } else if(restrictedCpu)note(when {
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
        val cpu=if(!isGpu && downOnlyCpu)readings.firstOrNull{it.source==d.routeName} else null
        val actual=when {
            isGpu -> if(gpu.result=="inactive") "—" else d.mhz(gpu.actualHz)
            downOnlyCpu -> d.mhz(cpu?.khz)
            st.running() && st["state"]=="normal" && st["handoff_pending"]!="1" -> d.mhz(st.number("cpucur_${d.id}"))
            else -> "—"
        }
        val hint=when {
            picks.isEmpty() -> "缺少有效频表，可用百分比"
            d.downOnly && current==null -> "低于最低可用档，不向上取整"
            cpu!=null && current!=null && current<cpu.minKHz -> "预览低于当前 Min，不压到下限"
            d.downOnly -> "${picks.size} 档 · 峰值 ${d.maxMHz} MHz × $pct% 向下预览"
            else -> "${picks.size} 档 · 写入 $pct%"
        }
        section(d.title,meta)
        card {
            row(this,"选择频点",hint,d.mhz(current),if(isGpu)"gpu" else "cpu", enabled=canEdit && picks.isNotEmpty()){
                val list=picks.reversed()
                choose(d.title+" · 上限",list.map{d.mhz(it.native)+" · ${it.percent}%"+if(!it.fromTable)"（硬件峰值）" else ""},list.indexOfFirst{it.native==current}){index->
                    if(f.canEdit && index in list.indices)f.stage(key,list[index].percent,100)
                }
            }
            f.bar(this,key,"百分比",1..100,100,"%",if(isGpu)"向下取硬件档" else "同一簇的核心共享上限")
            val info=when {
                isGpu -> if(gpu.result=="inactive") st.summary() else gpu.displaySummary()
                downOnlyCpu -> cpu?.cpuTargetSummary() ?: "未确认"
                else -> "实际可用上限，不是瞬时运行频率"
            }
            val warn=if(isGpu) (gpu.result!="inactive" && gpu.mismatch) || gpu.result in setOf("locked","rejected")
                else cpu?.result in setOf("floor","locked","rejected")
            row(this,if(cpu!=null)"Max 读回" else "节点读回",info,actual,tint=if(warn)danger else ink)
        }
        if(isGpu && gpu.result in setOf("locked","rejected"))note("GPU 节点被锁或拒写。可以保存目标，但不代表硬件已限频。")
    }
    if(f.pending){
        val msg=f.patch.entries.joinToString("\n"){(k,v)->"${domains.firstOrNull{it.configKey==k}?.title?:k}：${conf[k]}% → $v%"}
        val explain=if(downOnlyCpu) "仅保存所选上限。目标调高不会抬升已有的低上限；低于可用下限时不强行设为最低档。" else "手动调节会取消强度联动，覆盖相应的固定 AI 上限。仍受应用、温控与系统限制。"
        f.finish(if(f.patch.keys.all{it in supported}) null else "硬件映射已变化，请撤销后重读。",
            "$msg\n$explain",after={policyData.clearCategories()})
    }
    note("保存后核对配置，再用右上角刷新查看守护读回。具体档位受实际频表、下限和其它策略影响。")
    if(restrictedCpu)restrictedCpuCard()
    card {
        if(restrictedCpu)row(this,"游戏与满血应用","交还系统调度 · 管理场景",icon="game", link = true){go("apps","应用")}
        row(this,"智能目标",if(status.systemCpu())"按非游戏状态或分类调整 GPU" else "按非游戏状态或分类调整",icon="spark", link = true){go("ai_kin","智能目标")}
        row(this,"性能画像","独立保存精确频点",icon="layers", link = true){go("ai_profiles","性能画像")}
        row(this,"读回明细",icon="chart", link = true){go("readback","上限明细")}
    }
}
