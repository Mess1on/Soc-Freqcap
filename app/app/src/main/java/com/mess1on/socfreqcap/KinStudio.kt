// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.SystemClock

internal class KinSession {
    var entry: Screen? = null
    var target: KinTarget? = null
    var hardware: KinHardware? = null
    var hardwareMessage = ""
    var prepared: KinInput? = null
    var at = 0L
    var preference = 0
    var goal = ""
    var manual: Map<String, Int> = emptyMap()
    var request: String? = null
    var pending = false
    var advice: KinAdvice? = null
    var message = ""
    fun select(value: KinTarget) {
        if (target == value) return
        clear(); target = value; goal = ""
    }
    fun clear() {
        prepared = null; request = null; pending = false; advice = null; manual = emptyMap(); message = ""
    }
    fun ready(input: KinInput) {
        clear(); hardware = input.hardware; hardwareMessage = ""; prepared = input
        at = SystemClock.elapsedRealtime()
        manual = input.current.mapValues { 0 }
    }
}

// The status export is useful on older modules for viewing OPPs, never as a v3 authorization.
internal fun MainActivity.kinHardwareCard() {
    val s = studio.kin
    val hw = s.hardware ?: kinHardware(emptyMap(), status)
    val mode = when (hw.mode) { "smart" -> "智能"; "cap" -> "固定"; else -> "" }
    section("硬件能力", if (hw.writeCapable) "$mode · 可写快照" else "只读")
    card {
        row(this, if (s.hardware == null) "读取模块能力" else "刷新模块能力", "仅在本机读取完整 CPU / GPU 频点和写入条件",
            icon = "refresh", enabled = studioReady && !s.pending) { kinReadHardware(s) }
        for ((axis,d) in hw.domains) {
            val unit = if (axis == "gpu") "MHz" else "kHz"
            val detail = if (d.points.isEmpty()) "没有频点" else "${d.points.first()} – ${d.points.last()} $unit · ${d.points.size} 档"
            val reason = if (d.reason.isBlank() || d.reason == hw.reason) "" else "\n${d.reason}"
            val title = kinAxes.getValue(axis) + if (d.source.isBlank()) "" else " · ${d.source}"
            row(this, title, detail + reason, if (d.writable) "可写" else "只读", action = if (d.points.isEmpty()) null else ({
                showText("${kinAxes[axis]} · $unit", d.points.joinToString("  ·  "))
            }))
        }
    }
    val reason = s.hardwareMessage.ifBlank { if (s.hardware == null && ready) "尚未核对模块写入能力。" else hw.reason }
    if (reason.isNotBlank()) note(reason)
}

private fun MainActivity.kinPick(s: KinSession, kind: String) {
    val list = kinTargets.filter { it.kind == kind }
    choose(if (kind == "state") "选择非游戏状态" else "选择应用分类", list.map { it.name }, list.indexOfFirst { it == s.target }) {
        if (studio.kin === s && !busy && !s.pending) { s.select(list[it]); render() }
    }
}

internal fun MainActivity.kinHome(s: KinSession) {
    val t = s.target
    section("调节目标", "一次一个目标")
    card {
        row(this, "负载状态", "深度空闲至持续高载 · 不含游戏", t?.takeIf { it.kind == "state" }?.name.orEmpty(),
            "layers", enabled = !busy && !s.pending) { kinPick(s, "state") }
        row(this, "应用分类", "视频、社交、阅读、新闻和音频", t?.takeIf { it.kind == "category" }?.name.orEmpty(),
            "app", enabled = !busy && !s.pending) { kinPick(s, "category") }
        row(this, "性能画像", "按实际频点编辑 · 保存与启用分开", icon = "sliders", enabled = !busy && !s.pending, link = true) {
            go("ai_profiles", "性能画像")
        }
    }
    if (s.message.isNotBlank()) note(s.message)
    if (!pSmart) note("状态和分类仅在智能调度生效后可调。请先在「功能 → 调度模式」切换，再回来读取。")
    if (t?.id in listOf("news", "audio")) note("新闻、音频需要配套模块支持，不会借用其他分类写入。")
    if (t != null) {
        val b = s.prepared
        val draftKey = if (t.kind == "state") "state:${t.suffix}" else "cat:${t.id}"
        val hasDraft = policyData.drafts[draftKey]?.isNotEmpty() == true
        if (hasDraft) note("请先在对应的状态或分类页保存或撤销草稿。")
        if (s.request != null) {
            button(if (s.pending) "核对并重试原请求" else "查看待发送数据", !busy) { go("ai_kin_review", "发送前核对") }
        } else if (s.advice != null) {
            button("查看调节预览", !busy) { go("ai_kin_preview", "调节预览") }
        } else {
            button((if (b == null) "读取" else "重新读取") + " · ${t.title}", studioReady && pSmart && !hasDraft, b != null) { kinReadTarget(s, t) }
            if (b != null && pSmart && !hasDraft) kinControls(s, b)
        }
    } else note("选择目标后读取本机基线。每项建议都需要预览和确认。")
    kinHardwareCard()
}

