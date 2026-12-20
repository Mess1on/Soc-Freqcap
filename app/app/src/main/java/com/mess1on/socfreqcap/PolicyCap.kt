// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

private val capFields = linkedMapOf(
    "CPU_PCT_BIG" to "超大核", "CPU_PCT_MID2" to "次大核", "CPU_PCT_MID" to "中核",
    "CPU_PCT_LITTLE" to "小核", "GPU_PCT" to "GPU"
)

internal fun MainActivity.capPage() {
    if (restrictedCpu) {
        card {
            row(this,frequencyTitle,"选择频点或百分比",policyData.hint("cfg_freq"),if(downOnlyCpu)"cpu" else "gpu", link = true){go("cfg_freq",frequencyTitle)}
            row(this,"场景与交权","熄屏策略、名单游戏与满血应用",icon="game", link = true){go("cfg_limits","场景与交权")}
        }
        restrictedCpuCard()
        return
    }
    modeHint()
    val f=PolicyForm(this,pCap)
    val preset=policyData.preset
    val strength=f.n("PERF_STRENGTH")
    val supported=capFields.filterKeys{k-> k in conf && if(k=="GPU_PCT")status.number("gpu_max")>0 else status.any{(key,v)->key.startsWith("cpukey_") && v==k}}
    val strengthDraft=f.patch["PERF_STRENGTH"]?.toIntOrNull()
    val target=if(strengthDraft!=null && strengthDraft>=30 && preset!=null)runCatching{strengthLimits(strengthDraft,preset,conf,status)}.getOrNull() else null
    section("性能强度",when {strength==0->"手动"; strength<=40->"省电";strength>=85->"性能";else->"均衡"})
    card {
        if(preset==null) row(this,"读取芯片预设","载入后可联动调节各簇",icon="refresh",enabled=ready){loadPolicyPreset()}
        else if(preset["unavailable"]=="1")row(this,"重新读取预设",icon="refresh",enabled=ready){loadPolicyPreset()}
        else {
            val generic=preset["none"]=="1"
            row(this,"应用预设",if(generic)"当前芯片使用通用省电档" else "选择省电或均衡",icon="leaf",enabled=f.canEdit && !f.pending){
                val opts=if(generic)listOf("通用省电")else listOf("省电","均衡")
                choose("应用预设",opts){i->ask("应用${opts[i]}预设？","本次更改会覆盖手动强度和上限。","应用"){
                    if(generic)save(mapOf("STRATEGY" to "cap","PERF_STRENGTH" to "30","CPU_PCT_BIG" to "62","CPU_PCT_MID2" to "67","CPU_PCT_MID" to "70","CPU_PCT_LITTLE" to "80","GPU_PCT" to "49")){policyData.clearCategories()}
                    else mutate("应用预设","preset_apply",if(i==0)"sav" else "bal"){policyData.clearCategories()}
                }}
            }
            slider(this,"整体强度",if(strength==0)"当前为手动，拖动后开始联动" else "30 省电 · 60 均衡 · 100 峰值",if(strength in 30..100)strength else 60,30..100,
                unit="%",enabled=f.canEdit && "PERF_STRENGTH" in conf && supported.isNotEmpty()){v->
                runCatching{strengthLimits(v,preset,conf,status)}.fold(onSuccess={m->
                    f.reset();m.forEach{(k,n)->if(k in supported||k=="PERF_STRENGTH")f.put(k,n)};render()
                },onFailure={toast(it.message?:"预设不可用")})
            }
        }
    }
    section("分簇上限", "1–100%")
    if(supported.isEmpty())note("没有读到可用频率域，请刷新模块状态。")
    else card {
        supported.forEach{(k,name)->
            val n=f.n(k,100).coerceIn(1,100)
            slider(this,name,status.capHint(k,n),n,1..100,unit="%",enabled=f.canEdit){v->
                f.put(k,v.toString());f.put("PERF_STRENGTH",if(f.patch.keys.any{it in supported})"0" else conf["PERF_STRENGTH"].orEmpty());render()
            }
        }
    }
    note("预览值按频表计算。实际生效的上限请看首页中的节点读回。")
    val patch=when {
        target!=null->target.filterKeys{it in supported || it=="PERF_STRENGTH"}
        f.pending && f.patch.keys.any{it in supported} && "PERF_STRENGTH" in conf->f.patch+("PERF_STRENGTH" to strength.toString())
        else->f.patch
    }
    f.finish(batch=patch,after={policyData.clearCategories()})
    card {row(this,"场景与核心控制",if(capOnly) "熄屏策略与游戏交权" else "GPU Boost、熄屏策略和核心状态",icon="cpu", link = true){go("cfg_limits","场景与核心控制")}}
}

