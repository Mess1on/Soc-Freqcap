// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import org.junit.Assert.*
import org.junit.Test

class SnapshotTest {
    private val valid=fields("""alive=1
state=game
reason=game
screen=on
strat=0
paused=0
safemode=0
disabled=0
fas_api=2
fas_mode=1
fas_effective=1
fas_pending=0
fas_exclusive=1
handoff_pending=0
fas_state=trial
fas_fps=90
fas_policy=policy6
fas_base=4200000
fas_target=3600000
fas_actual=3600000
cpu_cap0=0,3600000,3600000,3600000,fas,0,4396800
cpucur_6=3600000""")
    private val system=fields("""alive=1
cap_only=1
cpu_system=1
cpu_control=system
min_control=system
walt_cap_active=0
walt_cap_pending=0
screen=on
state=normal
handoff_pending=0
cpu_0=3628800
cpukey_0=CPU_PCT_LITTLE
cpucur_0=2400000
cpu_max_khz_0=2400000
cpu_min_khz_0=384000
cpu_cur_khz_0=1324800
cpu_6=4608000
cpukey_6=CPU_PCT_BIG
cpucur_6=4200000
cpu_max_khz_6=4200000
cpu_min_khz_6=768000
cpu_cur_khz_6=2112000
gpu_max=1200000000
gpufreq=1200000000 420000000
gpu_cap=420000000,420000000,420000000,1,0
gpu_result=matched""")
    private val down=(system-"cpu_system") + fields("""cpu_downonly=1
cpu_control=downonly
strat=0
cpu_max_khz_6=2112000
cpucur_6=2112000
cpu_cur_khz_6=1632000
cpu_goal_6=2112000
cpu_result_6=matched
cpu_goal_0=2611200
cpu_result_0=lower
cap_events=ebpf
cap_event_count=85
cap_event_lost=0
cap_event_errno=0
cap_event_wakes=14
cap_event_checks=16
cap_event_cpu_writes=2
cap_event_gpu_writes=1""")
    @Test fun downOnlyIsNeitherLegacyNorSystemEvenWhenPaused(){
        val stopped=(down-"cpu_control"-"min_control"-"cap_only") + mapOf("paused" to "1","alive" to "0")
        for(s in listOf(down,stopped,down+("cpu_control" to "pending"))){
            assertEquals(CpuMode.DOWN_ONLY,s.cpuMode());assertTrue(s.restrictedCpu());assertFalse(s.systemCpu())
            assertEquals(listOf("CPU_PCT_LITTLE","CPU_PCT_BIG","GPU_PCT"),s.frequencyDomains().map{it.configKey})
            assertTrue(s.restrictedConfigAllowed("CPU_PCT_BIG","46"))
        }
        assertEquals(CpuMode.LEGACY,mapOf("cap_only" to "1").cpuMode())
        for(s in listOf(system,down+("cpu_system" to "1"),down+("cpu_control" to "system"),down-"cpu_downonly")){
            assertEquals(CpuMode.SYSTEM,s.cpuMode());assertFalse(s.restrictedConfigAllowed("CPU_PCT_BIG","46"))
            assertEquals(listOf("GPU_PCT"),s.frequencyDomains().map{it.configKey})
        }
        assertEquals("已暂停",stopped.summary());assertEquals("未确认",stopped.cpuSummary())
        assertTrue(down.summary().contains("只降"));assertTrue(down.cpuSummary().contains("Min 系统管理"))
        assertEquals("系统接管",down.waltSummary());assertEquals("未确认",(down+("walt_cap_active" to "2")).waltSummary())
        assertEquals("等待恢复",(down+("walt_cap_pending" to "1")).waltSummary())
    }
    @Test fun goalsUsePolicyIdsAndMaxNeverCurOrLegacyRows(){
        val st=down+mapOf("cpu_cap0" to "0,0,0,4200000,fas,0", "corehz_6" to "4500000")
        val (big,little,gpu)=st.domains()
        assertEquals("policy6",big.source);assertEquals(listOf("2112","768","1632"),big.cpuMHz)
        assertEquals("matched",big.result);assertEquals(2112000L,big.targetKHz)
        assertEquals("policy0",little.source);assertEquals("lower",little.result);assertEquals(2611200L,little.targetKHz)
        assertTrue(little.cpuTargetSummary().contains("不抬升"));assertEquals("420",gpu.amount)
        assertEquals("1.63",st.liveCores{error("legacy probe")}.peak())
        for(bad in listOf(st-"cpu_max_khz_6",st-"cpucur_6",st-"cpu_goal_6",st-"cpu_result_6",
            st+("cpu_max_khz_6" to "2112000000"),st+("cpu_goal_6" to "2111999"),st+("cpu_result_6" to "lower"),
            st+("cpu_min_khz_6" to "3000000"),st+("cpucur_6" to "3000000"),st+("cpu_result_6" to "bogus")))
            assertEquals("unconfirmed",bad.domains().first().result)
        assertEquals("—",(st-"cpu_max_khz_6").domains().first().amount)
        assertEquals("—",(st-"cpu_cur_khz_6"-"cpu_cur_khz_0").peak())
        for(result in listOf("pending","floor","inactive","unconfirmed","locked","rejected")){
            val d=(st+mapOf("cpu_goal_6" to "0","cpu_result_6" to result)).domains().first()
            assertEquals(result,d.result);assertEquals(0L,d.targetKHz);assertFalse(d.cpuTargetSummary().contains("相同"))
        }
    }
    @Test fun downOnlyHandbackHidesStaleGoalsButKeepsHardware(){
        for(s in listOf(down+("state" to "game"),down+("state" to "full"),down+("handoff_pending" to "1"),
            down+("alive" to "0"),down+("paused" to "1"),down+("safemode" to "1"),down+("disabled" to "1"))){
            val d=s.domains().first()
            assertEquals("inactive",d.result);assertEquals(0L,d.targetKHz)
            assertEquals(listOf("2112","768","1632"),d.cpuMHz);assertEquals("—",s.domains().last().amount)
        }
        val pending=down+("cpu_control" to "pending")
        assertEquals("pending",pending.domains().first().result);assertEquals("交权待确认",pending.cpuSummary())
        assertTrue(pending.gpuReadback().confirmed)
        val game=down+mapOf("state" to "game","fas_effective" to "1","fas_pending" to "1")
        assertFalse(game.inFas());assertEquals("游戏 · 系统调度",game.summary())
        assertEquals("满血 · 系统调度",(down+("state" to "full")).summary())
        assertEquals("交权待确认",(game-"handoff_pending").summary())
    }
    @Test fun eventStatusComesFromLiveR3Only(){
        val metrics=listOf("count","lost","errno","wakes","checks","cpu_writes","gpu_writes")
        for((k,label) in mapOf("ebpf" to "eBPF","perf" to "perf","poll" to "轮询兜底","off" to "已关闭")){
            val s=down+("cap_events" to k)
            assertEquals(label,s.capEventBackend())
            assertEquals(listOf("85","0","0","14","16","2","1"),metrics.map{s.capEventValue(it)})
        }
        assertEquals("-13",(down+("cap_event_errno" to "-13")).capEventValue("errno"))
        for(v in listOf("-1","1.5","0x1","+3","1 次","9223372036854775808"))
            assertEquals("—",(down+("cap_event_lost" to v)).capEventValue("lost"))
        for(s in listOf(system,down-"cap_events",down+("cap_events" to "guess"),down+("alive" to "0"),down+("paused" to "1"))){
            assertEquals("未确认",s.capEventBackend());assertTrue(metrics.all{s.capEventValue(it)=="—"})
        }
        assertEquals("—",(down-"cap_event_count").capEventValue("count"))
    }
    @Test fun systemReadsMaxMinCurPerRealPolicy(){
        val d=system.domains()
        assertEquals(listOf("policy6","policy0","GPU"),d.map{it.source})
        assertEquals(listOf("4200","768","2112"),d[0].cpuMHz)
        assertEquals(listOf("2400","384","1324.8"),d[1].cpuMHz)
        assertEquals(0L,d[0].targetKHz)
        assertEquals("2.11",system.liveCores { error("no legacy probe") }.peak())
        assertEquals("—",(system-"cpu_cur_khz_0"-"cpu_cur_khz_6").peak())
        assertEquals("系统接管",system.cpuSummary());assertEquals("系统接管",system.waltSummary())
        assertEquals(listOf("GPU_PCT"),system.frequencyDomains().map{it.configKey})
    }
    @Test fun systemNeverInventsMissingReadback(){
        val empty=(system-"cpu_max_khz_6")+mapOf("cpu_min_khz_6" to "0","cpu_cur_khz_6" to "-1")
        assertEquals(listOf("—","—","—"),empty.domains().first().cpuMHz)
        assertEquals("—",empty.domains().first().amount)
        assertTrue(system.domains().sameShape(empty.domains()))
        assertEquals("未确认",(system+("walt_cap_active" to "-1")).waltSummary())
    }
    @Test fun pendingCpuDoesNotBlockGpuOrGrantCpuEditing(){
        val p=(system-"cpu_system")+mapOf("cpu_control" to "pending","min_control" to "pending","walt_cap_pending" to "1","walt_cap_active" to "-1")
        assertTrue(p.systemCpu());assertEquals("交权待确认",p.cpuSummary());assertEquals("等待恢复",p.waltSummary())
        assertEquals(listOf("GPU_PCT"),p.frequencyDomains().map{it.configKey})
        assertEquals("420",p.domains().last().amount);assertTrue(p.gpuReadback().confirmed)
        assertEquals("正在交还系统",(p+("handoff_pending" to "1")).summary())
        for(t in listOf(p+("handoff_pending" to "1"),p+("state" to "full"),p+("state" to "game"))){
            assertFalse(t.gpuReadback().confirmed);assertEquals("—",t.domains().last().amount)
            assertEquals("2112",t.domains().first().cpuMHz.last())
        }
    }
    @Test fun stoppedExportStillBlocksCpuWithoutClaimingHandback(){
        val p=(system-"cpu_control"-"min_control"-"cap_only")+mapOf("alive" to "0","paused" to "1")
        assertTrue(p.systemCpu());assertEquals("未确认",p.cpuSummary());assertEquals("未确认",p.waltSummary())
        assertEquals(listOf("GPU_PCT"),p.frequencyDomains().map{it.configKey})
        assertFalse((p-"cpu_system"+("cap_only" to "1")).systemCpu())
        assertFalse((valid+("cpu_system" to "1")).inFas())
    }
    @Test fun gpuConfigRejectsOldCpuAndAuxiliaryKeys(){
        for(k in listOf("CPU_PCT_BIG","FSM_CPU_MOD_BIG","CPU_MIN_LOCK","LIMITER","THREAD_ALLOC","KERNEL_TUNE","PERF_STRENGTH","CAMERA_HOLD_PCT"))assertFalse(k,gpuConfigAllowed(k,"1"))
        for(k in listOf("GPU_PCT","FSM_GPU_MOD","AUTO_BATT","QUIET_NIGHT","SCREEN_POLICY"))assertTrue(k,gpuConfigAllowed(k,"1"))
    }
    @Test fun waltOnlyReportsConfirmedNormalSlots() {
        val s=valid + mapOf("state" to "normal", "cap_only" to "1", "walt_cap_pending" to "0", "walt_cap_active" to "2")
        assertEquals("已同步 2 簇",s.waltSummary())
        assertEquals("未确认",(s+ ("walt_cap_active" to "-1")).waltSummary())
        assertEquals("等待恢复",(s+ ("walt_cap_pending" to "1")).waltSummary())
        assertEquals("待复核",(s+ ("state" to "game")).waltSummary())
        assertEquals("未同步",(s+ ("walt_cap_active" to "0")).waltSummary())
        assertEquals("未确认",(s+ ("paused" to "1")).waltSummary())
        assertEquals("未确认",valid.waltSummary())
    }
    @Test fun fieldsKeepEqualsAndHandleCrLf(){
        assertEquals(mapOf("x" to "a=b","empty" to ""),fields("x = a=b\r\nnoise\nempty=\n"))
    }
    @Test fun reportConfirmedFas(){assertTrue(valid.inFas());assertEquals("FAS 调频中",valid.summary())}
    @Test fun rejectStaleFas(){
        for((k,v) in mapOf("alive" to "0","disabled" to "1","screen" to "off","paused" to "1","safemode" to "1","fas_mode" to "0","strat" to "1","fas_policy" to "policy7","fas_target" to "4100000","fas_actual" to "0","cpucur_6" to "3500000","fas_state" to "waiting","fas_exclusive" to "0","fas_pending" to "1","fas_fps" to "15","fas_base" to "3600000","handoff_pending" to "1")){
            assertFalse(k,(valid+(k to v)).inFas())
        }
    }
    @Test fun rejectMoreThanOneDomain(){assertFalse((valid+("cpu_cap1" to valid.getValue("cpu_cap0"))).inFas())}
    @Test fun waitingIsNotActive(){assertEquals("FAS 等待恢复",(valid+("fas_pending" to "1")).summary())}
    @Test fun pausesOverrideOldTelemetry(){assertEquals("正在停止",(valid+("paused" to "1")).summary());assertFalse((valid+("disabled" to "1")).running())}
    @Test fun cpuLimitIsNotLiveFrequency(){
        val s=fields("cpu_0=2800000\ncpukey_0=CPU_PCT_LITTLE\ncpucap_0=1996800\ncpucur_0=1200000\n")
        assertEquals("1200",s.domains().single().amount);assertEquals("—",s.peak())
    }
    @Test fun missingReadbackDoesNotBecomeTarget(){assertEquals("—",fields("cpu_0=2100000\ncpucap_0=2000000").domains().single().amount)}
    @Test fun maximumAcrossCores(){assertEquals("2.11",fields("corehz_4=1900800\ncorehz_5=2112000\ncoremax_5=4608000").peak())}
    @Test fun gpuHertzToMegahertz(){
        val s=fields("gpu_max=1200000000\nalive=1\nstate=normal\ngpu_cap=420000000,382000000,1050000000,1,0")
        assertEquals("1050",s.domains().single().amount);assertEquals("—",(s+("alive" to "0")).domains().single().amount)
        assertEquals("—",(s+("state" to "game")).domains().single().amount)
    }
    @Test fun powerIsEnergyPerTime(){val s=fields("alive=1\nenergy_mj=2500\nstat_on_ms=2000\nstat_power=on");assertEquals(1250,s.powerMw());assertNull((s+("alive" to "0")).powerMw())}
    @Test fun shortWindowIsNotStandbyResult(){
        val s=fields("alive=1\nstat_idle_ms=600000\nstat_idle_uah=10000")
        assertNull((s+("stat_idle_ms" to "599999")).standby("idle"));assertEquals(60.0,s.standby("idle")!!,.01);assertNull((s+("stat_meter" to "0")).standby("idle"))
    }
    @Test fun traceKeepsRealPrecisionEvenWhenTheCardRounds() {
        val a = fields("corehz_0=1996800\ncorehz_6=1017600")
        val b = fields("corehz_0=2000000\ncorehz_6=1017600")
        assertEquals(a.peak(), b.peak())
        val points = listOf(a,a,b).map { it.peakKHz() / 1e6f }
        val plotted = curve(points, 4.32f)
        assertEquals(plotted[0], plotted[1])
        assertTrue(plotted[2] > plotted[1])
        assertEquals(0L, fields("corehz_0=0\ncorehz_1=-1\ncpucur_0=1996800\ncorehz_2=99999999").peakKHz())
    }
    @Test fun restrictedTraceUsesOnlyValidPolicyCur() {
        for (s in listOf(system, down)) {
            val a = s + mapOf("corehz_6" to "4500000", "cpu_cur_khz_6" to "1996800")
            val b = a + ("cpu_cur_khz_6" to "2000000")
            assertEquals(a.peak(), b.peak())
            assertEquals(1996800L, a.peakKHz())
            assertEquals(2000000L, b.peakKHz())
            assertEquals(1324800L, (a + ("cpu_cur_khz_6" to "4608001")).peakKHz())
            assertEquals(0L, (a - "cpu_cur_khz_6" - "cpu_cur_khz_0").peakKHz())
        }
    }
    @Test fun traceUsesHardwareCpuPeakAcrossUnorderedDomains() {
        val cpu = Domain("little", 1200000, 3532800, "policy0")
        val prime = Domain("prime", 1958400, 4320000, "policy6")
        val gpu = Domain("GPU", 900000, 5200000, "GPU")
        assertEquals(4.32f, listOf(cpu,gpu,prime).traceCeilingGHz(), .00001f)
        assertEquals(0f, listOf(gpu).traceCeilingGHz(), 0f)
        assertEquals(0f, emptyList<Domain>().traceCeilingGHz(), 0f)
    }
    @Test fun chartUsesBoundedWindow(){assertEquals(40,curve(List(75){1f},4f).size);assertEquals(listOf(.5f,1f),curve(listOf(1f,2.5f),2f))}
    @Test fun chartRejectsBadInput(){assertTrue(curve(listOf(Float.NaN),1f).isEmpty());assertTrue(curve(listOf(3f),0f).isEmpty())}
    @Test fun applicationTargets(){assertTrue(studioTarget("com.example.app"));for(s in listOf("", "a;date", "a.b c", "a.b\n", "a.b'", "a."+"b".repeat(160)))assertFalse(studioTarget(s))}
    @Test fun rejectAmbiguousAdviceSource(){assertTrue(runCatching{studioFields("strategy=smart\nstrategy=cap\n")}.isFailure)}
    @Test fun staleSensors(){assertEquals("—",fields("temp=-1").unitValue("temp","°C"));assertEquals("0%",fields("batt=0").unitValue("batt","%"))}
}
