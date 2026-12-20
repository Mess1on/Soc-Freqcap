// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import java.util.Locale

internal typealias Fields = Map<String,String>
internal fun fields(raw:String):Fields = buildMap {
    for(line in raw.lineSequence()) {
        val i=line.indexOf('='); if(i>0) put(line.substring(0,i).trim(),line.substring(i+1).trim())
    }
}
internal fun Fields.number(key:String) = get(key)?.toLongOrNull() ?: -1L
internal fun Fields.unitValue(key:String,unit:String) = get(key)?.takeIf { (it.toDoubleOrNull() ?: -1.0)>=0 }?.plus(unit) ?: "—"
internal fun Fields.running() = get("alive")=="1" && get("disabled")!="1" && get("safemode")!="1" && get("paused")!="1"

/** Native export already runs dump_cores(0). Require the full ID set, not just one core. */
internal fun Fields.hasCompleteCoreSample():Boolean {
    val count=get("ncores")?.toIntOrNull() ?: return false
    if(count !in 1..64) return false
    val ids=get("coredet")?.split(',') ?: return false
    if(ids.size!=count) return false
    var seen=0L
    for(raw in ids){
        val id=raw.toIntOrNull() ?: return false
        if(id !in 0..63 || id.toString()!=raw) return false
        val bit=1L shl id
        if(seen and bit != 0L) return false
        seen=seen or bit
        val hz=number("corehz_$raw")
        if(hz !in 0L..10_000_000L || (hz==0L && get("coreonline_$raw")!="0")) return false
    }
    return keys.count { it.numbered("corehz_") } == count
}
internal inline fun Fields.liveCores(legacy:()->Fields):Fields = when {
    !running() -> emptyMap()
    restrictedCpu() || hasCompleteCoreSample() -> this
    else -> legacy()
}

/** cap_only alone also exists on R1. Only the R3 export grants manual Max edits,
 * even when stopped; conflicting R2 signals and a lone pending flag fail closed. */
internal enum class CpuMode { LEGACY, SYSTEM, DOWN_ONLY }
internal fun Fields.cpuMode(): CpuMode {
    val control = get("cpu_control")
    return when {
        get("cpu_system") == "1" || control == "system" -> CpuMode.SYSTEM
        get("cpu_downonly") == "1" -> CpuMode.DOWN_ONLY
        control == "pending" || control == "downonly" -> CpuMode.SYSTEM
        else -> CpuMode.LEGACY
    }
}
internal fun Fields.systemCpu() = cpuMode() == CpuMode.SYSTEM
internal fun Fields.downOnlyCpu() = cpuMode() == CpuMode.DOWN_ONLY
internal fun Fields.restrictedCpu() = cpuMode() != CpuMode.LEGACY