internal fun MainActivity.limitsPage() {
    modeHint()
    val f=PolicyForm(this,pCap)
    section("场景")
    card {
        toggle(this,"熄屏保持封顶","关闭后交还系统",f.value("SCREEN_POLICY","cap")!="uncap",f.canEdit && "SCREEN_POLICY" in conf){
            f.put("SCREEN_POLICY",if(it)"cap" else "uncap","cap");render()
        }
        if(restrictedCpu)row(this,"游戏与满血应用",if(downOnlyCpu)"仅撤回模块持有的 CPU / GPU 上限" else "撤回日常 GPU 上限，交还系统调度",icon="game", link = true){go("apps","应用")}
        else row(this,"名单游戏","默认撤回日常限频，保留温控",icon="game", link = true){go("fas","FAS 帧感调频")}
    }
    if (capOnly) {
        note(if (downOnlyCpu) "仅下压 CPU Max 和 GPU 上限。CPU Min、WALT 与调速器归系统。" else if (restrictedCpu) "熄屏策略仅用于 GPU。CPU Max、Min、Cur 与 WALT 只读。" else "仅管理 CPU / GPU 上限。最低频率、Boost、核心在线状态和调速器由系统管理。")
        f.finish()
        return
    }
    section("核心控制")
    card {
        f.flag(this,"GPU_BOOST_OFF","禁止 GPU Boost","低负载时抑制抬频，游戏、满血和熄屏时交还系统")
        if(active && status.containsKey("gbo"))row(this,"Boost 读回",status["gbo_detail"].orEmpty(),status["gbo"].orEmpty())
        f.flag(this,"BIG_OFFLINE","超大核离线","游戏或满血时拉回在线")
        f.flag(this,"BIG_MIN","超大核最低频","不关核，限制到最低可用频点")
        row(this,"CPU 下限",value="系统管理")
    }
    f.finish()
}

internal fun MainActivity.kernelPage() {
    modeHint(false)
    val f = PolicyForm(this, pCap)
    val info = policyData.kernel
    section("内核参数动态调优", if (info.isEmpty()) "未读取" else "已读取")
    card {
        f.pick(this, "KERNEL_TUNE", "调优档位", listOf("关闭", "均衡", "省电", "自定义"), f.n("KERNEL_TUNE", 0), "游戏或关闭时还原")
        f.flag(this, "KT_CPUSET", "自适配 cpuset", "按本机簇结构生成任务掩码", 0)
        if (info.isEmpty()) row(this, "读取本机内核能力", "仅点击时执行 cores 与 ktune_info", icon = "refresh") { loadPolicyKernel() }
        else row(this, "查看本机内核回读", "cores / ktune_info", icon = "info") { showText("内核能力", info) }
    }
    if (info.isNotEmpty()) {
        section("调速器参数", "−1 跟随预设")
        card {
            if ("KT_HISPEED" in conf) f.number(this, "KT_HISPEED", "hispeed load", 100, "%")
            (0..3).forEach { rank ->
                if ("KT_UP$rank" in conf) f.number(this, "KT_UP$rank", "簇 $rank 升频", 20000, "µs")
                if ("KT_DN$rank" in conf) f.number(this, "KT_DN$rank", "簇 $rank 降频", 20000, "µs")
            }
        }
    }
    f.finish()
}

internal fun MainActivity.threadPage() {
    modeHint(false)
    val f = PolicyForm(this, pCap)
    val fas = status.inFas()
    section("线程分配", if (fas) "FAS 接管时暂停" else if (pCap) "固定模式" else "只读")
    card {
        f.flag(this, "THREAD_ALLOC", "日常应用", "维护和读写线程避开峰值核心", 0)
        f.flag(this, "THREAD_ALLOC_GAME", "游戏应用", "仅对游戏名单生效；不改频率", 0)
        val state = status["ta_state"].orEmpty()
        val why = status["ta_why"].orEmpty()
        row(this, "守护回读", if (state.isEmpty()) "尚未上报" else "$state${if (why.isEmpty()) "" else " · $why"}", icon = "info")
        row(this, "高级调节", "扫描间隔与四类线程角色", icon = "sliders", link = true) { go("cfg_threads", "线程高级调节") }
    }
    section("分配原则")
    card {
        body(this, "按本机在线核心和实际负载选择组合，不固定绑单核；前台不确定、熄屏、相机或压力过高时交还系统。")
        if (fas) body(this, "当前 FAS 已获调频授权，本游戏线程分配暂停，原设置保留。")
    }
    f.finish()
}

internal fun MainActivity.threadTuning() {
    modeHint(false)
    val f = PolicyForm(this, pCap, "thread-tuning")
    section("线程高级调节", if (status["ta_tune_api"] == "1") "已支持" else "模块未声明能力")
    if (status["ta_tune_api"] != "1" && !demo) {
        card { body(this, "当前守护未声明线程高级调节接口；基础开关仍可用。") }
        return
    }
    card {
        f.bar(this, "THREAD_SCAN_SEC", "新线程扫描间隔", 2..30, 8, " 秒", "缩短发现更快，也增加扫描开销")
        f.bar(this, "THREAD_DELAY_SEC", "前台分配延迟", 0..10, 0, " 秒", "只影响首次分配，不延迟撤回")
        listOf(
            "THREAD_MAINT" to "日常维护线程", "THREAD_IO" to "日常读写线程",
            "THREAD_RENDER" to "游戏图形提交", "THREAD_WORK" to "游戏轻量作业"
        ).forEach { (key, title) ->
            val region = when (key) {
                "THREAD_MAINT" -> "非峰值区"
                "THREAD_IO" -> "低算力区"
                "THREAD_RENDER" -> "峰值区"
                else -> "中间区"
            }
            if (key in conf) f.pick(this, key, title, listOf("自动", region, "系统"), 0, "系统表示不干预此类")
        }
    }
    f.finish(confirm = "高级调节只改变线程角色和扫描节奏，不开启日常或游戏分配。")
}
