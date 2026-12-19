// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.widget.LinearLayout
import java.util.WeakHashMap

internal fun MainActivity.drawPolicy() {
    if (restrictedCpu && route in setOf("tuning", "threads", "cfg_threads", "cfg_fas", "cfg_learn")) {
        note("CPU 由系统调度，旧调频与线程设置保留但不生效。")
        restrictedCpuCard()
        return
    }
    when (route) {
        "policy" -> policyHome()
        "smart" -> smartPage()
        "cfg_state" -> statePage()
        "cfg_learn" -> learnPage()
        "cfg_temp" -> tempPage()
        "global" -> globalPage()
        "cap" -> capPage()
        "cfg_freq" -> frequencyPage()
        "cfg_limits" -> limitsPage()
        "tuning" -> kernelPage()
        "threads" -> threadPage()
        "cfg_threads" -> threadTuning()
        "fas" -> fasPage()
        "cfg_fas" -> fasTuning()
        "cfg_games" -> fasGames()
        "categories", "cfg_category" -> categoryPage()
        else -> note("此设置不可用")
    }
}

// Activity 重画时只保留纯数据；切换模块、断连时不复用旧草稿。
internal class PolicyState(val root: String?, val connected: Boolean, val cpuMode: CpuMode) {
    val drafts = mutableMapOf<String, MutableMap<String, String>>()
    var preset: Fields? = null
    var category: Fields? = null
    var categoryBasis = ""
    var games: Fields? = null
    var count = 32
    var kernel = ""
    var cores: Fields = emptyMap()
    fun hint(page: String) = if (drafts[page].isNullOrEmpty()) "" else "待保存"
    fun clearCategories() {
        category = null
        drafts.keys.filter { it.startsWith("cat:") }.forEach { drafts.remove(it) }
    }
}
private val policies = WeakHashMap<MainActivity, PolicyState>()
internal val MainActivity.policyData: PolicyState get() {
    val s = policies[this]
    val mode = status.cpuMode()
    if (s != null && s.root == rootDir && s.connected == ready && s.cpuMode == mode) return s
    return PolicyState(rootDir, ready, mode).also { policies[this] = it }
}
internal val MainActivity.restrictedCpu get() = !demo && status.restrictedCpu()
internal val MainActivity.downOnlyCpu get() = !demo && status.downOnlyCpu()
internal val MainActivity.capOnly get() = !demo && (restrictedCpu || status["cap_only"] == "1")
internal val MainActivity.frequencyTitle get() = if (status.systemCpu()) "GPU 上限" else "CPU / GPU 上限"
internal val MainActivity.pWritable get() = ready && !demo && !busy
internal val MainActivity.pCap get() = conf["STRATEGY"] == "cap" && status["strat"] != "1"
internal val MainActivity.pSmart get() = conf["STRATEGY"] == "smart"

internal fun MainActivity.modeHint(smart: Boolean = false) {
    when {
        !ready || demo -> note("只读预览 · 未连接可写模块")
        smart && !pSmart -> note("只读 · 在策略页切换到智能调度后可调整")
        !smart && !pCap -> note(if (conf["STRATEGY"] == "cap") "等待守护载入固定限频，请刷新状态" else "只读 · 切回固定限频后可调整，设置已保留")
        !active -> note("守护未运行 · 保存后下次启动生效")
    }
}

private fun MainActivity.policyHome() {
    val selected = conf["STRATEGY"]
    section("调度模式", if (!ready) "只读" else status.summary())
    card {
        fun mode(id: String, title: String, text: String, mark: String) {
            val chosen = selected == id
            row(this, title, text, if (chosen) "已选" else "", mark,
                enabled = chosen || (pWritable && "STRATEGY" in conf), tint = if (chosen) accent else ink,
                action = if (chosen) null else ({
                    val detail = if (downOnlyCpu) "CPU Max 与 GPU 上限只降不升。Min、WALT 和调速器归系统；游戏与满血应用仅撤回模块持有的限制。"
                    else if (restrictedCpu) "只调整 GPU 上限。CPU 和 WALT 只读；名单游戏和满血应用交还系统。"
                    else if (capOnly) "只管理 CPU / GPU 上限。名单游戏和满血应用交还系统，保留厂商温控限制。"
                    else if (id == "smart") "按负载和温度调节。游戏调频、线程分配和内核调优暂停，设置保留。"
                    else "按已保存的分簇上限调度，同时恢复已开启的游戏和线程策略。"
                    ask("切换到$title？", detail, "切换") {
                        if (pWritable && route == "policy" && conf["STRATEGY"] == selected)
                            save(mapOf("STRATEGY" to id)) { policyData.clearCategories() }
                    }
                }))
        }
        mode("cap", "固定限频", if(downOnlyCpu) "分簇 CPU Max 与独立 GPU 上限" else if(restrictedCpu) "自定日常 GPU 上限" else "自定各簇上限与游戏策略", "gauge")
        mode("smart", "智能调度", if(downOnlyCpu) "只降不升，不超手动上限" else if(restrictedCpu) "按负载切换 GPU 档位" else "根据负载与温度自动换档", "spark")
    }
    section("频率管理", status.strategy())
    card {
        row(this,frequencyTitle,"按硬件频点或百分比选择",policyData.hint("cfg_freq"),if(status.systemCpu())"gpu" else "cpu"){go("cfg_freq",frequencyTitle)}
        if(restrictedCpu)row(this,"游戏与满血应用","交还系统调度 · 管理应用场景",icon="game"){go("apps","应用")}
        row(this,"性能画像",if(restrictedCpu)"仅调节 GPU 额外上限" else "单独编辑、预览和启用",icon="layers"){go("ai_profiles","性能画像")}
    }
    if(restrictedCpu)restrictedCpuCard()
    fun smartGroup() {
        section("智能调度", if (pSmart) "" else "只读")
        card {
            row(this, "六态与智能设置", if (restrictedCpu) "GPU 档位、温度阈值" else "负载上限、学习、温度阈值", icon = "layers") { go("smart", "智能策略") }
            row(this, "智能监控", icon = "chart") { go("monitor", "智能监控") }
        }
    }
    fun capGroup() {
        section("固定限频", if (pCap) "" else "只读")
        card {
            row(this, "限频策略", if (restrictedCpu) "$frequencyTitle、熄屏与交权" else "性能强度、分簇与核心控制", icon = "sliders") { go("cap", "限频策略") }
            if (!capOnly) {
                row(this, "线程分配", icon = "cpu") { go("threads", "线程分配") }
                row(this, "内核参数调优", icon = "gear") { go("tuning", "内核参数调优") }
            }
            val gameTitle = if (capOnly) "FAS 帧率观察" else "FAS 帧感调频"
            row(this, gameTitle, icon = "game") { go("fas", gameTitle) }
            if (restrictedCpu) row(this, "频率读回", "CPU 系统读数与 GPU 实际上限", icon = "chart") { go("readback", "上限明细") }
            else if (capOnly) row(this, "CPU / WALT", "只跟随已确认的 CPU 上限", status.waltSummary(), "cpu") { go("readback", "上限明细") }
        }
    }
    if (pSmart) smartGroup() else capGroup()
    section("通用")
    card {
        row(this, "AI 调节", icon = "star") { go("ai", "AI 调节") }
        row(this, "全局配置", if (restrictedCpu) "低电与夜间" else if (capOnly) "辅助调速、低电与夜间" else "辅助调速、低电与夜间、系统优化", icon = "bolt") { go("global", "全局配置") }
        row(this, "分类上限", icon = "app") { go("categories", "分类上限") }
        row(this, "后台与休眠", icon = "moon") { go("sleep", "后台与休眠") }
    }
    if (pSmart) capGroup() else smartGroup()
}

