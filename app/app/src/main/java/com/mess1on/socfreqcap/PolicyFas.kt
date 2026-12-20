// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import java.util.Locale

private val fasDefaults = mapOf("FAS_MARGIN_60_X10" to 10, "FAS_TARGET_PM" to 0,
    "FAS_CORRECT" to 1, "FAS_LOW_FPS" to 0, "FAS_OBSERVE" to 0)
internal val MainActivity.fasSupported get() = status["fas_api"] == "2" && conf["FAS_ENABLED"]?.let { it == "0" || it == "1" } == true
private fun validFas(values: Fields) = fasDefaults.keys.all { key ->
    val n = values[key]?.toIntOrNull() ?: return@all false
    n.toString() == values[key] && when (key) {
        "FAS_MARGIN_60_X10" -> n in 0..30
        "FAS_TARGET_PM" -> n in -50..10
        "FAS_LOW_FPS" -> n == 0 || n in 5..240
        else -> n in 0..1
    }
}
private val MainActivity.fasAdvanced get() = fasSupported && status["fas_tune_api"] == "2" && validFas(conf)

internal fun MainActivity.fasPage() {
    modeHint()
    val f = PolicyForm(this, pCap && fasSupported)
    val s = status
    val label = when {
        !fasSupported -> "未检测到 FAS 接口"
        !active -> "守护未运行或已暂停"
        restrictedCpu && s["handoff_pending"] == "1" -> "正在交还系统"
        restrictedCpu && (s["fas_pending"] == "1" || s["fas_state"] == "pending") -> "交权待确认"
        s["fas_pending"] == "1" || s["fas_state"] == "pending" -> "等待恢复 CPU 上限"
        !pCap -> "已暂停"
        s["fas_mode"] != conf["FAS_ENABLED"] -> "等待守护确认"
        s["fas_mode"] == "0" -> "已关闭"
        s.inFas() -> "调频中"
        s["fas_state"]?.let { it == "trial" || it == "hold" } == true || s["fas_effective"] == "1" -> "等待回读复核"
        s["fas_state"] == "observe" && s["fas_exclusive"] == "0" && s["fas_effective"] == "0" &&
            s["fas_pending"] == "0" && s["handoff_pending"] == "0" && s["fas_tune_api"] == "2" &&
            s["state"] == "game" && s["reason"] == "game" && s["strat"] == "0" && s["screen"] == "on" &&
            s["fas_policy"] == "-" && listOf("fas_actual", "fas_base", "fas_target").all { s[it] == "0" } -> "仅观察"
        s["fas_state"]?.let { it == "warmup" || it == "baseline" } == true -> "采样中"
        s["fas_state"] == "cooldown" -> "冷却中"
        s["fas_state"] == "blocked" -> if (restrictedCpu) "观察暂停" else "暂不调频"
        else -> "等待确认"
    }
    if (capOnly) {
        section("游戏帧率", policyData.hint("fas"))
        card {
            f.flag(this, "FAS_ENABLED", "仅观察帧率", "游戏始终交还系统。采样有额外开销，关闭不影响游戏识别。")
            row(this, "当前状态", value = label, icon = "pulse")
            row(this, "参与游戏", "单独排除，不改游戏名单", icon = "game", link = true) { go("cfg_games", "参与游戏") }
        }
        f.finish(batch = if (f.on("FAS_ENABLED")) f.patch + ("FAS_OBSERVE" to "1") else f.patch)
        return
    }
    section("游戏调度", policyData.hint("fas"))
    card {
        f.flag(this, "FAS_ENABLED", "帧感调频", "仅对参与的名单游戏识别帧档，出现掉帧时撤回")
        val detail = if (s.inFas() && label == "调频中") "${s["fas_fps"]} 帧档 · ${s["fas_policy"]} · ${s.number("fas_actual") / 1000} MHz" else ""
        row(this, label, detail, icon = "pulse")
    }
    f.finish()
    section("参与范围")
    card {
        row(this, "参与游戏", "单独排除，不改游戏名单", icon = "game", link = true) { go("cfg_games", "参与游戏") }
        row(this, "高级调节", "仅观察、帧率余量与保护线", policyData.hint("cfg_fas"), "sliders", link = true) { go("cfg_fas", "高级调节") }
    }
    note("FAS 获得调频授权时，暂停该游戏的线程分配。仅观察不会接管线程。")
}

internal fun MainActivity.fasTuning() {
    modeHint()
    if (!fasAdvanced) note("模块尚未提供有效的高级调节参数，仅供查看。")
    val f = PolicyForm(this, pCap && fasAdvanced)
    val batch = fasDefaults.mapValues { (k, v) -> f.value(k, v.toString()) }
    val margin = f.n("FAS_MARGIN_60_X10", 10)
    val low = f.n("FAS_LOW_FPS")
    section("均帧保护线")
    card {
        f.bar(this, "FAS_MARGIN_60_X10", "帧率余量", 0..30, 10, " 格", "每格 0.1 FPS · 60 帧档放宽 ${margin / 10.0} FPS")
        f.bar(this, "FAS_TARGET_PM", "目标微调", -50..10, 0, "‰", "正值收紧，负值放宽")
        row(this, "1% Low 目标", "高于保护线时不试降", if (low == 0) "自动" else "$low FPS", enabled = f.canEdit) {
            input("1% Low 目标", "0 自动，或 5–240 FPS", low.toString(), true) {
                val n = it.trim().toIntOrNull()
                if (n != null && (n == 0 || n in 5..240)) f.stage("FAS_LOW_FPS", n, 0) else toast("请输入 0 或 5 至 240")
            }
        }
    }
    val ratio = (3 * (1000 + f.n("FAS_TARGET_PM")) - 5 * margin).coerceIn(2850, 3000)
    val samples = listOf(60, 90, 120).joinToString("\n") { fps ->
        val line = fps * ratio / 3000.0
        String.format(Locale.ROOT, "%d 帧档 → %.3f FPS", fps, line) + if (low > line) " · 不试降" else ""
    }
    note("均帧保护线示例，并非锁帧\n$samples")
    card {
        f.flag(this, "FAS_CORRECT", "实时修正", "短窗掉帧时提前撤回，关闭仍保留严重掉帧保护", 1)
        f.flag(this, "FAS_OBSERVE", "仅观察", "只采集呈现帧，不写 CPU 上限")
    }
    button("恢复推荐值", f.canEdit, true) {
        fasDefaults.forEach { (key, value) -> f.put(key, value.toString()) }; render()
    }
    f.finish(if (validFas(batch)) null else "调节值超出范围", batch = batch)
}
