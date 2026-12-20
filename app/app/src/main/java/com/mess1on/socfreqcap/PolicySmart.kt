// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

// 顺序与 status.fsm 的编号一致，路由参数只认这六个后缀。
private val stages = linkedMapOf(
    "DEEP" to "深度空闲", "LIGHT" to "轻度使用", "MOD" to "中度负载",
    "HEAVY" to "高负载", "SUSTAIN" to "持续高载", "GAME" to "游戏"
)

internal fun MainActivity.smartPage() {
    modeHint(true)
    val data = policyData
    val bounds = conf["FSM_BOUNDS"] != "0"
    val override = bounds && status["kin_protocol"]=="3"
    val current = if (active && status["strat"] == "1" && status["state"] == "normal")
        status.number("fsm").toInt() else -1
    card {
        row(this, "智能目标", "状态、应用分类与性能画像", icon = "spark", enabled = !busy, link = true) { go("ai_kin", "智能目标") }
    }
    kinHardwareCard()
    section("六态上限", if (restrictedCpu) "仅 GPU" else if (bounds) "CPU 频阶包络" else "按百分比")
    card {
        stages.entries.forEachIndexed { index, (id, name) ->
            fun percent(k: String) = conf[k]?.toIntOrNull()?.takeIf { it in 0..100 }?.let { "$it%" } ?: "内置"
            val cpu = if (bounds && !override) "CPU 自动" else "CPU ${percent("FSM_CPU_${id}_BIG")} / ${percent("FSM_CPU_${id}_OTHER")}"
            val gpu = percent("FSM_GPU_$id").let { if (it == "0%") "内置" else it }
            val tag = data.hint("state:$id").ifEmpty { if (index == current) "当前" else "" }
            row(this, name, if (restrictedCpu) "GPU $gpu" else "$cpu · GPU $gpu", tag, tint = if (index == current) accent else ink, link = true) {
                go("cfg_state", name, id)
            }
        }
    }
    section("智能设置")
    card {
        if (downOnlyCpu) row(this, "学习参数", "读取本机参数并预览建议",icon="spark",link=true){go("ai","AI 调节")}
        if (!restrictedCpu) row(this, "曲线与学习", "省电偏向、学习速度", data.hint("cfg_learn"), "spark", link = true) { go("cfg_learn", "曲线与学习") }
        row(this, "智能温控", "压频与恢复温度", data.hint("cfg_temp"), "temp", link = true) { go("cfg_temp", "温度与负载") }
        row(this, "分类上限", icon = "app", link = true) { go("categories", "分类上限") }
        row(this, "智能监控", icon = "chart", link = true) { go("monitor", "智能监控") }
    }
    note("名单游戏仍交还系统调度。六态中的游戏档不等于接管名单游戏。")
}

