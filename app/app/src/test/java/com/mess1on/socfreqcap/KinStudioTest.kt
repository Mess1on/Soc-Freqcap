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

    private val live = status + mapOf(
        "cpu_downonly" to "1", "cap_only" to "1", "cpu_control" to "downonly", "min_control" to "system",
        "kin_protocol" to "3", "kin_tune_axes" to "1", "kin_fresh" to "1", "walt_cap_pending" to "0", "walt_cap_active" to "0",
        "gpu_competitor" to "0", "gpu_result" to "matched", "reason" to "-", "safemode" to "0", "paused" to "0", "temp" to "42", "batt" to "78",
        "smart_tuning_protocol" to "2", "fsm_learn" to "1", "fsm_bounds" to "1", "alpha" to "521",
        "battery_bias" to "20", "learn_rate" to "80", "learn_progress" to "-1")
    private val v3 = prepared + mapOf("kin_tune_axes" to "1", "kin_fresh" to "1", "alpha" to "521", "gpu_result" to "matched", "gpu_locked" to "0")
    @Test fun bothFreshnessProofsAreRequired() {
        for (key in listOf("kin_fresh", "kin_tune_axes")) {
            assertTrue(runCatching { requireKinFrame(live - key, v3, "smart") }.isFailure)
            assertTrue(runCatching { requireKinFrame(live, v3 - key, "smart") }.isFailure)
            assertTrue(runCatching { requireKinFrame(live, v3 + (key to "0"), "smart") }.isFailure)
        }
    }
    private val cfg = mapOf("STRATEGY" to "smart", "FSM_LEARN" to "1", "FSM_BOUNDS" to "1",
        BIAS_KEY to "20", HISTORY_KEY to "-1", LEARN_KEY to "80")

    @Test fun twoSidedGrantUnlocksOnlyTheRealPair() {
        val b = kinInput(target, requireKinFrame(live,v3,"smart"),live)
        assertEquals(listOf("little=49:44", "big=52:57"), b.command(steps).drop(5))
        for (key in listOf("kin_tune_axes", "kin_protocol", "cpu_downonly", "cpu_control", "min_control", "cpukey_6"))
            assertTrue(key,runCatching { requireKinFrame(live-key,v3,"smart") }.isFailure)
        assertTrue(runCatching { requireKinFrame(live,v3-"kin_tune_axes","smart") }.isFailure)
        assertTrue(runCatching { requireKinFrame(status,prepared,"smart") }.isFailure)
        assertTrue(runCatching { requireKinFrame(live,v3+("alpha" to "520"),"smart") }.isFailure)
        assertTrue(runCatching { requireKinFrame(live+("cpukey_4" to "CPU_PCT_MID"),v3,"smart") }.isFailure)
    }

    @Test fun revokeImmediatelyOnTakeoverOrThermalProtection() {
        for ((k,v) in mapOf("disabled" to "1", "paused" to "1", "safemode" to "1", "state" to "game", "screen" to "off",
            "gpu_competitor" to "1", "fas_pending" to "1", "handoff_pending" to "1", "walt_cap_active" to "1",
            "walt_cap_pending" to "1", "cpu_control" to "pending", "min_control" to "pending", "fsm" to "5",
            "temp" to "54", "batt" to "20", "bcut" to "1", "reason" to "camera")) {
            assertFalse(k,(live+(k to v)).hasKinAxes())
            assertTrue(k,runCatching { requireKinFrame(live+(k to v),v3,"smart") }.isFailure)
        }
        for (k in listOf("vendor_clamp","soft_clamp","hard_clamp","protected","external","lowbat"))
            assertTrue(k,runCatching { requireKinFrame(live,v3+(k to "1"),"smart") }.isFailure)
    }

    @Test fun profileUsesRealPointsInFixedModeButNeverUnlocksLearning() {
        val st=live+("strat" to "0")
        val frame=v3+mapOf("kind" to "profile", "mode" to "cap", "target" to "balance", "fsm" to "",
            "fixed_cap_ready" to "1", "strategy_ready" to "0", "profile_ready" to "1", "active_profile" to "off", "loaded_profile" to "off",
            "current_little" to "1555200", "min_little" to "537600", "current_big" to "4396800", "min_big" to "883200",
            "current_gpu" to "1200", "min_gpu" to "191")
        assertTrue(st.kinEnabled("cap")); assertFalse(st.learningAvailable()); assertNull(st.loadedLearning())
        val b=profileInput("balance","cap",requireKinFrame(st,frame,"cap"),st)
        assertEquals(mapOf("little" to 1440000), b.plan(steps.mapValues { -1 }))
        assertEquals(listOf("little=1555200:1440000"), b.edit(mapOf("little" to 1440000)).command().drop(5))
        assertTrue(runCatching { requireKinFrame(st,frame,"smart") }.isFailure)
        assertTrue(runCatching { profileInput("balance","cap",frame+("loaded_profile" to "fast"),st) }.isFailure)
        assertTrue(runCatching { requireKinFrame(st,frame+("cpu_c0_readback_fresh" to "0"),"cap") }.isFailure)
        assertTrue(runCatching { requireKinFrame(st,frame+("cpu_c1_max" to "4500000"),"cap") }.isFailure)
        for (key in listOf("gpu_result","gpu_locked","gpu_readback_fresh"))
            assertFalse(key,kinHardware(frame-key,st).domains.getValue("gpu").writable)
    }

    @Test fun learningIsNotInferredFromConfiguration() {
        assertTrue(live.learningMatches(cfg))
        assertEquals(mapOf(BIAS_KEY to 20, HISTORY_KEY to -1, LEARN_KEY to 80), live.loadedLearning())
        assertFalse(live.learningMatches(cfg+(LEARN_KEY to "0")))
        assertFalse(live.learningMatches(cfg+("FSM_BOUNDS" to "0")))
        for (k in listOf("smart_tuning_protocol", "fsm_learn", "fsm_bounds", "strat", "learn_progress", "learn_rate", "battery_bias"))
            assertFalse(k, (live-k).learningMatches(cfg))
        for ((k,v) in mapOf("battery_bias" to "-1", "learn_rate" to "00", "learn_progress" to "1001"))
            assertNull((live+(k to v)).loadedLearning())
    }

    @Test fun categoryAndSustainedAreSingleTargetAndNeverElevateUnlimitedGpu() {
        val cat=kinTarget("category:audio")!!
        val frame=v3+mapOf("kind" to "category", "target" to "audio", "current_gpu" to "0", "baseline_gpu" to "0")
        val plan=kinInput(cat,requireKinFrame(live,frame,"smart"),live)
        assertEquals(listOf("little=49:44","big=52:47"),plan.command(steps.mapValues { -1 }).drop(5))
        assertEquals("audio_cpu_big",cat.savedKey("big"))
        assertTrue(runCatching { kinInput(cat,frame+("category_ready" to "0"),live) }.isFailure)
        val sustained=kinTarget("state:sustained")!!
        val high=kinInput(sustained,v3+("target" to "sustained"),live)
        assertFalse(high.allowRaise); assertTrue(high.plan(steps.mapValues { 1 }).isEmpty())
        assertTrue(runCatching { kinInput(target,v3-"allow_raise",live) }.isFailure)
    }

    @Test fun deviceWorkloadNeverExportsAppOrObservationData() {
        val raw = "telemetry_version=1\ncpuLoadPct=35.5\ngpuLoadPct=100\ntemperatureC=44\nbatteryPct=78\n" +
            "appCpuPct=24\napp_package=org.example.chat\nfas_fps=90\nextra=123\n"
        val expected = mapOf("cpuLoadPct" to 35.5, "gpuLoadPct" to 100.0, "temperatureC" to 44.0, "batteryPct" to 78.0)
        assertEquals(expected,workloadReadings(raw,""))
        assertEquals(expected.keys+"appCpuPct",studioMetrics.keys)
        assertTrue(runCatching { workloadReadings("telemetry_version=1\nbatteryPct=99\nfas_fps=90","") }.isFailure)
        assertTrue(runCatching { workloadReadings(raw+"cpuLoadPct=3","") }.isFailure)
    }

    @Test fun appWorkloadNeedsBothReadingsAndTheChosenPackage() {
        val pkg = "org.example.chat"
        val sample = "sample_version=2\napp_package=$pkg\ncpuLoadPct=28\nappCpuPct=7.25"
        assertEquals(mapOf("cpuLoadPct" to 28.0, "appCpuPct" to 7.25),workloadReadings(sample,pkg))
        for (raw in listOf(sample.replace(pkg,"org.example.other"),sample.replace("7.25","101"),
            sample.replace("28","NaN"),sample.substringBefore("appCpuPct"),sample.replace("version=2","version=1")))
            assertTrue(runCatching { workloadReadings(raw,pkg) }.isFailure)
    }

    @Test fun automaticBiasHonorsHeadroomAndStep() {
        assertTrue(safeBias(400,500,900)); assertFalse(safeBias(400,500,901))
        assertFalse(safeBias(400,501,600)); assertFalse(safeBias(0,101,700))
        assertFalse(safeBias(30,31,null)); assertTrue(safeBias(900,400,null))
        assertFalse(safeBias(900,399,50)); assertFalse(safeBias(0,-1,500))
    }

    @Test fun scopesAndPromptsDoNotRetainAnAppOrAnOldRequest() {
        val s = StudioState(null,true,"smart",CpuMode.DOWN_ONLY)
        s.target("org.example.chat"); assertTrue(s.prompt().contains("GPU")); assertTrue(s.extra)
        s.selectScope(TuneScope.CATEGORY)
        assertTrue(s.pkg.isEmpty()); assertEquals("category:video",s.kin.target?.key)
        s.kin.request="request"; s.kin.pending=true
        s.selectScope(TuneScope.STATE)
        assertFalse(s.hasRequest); assertEquals("state:deep_idle",s.kin.target?.key)
        s.selectScope(TuneScope.LEARN); assertNull(s.kin.target); assertTrue(s.prompt().contains("学习"))
        s.preset=2; assertEquals("smooth",s.preference())
        s.goal="日常操作"; assertEquals("balanced",s.preference())
    }

    @Test fun promptValidationCountsUnicodeAndRejectsHiddenControls() {
        assertEquals("一\n二",normalizedGoal(" 一\r\n二 "))
        assertEquals("测".repeat(160),normalizedGoal("测".repeat(160)))
        assertNull(normalizedGoal("测".repeat(161))); assertNull(normalizedGoal("🍎".repeat(121)))
        assertNull(normalizedGoal("\u202E目标")); assertNull(normalizedGoal("\t目标"))
        assertNull(normalizedGoal("一\n二",true)); assertNull(normalizedGoal("标题".repeat(13),true))
    }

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
