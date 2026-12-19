// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import org.junit.Assert.*
import org.junit.Test

class KinStudioTest {
    @Test fun oneNonGameTargetOnly() {
        assertEquals(listOf("deep_idle", "light_idle", "moderate", "heavy", "sustained"),
            kinTargets.filter { it.kind == "state" }.map { it.id })
        assertEquals(listOf("video", "social", "reading", "news", "audio"), kinTargets.filter { it.kind == "category" }.map { it.id })
        for (bad in listOf("state:game", "state:GAME", "category:music", "category:other", "profile:balance",
            "category:video:other", "state:moderate\n", "category:../video")) assertNull(kinTarget(bad))
        assertEquals("MOD", kinTarget("state:moderate")!!.suffix)
        assertEquals("reading", kinTarget("category:reading")!!.id)
    }

    private val status = mapOf("soc" to "sm8850", "alive" to "1", "disabled" to "0", "strat" to "1",
        "state" to "normal", "screen" to "on", "handoff_pending" to "0", "fsm" to "2",
        "cpukey_0" to "CPU_PCT_LITTLE", "cpu_0" to "3628800", "policyfreq_0" to "384000 998400 1228800 3628800",
        "cpukey_6" to "CPU_PCT_BIG", "cpu_6" to "4608000", "policyfreq_6" to "768000 883200 4396800",
        "gpu_max" to "1200000000", "gpufreq" to "1200000000 382000000 160000000")

    @Test fun mapRealPoliciesAndUnitsNotConfigDefaults() {
        val caps = kinHardware(emptyMap(), status)
        assertEquals(setOf("little", "big", "gpu"), caps.domains.keys)
        assertEquals("policy6", caps.domains.getValue("big").source)
        assertEquals(listOf(160, 382, 1200), caps.domains.getValue("gpu").points)
        // A legacy status table can be inspected but never grants a v3 write by itself.
        assertTrue(caps.domains.values.none { it.writable })
        val unknown = status + mapOf("cpukey_3" to "CPU_PCT_MID", "cpu_3" to "2500000")
        assertFalse("mid" in kinHardware(emptyMap(), unknown).domains)
    }

    private val target = kinTarget("state:moderate")!!
    private val token = "bc".repeat(32)
    private val prepared = mapOf(
        "protocol" to "3", "mode" to "smart", "state" to "normal", "fsm" to "MODERATE", "fresh" to "1",
        "stable" to "1", "safe" to "1", "protected" to "0", "game" to "0", "external" to "0",
        "write_capable" to "1", "strategy_ready" to "1", "category_ready" to "1", "fsm_bounds" to "1", "fsm_learn" to "1",
        "policy_c0" to "0", "policy_c1" to "6", "cpu_c0_min" to "384000", "cpu_c0_max" to "3628800",
        "cpu_c1_min" to "768000", "cpu_c1_max" to "4608000", "cpu_c0_readback_fresh" to "1", "cpu_c1_readback_fresh" to "1",
        "cpu_c0_opps" to "384000:537600:691200:787200:883200:998400:1113600:1228800:1324800:1440000:1555200:1670400:3628800",
        "cpu_c1_opps" to "768000:883200:1017600:4396800", "gpu_max_mhz" to "1200", "gpu_opps_mhz" to "160:191:222:1200",
        "gpu_tunable" to "1", "gpu_readback_fresh" to "1", "gpu_kind" to "kgsl", "temp" to "42", "batt" to "78",
        "lowbat" to "0", "thermal_state" to "normal", "battery_state" to "normal", "allow_raise" to "1",
        "hard_clamp" to "0", "soft_clamp" to "0", "vendor_clamp" to "0", "generation" to "0", "config_stamp" to token,
        "kind" to "state", "target" to "moderate", "current_little" to "49", "current_big" to "52", "current_gpu" to "50",
        "baseline_little" to "49", "baseline_big" to "52", "baseline_gpu" to "50", "inherited_little" to "1",
        "inherited_big" to "1", "inherited_gpu" to "1")
    private val steps = mapOf("little" to -1, "big" to 1, "gpu" to 0)

    @Test fun systemCpuNeverAppearsInSmartChanges() {
        val st = status + ("cpu_control" to "pending")
        val b = kinInput(target, prepared, st)
        assertEquals(setOf("gpu"), b.current.keys)
        assertTrue(runCatching { b.command(steps) }.isFailure)
        assertEquals(listOf("gpu=50:45"), b.command(mapOf("gpu" to -1)).drop(5))
        assertFalse(kinHardware(prepared + ("gpu_tunable" to "0"), st).writeCapable)
    }

