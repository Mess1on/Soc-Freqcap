// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

/** CPU values are in kHz throughout. GPU values are in MHz; legacy status uses Hz. */
internal data class KinDomain(val source: String, val points: List<Int>, val max: Int, val reason: String) {
    val writable get() = reason.isEmpty()
}
internal data class KinHardware(val domains: Map<String, KinDomain>, val mode: String, val reason: String) {
    val writeCapable get() = reason.isEmpty() && domains.values.any { it.writable }
}

private fun kinTable(raw: String?, max: Int, legacy: Boolean, divisor: Int = 1): List<Int> {
    if (raw.isNullOrBlank() || max < 1) return emptyList()
    val parts = if (legacy) raw.trim().split(Regex("\\s+")) else raw.split(':')
    if (parts.size !in 1..256) return emptyList()
    val points = parts.map {
        val n = it.toLongOrNull() ?: return emptyList()
        if (n.toString() != it || n !in divisor.toLong()..max.toLong() * divisor || n % divisor != 0L) return emptyList()
        (n / divisor).toInt()
    }
    if (legacy) return points.distinct().sorted()
    return if (points.zipWithNext().all { (a,b) -> a < b }) points else emptyList()
}

internal fun kinError(raw: String): String = when (raw.substringAfter("E/").substringBefore('\n').trim()) {
    "KIN_STALE", "AI_STALE", "STALE" -> "配置或状态已变化，请重新读取并预览。"
    "KIN_MODE", "AI_MODE", "MODE_CHANGED" -> "调度模式已变化，请返回「功能」页刷新。"
    "KIN_UNSAFE" -> "安全条件未满足，请核对温电保护、六态包络、学习和分类开关。"
    "KIN_CONFIG" -> "目标配置或动态基线不完整，请刷新并核对原策略。"
    "KIN_UNCHANGED" -> "目标上限未变化，无需写入。"
    "KIN_PROTECTED", "AI_POLICY", "PROTECTED" -> "温电保护、游戏或系统接管中，暂不可提交。"
    "KIN_INACTIVE", "AI_INACTIVE", "KIN_STATE" -> "守护状态已改变，请保持亮屏并重新读取。"
    "GPU_UNSUPPORTED", "KIN_GPU", "KIN_GPU_UNSUPPORTED", "AI_GPU" -> "GPU 不支持调节或频点缺失，请重新读取能力。"
    "KIN_CPU", "AI_CPU", "CPU_UNSUPPORTED" -> "CPU 双簇映射或频点不完整，暂不可提交。"
    "PROFILE_UNSUPPORTED" -> "此模块未实现性能画像，仅可查看。"
    "CATEGORY_UNSUPPORTED", "KIN_CATEGORY" -> "此模块未支持该分类，或未打开应用分类策略。"
    "BAD_ARGS", "BAD_KEY", "KIN_TARGET", "UNKNOWN", "NO_CMD", "UNKNOWN_CMD" -> "当前模块不支持该目标或接口，请更新配套模块。"
    "VERIFY", "KIN_VERIFY" -> "模块读回不一致，结果未确认，请刷新。"
    "RANGE" -> "超出模块允许的调节范围，请重新读取。"
    else -> if (raw.startsWith("E/")) "模块拒绝操作，请刷新后核对版本与配置。" else raw.take(140)
}

private fun kinReadOnly(f: Fields): String = when {
    f["protocol"] != "3" -> "未读取到 Kin v3 能力，旧版模块仅展示本机频表。"
    f["mode"] !in listOf("cap", "smart") -> "调度模式未确认，请刷新。"
    f["fresh"] != "1" -> "守护读数已过期或未加载，请保持亮屏并刷新。"
    f["game"] == "1" || f["fsm"] == "GAMING" -> "游戏由系统调度，不参与调节。"
    f["external"] == "1" -> "当前由其他策略接管，暂不可提交。"
    f["state"] != "normal" || f["stable"] != "1" -> "正在切换模式或负载状态，请稳定后刷新。"
    f["protected"] != "0" || f["safe"] != "1" -> "温电保护或安全条件未确认，暂不可提交。"
    f["write_capable"] != "1" -> "模块未授权写入，请检查守护、频表及策略状态。"
    f["mode"] == "smart" && f["strategy_ready"] != "1" -> "智能策略尚未就绪。"
    f["mode"] == "cap" && f["fixed_cap_ready"] != "1" -> "固定限频尚未就绪。"
    else -> ""
}

// The legacy parser below remains usable to inspect old tables. Every live request and
// write, including readback after a write, must pass this independent two-sided gate.
internal fun requireKinFrame(st: Fields, f: Fields, mode: String?): Fields {
    check(st.kinEnabled(mode) && f["mode"] == mode && f["kin_tune_axes"] == "1" && f["kin_fresh"] == "1") {
        "当前状态或配套模块未授权调节。请保持亮屏，解除接管后刷新。"
    }
    val hw = kinHardware(f,st)
    check(hw.writeCapable && hw.domains.getValue("little").writable && hw.domains.getValue("big").writable &&
        hw.domains.getValue("little").max < hw.domains.getValue("big").max && f["game"] == "0" && f["external"] == "0" &&
        (mode != "smart" || (f["fsm_bounds"] == "1" && f["fsm_learn"] == "1" && f["alpha"] == st["alpha"] && st.alphaReading()!=null))) {
        hw.reason.ifEmpty { "模式、学习参数或保护条件未确认，请刷新。" }
    }
    return f
}

