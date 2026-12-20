// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.SystemClock
import org.json.JSONObject
import java.util.UUID
import java.util.WeakHashMap

// Same lifetime as StudioState. No view, Activity, package, or persisted samples in this map.
private class ProfileSession {
    var entry: Screen? = null
    var id = "balance"
    var base: ProfileInput? = null
    var at = 0L
    var manual: Map<String, Int> = emptyMap()
    var message = ""
    var request: String? = null
    var retry = false
    var advice: KinAdvice? = null
    val previous = mutableMapOf<String, ProfileChange>()
    var awaiting: ProfileChange? = null

    fun clear(text: String = "") {
        base = null; manual = emptyMap(); request = null; retry = false; advice = null; message = text
    }
    fun select(target: String) {
        clear(); id = target
    }
    fun ready(b: ProfileInput, text: String = "") {
        clear(text); base = b; at = SystemClock.elapsedRealtime()
    }
}

private val sessions = WeakHashMap<StudioState, ProfileSession>()
private val MainActivity.profiles get() = sessions.getOrPut(studio) { ProfileSession() }
private val MainActivity.profileRoute get() = route=="ai_profiles" || (route in listOf("ai","ai_kin") && !studio.extra && studio.scope==TuneScope.PROFILE)
private val MainActivity.profileReady get() = studioReady && profileRoute
internal fun MainActivity.invalidateProfile() { profiles.clear() }
internal fun MainActivity.profileInFlight() = profiles.request!=null || profiles.retry
private fun MainActivity.current(s: ProfileSession, b: ProfileInput) =
    started && profileReady && profiles === s && s.base === b && s.id == b.target
private fun profileFresh(at: Long) {
    check(SystemClock.elapsedRealtime() - at in 0L until 300000L) { "画像快照已过期，请重新读取。" }
}
private fun profileLabel(id: String) = profileNames[id] ?: "跟随原策略"
private fun ProfileInput.caps() = current.entries.joinToString("\n") { (k, n) -> "${kinAxes.getValue(k)}  ${profileMHz(k, n)}" }

private fun MainActivity.readProfile(id: String): ProfileInput {
    val st = fields(api("status"))
    val mode = conf["STRATEGY"]
    check(st.cpuMode() == status.cpuMode() && st.kinEnabled(mode)) { "当前为只读状态，请核对模式与授权。" }
    if (mode == "smart") check(st.learningMatches(conf)) { "学习参数尚未同步，请刷新。" }
    val f = requireKinFrame(st, studioFields(api(*profilePrepare(id))), mode)
    return profileInput(id, mode, f, st)
}

private fun <T> MainActivity.profileFetch(s: ProfileSession, title: String, work: () -> T, done: (T) -> Unit) {
    if (!started || !profileReady || profiles !== s) return
    val target = s.id
    var result: Result<T>? = null
    fetch(title, { result = runCatching { work() }; "" }) {
        if (!profileRoute || profiles !== s || s.id != target) return@fetch
        result?.fold(onSuccess = done, onFailure = {
            s.clear(kinError(it.message ?: "操作失败，请重新读取。")); render(false)
        })
    }
}

internal fun MainActivity.readSelectedProfile() {
    if (profileReady && !profileInFlight()) loadProfile(profiles)
}

private fun MainActivity.loadProfile(s: ProfileSession) {
    if (!started || !profileReady || profiles !== s) return
    val target = s.id
    s.clear()
    profileFetch(s, "读取${profileLabel(target)}画像", { readProfile(target) }) { b ->
        s.ready(b)
        val last = s.awaiting
        if (last != null && last.before.target == target) {
            s.awaiting = null
            if (runCatching { last.verifyReadback(b) }.isSuccess) {
                s.message = "已复查保存值，实际生效以守护读回为准。"
            } else {
                s.previous.remove(target)
                s.message = "当前保存值或频表与上次提交不一致，请核对后再操作。"
            }
        }
        render(false)
    }
}