internal fun MainActivity.statePage() {
    val id = args
    if (id !in stages) return note("未知负载档位")
    modeHint(true)
    val bounds = conf["FSM_BOUNDS"] != "0"
    val f = PolicyForm(this, pSmart, "state:$id")
    val big = "FSM_CPU_${id}_BIG"
    val other = "FSM_CPU_${id}_OTHER"
    val gpu = "FSM_GPU_$id"
    val target = kinTargets.firstOrNull { it.suffix == id }
    if (target != null) card {
        row(this, "调节${target.name}", if(status.systemCpu()) "仅调整 GPU 上限，预览后提交" else "按真实频点核对 CPU 和 GPU 上限，预览后提交", icon = "spark", enabled = !busy && !f.pending, link = true) {
            go("ai_kin", "智能目标", target.key)
        }
        if (f.pending) bodyText(this, "请先保存或撤销本页更改。")
    }
    if (restrictedCpu) {
        section("图形", if (target != null && status.learningMatches(conf)) "CPU 通过智能目标预览" else "CPU 只读")
        card { f.bar(this, gpu, "GPU 上限", 0..100, 0, "%", "0 跟随内置档") }
        f.finish()
        return
    }
    val override=bounds && status["kin_protocol"]=="3" && id!="GAME"
    section("CPU 上限", if(override)"0 跟随曲线" else if (bounds) "曲线控制" else "百分比档")
    if (bounds && !override) {
        card { row(this, "跟随智能曲线", "关闭 CPU 频阶包络后，可编辑此档的百分比。", icon = "spark", link = true) { go("cfg_learn", "曲线与学习") } }
    } else {
        card {
            f.bar(this, big, "超大核", 0..100, 0, "%", if (f.value(big).isBlank()) "未单设，沿用内置值" else "")
            val dual = status.filterKeys { it.matches(Regex("cpukey_[0-9]+")) }.values.toSet() == setOf("CPU_PCT_LITTLE", "CPU_PCT_BIG")
            f.bar(this, other, if (dual) "LITTLE · 小核" else "其余核心", 0..100, 0, "%", if (dual) "" else "超大核以外各簇共用")
        }
    }
    section("图形")
    card { f.bar(this, gpu, "GPU 上限", 0..100, 0, "%", "0 跟随内置档") }
    val conflict = bounds && !override && f.patch.keys.any { it == big || it == other }
    val invalid=override && listOf(big,other).any{f.n(it,0) in 1..9}
    if(override)note("0 恢复自动。10–100% 按本档硬件峰值计算，仍受全局上限和温控约束。")
    f.finish(when { conflict->"请先撤销原百分比草稿，或关闭包络。"; invalid->"CPU 请设为 0 或 10–100%。";else->null })
}

internal fun MainActivity.learnPage() {
    modeHint(true)
    val f = PolicyForm(this, pSmart)
    val bounds = f.on("FSM_BOUNDS", 1)
    val learn = f.on("FSM_LEARN", 1)
    section("CPU 曲线")
    card {
        f.flag(this, "FSM_BOUNDS", "CPU 频阶包络", "关闭后使用各档的 CPU 百分比", 1)
        f.flag(this, "FSM_LEARN", "会话学习", "根据亮屏会话更新偏向，不清除历史", 1, bounds)
    }
    if (bounds) {
        section(if (learn) "学习参数" else "固定参数")
        card {
            if (learn) {
                f.bar(this, "FSM_BATTERY_BIAS", "省电倾向偏移", 0..1000, 0, hint = "在学习结果上增加偏向，不改写历史")
                f.bar(this, "FSM_LEARN_PROGRESS", "历史权重", -1..1000, -1, hint = "−1 自动，0 忽略历史，1000 完全采用")
                f.bar(this, "FSM_LEARN_RATE", "学习速度", 0..1000, 80, hint = "0 暂停更新，保留已有经验")
            } else f.bar(this, "FSM_ALPHA", "固定省电偏向", 0..1000, 0, hint = "0 均衡，1000 省电")
        }
    }
    section("场景")
    card {
        f.flag(this, "COOL_PERF", "低温性能", "凉快且轻载时略微放宽", 1)
        f.flag(this, "CHARGE_SAVER", "充电时也省电")
        f.bar(this, "DRAIN_HIGH", "高耗电判定", 5..40, 14, "%/小时")
    }
    f.finish()
}

internal fun MainActivity.tempPage() {
    modeHint(true)
    val f = PolicyForm(this, pSmart)
    section("智能温控")
    card {
        f.bar(this, "FSM_TEMP_IN", "开始压频", 45..80, 54, "℃")
        f.bar(this, "FSM_TEMP_OUT", "恢复温度", 40..70, 48, "℃")
    }
    if (f.value("FSM_TEMP_IN").isEmpty() || f.value("FSM_TEMP_OUT").isEmpty())
        note("未配置的温度以参考值显示，不改动则继续沿用内置阈值。")
    f.finish(if (f.n("FSM_TEMP_OUT", 48) >= f.n("FSM_TEMP_IN", 54)) "恢复温度应低于开始压频温度" else null)
}
