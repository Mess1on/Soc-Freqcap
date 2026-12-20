// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import java.util.WeakHashMap

// Page-scoped. No Activity or sampled telemetry is persisted.
internal class StudioState(val root: String?, val linked: Boolean, val strategy: String?, val cpuMode: CpuMode = CpuMode.LEGACY) {
    val gpuOnly get() = cpuMode != CpuMode.LEGACY
    val kin = KinSession()
    var aiEntry: Screen? = null
    var scope = if (strategy == "cap") TuneScope.PROFILE else TuneScope.LEARN
    var extra = false
    var pkg = ""
    var filter = ""
    var shown = 24
    var current: StudioBase? = null
    var request: StudioRequest? = null
    var pending = false
    var draft: StudioDraft? = null
    var cloudDraft: StudioDraft? = null
    var message = ""
    var preset = 0
    var goal = ""
    var readAt = 0L
    val answers = IntArray(5)
    fun discard() {
        request = null; pending = false; draft = null; cloudDraft = null; message = ""
    }
    val hasRequest get() = request != null || pending || kin.request != null || kin.pending
    fun selectScope(next: TuneScope) {
        extra = false; scope = next; pkg = ""; current = null; discard(); answers.fill(0)
        kin.clear(); kin.hardware = null; kin.hardwareMessage = ""; kin.target = when (next) {
            TuneScope.STATE -> kinTarget("state:deep_idle")
            TuneScope.CATEGORY -> kinTarget("category:video")
            else -> null
        }
    }
    fun target(value: String) {
        discard(); current = null; pkg = value; answers.fill(0); kin.clear()
        kin.target = null; kin.hardware = null; kin.hardwareMessage = ""
        extra = value.isNotEmpty() || strategy == "cap"
        if (!extra) scope = TuneScope.LEARN
    }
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

internal fun MainActivity.readScope(s: StudioState) {
    if (!started || !studioReady || studio !== s || s.hasRequest || profileInFlight() || !status.kinEnabled(s.strategy)) return
    when {
        s.extra -> studioRead(s)
        s.scope == TuneScope.PROFILE -> readSelectedProfile()
        !pSmart || !status.learningMatches(conf) -> return
        s.scope == TuneScope.LEARN -> studioRead(s)
        else -> s.kin.target?.takeUnless { kinBlocked(it) }?.let { kinReadTarget(s.kin, it) }
    }
}

internal fun MainActivity.refreshStudio(s: StudioState) {
    if (studio !== s || !studioReady || s.hasRequest || profileInFlight()) return
    s.discard(); s.current=null; s.kin.clear(); s.kin.hardware=null; invalidateProfile()
    var newConfig: Fields = emptyMap()
    fetch("读取本机配置", {
        newConfig = fields(api("conf_get"))
        check(newConfig["STRATEGY"] in listOf("cap","smart")) { "配置不完整" }
        api("status")
    }) { text ->
        val frame=fields(text)
        check(frame["alive"] in listOf("0","1")) { "守护未返回状态" }
        if (studio !== s) return@fetch
        if (newConfig != conf) undo=null
        conf=newConfig; status=frame; render(false)
        if (studio === s) readScope(s)
    }
}

internal fun MainActivity.drawStudio() {
    val s=studio
    when (route) {
        "ai", "ai_kin" -> {
            if (s.aiEntry !== history.last()) {
                s.aiEntry=history.last()
                invalidateProfile()
                if (route=="ai_kin") {
                    val t=kinTarget(args)
                    s.selectScope(if(t?.kind=="category") TuneScope.CATEGORY else TuneScope.STATE)
                    if(t!=null)s.kin.select(t)
                } else if (studioTarget(args)) s.target(args)
                else s.selectScope(if(pSmart) TuneScope.LEARN else TuneScope.PROFILE)
                // Only a local read. Never send a tuning request on page entry.
                val entry=s.aiEntry
                main.post { if (started && studio===s && history.lastOrNull()===entry && studioReady) refreshStudio(s) }
            }
            kinCurrent(s)
            when {
                s.extra -> studioHome(s)
                s.scope==TuneScope.LEARN -> studioHome(s)
                s.scope==TuneScope.PROFILE -> profilePage()
                else -> kinHome(s.kin)
            }
            if(!s.hasRequest && !profileInFlight()) card {
                row(this, "调节单个应用", "只读取你选择的应用，不发送应用列表", icon="app", enabled=studioReady, link=true) {
                    s.filter="";s.shown=24;go("ai_pick","选择应用")
                }
                if (s.strategy == "cap" && !s.extra) row(this,"固定模式 · 整机调节","不更改调度模式",icon="gpu",enabled=studioReady){
                    invalidateProfile(); s.target(""); render(false); readScope(s)
                }
                row(this,"AI 调节额度", "免登录 · 北京时间零点重置",guestUsage.text(),"chart",enabled=!busy,link=true){go("quota","AI 调节额度")}
            }
        }
        "quota" -> drawGuestQuota()
        "ai_profiles" -> profilePage()
        "ai_kin_review" -> kinReview(s.kin)
        "ai_kin_preview" -> kinPreview(s.kin)
        "ai_pick" -> studioPicker(s)
        "ai_prompts" -> studioPrompts(s)
        "ai_survey" -> studioSurvey(s)
        "ai_review" -> studioReview(s)
        "ai_preview" -> studioPreview(s)
        else -> note("此页面不可用，请返回重新选择。")
    }
}

private fun MainActivity.studioHome(s: StudioState) {
    val app=s.pkg.isNotBlank()
    if (!s.extra && !pSmart) {
        note("学习参数仅在智能调度下生效。不会自动切档。")
        button("查看调度模式", !busy, true) { go("policy","调度模式") };return
    }
    if(!status.kinEnabled(s.strategy) || (!s.extra && !status.learningMatches(conf))) {
        if (s.message.isNotBlank()) note(s.message)
        note("当前只读。请确认配套模块正在亮屏常态，未处于温电保护或交权中。智能档还需启用学习，并等候守护加载已保存的参数。")
        return
    }
    if (s.message.isNotBlank()) note(s.message)
    val base=s.current
    if (app) section("单应用调节",studioName(s.pkg))
    if (s.draft!=null) button("查看调节预览",!busy) {go("ai_preview","调节预览")}
    if (s.request!=null) {
        button(if(s.pending) "按原请求重试" else "查看待发送数据",!busy){go("ai_review","发送前核对")}
        return
    }
    if (base==null || s.extra) card {
        row(this,if(base==null)"读取调节基线" else "刷新调节基线",if(app) s.pkg else "本机读取，不会提交参数",icon="refresh",enabled=studioReady) {studioRead(s)}
    }
    if (base!=null && s.extra) card {
        for ((key,limit) in base.allowed) row(this,limit.title,value=base.display(key,base.before.getValue(key)))
    }
    goalCard(s)
    button("AI 调节",studioReady && base!=null && guestUsage.canSend(false)){studioSample(s)}
    if(!guestUsage.canSend(false))note("今日建议额度已用完。本地预览不受影响。")
    else note("先采集本机负载，核对后再发送。建议需预览并确认才会写入。")
    if (!s.extra && pSmart) {
        section("问答调优", "仅在本机")
        button(if(s.answers.any{it!=0}) "继续问答" else "开始问答",studioReady && base!=null,true){go("ai_survey","问答调优")}
        note("可单独预览，也可以合并已有 AI 建议。你明确选择的答案优先。")
    }
}

internal fun MainActivity.goalCard(s:StudioState) {
    card {
        row(this, "调节目标", s.prompt(), if(s.goal.isBlank()) intentNames[s.preset] else "自定义", "spark", enabled=!busy && !s.pending && !s.kin.pending, link=true) { go("ai_prompts","调节目标") }
    }
}