internal fun MainActivity.profilePage() {
    val s = profiles
    if (s.entry !== history.last()) {
        s.entry = history.last()
        if (route == "ai_profiles") studio.selectScope(TuneScope.PROFILE)
        s.select(args.removePrefix("profile:").takeIf { it in profileNames } ?: s.id)
    }
    val b = s.base
    val request = s.request
    if (b != null && request != null) return profileReview(s, b, request)
    val name = profileLabel(s.id)
    val mode = when (conf["STRATEGY"]) { "cap" -> "固定限频"; "smart" -> "智能调度"; else -> "模式未知" }
    if (status.hasKinAxes()) note("画像只设置额外上限。每次建议最多移动一个真实频点，保存不会自动切换日用配置。")
    else if (downOnlyCpu) note("当前快照未授权 CPU 画像。CPU Max 可在全局上限按簇设置。")
    else if (restrictedCpu) note("只编辑 GPU 额外上限。旧 CPU 画像保留但不生效；若模块未授权画像，可直接设置 GPU 上限。")
    section("编辑画像", mode)
    card {
        row(this, "选择画像", "仅切换编辑对象，不会启用", name, "layers", enabled = !busy) {
            val ids = profileNames.keys.toList()
            choose("选择编辑对象", ids.map { profileLabel(it) + if (it == b?.active) " · 日用" else "" }, ids.indexOf(s.id)) { i ->
                if (s !== profiles || busy || ids[i] == s.id) return@choose
                s.select(ids[i]); render(false)
                if (status.kinEnabled(conf["STRATEGY"])) readSelectedProfile()
            }
        }
        if (b != null) {
            val loaded = b.loaded?.let { " · 守护载入：${profileLabel(it)}" }.orEmpty()
            row(this, "日用额外上限", "模块保存值$loaded", profileLabel(b.active), "shield")
        }
    }
    if (s.message.isNotBlank()) note(s.message)
    if (!ready || demo) note("只读预览 · 连接配套模块后可读取画像。")
    else if (!status.kinEnabled(conf["STRATEGY"])) {
        note("未确认调节能力或处于保护状态，画像仅供查看。")
        if (route == "ai_profiles") button("刷新配置与授权", studioReady, true) { refreshStudio(studio) }
    } else button(if (b == null) "读取${name} · 真实频点" else "重新读取${name}", profileReady, b != null) { loadProfile(s) }
    if (b == null) {
        if (restrictedCpu) card { row(this, frequencyTitle, "不依赖画像授权", icon = if (downOnlyCpu) "cpu" else "gpu", link = true) { go("cfg_freq", frequencyTitle) } }
        else note("每组画像只保存 CPU / GPU 的额外上限，不更改调度模式。旧模块只能浏览频表。")
        val hw = kinHardware(emptyMap(), status)
        section("本机频表", "只读")
        card {
            for ((axis, d) in hw.domains) {
                val title = kinAxes.getValue(axis)
                val list = d.points.map { profileMHz(axis, it) }
                if (list.isEmpty()) row(this, title, "频点未确认")
                else row(this, title, "${list.first()} – ${list.last()}", "${list.size} 档") { showText(title, list.joinToString("\n")) }
            }
        }
    } else profileEditor(s, b)
}

private fun MainActivity.profileEditor(s: ProfileSession, b: ProfileInput) {
    val name = profileLabel(b.target)
    val dirty = s.manual.isNotEmpty()
    section("${name} · 上限", "仅真实频点")
    card {
        for ((axis, d) in b.hardware.domains) {
            val title = kinAxes.getValue(axis)
            val old = b.current[axis]
            if (old == null) {
                row(this, title, d.reason.ifEmpty { "模块未开放此频率域" }, "只读")
                continue
            }
            val options = b.choices(axis)
            val next = s.manual[axis] ?: old
            val sub = if (next == old) "${d.source} · ${options.size} 档可选" else "原值 ${profileMHz(axis, old)}"
            row(this, title, sub, profileMHz(axis, next), enabled = profileReady && options.size > 1,
                tint = if (next == old) ink else accent) {
                if (!current(s, b)) return@row
                choose("$title · 上限", options.map { profileMHz(axis, it) + if (it == old) " · 原值" else "" }, options.indexOf(next)) { i ->
                    if (!current(s, b)) return@choose
                    s.manual = if (options[i] == old) s.manual - axis else s.manual + (axis to options[i])
                    s.advice = null; s.message = ""; render()
                }
            }
        }
    }
    if (!b.allowRaise) note("受温度、电量或负载限制，本次只能降低画像上限。")
    if (dirty) {
        button("预览 ${s.manual.size} 项更改", profileReady) { profilePreview(s, b, b.edit(s.manual)) }
        button("放弃手动选择", !busy, true) { s.manual = emptyMap(); render() }
        return note("保存只更新${name}，不切换日用画像。请先处理手动选择，再切换或请求 AI。")
    }
    val last = s.previous[b.target]
    if (last != null) {
        val restore = last.restore(b)
        if (restore != null) button("撤回上次修改 · 预览原值", profileReady, true) { profilePreview(s, b, restore, restoring = true) }
        else note("当前值、频表或安全条件不允许恢复上次原值。")
    }
    section("日用额外上限", profileLabel(b.active))
    note("启用后只会进一步收紧原策略，不会锁频或改变调度模式。保存值不代表硬件已经生效。")
    if (b.target != b.active) button("将${name}作为日用额外上限", profileReady, true) {
        profilePreview(s, b, b.activate(true))
    }
    if (b.active != "off") button("切回跟随原策略", profileReady, true) {
        if (!current(s, b)) return@button
        if (b.active == b.target) profilePreview(s, b, b.activate(false))
        else {
            // Deactivation is scoped to the actual active target and must use its own CAS stamp.
            profileFetch(s, "核对日用画像", {
                b.verify(readProfile(b.target))
                readProfile(b.active).also { check(it.active == b.active) { "日用画像已改变，请重新读取。" } }
            }) { active ->
                if (!current(s, b)) return@profileFetch
                s.select(active.target); s.ready(active); render(false)
                profilePreview(s, active, active.activate(false))
            }
        }
    }
    profileCloud(s, b)
}

