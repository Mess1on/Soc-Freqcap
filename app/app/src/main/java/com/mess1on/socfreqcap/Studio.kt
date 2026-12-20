// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.SystemClock
import java.util.WeakHashMap

// Only UI data, never a View, callback or Activity. Nothing from a sample is persisted.
internal class StudioState(val root: String?, val linked: Boolean, val strategy: String?, val cpuMode: CpuMode = CpuMode.LEGACY) {
    val gpuOnly get() = cpuMode != CpuMode.LEGACY
    val kin = KinSession()
    var aiEntry: Any? = null
    var fpsEntry: Any? = null
    var pkg = ""
    var fpsPkg = ""
    var filter = ""
    var shown = 24
    var frame: StudioFrame? = null
    var current: StudioBase? = null
    var request: StudioRequest? = null
    var pending = false
    var draft: StudioDraft? = null
    var cloudDraft: StudioDraft? = null
    var message = ""
    var preset = 0
    var custom = ""
    var goal = ""
    val answers = IntArray(5)
    fun discard() {
        request = null; pending = false; draft = null; cloudDraft = null; message = ""
    }
    fun target(value: String) {
        if (pkg == value) return
        discard(); current = null; pkg = value; answers.fill(0)
        preset = 0; custom = ""; goal = ""
    }
    fun freshFrame(): StudioFrame? = frame?.takeIf { it.pkg == pkg && SystemClock.elapsedRealtime() - it.at in 0L until 300000L }
}
private val studios = WeakHashMap<MainActivity, StudioState>()
internal val MainActivity.studio: StudioState get() {
    val old = studios[this]
    val mode = status.cpuMode()
    if (old != null && old.root == rootDir && old.linked == ready && old.strategy == conf["STRATEGY"] && old.cpuMode == mode) return old
    return StudioState(rootDir, ready, conf["STRATEGY"], mode).also { studios[this] = it }
}
internal val MainActivity.studioReady get() = ready && !demo && !busy
internal fun MainActivity.studioName(pkg: String) = installed.firstOrNull { it.first == pkg }?.second
    ?.filterNot { it.isISOControl() || it.category == CharCategory.FORMAT }?.take(64)?.ifBlank { null } ?: pkg

internal fun MainActivity.drawStudio() {
    val s = studio
    // Treat arguments as entry defaults. Returning from the picker must not undo a selection.
    when (route) {
        "ai" -> {
            if (s.aiEntry !== history.last()) {
                s.aiEntry = history.last()
                if (studioTarget(args)) s.target(args)
            }
            studioHome(s)
        }
        "fps" -> {
            if (s.fpsEntry !== history.last()) {
                s.fpsEntry = history.last()
                if (studioTarget(args)) s.fpsPkg = args
            }
            studioFrames(s)
        }
        "quota" -> drawGuestQuota()
        "ai_kin" -> {
            if (s.kin.entry !== history.last()) {
                s.kin.entry = history.last()
                kinTarget(args)?.let { s.kin.select(it) }
            }
            kinHome(s.kin)
        }
        "ai_profiles" -> profilePage()
        "ai_kin_review" -> kinReview(s.kin)
        "ai_kin_preview" -> kinPreview(s.kin)
        "ai_pick" -> studioPicker(s, args == "fps")
        "ai_prompts" -> studioPrompts(s)
        "ai_survey" -> studioSurvey(s)
        "ai_review" -> studioReview(s)
        "ai_preview" -> studioPreview(s)
        else -> note("此页面不可用，请返回重新选择。")
    }
}