// 每页一个提交范围。仅保留变更的键，未修改的项始终跟随最新快照。
internal class PolicyForm(
    private val a: MainActivity,
    private val allowed: Boolean,
    private val id: String = a.route,
    private val source: Fields = a.conf
) {
    private val page = a.route
    private val argument = a.args
    private val store = a.policyData
    private val draft = store.drafts.getOrPut(id) { mutableMapOf() }
    val pending get() = draft.isNotEmpty()
    val canEdit get() = allowed && a.pWritable && a.route == page && a.args == argument && a.policyData === store
    val patch: Fields get() = draft.toMap()
    fun value(k: String, fallback: String = "") = draft[k] ?: source[k].orEmpty().ifEmpty { fallback }
    fun n(k: String, default: Int = 0) = value(k).toIntOrNull() ?: default
    fun on(k: String, default: Int = 0) = n(k, default) == 1
    fun put(k: String, v: String, default: String = "") {
        if (!canEdit || k !in source) return
        if (v == source[k].orEmpty().ifEmpty { default }) draft.remove(k) else draft[k] = v
    }
    fun stage(k: String, v: Int, default: Int) {
        put(k, v.toString(), default.toString())
        a.render()
    }
    fun reset() { draft.clear() }
    fun flag(box: LinearLayout, k: String, title: String, hint: String = "", default: Int = 0, enabled: Boolean = true) {
        a.toggle(box, title, hint, on(k, default), canEdit && enabled && k in source) {
            stage(k, if (it) 1 else 0, default)
        }
    }
    fun bar(box: LinearLayout, k: String, title: String, range: IntRange, default: Int,
            unit: String = "", hint: String = "", enabled: Boolean = true) {
        a.slider(box, title, hint, n(k, default).coerceIn(range), range, unit = unit,
            enabled = canEdit && enabled && k in source) { v -> if (v in range) stage(k, v, default) }
    }
    fun pick(box: LinearLayout, k: String, title: String, options: List<String>, default: Int = 0, hint: String = "") {
        val i = n(k, default)
        a.row(box, title, hint, options.getOrNull(i) ?: "未知", enabled = canEdit && k in source) {
            a.choose(title, options, i) { if (it in options.indices) stage(k, it, default) }
        }
    }
    fun number(box: LinearLayout, k: String, title: String, max: Int, unit: String) {
        val v = n(k, -1)
        a.row(box, title, value = if (v == -1) "跟随预设" else "$v $unit", enabled = canEdit && k in source) {
            a.input(title, "0–$max $unit，-1 跟随预设", v.toString()) {
                val next = it.trim().toIntOrNull()
                if (next == null || next !in -1..max) a.toast("请填写 -1 至 $max 的整数") else stage(k, next, -1)
            }
        }
    }
    fun finish(error: String? = null, confirm: String = "", batch: Fields = patch,
               custom: (() -> Unit)? = null, after: (() -> Unit)? = null) {
        if (!pending) return
        if (error != null) a.note(error)
        a.button("保存更改", canEdit && error == null && batch.isNotEmpty()) {
            fun submit() {
                if (!canEdit || error != null || !pending) return
                if (custom != null) custom() else a.save(batch) { reset(); after?.invoke() }
            }
            if (confirm.isEmpty()) submit() else a.ask("保存更改？", confirm, "保存") { submit() }
        }
        a.button("撤销更改", !a.busy, true) { reset(); a.render() }
    }
}
