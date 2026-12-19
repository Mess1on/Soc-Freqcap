// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.roundToInt

internal val studioPkg = Regex("[A-Za-z][A-Za-z0-9_]*(?:\\.[A-Za-z][A-Za-z0-9_]*)+")
internal fun studioTarget(pkg: String) = pkg.length <= 160 && studioPkg.matches(pkg)
private val tokenFormat = Regex("[a-f0-9]{64}")
private val decimal = Regex("-?(?:0|[1-9][0-9]{0,5})(?:\\.[0-9]{1,4})?")
private val idPattern = Regex("(?:[a-f0-9]{16,}|[0-9]{14,}|[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}|[a-f0-9]{2}(?:-[a-f0-9]{2}){5}|(?:[0-9]{1,3}\\.){3}[0-9]{1,3})", RegexOption.IGNORE_CASE)
private fun String?.model() = this?.replace(Regex("[() ]+"), " ")?.trim()?.takeIf {
    it.matches(Regex("[A-Za-z0-9][A-Za-z0-9 ._+-]{0,47}")) && !idPattern.matches(it) && !studioPkg.containsMatchIn(it)
}
private fun String?.number(range: IntRange): Int? = this?.toIntOrNull()?.takeIf { it in range && it.toString() == this }
private fun String?.reading(low: Int, high: Int) = this?.takeIf { decimal.matches(it) }?.toDoubleOrNull()?.takeIf { it >= low && it <= high }
private fun String?.opps(range: IntRange): JSONArray? {
    val a = this?.split(':') ?: return null
    if (a.size !in 1..12) return null
    val values = a.map { it.number(range) ?: return null }
    return if (values.zipWithNext().all { it.first < it.second }) JSONArray(values) else null
}
internal fun studioFields(raw: String): Map<String, String> {
    check(raw.length <= 20000) { "模块响应过长" }
    val fields = linkedMapOf<String,String>()
    for (line in raw.lineSequence()) {
        val key = line.substringBefore('=', "")
        if (key.matches(Regex("[A-Za-z0-9_]+"))) {
            check(fields.put(key, line.substringAfter('=').trim()) == null) { "模块响应有重复字段" }
        }
    }
    return fields
}

// Kin is a separate wire format. Do not widen v2's 12-OPP context or reuse its changes parser.
internal object KinApi {
    const val CONTEXT = "kin_context"
    const val PREPARE = "kin_prepare"
    const val APPLY = "kin_apply"
    const val VERSION = 3
}
internal data class KinTarget(val kind: String, val id: String, val name: String, val suffix: String = "") {
    val key get() = "$kind:$id"
    val title get() = (if (kind == "state") "状态" else "分类") + " · $name"
}
internal val kinTargets = listOf(
    KinTarget("state", "deep_idle", "深度空闲", "DEEP"), KinTarget("state", "light_idle", "轻度使用", "LIGHT"),
    KinTarget("state", "moderate", "中度负载", "MOD"), KinTarget("state", "heavy", "高负载", "HEAVY"),
    KinTarget("state", "sustained", "持续高载", "SUSTAIN"), KinTarget("category", "video", "视频"),
    KinTarget("category", "social", "社交"), KinTarget("category", "reading", "阅读"),
    KinTarget("category", "news", "新闻"), KinTarget("category", "audio", "音频")
)
internal fun kinTarget(key: String) = kinTargets.singleOrNull { it.key == key }
internal val kinAxes = linkedMapOf("little" to "LITTLE · 小核", "big" to "BIG · 超大核", "gpu" to "GPU")

// Android's getInt also accepts fractional numbers and strings. Never coerce a model value.
internal fun kinSteps(axes: Set<String>, steps: Map<String, Any?>): Map<String, Int> {
    require(axes.isNotEmpty() && kinAxes.keys.containsAll(axes) && axes == steps.keys) { "建议与可调频率域不符" }
    return axes.associateWith { key ->
        val step = steps[key]
        require(step is Int && step in -1..1) { "仅接受 -1、0 或 1 的调节方向" }
        step
    }
}
internal data class KinAdvice(val summary: String, val steps: Map<String, Int>)
internal fun kinAdvice(r: JSONObject, axes: Set<String>): KinAdvice {
    val d = r.getJSONObject("recommendation")
    require(d.keys().asSequence().toSet() == setOf("summary", "steps"))
    val text = d.get("summary") as String
    require(text.isNotBlank() && text == text.trim() && text.length <= 240 &&
        text.none { it.isISOControl() || it.category == CharCategory.FORMAT })
    val steps = d.getJSONObject("steps")
    return KinAdvice(text, kinSteps(axes, steps.keys().asSequence().associateWith { steps.get(it) }))
}

