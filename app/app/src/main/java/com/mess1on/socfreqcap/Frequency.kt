// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import java.util.Locale
import kotlin.math.abs

/** The daemon uses kHz for CPU policies and Hz for the legacy GPU export. */
internal enum class FrequencyKind { CPU, GPU }

internal data class FrequencyChoice(
    val native: Long,
    val percent: Int,
    val fromTable: Boolean = true
)

internal data class FrequencyDomain(
    val kind: FrequencyKind,
    val id: String,
    val configKey: String,
    val title: String,
    val maxNative: Long,
    val points: List<Long>,
    val sharedCores: List<Int> = emptyList(),
    val downOnly: Boolean = false
) {
    val unit: String get() = if (kind == FrequencyKind.CPU) "kHz" else "Hz"
    val maxMHz: String get() = formatFrequencyMHz(maxNative, kind)

    /** Config preview only. Never invent an OPP (including a boost-only hardware peak)
     * or clamp a sub-minimum request upward. Runtime Min and goals come from status. */
    fun project(pct: Int): Long? = when {
        pct !in 1..100 || maxNative <= 0 -> null
        downOnly -> {
            val ceiling = percentageOf(maxNative, pct)
            points.filter { it in 1L..ceiling }.maxOrNull()
        }
        kind == FrequencyKind.CPU -> cpuFrequencyForPercent(maxNative, points, pct)
        else -> gpuFrequencyForPercent(maxNative, points, pct)
    }
}

internal data class GpuReadback(
    val requestedHz: Long?,
    val targetHz: Long?,
    val actualHz: Long?,
    val backend: Int?,
    val pending: Boolean,
    val result: String,
    val competitor: Boolean
) {
    val hasEvidence: Boolean get() = actualHz != null
    /** Legacy gpu_cap has no ownership/result proof and is intentionally not confirmed. */
    val confirmed: Boolean
        get() = !pending && actualHz != null && targetHz == actualHz && result == "matched"
    val mismatch: Boolean
        get() = targetHz != null && actualHz != null && targetHz != actualHz
}

private val gpuResults = setOf(
    "matched", "limited", "locked", "pending", "unconfirmed", "rejected", "inactive"
)

internal fun gpuResultLabel(result: String): String = when (result) {
    "matched" -> "已匹配"
    "limited" -> "受限"
    "lower" -> "上限更低，不抬升"
    "floor" -> "下限不可达"
    "locked" -> "已锁定"
    "pending" -> "等待读回"
    "rejected" -> "已拒绝"
    "inactive" -> "未运行"
    else -> "未确认"
}

private fun positiveLong(text: String?): Long? {
    val value = text?.trim() ?: return null
    if (value.length !in 1..19 || value[0] !in '1'..'9' || value.any { it !in '0'..'9' }) return null
    return value.toLongOrNull()
}

private fun parseGpuCap(raw: String?, maxHz: Long?): List<Long>? {
    val p = raw?.split(',') ?: return null
    if (p.size != 5 || p[3].length != 1 || p[3][0] !in '0'..'3' || p[4] != "0" && p[4] != "1") return null
    val want=positiveLong(p[0]) ?: return null
    val target=positiveLong(p[1]) ?: return null
    val actual=positiveLong(p[2]) ?: return null
    if (maxHz != null && maxOf(want,target,actual) > maxHz) return null
    return listOf(want, target, actual, p[3].toLong(), p[4].toLong())
}

/** The module emits ASCII decimal Hz/kHz. Validate the whole table before offering any choice. */
internal fun frequencyTable(raw: String?, maxNative: Long, kind: FrequencyKind): List<Long> {
    if (raw == null || maxNative <= 0L) return emptyList()
    val minimum=if(kind == FrequencyKind.CPU) 1_000L else 1_000_000L
    val values=LongArray(minOf(512,raw.length/4+1))
    var count=0
    var idx=0
    val tens=maxNative/10
    val ones=(maxNative%10).toInt()
    while(idx<raw.length) {
        val c=raw[idx]
        if(c==' ' || c in '\t'..'\r'){idx++;continue}
        if(c !in '1'..'9' || count>=values.size) return emptyList()
        var value=0L
        while(idx < raw.length){
            val digit=raw[idx]-'0'
            if(digit !in 0..9)break
            if(value>tens || (value==tens && digit>ones))return emptyList()
            value=value*10+digit
            idx++
        }
        if(value<minimum) return emptyList()
        values[count++]=value
    }
    if(count==0)return emptyList()
    values.sort(0,count)
    val points=ArrayList<Long>(count)
    for(i in 0 until count)if(i==0 || values[i]!=values[i-1])points+=values[i]
    return points
}

private fun String.policyKey(): Boolean = when (this) {
    "CPU_PCT_BIG", "CPU_PCT_MID2", "CPU_PCT_MID", "CPU_PCT_LITTLE" -> true
    else -> false
}

