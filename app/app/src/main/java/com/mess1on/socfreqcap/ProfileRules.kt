// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import kotlin.math.abs

internal val profileNames = linkedMapOf("balance" to "均衡", "performance" to "性能", "powersave" to "省电",
    "fast" to "快速", "video" to "视频", "social" to "社交", "reading" to "阅读", "music" to "音乐")

internal fun profilePrepare(id: String): Array<String> {
    require(id in profileNames) { "不支持此画像。" }
    return arrayOf(KinApi.PREPARE, "kind=profile", "target=$id")
}

// Display only. Selection and CAS use the original integers, never parsed or rounded MHz labels.
internal fun profileMHz(axis: String, n: Int): String {
    val fraction = (n % 1000).toString().padStart(3, '0').trimEnd('0')
    return when {
        axis == "gpu" -> "$n MHz"
        fraction.isEmpty() -> "${n / 1000} MHz"
        else -> "${n / 1000}.$fraction MHz"
    }
}

private val profileToken = Regex("[a-f0-9]{64}")

internal fun profileInput(id: String, mode: String?, f: Fields, st: Fields): ProfileInput {
    check(id in profileNames && f["protocol"] == "3" && f["kind"] == "profile" && f["target"] == id &&
        f["profile_ready"] == "1") { "未确认此画像的读写能力，请核对配套模块。" }
    check(st.running() && st["screen"] == "on" && st["state"] == "normal" && st["handoff_pending"] == "0") {
        "守护未接管亮屏常态，请稍后再读。"
    }
    val hw = kinHardware(f, st)
    val fsm = f["fsm"].orEmpty()
    check(mode == hw.mode && when (mode) {
        "cap" -> st["strat"] == "0" && fsm.isEmpty()
        "smart" -> st["strat"] == "1" && kinTargets.any { it.kind == "state" && it.id.uppercase() == fsm }
        else -> false
    }) { "调度模式或负载状态未确认，请刷新策略。" }
    check(hw.writeCapable && f["write_capable"] == "1" && f["game"] == "0" && f["external"] == "0") {
        hw.reason.ifBlank { "当前处于游戏、外部接管或无可调频率域。" }
    }
    val active = f["active_profile"].orEmpty()
    val stamp = f["config_stamp"].orEmpty()
    val gen = f["generation"]?.toLongOrNull()
    check((active == "off" || active in profileNames) && profileToken.matches(stamp) && gen != null && gen >= 0 &&
        gen.toString() == f["generation"] && f["allow_raise"] in listOf("0", "1")) { "画像、配置指纹或安全信息无效。" }
    val current = linkedMapOf<String, Int>()
    val minimum = linkedMapOf<String, Int>()
    val preserved = linkedMapOf<String, String>()
    for ((axis, domain) in hw.domains) {
        val now = f["current_$axis"]
        if (st.restrictedCpu() && axis != "gpu" && !(st.hasKinAxes() && f["kin_tune_axes"]=="1")) {
            // v3 echoes all stored axes; compare unchanged CPU fields without offering them as edits.
            preserved[axis] = now.orEmpty()
            continue
        }
        val floor = f["min_$axis"]
        if (now == "" && floor == "") continue
        val n = now?.toIntOrNull()
        val low = floor?.toIntOrNull()
        check(domain.writable && n != null && n.toString() == now && n in domain.points &&
            low != null && low.toString() == floor && low in domain.points.first() until n &&
            (axis != "gpu" || domain.max <= 4000)) { "${kinAxes[axis]} 的当前上限、频表或安全下限无效。" }
        current[axis] = n
        minimum[axis] = low
    }
    check(current.isNotEmpty()) { "当前没有可确认的画像上限。" }
    val raise = f["allow_raise"] == "1" && fsm != "SUSTAINED" && f["thermal_state"] == "normal" &&
        f["battery_state"] in listOf("normal", "charging") && f.number("temp") in 1L..53L && f.number("batt") in 21L..100L &&
        listOf("lowbat", "hard_clamp", "soft_clamp", "vendor_clamp").all { f[it] == "0" }
    val loaded = f["loaded_profile"]?.takeIf { it.isNotEmpty() }
    check(loaded == null || loaded == "off" || loaded in profileNames) { "守护报告了未知的画像。" }
    if (f["kin_tune_axes"] == "1") {
        check(loaded == active) { "日用画像尚未加载，请等待守护刷新。" }
        if (id in setOf("video", "social", "reading", "music"))
            check(f["app_profile"] == "1" || id == active) { "请先开启应用画像自动匹配。" }
    }
    return ProfileInput(id, hw, active, current, minimum, raise, stamp, gen, fsm, f["category"].orEmpty(), loaded, preserved)
}

