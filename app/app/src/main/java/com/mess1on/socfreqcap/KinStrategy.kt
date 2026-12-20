// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

internal fun KinTarget.prepareCommand(): Array<String> {
    require(this in kinTargets) { "不支持此智能目标" }
    return arrayOf(KinApi.PREPARE, "kind=$kind", "target=$id")
}

// Readback only. No model-provided key is ever sent to a configuration writer.
internal fun KinTarget.savedKey(axis: String): String {
    require(this in kinTargets && axis in kinAxes)
    return if (kind == "category") {
        if (axis == "gpu") "${id}_gpu" else "${id}_cpu_$axis"
    } else when (axis) {
        "gpu" -> "FSM_GPU_$suffix"
        "big" -> "FSM_CPU_${suffix}_BIG"
        else -> "FSM_CPU_${suffix}_OTHER"
    }
}

/** The compare-and-swap stamp is local only. Never serialize this class or the module's raw response. */
internal data class KinInput(
    val target: KinTarget, val hardware: KinHardware, val current: Map<String, Int>,
    val baseline: Map<String, Int>, val inherited: Set<String>, val allowRaise: Boolean,
    val generation: Long, val stamp: String, val fsm: String, val category: String
) {
    fun verify(other: KinInput) {
        check(fsm == other.fsm && category == other.category) { "负载状态或前台分类已改变，请重新读取。" }
        check(this == other) { "配置、代次、保护条件或频表已变化，请重新读取并预览。" }
    }
    fun display(axis: String, n: Int, before: Boolean = false): String = when {
        n == 0 -> if (target.kind == "state") "跟随内置" else "不额外限制"
        before && axis in inherited -> if (target.kind == "state") "动态 $n%" else "默认 $n%"
        else -> "$n%"
    }
    // Percentages are the only persisted unit. OPPs guard the low end; 0 is never 0 MHz.
    private fun next(axis: String, step: Int): Int {
        val old = current.getValue(axis)
        if (step == 0 || old == 0 || (step > 0 && !allowRaise)) return old
        val d = hardware.domains.getValue(axis)
        check(d.writable && d.points.size >= 3) { "该频率域不可写，请刷新能力。" }
        val base = baseline.getValue(axis)
        val state = target.kind == "state"
        val margin = if (state) 20 else 15
        val floor = when { axis == "gpu" -> 20; target.id == "deep_idle" -> 25; else -> 32 }
        val want = if (step > 0) minOf(100, old + 5, base + margin) else maxOf(floor, old - 5, base - margin)
        if ((want - old) * step <= 0) return old
        val limit = d.max * want / 100L
        if (limit <= d.points[1]) return old
        if (state && axis != "gpu" && axis in inherited && (want < floor || (d.max >= 3000000 && limit < 1000000))) return old
        return want
    }
    fun plan(steps: Map<String, Int>): Map<String, Int> = kinSteps(current.keys, steps)
        .mapValues { (axis, step) -> next(axis, step) }.filter { (axis, value) -> current[axis] != value }
    fun command(steps: Map<String, Int>): Array<String> {
        val edits = plan(steps)
        require(target in kinTargets && edits.isNotEmpty() && stamp.matches(Regex("[a-f0-9]{64}")) && generation >= 0)
        val words = mutableListOf(KinApi.APPLY, "kind=${target.kind}", "target=${target.id}",
            "generation=$generation", "config_stamp=$stamp")
        for ((axis, n) in edits) words += "$axis=${current.getValue(axis)}:$n"
        return words.toTypedArray()
    }
    fun verifySaved(steps: Map<String, Int>, reply: Fields) {
        val edits = plan(steps)
        check(edits.isNotEmpty() && reply["protocol"] == "3" && reply["verified"] == "1" &&
            reply["kind"] == target.kind && reply["target"] == target.id && reply["changed"] == edits.size.toString() &&
            edits.all { (axis,v) -> reply["saved_$axis"] == v.toString() }) { "保存回执不匹配，请重新读取。" }
    }
}

internal fun kinInput(target: KinTarget, f: Fields, st: Fields): KinInput {
    check(target in kinTargets && f["kind"] == target.kind && f["target"] == target.id) { "返回目标与选择不符。" }
    val hw = kinHardware(f, st)
    check(hw.mode == "smart" && st["strat"] == "1") { "仅在智能调度生效后可调整状态和分类。" }
    check(hw.writeCapable) { hw.reason.ifEmpty { "没有可用的频率域。" } }
    check(f["game"] == "0" && f["external"] == "0" && f["allow_raise"] in listOf("0", "1")) { "未确认调节许可或已有外部接管。" }
    if (target.kind == "category") check(f["category_ready"] == "1") { "请先启用应用分类策略。" }
    val fsm = f["fsm"].orEmpty()
    check(kinTargets.any { it.kind == "state" && it.id.uppercase() == fsm }) { "当前不处于可调的非游戏状态。" }
    val stamp = f["config_stamp"].orEmpty()
    val gen = f["generation"]?.toLongOrNull()
    check(gen != null && gen >= 0 && gen.toString() == f["generation"] && stamp.matches(Regex("[a-f0-9]{64}"))) {
        "缺少有效的配置指纹或学习代次，请升级模块。"
    }
    val current = linkedMapOf<String, Int>()
    val defaults = linkedMapOf<String, Int>()
    val inherited = mutableSetOf<String>()
    for ((axis, domain) in hw.domains) {
        if (!domain.writable || f["current_$axis"].isNullOrEmpty()) continue
        fun pct(prefix: String): Int {
            val text = f["${prefix}_$axis"]
            val n = text?.toIntOrNull()
            check(n != null && n.toString() == text && n in (if (axis == "gpu") 0..100 else 10..100)) {
                "${kinAxes[axis]} 的当前值或基线无效。"
            }
            return n
        }
        current[axis] = pct("current")
        defaults[axis] = pct("baseline")
        when (f["inherited_$axis"]) {
            "1" -> inherited += axis
            "0" -> Unit
            else -> error("未确认 ${kinAxes[axis]} 的继承状态。")
        }
    }
    check(current.isNotEmpty()) { "没有可调的 CPU 或 GPU 上限。" }
    val raise = f["allow_raise"] == "1" && target.id != "sustained" && fsm != "SUSTAINED" &&
        f["thermal_state"] == "normal" && f["battery_state"] in listOf("normal", "charging") &&
        f.number("temp") in 1L..53L && f.number("batt") in 21L..100L &&
        listOf("lowbat", "hard_clamp", "soft_clamp", "vendor_clamp").all { f[it] == "0" }
    return KinInput(target, hw, current, defaults, inherited, raise, gen, stamp, fsm, f["category"].orEmpty())
}