// Kin wire: no device names, app package, OPP list or local compare token.
internal fun kinTelemetry(cfg:Fields,sample:JSONObject):JSONObject {
    val values=kinLearning(cfg)
    return sample.put("current",JSONObject().put("battery_bias",values.first)
        .put("learn_progress",values.second).put("learn_rate",values.third))
}
internal fun kinLearning(cfg:Fields):Triple<String,Int,Int> {
    fun number(k:String,range:IntRange):Int {
        val raw=cfg[k].orEmpty()
        val n=raw.toIntOrNull()
        require(n!=null && n in range && n.toString()==raw){"学习配置不完整，请刷新模块。"}
        return n
    }
    return Triple(number(BIAS_KEY,0..1000).toString(),number(HISTORY_KEY,-1..1000),number(LEARN_KEY,0..1000))
}

internal const val BIAS_KEY = "FSM_BATTERY_BIAS"
internal const val HISTORY_KEY = "FSM_LEARN_PROGRESS"
internal const val LEARN_KEY = "FSM_LEARN_RATE"
internal data class StudioLimit(val title: String, val range: IntRange, val tiers: Int = 0)
private val learning = linkedMapOf(
    BIAS_KEY to StudioLimit("省电倾向偏移", 0..1000), HISTORY_KEY to StudioLimit("历史权重", -1..1000),
    LEARN_KEY to StudioLimit("学习速度", 0..1000))
private val appLimits = linkedMapOf(
    "APP_CPU_BIG_PCT" to StudioLimit("大核额外上限", 35..100, 1),
    "APP_CPU_OTHER_PCT" to StudioLimit("其余 CPU 额外上限", 35..100, 2),
    "APP_GPU_PCT" to StudioLimit("GPU 额外上限", 30..100))
private val fixedLimits = linkedMapOf(
    "CPU_PCT_BIG" to StudioLimit("大核上限", 35..100, 1), "CPU_PCT_MID2" to StudioLimit("次高频簇上限", 35..100, 4),
    "CPU_PCT_MID" to StudioLimit("中核上限", 35..100, 3), "CPU_PCT_LITTLE" to StudioLimit("小核上限", 35..100, 2),
    "GPU_PCT" to StudioLimit("GPU 上限", 30..100))

// 只从白名单构造 JSON。真实目标和配置指纹不进入 context。
internal class StudioBase(val mode: String, val pkg: String, val context: JSONObject, val before: Map<String, Int>,
    val allowed: Map<String, StudioLimit>, val token: String = "", val weight: Int? = null) {
    val smart get() = mode == "smart" && pkg.isEmpty()
    val title get() = if (mode == "smart") "智能调度" else "固定限频"
    fun display(k: String, n: Int) = when {
        k == HISTORY_KEY && n == -1 -> "自动"
        k == LEARN_KEY && n == 0 -> "暂停学习"
        k == BIAS_KEY -> "$n"
        smart -> "$n / 1000"
        n == 0 -> "跟随模式"
        else -> "$n%"
    }
    fun verify(other: StudioBase) {
        check(mode == other.mode && pkg == other.pkg && token == other.token && before == other.before &&
            allowed == other.allowed && context.getJSONObject("config").toString() == other.context.getJSONObject("config").toString()) {
            "配置或目标已变化，请重新读取"
        }
    }
    fun validate(changes: Map<String,Int>) {
        check(changes.size in 1..3 && changes.all { (key, value) ->
            val old = before[key]
            old != null && old != value && allowed[key]?.range?.contains(value) == true &&
                (key != BIAS_KEY || abs(value - old) <= 500)
        }) { "建议与本机参数不匹配" }
    }
    fun command(changes: Map<String,Int>): Array<String> {
        validate(changes)
        if (pkg.isNotEmpty()) {
            check(studioTarget(pkg) && tokenFormat.matches(token))
            val caps = appLimits.keys.joinToString(":") { (changes[it] ?: before.getValue(it)).toString() }
            return arrayOf("ai_app_apply", pkg, mode, token, caps)
        }
        val words = if (smart) mutableListOf("ai_apply", token) else mutableListOf("ai_cap_apply")
        for ((k,v) in changes) words.add("$k=${before.getValue(k)}:$v")
        return words.toTypedArray()
    }
}