/** Local snapshot only: the stamp and complete tables must not go into the AI payload. */
internal data class ProfileInput(
    val target: String, val hardware: KinHardware, val active: String, val current: Map<String, Int>,
    val minimum: Map<String, Int>, val allowRaise: Boolean, val stamp: String, val generation: Long,
    val fsm: String, val category: String, val loaded: String?, val preserved: Fields = emptyMap()
) {
    fun verify(fresh: ProfileInput) {
        check(this == fresh) { "画像、负载、模式或频表已变化，请重新读取并预览。" }
    }

    fun choices(axis: String): List<Int> {
        val old = current[axis] ?: return emptyList()
        val d = hardware.domains.getValue(axis)
        return if (!d.writable) emptyList() else d.points.filter { it > minimum.getValue(axis) && (allowRaise || it <= old) }
    }

    /** AI directions must cover exactly the advertised subset; they are not editable keys or MHz. */
    fun plan(steps: Map<String, Int>): Map<String, Int> {
        val changes = linkedMapOf<String, Int>()
        for ((axis, step) in kinSteps(current.keys, steps)) {
            if (step == 0 || (step > 0 && !allowRaise)) continue
            val d = hardware.domains.getValue(axis)
            val old = current.getValue(axis)
            val next = d.points.getOrNull(d.points.indexOf(old) + step) ?: continue
            if (next !in choices(axis) || abs(next - old) * 100L > old * 20L) continue
            val floorPct = if (axis == "gpu") 24L else 32L
            if (step < 0 && (next <= d.points[1] || next * 100L < d.max * floorPct)) continue
            changes[axis] = next
        }
        return changes
    }

    fun edit(values: Map<String, Int>) = ProfileChange(this, values.filter { (axis, n) -> current[axis] != n }, null)
    fun activate(enable: Boolean) = ProfileChange(this, emptyMap(), enable)
}

/** Commands are either a sparse OPP edit or a global selector change, never both. */
internal class ProfileChange(val before: ProfileInput, val edits: Map<String, Int>, private val enable: Boolean?) {
    val after = before.current + edits
    val activeAfter = when (enable) { true -> before.target; false -> "off"; null -> before.active }
    val switchOnly get() = enable != null
    private val count = if (switchOnly) 1 else edits.size

    init {
        require(before.target in profileNames && before.generation >= 0 && profileToken.matches(before.stamp))
        if (switchOnly) require(edits.isEmpty() && before.active != activeAfter && (enable == true || before.active == before.target))
        else require(edits.isNotEmpty() && edits.all { (axis, n) ->
            axis in kinAxes && n != before.current[axis] && n in before.choices(axis)
        }) { "没有符合频表和安全条件的更改。" }
    }

    fun command(): Array<String> {
        val words = mutableListOf(KinApi.APPLY, "kind=profile", "target=${before.target}",
            "generation=${before.generation}", "config_stamp=${before.stamp}")
        if (switchOnly) {
            words += if (enable == true) "activate=1" else "activate=0"
        } else {
            for (axis in kinAxes.keys) edits[axis]?.let { words += "$axis=${before.current.getValue(axis)}:$it" }
        }
        return words.toTypedArray()
    }

    fun verifyReceipt(reply: Fields) {
        check(reply["protocol"] == "3" && reply["verified"] == "1" && reply["kind"] == "profile" &&
            reply["target"] == before.target && reply["active_profile"] == activeAfter && reply["changed"] == count.toString() &&
            kinAxes.keys.all { reply["saved_$it"] == (before.preserved[it] ?: after[it]?.toString().orEmpty()) }) { "画像保存回执不匹配。" }
    }

    // The successful write may change generation, stamp and load state. Recheck all persisted fields instead.
    fun verifyReadback(fresh: ProfileInput) {
        check(fresh.target == before.target && fresh.hardware == before.hardware && fresh.current == after && fresh.preserved == before.preserved &&
            fresh.active == activeAfter && (!switchOnly || fresh.loaded == null || fresh.loaded == activeAfter)) {
            "画像保存值、频表或日用选择与预览不一致。"
        }
    }

    // Rebuild from the new CAS snapshot. Never restore a stale stamp or silently switch the active profile.
    fun restore(fresh: ProfileInput): ProfileChange? {
        if (switchOnly || fresh.target != before.target || fresh.hardware != before.hardware || fresh.current != after) return null
        val old = before.current.filterKeys { it in edits }
        return if (old.all { (axis, n) -> n in fresh.choices(axis) }) fresh.edit(old) else null
    }
}

/** Reads only. Caller supplies interruptible backoff and IO; a verified file can precede daemon reload. */
internal fun profileReadback(change: ProfileChange, read: (Long) -> Triple<Fields, Fields, ProfileInput>?): Triple<Fields, Fields, ProfileInput>? {
    for (delay in listOf(0L, 300L, 700L, 1400L, 2000L)) {
        try {
            val result = read(delay) ?: return null
            if (result.first["STRATEGY"] != change.before.hardware.mode) return null
            change.verifyReadback(result.third)
            return result
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            return null
        } catch (_: Exception) {
            // prepare may refuse a stale daemon frame until the new file is loaded.
        }
    }
    return null
}