private fun MainActivity.kinControls(s: KinSession, b: KinInput) {
    val state = b.target.kind == "state"
    val blocked = if (b.allowRaise) "" else "持续高载、温电保护或读数不足，不能调高上限。"
    section(b.target.title, "本机调节")
    val edits = b.plan(s.manual)
    card {
        for ((axis,n) in b.current) {
            val names = listOf("降低一档", "保持不变", "提高一档")
            val options = (-1..1).filter { step -> step == 0 || axis in b.plan(s.manual + (axis to step)) }
            val old = b.display(axis, n, true)
            val next = edits[axis]?.let { " → ${b.display(axis,it)}" }.orEmpty()
            row(this, kinAxes.getValue(axis), old + next, if (options.size == 1) "无安全相邻档" else names[s.manual.getValue(axis) + 1],
                enabled = studioReady && options.size > 1) {
                if (busy || s.prepared !== b) return@row
                choose(kinAxes.getValue(axis), options.map { names[it + 1] }, options.indexOf(s.manual.getValue(axis))) { index ->
                    if (studio.kin === s && s.prepared === b) { s.manual = s.manual + (axis to options[index]); render() }
                }
            }
        }
    }
    if (blocked.isNotBlank()) note(blocked)
    if ("gpu" !in b.current) note("GPU 不支持调节或未报告基线，已从本次请求移除。")
    note(if (state) "单次最多调整 5 个百分点。仅改动的轴改为固定上限，温控仍可进一步收紧。"
        else "分类上限只会进一步限制当前策略。GPU 为 0 表示不额外限制，不是 0 MHz。")
    button("预览本机更改", studioReady && edits.isNotEmpty(), true) {
        s.advice = KinAdvice("本机手动调节，未请求云端。", s.manual)
        go("ai_kin_preview", "调节预览")
    }
    if(b.target.kind=="category" && b.target.id=="reading") {
        note("阅读是 Soc 独立分类，当前 Kin 接口未提供该分类。可在本机调节，不会混用新闻策略。")
        return
    }
    section("云端建议", kinUsage.text())
    card {
        row(this, "调节偏好", value = intentNames[s.preference], icon = "spark", enabled = !busy) {
            choose("调节偏好", intentNames, s.preference) { s.preference = it; render() }
        }
        row(this, "补充需求", s.goal.ifEmpty { "选填 · 不要填写个人信息" }, enabled = !busy) {
            input("补充需求", "最多 160 字", s.goal) { value ->
                val text = value.trim()
                if (text.codePointCount(0,text.length) > 160 || text.toByteArray().size > 480 ||
                    text.any { it.isISOControl() || it.category == CharCategory.FORMAT }) toast("内容过长或含不可用字符")
                else { s.goal = text; render() }
            }
        }
    }
    if (!kinUsage.canSend(false)) note("今日额度已用完，仍可本机调节。")
    note("云端仅给出方向，不合并手动选项。先在本机采样，核对后再发送。")
    button("采样并核对请求", studioReady && kinUsage.canSend(false)) { kinSample(s, b) }
}
