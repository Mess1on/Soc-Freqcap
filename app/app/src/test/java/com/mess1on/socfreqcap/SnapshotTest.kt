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
    @Test fun chartUsesBoundedWindow(){assertEquals(40,curve(List(75){1f},4f).size);assertEquals(listOf(.5f,1f),curve(listOf(1f,2.5f),2f))}
    @Test fun chartRejectsBadInput(){assertTrue(curve(listOf(Float.NaN),1f).isEmpty());assertTrue(curve(listOf(3f),0f).isEmpty())}
    @Test fun applicationTargets(){assertTrue(studioTarget("com.example.app"));for(s in listOf("", "a;date", "a.b c", "a.b\n", "a.b'", "a."+"b".repeat(160)))assertFalse(studioTarget(s))}
    @Test fun rejectAmbiguousAdviceSource(){assertTrue(runCatching{studioFields("strategy=smart\nstrategy=cap\n")}.isFailure)}
    @Test fun staleSensors(){assertEquals("—",fields("temp=-1").unitValue("temp","°C"));assertEquals("0%",fields("batt=0").unitValue("batt","%"))}
}