private fun MainActivity.studioHome(s: StudioState) {
    val base = s.current
    val app = s.pkg.isNotEmpty()
    val mode = base?.title ?: when (conf["STRATEGY"]) { "smart" -> "智能调度"; "cap" -> "固定限频"; else -> "未确认模式" }
    if (downOnlyCpu) note("AI 仅调节 GPU。CPU Max 请在全局上限按簇设置；游戏和满血应用交还系统。")
    else if (restrictedCpu) note("仅调节 GPU。旧 CPU 与学习参数保留但不用于限频；游戏和满血应用交还系统。")
    if (!app) card {
        row(this, "智能目标", if (restrictedCpu) "智能模式按负载状态或分类调节 GPU" else if (pSmart) "按负载状态或应用分类调节 CPU / GPU" else "状态与分类需智能模式，固定上限请用下方整机调节",
            icon = "layers", enabled = !busy, link = true) { go("ai_kin", "智能目标") }
        row(this, "性能画像", "八组独立预设 · 真实频点与 AI 方向建议", icon="sliders", enabled=!busy, link = true) { go("ai_profiles", "性能画像") }
    }
    section("调节范围", mode)
    card {
        row(this, if (app) studioName(s.pkg) else "整台设备", if (app) s.pkg else "也可只调节一个应用", icon = if (app) "app" else "cpu", enabled = !busy, link = true) {
            s.filter = ""; s.shown = 24; go("ai_pick", "调节范围", "ai")
        }
        if (!restrictedCpu || app || !pSmart) row(this, if (base == null) "读取当前配置" else "重新读取配置", "只在本机核对守护和可调参数", icon = "refresh", enabled = studioReady, tint = accent) { studioRead(s) }
    }
    if (restrictedCpu && !app && pSmart) {
        note("整机调节请使用上方智能目标或性能画像；也可选择单个应用。")
        card {
            row(this, frequencyTitle, icon=if(downOnlyCpu)"cpu" else "gpu", link = true) { go("cfg_freq", frequencyTitle) }
            row(this, "AI 调节额度", value=guestUsage.text(), icon="chart", link = true) { go("quota", "AI 调节额度") }
            row(this, "帧提交采样", icon="pulse", link = true) { go("fps", "帧提交采样") }
        }
        return
    }
    if (s.message.isNotBlank()) note(s.message)
    if (s.draft != null) button("查看参数预览", !busy) { go("ai_preview", "参数预览") }
    if (s.request != null) button(if (s.pending) "检查并重试同一请求" else "查看待发送的数据", !busy) { go("ai_review", "发送前核对") }
    if (base != null) {
        section("当前参数", "本机快照")
        card {
            for ((k, limit) in base.allowed) {
                val n = base.before.getValue(k)
                val sub = if (k == HISTORY_KEY && n == -1 && base.weight != null) "当前 ${base.weight} / 1000" else ""
                row(this, limit.title, sub, base.display(k, n))
            }
            row(this, "硬件与配置明细", icon = "info") { showText("本机配置", base.context.toString(2)) }
        }
    } else if (ready && !active) note("请先确认限频守护正在运行，并保持亮屏。")
    if (!app && conf["STRATEGY"] == "smart") card {
        row(this, "问答调优", "仅在本机计算，可与云端建议合并", icon = "sliders", enabled = !busy && !s.pending, link = true) { go("ai_survey", "问答调优") }
    }
    section("云端建议")
    card {
        row(this, "调节目标", s.prompt(), icon = "spark", enabled = !busy && !s.pending, link = true) { go("ai_prompts", "调节目标") }
        row(this, "AI 调节额度", "免登录 · 北京时间零点重置", guestUsage.text(), "chart", enabled = !busy, link = true) { go("quota", "AI 调节额度") }
        row(this, "帧提交采样", "可选 · 与屏幕显示帧率不同", icon = "pulse", enabled = !busy, link = true) { go("fps", "帧提交采样", s.pkg) }
    }
    if(!guestUsage.canSend(s.pending))note("今日 3 次免登录建议已用完。明天可继续使用，本机问答不消耗额度。")
    else note("无需登录。先采样，再核对发送内容。云端只给建议，确认后才写入。")
    button(if (app) "采样目标应用" else "采样整机负载", studioReady && base != null && !s.pending && guestUsage.canSend(false)) { studioSample(s) }
    if (base == null) note("请先读取当前配置。")
}
