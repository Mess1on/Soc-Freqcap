// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.SystemClock
import org.json.JSONObject
import java.util.UUID

private const val KIN_TTL = 300000L
private fun kinFresh(at: Long) {
    check(SystemClock.elapsedRealtime() - at in 0L until KIN_TTL) { "目标快照已过期，请重新读取。" }
}

// fetch checks the page epoch and Activity lifecycle; also bind completion to this exact session.
private fun <T> MainActivity.kinFetch(s: KinSession, title: String, task: () -> T, done: (T) -> Unit) {
    if (!studioReady || studio.kin !== s) return
    val target = s.target
    var result: Result<T>? = null
    fetch(title, { result = runCatching { task() }; "" }) {
        if (studio.kin !== s || s.target != target) return@fetch
        result?.fold(onSuccess = done, onFailure = {
            val message = kinError(it.message ?: "读取失败，请刷新模块。")
            s.clear(); s.hardware = null; s.hardwareMessage = message; s.message = message
            if (route == "ai_kin_review" || route == "ai_kin_preview") back() else render()
        })
    }
}

internal fun MainActivity.kinReadHardware(s: KinSession) {
    if (!studioReady || s.pending || s.request != null || s.advice != null) return
    s.clear(); s.hardware = null; s.hardwareMessage = ""
    kinFetch(s, "读取完整频点", {
        val st = fields(api("status"))
        val frame = studioFields(api(KinApi.CONTEXT))
        val hw = kinHardware(frame, st)
        check(hw.mode == conf["STRATEGY"] || hw.mode.isEmpty()) { "调度模式已改变，请返回「功能」页刷新。" }
        val blocked = runCatching { requireKinFrame(st, frame, conf["STRATEGY"]) }.exceptionOrNull()
        if (blocked == null || !hw.writeCapable) hw else {
            val reason = blocked.message ?: "仅供查看。"
            hw.copy(reason = reason, domains = hw.domains.mapValues { it.value.copy(reason = reason) })
        }
    }) { hw -> s.hardware = hw; render() }
}

private fun MainActivity.kinPrepare(t: KinTarget): KinInput {
    val st = fields(api("status"))
    check(st.running() && st["screen"] == "on" && st["state"] == "normal" && st["handoff_pending"] == "0") {
        "守护未接管亮屏常态，或处于保护中，请稍后再试。"
    }
    check(st["strat"] == "1" && conf["STRATEGY"] == "smart") { "模式已变化，请返回「功能」页刷新。" }
    check(st.cpuMode() == status.cpuMode() && st.learningMatches(conf)) { "授权已变化或学习参数未加载，请刷新。" }
    val frame = requireKinFrame(st, studioFields(api(*t.prepareCommand())), "smart")
    return kinInput(t, frame, st)
}

internal fun MainActivity.kinReadTarget(s: KinSession, t: KinTarget) {
    if (!studioReady || s.pending || s.target != t || kinBlocked(t) || !status.learningMatches(conf)) return
    s.clear()
    kinFetch(s, "读取${t.title}", { kinPrepare(t) }) { b -> s.ready(b); render() }
}

internal fun MainActivity.kinSample(s: KinSession, b: KinInput) {
    if (s.prepared !== b || !studioReady || s.pending || !kinUsage.canSend(false) ||
        kinBlocked(b.target) || b.target.key == "category:reading") return
    val t = b.target
    val pref = studio.preference()
    val goal = studio.prompt()
    val at = s.at
    kinFetch(s, "采集整机负载", {
        kinFresh(at)
        b.verify(kinPrepare(t))
        val cfg = fields(api("conf_get"))
        check(cfg.learningReading() == conf.learningReading() && cfg["STRATEGY"] == "smart") { "本机学习参数已变化，请刷新。" }
        val sample = kinTelemetry(cfg,studioMetrics(api("ai_snapshot"), ""))
        b.verify(kinPrepare(t))
        kinFresh(at)
        val strategy = JSONObject().put("version", KinApi.VERSION).put("kind", t.kind)
            .put("target", t.id).put("current", JSONObject(b.current))
        JSONObject().put("requestId", UUID.randomUUID().toString().replace("-", ""))
            .put("telemetry", sample).put("strategy", strategy)
            .put("preference", pref).put("goal", goal).toString()
    }) { raw ->
        if (s.prepared === b) {
            s.request = raw; s.message = ""
            go("ai_kin_review", "发送前核对")
        }
    }
}