// Device facts are shared by both protocols. The v2 learning gates below must not apply to
// a category/state transaction (and conversely v3 must never bypass v2 write validation).
internal data class StudioFacts(val context: JSONObject, val fixed: Map<String, Int>, val tiers: Int, val gpu: Boolean)
internal fun studioFacts(mode: String, cfg: Fields, f: Fields): StudioFacts {
    check(f["context_version"] == "2") { "需要配套的 AI 模块" }
    check(mode in listOf("smart", "cap") && mode == cfg["STRATEGY"] && mode == f["strategy"]) { "当前模式未确认" }
    val d = JSONObject().putOpt("model", f["device_model"].model()).putOpt("soc", f["device_soc"].model())
        .putOpt("androidSdk", f["android_sdk"].number(23..50)).putOpt("ramMiB", f["ram_mib"].number(128..131072))
    val cpu = f.filterKeys { it.matches(Regex("cpu_[0-9]{1,3}")) }.values.take(8).mapNotNull { line ->
        val a = line.split(',')
        val cores = a.getOrNull(0).number(1..32) ?: return@mapNotNull null
        val min = a.getOrNull(1).number(1..8000000) ?: return@mapNotNull null
        val max = a.getOrNull(2).number(min..8000000) ?: return@mapNotNull null
        JSONObject().put("cores", cores).put("minKHz", min).put("maxKHz", max)
            .putOpt("capKHz", a.getOrNull(3).number(min..max)).putOpt("oppsKHz", a.getOrNull(4).opps(min..max))
    }.sortedWith(compareBy({ it.getInt("maxKHz") }, { it.getInt("cores") }))
    if (cpu.isNotEmpty()) d.put("cpu", JSONArray(cpu))
    check(d.has("model") || d.has("soc") || cpu.isNotEmpty()) { "无法核实设备能力" }
    val tiers = cpu.map { it.getInt("maxKHz") }.distinct().size
    var gpu = false
    val kind = f["gpu_kind"]
    if (kind in listOf("kgsl", "mtk", "mali")) {
        val top = f["gpu_max_mhz"].number(1..5000)
        val range = 1..(top ?: 5000)
        gpu = top != null && f["gpu_tunable"] == "1"
        d.put("gpu", JSONObject().put("kind", kind).putOpt("model", f["gpu_model"].model()).putOpt("maxMHz", top)
            .putOpt("capMHz", f["gpu_cap_mhz"].number(range)).putOpt("oppsMHz", f["gpu_opps_mhz"].opps(range)).put("tunable", gpu))
    }
    val actual = JSONObject().put("strategy", mode)
    val fixed = linkedMapOf<String,Int>()
    val names = listOf("cpuBigPct", "cpuMid2Pct", "cpuMidPct", "cpuLittlePct", "gpuPct")
    fixedLimits.keys.forEachIndexed { i, k ->
        val n = (if (mode == "cap") f["active_$k"] else cfg[k]).number(1..100)
        if (n != null) { actual.put(names[i], n); fixed[k] = n }
    }
    for ((k,name) in mapOf("FSM_BOUNDS" to "fsmBounds", "BIG_MIN" to "bigMin", "APP_PROFILE" to "appProfile")) {
        if (cfg[k] in listOf("0", "1")) actual.put(name, cfg[k] == "1")
    }
    return StudioFacts(JSONObject().put("device", d).put("config", actual), fixed, tiers, gpu)
}

internal fun studioContext(mode: String, pkg: String, cfg: Map<String,String>, f: Map<String,String>, gpuOnly: Boolean = false): StudioBase {
    val (context, fixed, tiers, gpu) = studioFacts(mode, cfg, f)
    if (gpuOnly) {
        check(pkg.isNotEmpty() || mode == "cap") { "请使用智能目标调节 GPU，CPU 学习曲线仅保留旧配置。" }
        // v2 derives its writable axes from device.cpu. Keep app's original CPU values for the required CAS triple only.
        val device = context.getJSONObject("device")
        device.remove("cpu")
        check(device.has("model") || device.has("soc")) { "未读到机型或芯片信息，请直接设置 GPU 上限。" }
        val config = context.getJSONObject("config")
        for (key in listOf("cpuBigPct", "cpuMid2Pct", "cpuMidPct", "cpuLittlePct", "bigMin", "fsmBounds")) config.remove(key)
    }
    if (pkg.isEmpty() && mode == "smart") {
        val token = f["smart_token"].orEmpty()
        check(tokenFormat.matches(token) && f["smart_tuning_protocol"] == "2") { "守护尚未加载智能参数" }
        check(f["fsm_bounds"] == "1" && f["fsm_learn"] == "1" && cfg["FSM_BOUNDS"] == "1" && cfg["FSM_LEARN"] == "1") { "需开启六态包络和学习" }
        val old = learning.mapValues { (k, meta) ->
            val n = f[k.removePrefix("FSM_").lowercase()].number(meta.range)
            check(n != null && cfg[k] == n.toString()) { "请等待守护重新加载配置" }; n
        }
        return StudioBase(mode, pkg, context, old, learning, token, f["learning_weight"].number(0..1000))
    }
    val app = pkg.isNotEmpty()
    val limits = (if (app) appLimits else fixedLimits).filter { (k,v) ->
        (app || k in fixed) && if (v.tiers == 0) gpu else !gpuOnly && tiers >= v.tiers
    }
    check(limits.isNotEmpty()) { "未读到可调的硬件上限" }
    if (!app) return StudioBase(mode, pkg, context, fixed, limits)
    val category = f["app_category"]
    val manual = f["app_mode"]
    val token = f["app_state_token"].orEmpty()
    check(studioTarget(pkg) && pkg == f["app_package"] && tokenFormat.matches(token)) { "目标应用未确认" }
    check(category != "game" && manual !in listOf("full", "keep", "soff")) { "此应用有专用档，不覆盖" }
    check(category in listOf("video", "social", "reading", "tool", "other") && manual in listOf("default", "custom")) { "未知应用档位" }
    val caps = f["app_caps"].orEmpty().split(':')
    check(caps.size == 3) { "应用上限不可用" }
    val old = appLimits.keys.zip(caps).associate { (k,raw) ->
        k to if (raw == "0") 0 else (raw.number(appLimits.getValue(k).range) ?: error("无效的应用上限"))
    }
    context.put("app", JSONObject().put("category", category).put("manualMode", manual).put("current", JSONObject(old)))
    return StudioBase(mode, pkg, context, old, limits, token)
}

