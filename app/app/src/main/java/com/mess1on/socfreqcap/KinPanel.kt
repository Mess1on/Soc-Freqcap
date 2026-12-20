// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

internal enum class TuneScope(val text: String) {
    LEARN("学习参数"), STATE("智能策略"), CATEGORY("应用分类"), PROFILE("性能配置")
}

// A table, an old v3 status, or an ai_mode response alone is never an authorization.
internal fun Fields.hasKinAxes() = downOnlyCpu() && running() && get("kin_protocol") == "3" &&
    get("kin_tune_axes") == "1" && get("kin_fresh") == "1" && get("cpu_control") == "downonly" && get("min_control") == "system" &&
    get("cap_only") == "1" && get("disabled") == "0" && get("safemode") == "0" && get("paused") == "0" &&
    get("walt_cap_pending") == "0" && get("walt_cap_active") == "0" && get("handoff_pending") == "0" &&
    get("state") == "normal" && get("screen") == "on" && get("gpu_competitor") == "0" &&
    get("fas_pending") != "1" && get("fas_effective") != "1" && get("fas_state") != "pending" &&
    get("reason") == "-" && get("fgtype") != "0" && get("fsm") != "5" &&
    listOf("th", "bcut", "hrs", "hrh").none { it in this && get(it) != "0" } &&
    number("temp") in 1L..53L && number("batt") in 21L..100L

internal fun Fields.learningAvailable() = hasKinAxes() && get("strat") == "1" && get("fsm_learn") == "1" &&
    get("fsm_bounds") == "1" && loadedLearning() != null

internal fun Fields.learningMatches(cfg: Fields) = learningAvailable() && cfg["STRATEGY"] == "smart" &&
    cfg["FSM_BOUNDS"] == "1" && cfg["FSM_LEARN"] == "1" && loadedLearning() == cfg.learningReading()

internal fun Fields.kinEnabled(mode: String?) = hasKinAxes() && when (mode) {
    "smart" -> learningAvailable()
    "cap" -> get("strat") == "0"
    else -> false
}

internal fun Fields.alphaReading(): Int? = get("alpha")?.toIntOrNull()?.takeIf { it in 0..1000 && it.toString() == get("alpha") }

// The automatic increase is bounded again against a fresh alpha immediately before submission.
internal fun safeBias(old: Int, next: Int, alpha: Int?): Boolean = old in 0..1000 && next in 0..1000 &&
    kotlin.math.abs(old - next) <= 500 && (next <= old || (alpha != null && alpha in 0..1000 &&
    next <= 500 && next - old <= 100 && alpha + (next - old) <= 1000))

internal fun Fields.learningReading(): Map<String,Int>? = runCatching {
    val (a,b,c) = kinLearning(this)
    linkedMapOf(BIAS_KEY to a.toInt(), HISTORY_KEY to b, LEARN_KEY to c)
}.getOrNull()

internal fun Fields.loadedLearning(): Map<String,Int>? {
    if (!running() || get("smart_tuning_protocol") != "2" || get("strat") != "1" ||
        get("state") != "normal" || get("screen") != "on" || get("handoff_pending") != "0") return null
    return mapOf(BIAS_KEY to get("battery_bias").orEmpty(), HISTORY_KEY to get("learn_progress").orEmpty(),
        LEARN_KEY to get("learn_rate").orEmpty()).learningReading()
}

internal fun MainActivity.kinPair(items: List<String>, selected: Int = -1, enabled: Boolean, tap: (Int) -> Unit) {
    // COUI consumes a list of elements; the detached Views page is never displayed.
    if (coui) {
        val entry = history.lastOrNull()
        card {
            items.forEachIndexed { id, text ->
                row(this, text, enabled = enabled, marked = if (selected >= 0) id == selected else null) {
                    if (enabled && !busy && history.lastOrNull() === entry) tap(id)
                }
            }
        }
        return
    }
    val columns = TabLayout.columns(resources.configuration.screenWidthDp, resources.configuration.fontScale)
    items.indices.chunked(columns).forEach { indexes ->
        val box = horizontal()
        indexes.forEachIndexed { slot, id ->
            val text = items[id]
            val v = actionLabel(text, secondary = selected != id, enabled = enabled) { if (!busy) tap(id) }
            v.isSelected = selected == id
            box.addView(v,lp(0,-2,1f).apply { if (slot != 0) marginStart = dp(9) })
        }
        page.addView(box,lp().apply { bottomMargin = dp(8) })
    }
}

internal fun MainActivity.localDirections(canRaise:Boolean, enabled:Boolean, tap:(Int)->Unit) {
    section("本地预览", "不联网")
    if (canRaise) kinPair(listOf("更省电", "更流畅"),enabled=enabled) { tap(if(it==0) -1 else 1) }
    else button("更省电",enabled,true) { tap(-1) }
}

internal fun MainActivity.kinCurrent(s:StudioState) {
    val saved=conf.learningReading()
    val loaded=status.loadedLearning()
    val applied=status.learningMatches(conf)
    val unlocked = !busy && !s.hasRequest && !profileInFlight()
    val mode=when(status["strat"]) {"1"->"智能调度";"0"->"固定限频";else->"未确认"}
    section("当前配置参数",if(ready && active)mode else "未连接守护")
    card {
        row(this,"运行模式",when {
            demo -> "演示数据，不会写入"
            !active -> "请先连接并启动配套模块"
            !pSmart || status["strat"]!="1" -> "学习与智能策略需要亮屏智能档"
            applied -> "守护已加载 · 当前偏向 ${status.alphaReading() ?: "—"} / 1000"
            else -> "已保存与实际加载分开显示，刷新后再调节"
        }, "刷新", "refresh", enabled=studioReady && unlocked) { refreshStudio(s) }
        val shown = loaded ?: saved
        if (shown != null) {
            fun value(k:String,n:Int) = when {
                k==HISTORY_KEY && n<0 -> status.number("learning_weight").takeIf { applied && it in 0L..1000L }?.let { "自动 · $it / 1000" } ?: "自动"
                k==LEARN_KEY && n==0 -> "暂停"
                k==BIAS_KEY -> n.toString()
                else -> "$n / 1000"
            }
            for ((key,title) in listOf(BIAS_KEY to "省电倾向偏移", HISTORY_KEY to "学习进度", LEARN_KEY to "学习速度")) {
                val current=shown.getValue(key)
                val pendingValue=saved?.get(key)
                val detail=when {
                    loaded==null -> "已保存，未确认生效"
                    pendingValue==null -> "守护读数，保存值未确认"
                    pendingValue!=current -> "待加载：${value(key,pendingValue)}"
                    !applied -> "守护读数，暂不可调"
                    else -> ""
                }
                row(this,title,detail,value(key,current))
            }
        } else bodyText(this,"未读到完整学习参数，保留现有策略。")
    }
    if(maxOf(saved?.get(BIAS_KEY) ?: 0, loaded?.get(BIAS_KEY) ?: 0)>500) note("省电偏移较高，可能影响亮屏响应。")
    section("调节范围", "每次一个目标")
    kinPair(TuneScope.values().map { it.text }, if (s.extra) -1 else s.scope.ordinal, unlocked) {
        val pick=TuneScope.values()[it]
        if (s.scope!=pick || s.extra) {
            invalidateProfile(); s.selectScope(pick); render(false); readScope(s)
        }
    }
    if (s.hasRequest || profileInFlight()) note("请先核对或放弃待发请求，再切换目标。")
}