internal fun kinHardware(f: Fields, st: Fields): KinHardware {
    val legacy = f["protocol"] != "3"
    val policy = listOf("little", "big").mapIndexed { i, axis ->
        val expected = "CPU_PCT_${axis.uppercase()}"
        val id = if (legacy) st.entries.singleOrNull {
            it.key.matches(Regex("cpukey_[0-9]{1,3}")) && it.value == expected
        }?.key?.substringAfter('_') else f["policy_c$i"]
        id?.toIntOrNull()?.takeIf { it in 0..254 && id == it.toString() }
    }
    val keys = st.filterKeys { it.matches(Regex("cpukey_[0-9]{1,3}")) }
    val mapped = policy.none { it == null } && policy.distinct().size == 2 && (keys.isEmpty() ||
        (keys.size == 2 && keys["cpukey_${policy[0]}"] == "CPU_PCT_LITTLE" && keys["cpukey_${policy[1]}"] == "CPU_PCT_BIG"))
    // R2 and early R4 builds cannot opt into new CPU controls by table presence alone.
    val axes = st.hasKinAxes() && f["kin_tune_axes"]=="1" && !legacy
    val system = st.restrictedCpu() && !axes
    val reason = kinReadOnly(f).ifEmpty {
        when {
            ("kin_tune_axes" in f || "kin_tune_axes" in st) && !axes -> "当前快照未获得双端调节授权。"
            !system && (!mapped || (axes && keys.size != 2)) -> "仅支持已核实的双 CPU 簇映射。"
            axes && (!st.kinEnabled(f["mode"]) || f["game"] != "0" || f["external"] != "0") -> "运行状态或控制权未确认。"
            axes && (f["thermal_state"] != "normal" || f["battery_state"] !in listOf("normal", "charging") ||
                f.number("temp") !in 1L..53L || f.number("batt") !in 21L..100L ||
                listOf("lowbat", "hard_clamp", "soft_clamp", "vendor_clamp").any { f[it] != "0" }) -> "温电与系统保护未解除。"
            else -> ""
        }
    }
    val domains = linkedMapOf<String, KinDomain>()
    for ((i, axis) in listOf("little", "big").withIndex()) {
        val id = policy[i]
        val top = (if (legacy) st["cpu_$id"] else f["cpu_c${i}_max"])?.toIntOrNull()?.takeIf { it in 100000..8000000 } ?: 0
        val points = kinTable(if (legacy) st["policyfreq_$id"] else f["cpu_c${i}_opps"], top, legacy)
        val why = when {
            st.downOnlyCpu() && !axes -> "未确认调节授权，仅展示可读频点"
            axes && st["cpu_$id"] != top.toString() -> "硬件峰值与上次读回不符"
            system -> "CPU 仅供查看，旧上限不生效"
            id == null -> "未确认真实 CPU 簇"
            points.size < 3 || points.first() < 100000 -> "CPU 频点缺失或不完整"
            !legacy && f["cpu_c${i}_min"] != points.first().toString() -> "CPU 最低频点未确认"
            !legacy && f["cpu_c${i}_readback_fresh"] != "1" -> "CPU 读回未确认或已过期"
            else -> reason
        }
        domains[axis] = KinDomain(if (id == null) "未映射" else "policy$id", points, top, why)
    }
    val top = (if (legacy) st.number("gpu_max") / 1000000 else f.number("gpu_max_mhz")).takeIf { it in 1L..5000L }?.toInt() ?: 0
    val points = if (legacy) kinTable(st["gpufreq"], top, true, 1000000) else kinTable(f["gpu_opps_mhz"], top, false)
    val why = when {
        points.size < 3 -> "GPU 缺少完整频点"
        !legacy && f["gpu_locked"] == "1" -> "上限节点只读，请核对其他调度器；本应用不会抢锁"
        !legacy && f["gpu_result"] == "rejected" -> "驱动拒绝了上次请求，未取得上限控制权"
        !legacy && f["gpu_result"] == "unconfirmed" -> "驱动读回高于目标或读回失败，请检查其他控制器"
        axes && (f["gpu_locked"] != "0" || f["gpu_result"] != "matched" || st["gpu_result"] != "matched") -> "GPU 控制权或最近读回未确认"
        axes && st.number("gpu_max") / 1000000L != top.toLong() -> "GPU 硬件峰值与读回不符"
        !legacy && f["gpu_tunable"] != "1" -> "模块未确认 GPU 控制通道"
        !legacy && f["gpu_readback_fresh"] != "1" -> "GPU 读回未确认或已过期"
        else -> reason
    }
    domains["gpu"] = KinDomain((if (legacy) st else f)["gpu_kind"].orEmpty().uppercase().take(12), points, top, why)
    return KinHardware(domains, f["mode"].orEmpty(), reason)
}