internal val studioMetrics = linkedMapOf("cpuLoadPct" to ("整机 CPU" to "%"), "appCpuPct" to ("主进程占整机 CPU" to "%"),
    "gpuLoadPct" to ("整机 GPU" to "%"), "temperatureC" to ("温度" to " ℃"), "batteryPct" to ("电量" to "%"),
    "frameSubmitHz" to ("帧提交速率" to " 次/秒"))
internal fun studioMetrics(raw: String, pkg: String): JSONObject {
    val f = studioFields(raw)
    if (pkg.isEmpty()) check(f["telemetry_version"] == "1") { "设备采样协议不匹配" }
    else check(f["sample_version"] == "2" && studioTarget(pkg) && f["app_package"] == pkg) { "前台目标未确认" }
    val t = JSONObject()
    for (k in studioMetrics.keys) {
        if (k == "frameSubmitHz" || (k == "appCpuPct" && pkg.isEmpty())) continue
        t.putOpt(k, if (k == "temperatureC") f[k].reading(-10,125) else f[k].reading(0,100))
    }
    if (pkg.isEmpty()) check(t.has("cpuLoadPct") || t.has("gpuLoadPct") || t.has("temperatureC")) { "未读到真实负载或温度" }
    else check(t.has("cpuLoadPct") && t.has("appCpuPct")) { "缺少前台负载样本" }
    return t
}
internal class StudioFrame(val pkg: String, raw: String) {
    val at = android.os.SystemClock.elapsedRealtime()
    val backend: String
    val hz: Int
    val samples: Int
    init {
        val f = studioFields(raw)
        check(f["state"] != "exited") { "目标进程已退出" }
        check(f["state"] != "no_data") { "没有足够帧事件，请保持画面运动" }
        check(f["version"] == "1" && f["state"] == "ok" && f["metric"] == "buffer_submit" &&
            (f["app_package"] == null || f["app_package"] == pkg)) { "未得到有效帧提交数据" }
        backend = when (f["backend"]) { "ebpf" -> "eBPF"; "tracefs" -> "tracefs"; else -> error("采样来源未知") }
        hz = f["fps"].reading(0,480)?.roundToInt() ?: error("帧提交速率无效")
        samples = f["samples"].number(1..100000) ?: error("帧样本数无效")
    }
}

internal class StudioDraft(val base: StudioBase, val summary: String, val changes: Map<String,Int>, val survey: Boolean = false)
internal class StudioRequest(val base: StudioBase, val raw: String, val at: Long, val frameAt: Long?) {
    fun verifyTime() {
        val now = android.os.SystemClock.elapsedRealtime()
        check(now - at in 0L until 300000L && (frameAt == null || now - frameAt in 0L until 300000L)) { "采样已过期，请重新采样" }
    }
    fun parse(r: JSONObject): StudioDraft? {
        val d = r.getJSONObject("recommendation")
        check(d.getString("strategy") == base.mode)
        if (base.pkg.isEmpty()) check(d.getString("scope") == "device" && !d.has("target"))
        else check(d.getString("scope") == "app" && d.getString("target") == JSONObject(raw)
            .getJSONObject("context").getJSONObject("app").getString("package"))
        val summary = d.get("summary") as String
        check(summary.isNotBlank() && summary.length <= 640)
        val c = d.getJSONObject("changes")
        check(c.length() in 1..3)
        val patch = linkedMapOf<String,Int>()
        for (key in c.keys()) {
            val n = c.get(key) as Int
            check(base.allowed[key]?.range?.contains(n) == true)
            if (base.before[key] != n) patch[key] = n
        }
        if (patch.isEmpty()) return null
        base.validate(patch)
        return StudioDraft(base, summary, patch)
    }
}