private fun MainActivity.profilePreview(s: ProfileSession, b: ProfileInput, change: ProfileChange?,
    advice: KinAdvice? = null, restoring: Boolean = false, local: Boolean = false) {
    if (!current(s, b)) return
    val name = profileLabel(b.target)
    val switching = change?.switchOnly == true
    val title = when {
        switching -> "日用选择"
        restoring -> "恢复${name}原值"
        local -> "本地方案 · ${name}"
        advice != null -> "AI 建议 · ${name}"
        else -> "手动调节 · ${name}"
    }
    val detail = when {
        switching && change != null -> "${profileLabel(b.active)} → ${profileLabel(change.activeAfter)}\n" +
            if (change.activeAfter == "off") "仅移除全局额外上限，保留所有画像。" else "使用已保存的上限：\n${b.caps()}"
        b.active == b.target -> "只更新${name}。它是当前日用画像，守护重载后可能影响运行上限。"
        else -> "只保存${name}，不会启用或切换画像。"
    }
    sheet("$title · 预览") { box, dialog ->
        if (advice != null) bodyText(box, advice.summary)
        if (!switching) for ((axis, old) in b.current) {
            val next = change?.edits?.get(axis)
            val before = profileMHz(axis, old)
            val text = when {
                next != null -> "$before → ${profileMHz(axis, next)}"
                (advice?.steps?.get(axis) ?: 0) != 0 -> "$before · 无安全相邻档，已跳过"
                else -> "$before · 保持不变"
            }
            row(box, kinAxes.getValue(axis), text)
        }
        if (change == null) return@sheet bodyText(box, "没有可安全执行的更改，不会写入。")
        bodyText(box, detail)
        val label = if (switching) "确认切换" else "确认并应用"
        val commit: () -> Unit = applyChange@{
            dialog.dismiss()
            if (!current(s, b)) return@applyChange
            ask("提交$title？", "$detail\n保持原调度模式，实际运行仍受原上限与系统保护约束。", "提交") {
                if (current(s, b)) profileCommit(s, change, restoring)
            }
        }
        if (coui) button(label, action = commit) else box.addView(actionLabel(label, action = commit), lp())
    }
}

private fun MainActivity.profileCommit(s: ProfileSession, change: ProfileChange, restoring: Boolean) {
    val b = change.before
    val at = s.at
    // Consume the preview before dispatch, including on interrupted or ambiguous writes.
    s.clear("正在提交，请等待核对结果。")
    render(false)
    profileFetch(s, "提交并复核保存值", {
        profileFresh(at)
        b.verify(readProfile(b.target))
        val command = change.command()
        profileFresh(at)
        try {
            change.verifyReceipt(studioFields(api(*command)))
        } catch (e: Exception) {
            error(kinError(e.message ?: "回执无效。") + " 结果未确认，请重新读取，不要重复提交。")
        }
        // This runs in fetch's IO worker. Only retry reads, never kin_apply.
        val deadline = SystemClock.elapsedRealtime() + 5500L
        profileReadback(change) { delayMs ->
            if (SystemClock.elapsedRealtime() + delayMs > deadline) return@profileReadback null
            if (delayMs > 0L) Thread.sleep(delayMs)
            val f = studioFields(api(*profilePrepare(b.target)))
            val cfg = fields(api("conf_get"))
            val st = fields(api("status"))
            requireKinFrame(st, f, cfg["STRATEGY"])
            Triple(cfg, st, profileInput(b.target, cfg["STRATEGY"], f, st))
        }
    }) { saved ->
        if (restoring) s.previous.remove(b.target) else if (!change.switchOnly) s.previous[b.target] = change
        s.awaiting = if (saved == null) change else null
        if (saved == null) {
            s.clear("模块已确认落盘，但暂未复查到一致的画像。请等待守护重载后重新读取，不要重复提交。")
        } else {
            val (cfg, st, fresh) = saved
            conf = cfg; status = st
            val what = if (change.switchOnly) "日用选择" else "${profileLabel(b.target)}的 ${change.edits.size} 项上限"
            s.ready(fresh, "已核对${what}的保存值。落盘不代表生效，请以守护读回为准。")
        }
        render(false)
    }
}

