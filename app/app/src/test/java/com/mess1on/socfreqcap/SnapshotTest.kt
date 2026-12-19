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