/** Keep the R2 allowlist. R3 grants only real, unambiguous global CPU policies. */
private fun Fields.mappedPolicy(key: String): String? {
    if (!key.policyKey()) return null
    val id = entries.singleOrNull { it.key.numbered("cpukey_") && it.value == key }
        ?.key?.substringAfter('_') ?: return null
    val index = id.toIntOrNull() ?: return null
    return id.takeIf { index in 0..254 && index.toString() == id && number("cpu_$id") in 1_000L..10_000_000L }
}

internal fun Fields.restrictedConfigAllowed(key: String, value: String): Boolean {
    if (gpuConfigAllowed(key, value)) return true
    if (!downOnlyCpu() || mappedPolicy(key) == null) return false
    val n = value.toIntOrNull() ?: return false
    return n in 1..100 && n.toString() == value
}

internal fun String.numbered(prefix:String): Boolean {
    if(length <= prefix.length || !startsWith(prefix)) return false
    for (i in prefix.length until length) if (this[i] !in '0'..'9') return false
    return true
}

/** Mirrors fixed_snap(..., kind=0): nearest available CPU point, lower on ties. */
internal fun cpuFrequencyForPercent(maxKHz: Long, points: List<Long>, percent: Int): Long? {
    if (maxKHz <= 0L || percent !in 1..100 || points.isEmpty()) return null
    if (percent == 100) return maxKHz
    val want = percentageOf(maxKHz, percent)
    val candidates = points.filter { it > 0L }
    if (candidates.isEmpty()) return null
    val nearest = candidates.minWithOrNull(compareBy<Long>({ abs(it - want) }, { it }))
    return nearest
}

/** Mirrors gpu_snap(): highest real GPU point not above the percentage request. */
internal fun gpuFrequencyForPercent(maxHz: Long, points: List<Long>, percent: Int): Long? {
    if (maxHz <= 0L || percent !in 1..100 || points.isEmpty()) return null
    val want = percentageOf(maxHz, percent)
    return points.filter { it <= want }.maxOrNull() ?: points.minOrNull()
}

/** Exact floor(max * p / 100), without overflowing at the upper end of Long. */
private fun percentageOf(max: Long, p: Int): Long =
    max / 100 * p + max % 100 * p / 100

/**
 * 100 monotonically increasing requests produce at most 100 ordered plateaux.
 * Traverse the sorted OPP table once. On each plateau keep the percentage
 * nearest to that OPP; iteration order breaks ties in favour of the lower p.
 * No table or result is shared between different policies.
 */
internal fun mappableFrequencyChoices(
    maxNative: Long,
    points: List<Long>,
    kind: FrequencyKind,
    downOnly: Boolean = false
): List<FrequencyChoice> {
    if (maxNative <= 0L || points.isEmpty()) return emptyList()
    val table = LongArray(points.size)
    var n = 0
    var sorted = true
    for (v in points) if (v in 1..maxNative) {
        if (n > 0 && table[n - 1] > v) sorted = false
        table[n++] = v
    }
    if (n == 0) return emptyList()
    if (!sorted) table.sort(0, n)
    var len = 1
    for (i in 1 until n) if (table[i] != table[len - 1]) table[len++] = table[i]
    val cpu = kind == FrequencyKind.CPU && !downOnly
    val highest = table[len - 1]
    val result = ArrayList<FrequencyChoice>(minOf(len + 1, 100))
    var i = 0
    var active = 0L
    var best = 0
    var ideal = 0.0
    for (pct in 1..100) {
        val want = percentageOf(maxNative, pct)
        // R3 never rounds up, even below the first hardware point.
        if (downOnly && want < table[0]) continue
        while (i + 1 < len && table[i + 1] <= want) i++
        if (cpu && i + 1 < len && want - table[i] > table[i + 1] - want) i++
        val selected = if (cpu && pct == 100) maxNative else table[i]
        if (selected != active) {
            if (best != 0) result += FrequencyChoice(active, best)
            active = selected
            ideal = selected.toDouble() * 100.0 / maxNative.toDouble()
            best = pct
        } else if (abs(pct - ideal) < abs(best - ideal)) best = pct
    }
    result += FrequencyChoice(active, best, active == highest)
    return result
}

internal fun adjacentChoices(
    choices: List<FrequencyChoice>,
    current: Long?,
    direction: Int
): FrequencyChoice? {
    if (direction !in -1..1 || direction == 0 || choices.isEmpty()) return null
    val sorted = choices.sortedBy { it.native }
    val index = current?.let { c ->
        sorted.indexOfFirst { it.native == c }.takeIf { it >= 0 }
            ?: sorted.indexOfFirst { it.native >= c }.takeIf { it >= 0 }
            ?: sorted.lastIndex
    } ?: if (direction < 0) sorted.lastIndex + 1 else -1
    val next = index + direction
    return sorted.getOrNull(next)
}