private fun MainActivity.profileCloud(s: ProfileSession, b: ProfileInput) {
    section("AI 方向建议", kinUsage.text())
    val advice = s.advice
    if (advice != null) {
        button("查看建议与频点预览", profileReady) { previewAdvice(s, b, advice) }
        button("放弃建议", !busy, true) { s.advice = null; render() }
        return
    }
    goalCard(studio)
    localDirections(b.allowRaise, profileReady) { step ->
        if (current(s,b)) {
            val steps = b.current.mapValues { step }
            val edits = b.plan(steps)
            val plan = KinAdvice(if (step < 0) "本地省电方案" else "本地流畅方案", steps)
            profilePreview(s, b, if (edits.isEmpty()) null else b.edit(edits), plan, local = true)
        }
    }
    note("先在本机采样，核对后再发送。AI 只建议方向，本机最多移动相邻一档且幅度不超过 20%。")
    if (!kinUsage.canSend(false)) note("今日额度已用完，本机调节不受影响。")
    button("AI 调节", profileReady && kinUsage.canSend(false)) {
        if (!current(s, b) || !kinUsage.canSend(false)) return@button
        val at = s.at
        val pref = studio.preference()
        val goal = studio.prompt()
        profileFetch(s, "采集整机负载", {
            profileFresh(at); b.verify(readProfile(b.target))
            val cfg = fields(api("conf_get"))
            val sample = kinTelemetry(cfg,studioMetrics(api("ai_snapshot"), ""))
            b.verify(readProfile(b.target)); profileFresh(at)
            val strategy = JSONObject().put("version", KinApi.VERSION).put("kind", "profile")
                .put("target", b.target).put("current", JSONObject(b.current))
            JSONObject().put("requestId", UUID.randomUUID().toString().replace("-", ""))
                .put("telemetry", sample).put("strategy", strategy)
                .put("preference", pref).put("goal", goal).toString()
        }) { raw ->
            if (s.base === b) { s.request = raw; s.message = ""; render(false) }
        }
    }
}

private fun MainActivity.profileReview(s: ProfileSession, b: ProfileInput, raw: String) {
    val payload = JSONObject(raw)
    val sample = payload.getJSONObject("telemetry")
    section("发送前核对", profileLabel(b.target))
    card {
        row(this, "调节需求", payload.getString("goal"))
        row(this, "画像上限", b.caps())
        for ((k, label) in studioMetrics) if (sample.has(k)) row(this, label.first, value = sample.get(k).toString() + label.second)
        row(this, "完整请求", "不含计额标识", icon = "log") { showText("发送数据", payload.toString(2)) }
    }
    note("发送学习偏好、画像上限、整机负载和需求至 Kin 策略接口。另附安装随机标识计额，不发送包名、完整频表或配置指纹。建议不会自动应用。")
    if (s.message.isNotBlank()) note(s.message)
    if (!kinUsage.canSend(s.retry)) note("今日额度已用完。")
    button(if (s.retry) "按原请求重试" else "发送并生成建议", profileReady && kinUsage.canSend(s.retry)) {
        if (!current(s, b) || s.request != raw || !kinUsage.canSend(s.retry)) return@button
        val at = s.at
        profileFetch(s, "复核画像与采样", { profileFresh(at); b.verify(readProfile(b.target)); profileFresh(at) }) {
            if (!current(s, b) || s.request != raw || !kinUsage.canSend(s.retry)) return@profileFetch
            s.retry = true
            guestTune(payload) { r ->
                if (profiles !== s || s.request != raw || s.base !== b) return@guestTune
                if (!r.optBoolean("ok")) {
                    val code = r.optString("error")
                    s.retry = canRetryGuest(code)
                    s.message = guestError(code) + if (s.retry) " 重试沿用同一请求。" else ""
                    if (!s.retry) s.request = null
                    render(false); return@guestTune
                }
                s.request = null; s.retry = false
                val advice = runCatching { kinAdvice(r, b.current.keys) }.getOrNull()
                s.advice = advice
                s.message = if (advice == null) "建议格式或可调轴不匹配，没有写入。" else "AI 方向已生成，请预览后决定。"
                render(false)
                if (advice != null) previewAdvice(s, b, advice)
            }
        }
    }
    button("放弃请求", !busy, true) { s.retry = false; s.request = null; s.message = ""; render(false) }
}

private fun MainActivity.previewAdvice(s: ProfileSession, b: ProfileInput, advice: KinAdvice) {
    if (!current(s, b) || s.advice !== advice) return
    val edits = b.plan(advice.steps)
    profilePreview(s, b, if (edits.isEmpty()) null else b.edit(edits), advice)
}