/** Shared R2/R3 manual surface, including the importer. R3 adds mapped CPU_PCT only. */
private val gpuSettings = setOf(
    "STRATEGY", "GPU_PCT", "SCREEN_POLICY", "APP_PROFILE", "FAS_ENABLED", "FAS_OBSERVE",
    "FSM_GPU_DEEP", "FSM_GPU_LIGHT", "FSM_GPU_MOD", "FSM_GPU_HEAVY", "FSM_GPU_SUSTAIN", "FSM_GPU_GAME",
    "FSM_TEMP_IN", "FSM_TEMP_OUT", "AUTO_BATT", "BATT_LOW", "BATT_CRIT", "BATT_LOW_CUT", "BATT_CRIT_CUT",
    "QUIET_NIGHT", "QUIET_NIGHT_S", "QUIET_NIGHT_START", "QUIET_NIGHT_END", "LOG_VERBOSE", "FG_ACC", "PROBE_CADENCE"
)
internal fun gpuConfigAllowed(k:String, v:String) = k in gpuSettings && (k!="FAS_OBSERVE" || v=="1")
private fun Fields.cpuPending() = get("cpu_control") == "pending" || get("min_control") == "pending"
private fun Fields.downOnlyReady() = get("cap_only") == "1" && get("cpu_control") == "downonly" && get("min_control") == "system"
internal fun Fields.cpuSummary(): String = when {
    !running() || !restrictedCpu() -> "未确认"
    cpuPending() || (downOnlyCpu() && get("handoff_pending") == "1") -> "交权待确认"
    downOnlyCpu() && !downOnlyReady() -> "未确认"
    downOnlyCpu() && get("state") == "normal" -> "Max 只降 · Min 系统管理"
    downOnlyCpu() && get("state") in listOf("game", "full") -> if (get("handoff_pending") == "0") "系统接管" else "交权待确认"
    get("cpu_control") == "system" && get("min_control") == "system" -> "系统接管"
    else -> "未确认"
}
internal fun Fields.waltSummary(): String = when {
    !running() || get("cap_only") != "1" -> "未确认"
    get("walt_cap_pending") == "1" -> "等待恢复"
    restrictedCpu() -> if (get("walt_cap_pending") == "0" && get("walt_cap_active") == "0") "系统接管" else "未确认"
    get("walt_cap_pending") != "0" || number("walt_cap_active") !in 0L..4L -> "未确认"
    number("walt_cap_active") == 0L -> "未同步"
    get("state") != "normal" || get("screen") != "on" -> "待复核"
    else -> "已同步 ${number("walt_cap_active")} 簇"
}
internal fun Fields.inFas():Boolean {
    if (restrictedCpu() || !running() || get("state")!="game" || get("reason")!="game" || get("screen")!="on" || get("strat")!="0" ||
        get("fas_api")!="2" || get("fas_mode")!="1" || get("fas_effective")!="1" || get("fas_pending")!="0" ||
        get("fas_exclusive")!="1" || get("handoff_pending")!="0" || get("fas_state") !in listOf("hold","trial") ||
        number("fas_fps") !in 24L..240L) return false
    val policy=get("fas_policy")?.takeIf { Regex("policy(0|[1-9][0-9]*)").matches(it) } ?: return false
    val t=get("fas_target") ?: return false
    if(!listOf(t,get("fas_base").orEmpty()).all { Regex("[1-9][0-9]{0,9}").matches(it) } ||
        t.toLong()>=number("fas_base") || t!=get("fas_actual") || t!=get("cpucur_${policy.drop(6)}")) return false
    val f=filterKeys{it.matches(Regex("cpu_cap[0-9]+"))}.values.map{it.split(',')}.singleOrNull{it.getOrNull(4)=="fas"} ?: return false
    return f.size==7 && f[0] in listOf("0","1","2","3") && f[1]==t && f[2]==t && f[3]==t && f[5]=="0" && (f[6].toLongOrNull()?:0L)>=number("fas_base")
}
internal fun Fields.summary():String = when {
    get("disabled")=="1" -> "模块已停用"
    get("safemode")=="1" -> "安全模式"
    get("paused")=="1" -> if(get("alive")=="1") "正在停止" else "已暂停"
    get("alive")=="0" -> "守护未运行"
    !running() -> "状态未知"
    !restrictedCpu() && (get("fas_pending")=="1" || get("fas_state")=="pending") -> "FAS 等待恢复"
    inFas() -> "FAS 调频中"
    get("handoff_pending")=="1" -> "正在交还系统"
    downOnlyCpu() && cpuPending() -> "CPU 交权待确认"
    downOnlyCpu() && get("state")=="normal" -> when {
        !downOnlyReady() -> "CPU 控制待确认"
        get("screen")=="deep" -> "深睡 · 只降策略"
        get("screen")=="off" -> "熄屏 · 只降策略"
        get("strat")=="1" -> "智能策略 · 只降"
        get("strat")=="0" -> "固定策略 · 只降"
        else -> "CPU / GPU 只降策略"
    }
    get("state")=="normal" && systemCpu() -> when {
        get("screen")=="deep" -> "深睡 · CPU 只读"
        get("screen")=="off" -> "熄屏 · CPU 只读"
        get("strat")=="1" -> "GPU 智能策略"
        else -> "GPU 固定策略"
    }
    get("state")=="normal" -> when {
        get("screen")=="deep" -> "深睡封顶中"
        get("screen")=="off" -> "熄屏封顶中"
        get("strat")=="1" -> "智能调度中"
        else -> "常态限频中"
    }
    !restrictedCpu() && get("state")=="game" && (get("fas_effective")=="1" || values.any{it.contains(",fas,")}) -> "FAS 待复核"
    get("state") in listOf("game","full") && get("handoff_pending")!="0" -> "交权待确认"
    downOnlyCpu() && get("state")=="game" -> "游戏 · 系统调度"
    downOnlyCpu() && get("state")=="full" && get("reason")!="camera" -> "满血 · 系统调度"
    get("state") in listOf("game","full") -> when(get("reason")) {
        "game" -> "游戏 · 系统调度"
        "camera" -> "相机 · 系统调度"
        else -> "已交还系统"
    }
    else -> "等待守护上报"
}
internal fun Fields.strategy() = when(get("strat")){"0"->"固定限频";"1"->"智能调度";else->"—"}
internal data class Domain(
    val name:String,
    val khz:Long,
    val maxKHz:Long,
    val source:String,
    val targetKHz:Long = 0L,
    val actualKnown:Boolean = true,
    val result:String = "",
    val competitor:Boolean = false,
    val minKHz:Long = -1L,
    val curKHz:Long = -1L
) {
    // khz is the node's Max readback, not its hardware peak or instantaneous clock.
    val cpuMHz get() = listOf(khz,minKHz,curKHz).map { formatFrequencyMHz(it,FrequencyKind.CPU) }
    val pct get()= if(khz<=0 || maxKHz<=0) 0f else (khz.toFloat()/maxKHz).coerceIn(0f,1f)
    val amount get()= if(khz<=0) "—" else String.format(Locale.ROOT,"%.0f",khz/1000.0)
}
private fun Fields.policyKHz(key:String, peak:Long):Long {
    val n=number(key)
    return if(peak in 1_000L..10_000_000L && n in 1_000L..peak && n.toString()==get(key)) n else -1L
}