internal fun MainActivity.kinReview(s: KinSession) {
    val b = s.prepared ?: return note("快照无效，请返回重新读取。")
    val raw = s.request ?: return note("请求未保留，请返回重新采样。")
    val payload = JSONObject(raw)
    val sample = payload.getJSONObject("telemetry")
    section(b.target.title, "仅发送当前目标")
    card {
        row(this, "目标需求", payload.getString("goal"))
        for ((axis,v) in b.current) row(this, kinAxes.getValue(axis), value = b.display(axis,v,true))
        for ((key, info) in studioMetrics) if (sample.has(key)) row(this, info.first, value = sample.get(key).toString() + info.second)
        row(this, "完整请求", "不含计额标识", icon = "log") { showText("发送数据", payload.toString(2)) }
    }
    note("发送至 Kin 策略接口：学习偏好、整机负载与当前目标值。另附安装随机标识计额，不发包名和配置指纹。建议不会自动写入。")
    if (s.message.isNotBlank()) note(s.message)
    if (!kinUsage.canSend(s.pending)) note("今日额度已用完。")
    button(if (s.pending) "按原请求重试" else "发送并生成建议", studioReady && kinUsage.canSend(s.pending)) {
        val at = s.at
        kinFetch(s, "核对目标和采样", { kinFresh(at); b.verify(kinPrepare(b.target)); kinFresh(at) }) {
            if (!started || s.request != raw || s.prepared !== b || !kinUsage.canSend(s.pending)) return@kinFetch
            s.pending = true
            guestTune(payload) { r ->
                if (studio.kin !== s || s.request != raw || s.prepared !== b) return@guestTune
                if (!r.optBoolean("ok")) {
                    val code = r.optString("error")
                    s.pending = canRetryGuest(code)
                    s.message = guestError(code) + if (s.pending) " 重试沿用原请求。" else ""
                    if (s.pending) render() else { s.request = null; back() }
                    return@guestTune
                }
                s.request = null; s.pending = false
                val result = runCatching { kinAdvice(r, b.current.keys) }.getOrNull()
                if (result == null) { s.message = "建议格式或可调轴不匹配，没有写入。"; back(); return@guestTune }
                s.message = ""; s.advice = result
                back(); go("ai_kin_preview", "调节预览")
            }
        }
    }
    button("放弃请求", !busy, true) { s.pending = false; s.request = null; s.message = ""; back() }
}

internal fun MainActivity.kinPreview(s: KinSession) {
    val b = s.prepared ?: return note("快照无效，请返回重新读取。")
    val advice = s.advice ?: return note("没有待提交的建议。")
    val t = b.target
    val edits = b.plan(advice.steps)
    section(t.title, "${edits.size} 项更改")
    card {
        bodyText(this, advice.summary)
        for ((axis,old) in b.current) {
            val before = b.display(axis, old, true)
            val direction = advice.steps.getValue(axis)
            val next = edits[axis]
            val detail = when {
                next != null -> "$before → ${b.display(axis,next)}"
                direction == 0 -> "$before · 保持不变"
                direction > 0 && !b.allowRaise -> "$before · 受保护，未调高"
                else -> "$before · 跟随内置、无需限制或没有安全相邻档"
            }
            row(this, kinAxes.getValue(axis), detail, if (next != null) "将修改" else "不写入")
        }
    }
    if (edits.isEmpty()) note("没有可安全执行的更改，不会写入。")
    else {
        val text = if (t.kind == "state") "修改项将固定为百分比，不再跟随原动态基线。" else "仅更新此分类，其他分类和应用名单不变。"
        note(text + "实际运行上限仍受温控、供电与系统策略限制。")
        button("确认并应用", studioReady) {
            ask("提交${t.title}？", "$text\n将重新核对模式、状态、频表与配置指纹。只有一致时才提交 ${edits.size} 项更改。", "写入") {
                if (!started || !studioReady || route != "ai_kin_preview" || studio.kin !== s || s.advice !== advice || s.prepared !== b) return@ask
                if (kinBlocked(t)) {
                    s.clear(); s.message = "该目标有未保存的草稿，请先保存或撤销。"; back(); return@ask
                }
                val at = s.at
                // Consume the preview before dispatch. A failed, interrupted or ambiguous write is not retryable.
                s.clear(); s.hardware = null; s.message = "已发起提交，结果未确认前请重新读取。"
                kinFetch(s, "写入并核对保存值", {
                    kinFresh(at)
                    val fresh = kinPrepare(t)
                    b.verify(fresh)
                    val command = fresh.command(advice.steps)
                    kinFresh(at)
                    val reply = api(*command)
                    try {
                        fresh.verifySaved(advice.steps, studioFields(reply))
                        val cfg = fields(api("conf_get"))
                        val st = fields(api("status"))
                        val saved = if (t.kind == "state") cfg else fields(api("cat_get"))
                        check(cfg["STRATEGY"] == "smart" && st["strat"] == "1" && edits.all { (axis,n) ->
                            saved[t.savedKey(axis)] == n.toString()
                        })
                        cfg to st
                    } catch (_: Exception) { error("已提交但保存值或模式未确认，请刷新并重新读取，不要重复提交。") }
                }) { (cfg,st) ->
                    conf = cfg; status = st; undo = null
                    if (t.kind == "category") policyData.category = null
                    s.message = "${t.title}已核对 ${edits.size} 项保存值。实际生效以守护重新加载后的读回为准。"
                    back()
                }
            }
        }
    }
    button("放弃预览", !busy, true) { s.advice = null; back() }
}
