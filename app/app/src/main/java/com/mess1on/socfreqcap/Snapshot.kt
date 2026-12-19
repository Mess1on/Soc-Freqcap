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
    hasCompleteCoreSample() -> this
    else -> legacy()
}
internal fun Fields.waltSummary(): String = when {
    !running() || get("cap_only") != "1" -> "未确认"
    get("cpu_control") == "system" && get("min_control") == "system" -> "系统接管"
    get("walt_cap_pending") == "1" -> "等待恢复"
    get("walt_cap_pending") != "0" || number("walt_cap_active") !in 0L..4L -> "未确认"
    number("walt_cap_active") == 0L -> "未同步"
    get("state") != "normal" || get("screen") != "on" -> "待复核"
    else -> "已同步 ${number("walt_cap_active")} 簇"
}
internal fun Fields.inFas():Boolean {
    if (!running() || get("state")!="game" || get("reason")!="game" || get("screen")!="on" || get("strat")!="0" ||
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
    get("fas_pending")=="1" || get("fas_state")=="pending" -> "FAS 等待恢复"
    inFas() -> "FAS 调频中"
    get("handoff_pending")=="1" -> "正在交还系统"
    get("state")=="normal" -> when {
        get("screen")=="deep" -> "深睡封顶中"
        get("screen")=="off" -> "熄屏封顶中"
        get("strat")=="1" -> "智能调度中"
        else -> "常态限频中"
    }
    get("state")=="game" && (get("fas_effective")=="1" || values.any{it.contains(",fas,")}) -> "FAS 待复核"
    get("state") in listOf("game","full") && get("handoff_pending")!="0" -> "交权待确认"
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
    val competitor:Boolean = false
) {
    val pct get()= if(khz<=0 || maxKHz<=0) 0f else (khz.toFloat()/maxKHz).coerceIn(0f,1f)
    val amount get()= if(khz<=0) "—" else String.format(Locale.ROOT,"%.0f",khz/1000.0)
}
internal fun Fields.domains():List<Domain> {
    val names=mapOf("BIG" to "超大核", "MID2" to "次大核", "MID" to "中核", "LITTLE" to "小核")
    val cpu=keys.filter{it.numbered("cpu_")}.map { k ->
        val i=k.drop(4); val n=get("cpukey_$i")?.removePrefix("CPU_PCT_")
        Domain(names[n] ?: "CPU $i",number("cpucur_$i"),number(k),"policy$i")
    }.sortedByDescending{it.maxKHz}
    val readback = gpuReadback()
    val gpu=readback.actualHz
    val live = running() && get("state")=="normal" && get("handoff_pending")!="1"
    val actual = if(live) (gpu?:0)/1000 else 0L
    val target = (readback.targetHz ?: 0L)/1000
    return if(number("gpu_max")>0) cpu+Domain(
        "GPU", actual, number("gpu_max")/1000, "GPU", target,
        actualKnown = live && readback.confirmed,
        result = readback.result,
        competitor = readback.competitor
    ) else cpu
}
internal fun Fields.peak():String {
    var top=0L
    for((k,v) in this) if(k.numbered("corehz_")) v.toLongOrNull()?.let { if(it>top)top=it }
    return if(top>0) String.format(Locale.ROOT,"%.2f",top/1e6) else "—"
}

internal fun List<Domain>.sameShape(other:List<Domain>):Boolean {
    if (size!=other.size) return false
    for(i in indices) if(this[i].source!=other[i].source || this[i].name!=other[i].name ||
        this[i].maxKHz!=other[i].maxKHz) return false
    return true
}