/** Max/Min/Cur are current export samples even in game. Goals and results belong
 * to the daemon, so never substitute cpucur, a configured percentage or old cap rows. */
private fun Fields.cpuDomain(id:String,name:String,peak:Long):Domain {
    val max=policyKHz("cpu_max_khz_$id",peak)
    val min=policyKHz("cpu_min_khz_$id",peak)
    val cur=policyKHz("cpu_cur_khz_$id",peak)
    val base=Domain(name,max,peak,"policy$id",actualKnown=max>0,minKHz=min,curKHz=cur)
    if(!downOnlyCpu())return base
    if(!running() || get("state")!="normal" || get("handoff_pending")=="1")return base.copy(result="inactive")
    if(cpuPending())return base.copy(result="pending")
    if(!downOnlyReady() || get("handoff_pending")!="0")return base.copy(result="unconfirmed")
    val raw=get("cpu_result_$id").orEmpty()
    if(raw=="inactive")return base.copy(result="inactive")
    val goal=policyKHz("cpu_goal_$id",peak).coerceAtLeast(0L)
    val agrees=max>0 && min in 1L..max && number("cpucur_$id")==max
    val result=when(raw){
        "matched" -> if(agrees && max==goal) "matched" else "unconfirmed"
        "lower" -> if(agrees && max<goal) "lower" else "unconfirmed"
        "pending", "floor", "locked", "rejected" -> raw
        else -> "unconfirmed"
    }
    return base.copy(targetKHz=goal,result=result)
}