internal fun formatFrequencyMHz(native: Long, kind: FrequencyKind): String {
    if (native <= 0L) return "—"
    val mhz = if (kind == FrequencyKind.CPU) native / 1000.0 else native / 1_000_000.0
    return if (mhz == mhz.toLong().toDouble()) {
        String.format(Locale.ROOT, "%.0f", mhz)
    } else {
        String.format(Locale.ROOT, "%.1f", mhz)
    }
}

internal fun parseSharedCores(raw: String?): List<Int> {
    if (raw.isNullOrBlank()) return emptyList()
    val out = linkedSetOf<Int>()
    for (part in raw.split(',')) {
        val token = part.trim()
        if (token.isEmpty()) return emptyList()
        val range = token.split('-')
        when (range.size) {
            1 -> range[0].toIntOrNull()?.takeIf { it in 0..63 }?.let(out::add)
                ?: return emptyList()
            2 -> {
                val first = range[0].toIntOrNull()
                val last = range[1].toIntOrNull()
                if (first == null || last == null || first !in 0..63 || last !in first..63) return emptyList()
                for (core in first..last) out += core
            }
            else -> return emptyList()
        }
    }
    return out.toList()
}

private fun cpuTitle(key: String): String = when (key) {
    "CPU_PCT_BIG" -> "超大核"
    "CPU_PCT_MID2" -> "次大核"
    "CPU_PCT_MID" -> "中核"
    "CPU_PCT_LITTLE" -> "小核"
    else -> "CPU"
}

/** Build only from cpukey_<number>; no synthetic MID or guessed cluster. */
internal fun Fields.frequencyDomains(): List<FrequencyDomain> {
    val cpu = if (systemCpu()) emptyList() else keys.filter { it.numbered("cpukey_") }
        .mapNotNull { key ->
            val id = key.substringAfter('_')
            val configKey = get(key)?.takeIf { it.policyKey() }
                ?: return@mapNotNull null
            val max = number("cpu_$id")
            if (max <= 0L || (downOnlyCpu() && mappedPolicy(configKey) != id)) return@mapNotNull null
            FrequencyDomain(
                kind = FrequencyKind.CPU,
                id = id,
                configKey = configKey,
                title = cpuTitle(configKey),
                maxNative = max,
                points = frequencyTable(get("policyfreq_$id"), max, FrequencyKind.CPU),
                sharedCores = parseSharedCores(get("coretier_$configKey")),
                downOnly = downOnlyCpu()
            )
        }.sortedBy { it.id.toIntOrNull() ?: Int.MAX_VALUE }
    val gpuMax = number("gpu_max")
    val gpu = if (gpuMax > 0L) listOf(
        FrequencyDomain(
            kind = FrequencyKind.GPU,
            id = "gpu",
            configKey = "GPU_PCT",
            title = "GPU",
            maxNative = gpuMax,
            points = frequencyTable(get("gpufreq"), gpuMax, FrequencyKind.GPU),
            downOnly = downOnlyCpu()
        )
    ) else emptyList()
    return cpu + gpu
}

internal fun Fields.gpuReadback(): GpuReadback {
    val max = number("gpu_max").takeIf { it > 0L }
    val row = parseGpuCap(get("gpu_cap"), max)
    val explicit = get("gpu_result")?.takeIf { it in gpuResults }
    val pending = row?.getOrNull(4) == 1L || get("gpu_result") == "pending"
    val competitor = get("gpu_competitor") == "1"
    val inactive = !running() || get("state")!="normal" || get("screen") in setOf("off","deep") || get("handoff_pending")=="1"
    val result = when {
        inactive -> "inactive"
        pending -> "pending"
        explicit=="locked" || explicit=="rejected" -> explicit
        downOnlyCpu() && get("gpu_result")=="floor" -> "floor"
        row == null -> "unconfirmed"
        downOnlyCpu() && row[1]>row[0] -> "unconfirmed"
        downOnlyCpu() && get("gpu_result")=="lower" && row[2]<row[1] -> "lower"
        explicit=="matched" && row[1]!=row[2] -> "unconfirmed"
        explicit != null -> explicit
        // Legacy status has no ownership/verification proof. Do not infer a
        // match from a target row and never substitute gpu_max for actual.
        else -> "unconfirmed"
    }
    return GpuReadback(
        requestedHz = row?.getOrNull(0),
        targetHz = row?.getOrNull(1),
        actualHz = row?.getOrNull(2),
        backend = row?.getOrNull(3)?.toInt(),
        pending = pending,
        result = result,
        competitor = competitor
    )
}

internal fun GpuReadback.displaySummary(): String {
    fun mhz(v: Long?) = v?.let { formatFrequencyMHz(it, FrequencyKind.GPU) } ?: "未知"
    val core = when {
        requestedHz != null && targetHz != null && actualHz != null ->
            "请求 ${mhz(requestedHz)} · 目标 ${mhz(targetHz)} · 实际 ${mhz(actualHz)} MHz"
        actualHz != null -> "实际 ${mhz(actualHz)} MHz"
        else -> "实际未知"
    }
    return "$core · ${gpuResultLabel(result)}"
}