    @Test fun downOnlyAllowsManualCpuButKinRemainsGpuOnly() {
        val st = status + mapOf("cpu_downonly" to "1", "cpu_control" to "downonly")
        assertTrue(st.restrictedConfigAllowed("CPU_PCT_BIG", "46"))
        val b = kinInput(target, prepared, st)
        assertEquals(setOf("gpu"), b.current.keys)
        assertTrue(runCatching { b.command(steps) }.isFailure)
        assertEquals(listOf("gpu=50:45"), b.command(mapOf("gpu" to -1)).drop(5))
    }

    @Test fun fullTableAndFailClosedGates() {
        val hw = kinHardware(prepared, status)
        assertTrue(hw.writeCapable)
        assertEquals(13, hw.domains.getValue("little").points.size)
        for ((k,v) in mapOf("fresh" to "0", "stable" to "0", "protected" to "1", "write_capable" to "0",
            "game" to "1", "external" to "1", "policy_c1" to "0", "strategy_ready" to "0", "protocol" to "2")) {
            assertFalse(k, kinHardware(prepared + (k to v), status).writeCapable)
        }
        val bad = kinHardware(prepared + ("cpu_c0_opps" to "384000:384000:691200"), status)
        assertFalse(bad.domains.getValue("little").writable)
        for (k in listOf("gpu_tunable", "gpu_readback_fresh")) {
            val b = kinInput(target, prepared + (k to "0"), status)
            assertEquals(setOf("little", "big"), b.current.keys)
            assertTrue(runCatching { b.plan(steps) }.isFailure)
        }
    }

    @Test fun onlyChangedAxesBecomeBoundCasPairs() {
        val b = kinInput(target, prepared, status)
        assertEquals(listOf("kin_prepare", "kind=state", "target=moderate"), target.prepareCommand().toList())
        assertEquals(listOf("kin_apply", "kind=state", "target=moderate", "generation=0", "config_stamp=$token",
            "little=49:44", "big=52:57"), b.command(steps).toList())
        assertEquals("FSM_CPU_MOD_OTHER", target.savedKey("little"))
        assertEquals("FSM_CPU_MOD_BIG", target.savedKey("big"))
        assertEquals("FSM_GPU_MOD", target.savedKey("gpu"))
        assertTrue(runCatching { target.savedKey("mid") }.isFailure)
        val saved = mapOf("protocol" to "3", "kind" to "state", "target" to "moderate", "changed" to "2",
            "verified" to "1", "saved_little" to "44", "saved_big" to "57")
        b.verifySaved(steps, saved)
        assertTrue(runCatching { b.verifySaved(steps, saved + ("saved_big" to "52")) }.isFailure)
        assertTrue(runCatching { b.verify(b.copy(generation = 1)) }.isFailure)
        assertTrue(runCatching { b.verify(b.copy(fsm = "HEAVY")) }.isFailure)
        assertTrue(runCatching { b.verify(b.copy(stamp = "a".repeat(64))) }.isFailure)
        assertTrue(runCatching { b.command(steps.mapValues { 0 }) }.isFailure)
    }

    @Test fun protectedRaisesAndUnlimitedGpuCannotBecomeCaps() {
        val video = kinTarget("category:video")!!
        val f = prepared + mapOf("kind" to "category", "target" to "video", "current_gpu" to "0", "baseline_gpu" to "0", "allow_raise" to "0")
        val b = kinInput(video, f, status)
        assertEquals("video_cpu_little", video.savedKey("little"))
        assertEquals("video_gpu", video.savedKey("gpu"))
        assertEquals(mapOf("little" to 44), b.plan(steps + ("gpu" to -1)))
        assertTrue(runCatching { kinInput(target, f, status) }.isFailure)
        assertTrue(runCatching { kinInput(video, f + ("category_ready" to "0"), status) }.isFailure)
        assertTrue(runCatching { kinInput(video, f + ("config_stamp" to "bad"), status) }.isFailure)
        assertTrue(runCatching { kinInput(video, f + ("current_big" to "1000"), status) }.isFailure)
    }

    @Test fun stepsMustExactlyMatchAdvertisedAxes() {
        val axes = setOf("little", "big")
        val steps = mapOf("big" to -1, "little" to 1)
        assertEquals(steps, kinSteps(axes, steps))
        assertTrue(runCatching { kinSteps(axes, steps - "big") }.isFailure)
        assertTrue(runCatching { kinSteps(axes, steps + ("gpu" to 0)) }.isFailure)
        for (v in listOf(2, -2, 500, 1.0, "0", true, null))
            assertTrue(runCatching { kinSteps(axes, steps + ("big" to v)) }.isFailure)
        for (k in listOf("mid", "mid2", "GPU_PCT", "little=0", "freq_max_c0"))
            assertTrue(runCatching { kinSteps(setOf(k), mapOf(k to 0)) }.isFailure)
        assertTrue(runCatching { kinSteps(emptySet(), emptyMap()) }.isFailure)
    }
}