internal fun Domain.cpuTargetSummary():String {
    val text=when(result){
        "matched" -> "Max 与目标相同"
        "lower" -> "系统 Max 更低，不抬升"
        "pending" -> "等待确认"
        "floor" -> "下限不可达，不压到最低档"
        "locked" -> "节点已锁定"
        "rejected" -> "写入被拒绝"
        "inactive" -> "未启用"
        else -> "未确认"
    }
    val target=if(targetKHz>0) formatFrequencyMHz(targetKHz,FrequencyKind.CPU)+" MHz" else "—"
    return "目标 $target · $text"
}

internal fun Fields.domains():List<Domain> {
    val names=mapOf("BIG" to "超大核", "MID2" to "次大核", "MID" to "中核", "LITTLE" to "小核")
    val system=restrictedCpu()
    val cpu=keys.filter{it.numbered("cpu_")}.map { k ->
        val i=k.drop(4); val n=get("cpukey_$i")?.removePrefix("CPU_PCT_")
        val name=names[n] ?: "CPU $i"
        if(system) cpuDomain(i,name,number(k))
        else Domain(name,number("cpucur_$i"),number(k),"policy$i")
    }.sortedByDescending{it.maxKHz}
    val readback = gpuReadback()
    val gpu=readback.actualHz
    val live = readback.result != "inactive"
    val actual = if(live) (gpu?:0)/1000 else 0L
    val target = if(live) (readback.targetHz ?: 0L)/1000 else 0L
    return if(number("gpu_max")>0) cpu+Domain(
        "GPU", actual, number("gpu_max")/1000, "GPU", target,
        actualKnown = live && readback.confirmed,
        result = readback.result,
        competitor = readback.competitor
    ) else cpu
}
/** Keep chart samples in kHz. On R2/R3 only policy Cur is live, never Max or Goal. */
internal fun Fields.peakKHz():Long {
    var top=0L
    val system=restrictedCpu()
    val key=if(system) "cpu_cur_khz_" else "corehz_"
    for((k,v) in this) if(k.numbered(key)) {
        val khz=if(system) policyKHz(k,number("cpu_${k.removePrefix(key)}")) else v.toLongOrNull() ?: continue
        if(khz in 1L..10_000_000L && khz>top)top=khz
    }
    return top
}
internal fun Fields.peak():String {
    val top=peakKHz()
    return if(top>0) String.format(Locale.ROOT,"%.2f",top/1e6) else "—"
}

internal fun List<Domain>.traceCeilingGHz(): Float =
    (maxOfOrNull { if (it.source != "GPU") it.maxKHz else 0L } ?: 0L).coerceAtLeast(0L) / 1e6f

/** Report only the backend selected by the live daemon, never a compiled capability. */
internal fun Fields.capEventBackend():String = when {
    !downOnlyCpu() || !running() -> "未确认"
    else -> when(get("cap_events")) {
        "ebpf" -> "eBPF"
        "perf" -> "perf"
        "poll" -> "轮询兜底"
        "off" -> "已关闭"
        else -> "未确认"
    }
}
internal fun Fields.capEventValue(metric:String):String {
    if(capEventBackend()=="未确认")return "—"
    val raw=when(metric){
        "count" -> get("cap_event_count")
        "lost" -> get("cap_event_lost")
        "errno" -> get("cap_event_errno")
        "wakes" -> get("cap_event_wakes")
        "checks" -> get("cap_event_checks") ?: get("cap_checks")
        "cpu_writes" -> get("cap_event_cpu_writes") ?: get("cap_cpu_writes")
        "gpu_writes" -> get("cap_event_gpu_writes") ?: get("cap_gpu_writes")
        else -> null
    } ?: return "—"
    val n=raw.toLongOrNull() ?: return "—"
    if(n.toString()!=raw)return "—"
    return if(metric=="errno") {
        if(raw.toIntOrNull()!=null) raw else "—"
    } else if(n>=0L) raw else "—"
}

internal fun List<Domain>.sameShape(other:List<Domain>):Boolean {
    if (size!=other.size) return false
    for(i in indices) if(this[i].source!=other[i].source || this[i].name!=other[i].name ||
        this[i].maxKHz!=other[i].maxKHz) return false
    return true
}
