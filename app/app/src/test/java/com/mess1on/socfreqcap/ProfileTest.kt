// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import org.junit.Assert.*
import org.junit.Test

class ProfileTest {
    private val token = "ab".repeat(32)
    private val status = mapOf("alive" to "1", "disabled" to "0", "strat" to "0", "screen" to "on",
        "state" to "normal", "handoff_pending" to "0", "cpukey_0" to "CPU_PCT_LITTLE", "cpukey_6" to "CPU_PCT_BIG")
    private val frame = mapOf(
        "protocol" to "3", "kind" to "profile", "target" to "balance", "mode" to "cap", "active_profile" to "off",
        "generation" to "0", "config_stamp" to token, "state" to "normal", "fresh" to "1", "stable" to "1",
        "protected" to "0", "safe" to "1", "game" to "0", "external" to "0", "fsm" to "", "profile_ready" to "1",
        "write_capable" to "1", "fixed_cap_ready" to "1", "strategy_ready" to "0", "allow_raise" to "1",
        "lowbat" to "0", "thermal_state" to "normal", "battery_state" to "normal", "temp" to "42", "batt" to "78",
        "hard_clamp" to "0", "soft_clamp" to "0", "vendor_clamp" to "0", "policy_c0" to "0", "policy_c1" to "6",
        "cpu_c0_min" to "384000", "cpu_c0_max" to "2400000", "cpu_c0_readback_fresh" to "1",
        "cpu_c0_opps" to "384000:768000:998400:1200000:1440000:2400000",
        "cpu_c1_min" to "768000", "cpu_c1_max" to "3600000", "cpu_c1_readback_fresh" to "1",
        "cpu_c1_opps" to "768000:1080000:1440000:1800000:2200000:3600000",
        "gpu_kind" to "kgsl", "gpu_tunable" to "1", "gpu_readback_fresh" to "1", "gpu_max_mhz" to "1200",
        "gpu_opps_mhz" to "160:300:400:500:600:720:1200", "min_gpu" to "300", "current_gpu" to "500",
        "min_little" to "768000", "current_little" to "1200000", "min_big" to "1080000", "current_big" to "1800000")
    private fun read(vararg changes: Pair<String, String>) = profileInput("balance", "cap", frame + changes, status)
    private fun rejects(f: () -> Unit) = assertTrue(runCatching(f).isFailure)

    @Test fun systemProfileRetainsCpuValuesButOnlyOffersGpuEdits() {
        val b = profileInput("balance", "cap", frame, status + ("cpu_system" to "1"))
        assertEquals(mapOf("gpu" to 500), b.current)
        assertTrue(b.choices("big").isEmpty())
        rejects { b.edit(mapOf("little" to 1440000)) }
        rejects { b.plan(mapOf("little" to 1, "gpu" to -1)) }
        val edit = b.edit(mapOf("gpu" to 600))
        assertEquals(listOf("gpu=500:600"), edit.command().drop(5))
        val receipt = mapOf("protocol" to "3", "verified" to "1", "kind" to "profile", "target" to "balance",
            "active_profile" to "off", "changed" to "1", "saved_gpu" to "600", "saved_big" to "1800000", "saved_little" to "1200000")
        edit.verifyReceipt(receipt)
        rejects { edit.verifyReceipt(receipt + ("saved_big" to "1440000")) }
    }

    @Test fun downOnlyNeverEditsCpuThroughProfiles() {
        val b = profileInput("balance", "cap", frame, status + ("cpu_downonly" to "1"))
        assertEquals(mapOf("gpu" to 500), b.current)
        assertEquals(mapOf("big" to "1800000", "little" to "1200000"), b.preserved)
        rejects { b.edit(mapOf("big" to 1440000)) }
        assertEquals(listOf("gpu=500:400"), b.edit(mapOf("gpu" to 400)).command().drop(5))
    }

    @Test fun eightTargetsBothModesAndExactUnits() {
        assertEquals(listOf("balance", "performance", "powersave", "fast", "video", "social", "reading", "music"), profileNames.keys.toList())
        for (id in profileNames.keys) {
            assertEquals(listOf("kin_prepare", "kind=profile", "target=$id"), profilePrepare(id).toList())
            val smart = frame + mapOf("target" to id, "mode" to "smart", "strategy_ready" to "1", "fixed_cap_ready" to "0", "fsm" to "HEAVY")
            assertEquals(id, profileInput(id, "smart", smart, status + ("strat" to "1")).target)
        }
        for (bad in listOf("off", "audio", "game", "balance\n", "../fast")) rejects { profilePrepare(bad) }
        assertEquals(listOf(998400, 1200000, 1440000, 2400000), read().choices("little"))
        assertEquals("998.4 MHz", profileMHz("little", 998400))
        assertEquals("1000.001 MHz", profileMHz("big", 1000001))
        assertEquals("500 MHz", profileMHz("gpu", 500))
    }

    @Test fun staleAmbiguousOrPartialFramesCannotAuthorizeWrites() {
        for ((key, bad) in listOf("target" to "music", "kind" to "state", "mode" to "smart", "protocol" to "2",
            "write_capable" to "0", "profile_ready" to "0", "fixed_cap_ready" to "0", "active_profile" to "game",
            "generation" to "00", "config_stamp" to "bad", "fresh" to "0", "safe" to "0", "protected" to "1",
            "game" to "1", "external" to "1", "allow_raise" to "", "policy_c1" to "0", "cpu_c1_readback_fresh" to "0",
            "current_big" to "1800", "min_big" to "1800000", "current_little" to "0998400", "current_gpu" to "0",
            "min_gpu" to "", "gpu_tunable" to "0", "gpu_opps_mhz" to "160:500:400", "current_gpu" to "501")) {
            rejects { read(key to bad) }
        }
        rejects { profileInput("balance", "smart", frame, status) }
        rejects { profileInput("balance", "cap", frame, status + ("strat" to "1")) }
        rejects { profileInput("balance", "cap", frame, status + ("handoff_pending" to "1")) }
        rejects { profileInput("balance", "cap", frame - "min_gpu", status) }
    }

    @Test fun aiOnlyMovesOneSafeAdjacentOppByAtMostTwentyPercent() {
        val up = mapOf("little" to 1, "big" to 1, "gpu" to 1)
        // 1200 -> 1440 and 500 -> 600 are exactly 20%; 1800 -> 2200 exceeds it.
        assertEquals(mapOf("little" to 1440000, "gpu" to 600), read().plan(up))
        assertEquals(mapOf("little" to 998400, "big" to 1440000, "gpu" to 400), read().plan(up.mapValues { -1 }))
        assertTrue(read().plan(up.mapValues { 0 }).isEmpty())
        assertFalse("gpu" in read("min_gpu" to "400").plan(up.mapValues { -1 }))
        assertFalse("gpu" in read("gpu_opps_mhz" to "160:400:500:600").plan(up.mapValues { -1 }))
        assertFalse("gpu" in read("gpu_max_mhz" to "2000").plan(up.mapValues { -1 }))
        for ((k, v) in mapOf("allow_raise" to "0", "temp" to "54", "batt" to "20", "thermal_state" to "hot",
            "lowbat" to "1", "vendor_clamp" to "1", "hard_clamp" to "1", "soft_clamp" to "1")) {
            val b = read(k to v)
            assertTrue(b.plan(up).isEmpty())
            rejects { b.edit(mapOf("gpu" to 600)) }
        }
        val cpu = read("current_gpu" to "", "min_gpu" to "", "gpu_tunable" to "0")
        assertEquals(mapOf("little" to 1440000), cpu.plan(up - "gpu"))
        rejects { cpu.plan(up) }
        rejects { cpu.plan(mapOf("little" to -2, "big" to 1)) }
        rejects { cpu.plan(mapOf("little" to -1, "mid" to 1)) }
    }

    @Test fun editingAndActivationAreSeparateCompareAndSwapCommands() {
        val b = read("active_profile" to "music")
        val prefix = listOf("kin_apply", "kind=profile", "target=balance", "generation=0", "config_stamp=$token")
        val edit = b.edit(mapOf("gpu" to 720, "big" to 1800000, "little" to 998400))
        assertEquals(prefix + listOf("little=1200000:998400", "gpu=500:720"), edit.command().toList())
        assertEquals("music", edit.activeAfter)
        assertEquals(prefix + "activate=1", b.activate(true).command().toList())
        rejects { b.activate(false) }
        val off = read("active_profile" to "balance").activate(false)
        assertEquals(prefix + "activate=0", off.command().toList())
        assertEquals("off", off.activeAfter)
        rejects { b.edit(b.current) }
        rejects { b.edit(mapOf("gpu" to 0)) }
        rejects { b.edit(mapOf("gpu" to 300)) }
        rejects { b.edit(mapOf("big" to 1800001)) }
        rejects { b.edit(mapOf("activate" to 1)) }
        rejects { read().activate(false) }
        rejects { read("active_profile" to "balance").activate(true) }
        rejects { b.verify(b.copy(stamp = "f".repeat(64))) }
        rejects { b.verify(b.copy(generation = 1)) }
        rejects { b.verify(b.copy(active = "off")) }
        rejects { b.verify(b.copy(allowRaise = false)) }
    }

    @Test fun receiptCoversUnchangedAndUnavailableAxesIncludingActivation() {
        val b = read("current_gpu" to "", "min_gpu" to "", "gpu_tunable" to "0")
        val edit = b.edit(mapOf("little" to 998400))
        val receipt = mapOf("protocol" to "3", "verified" to "1", "kind" to "profile", "target" to "balance",
            "changed" to "1", "active_profile" to "off", "saved_little" to "998400", "saved_big" to "1800000", "saved_gpu" to "")
        edit.verifyReceipt(receipt)
        for ((k,v) in mapOf("verified" to "0", "changed" to "2", "target" to "fast", "active_profile" to "balance",
            "saved_little" to "1200000", "saved_big" to "1080000", "saved_gpu" to "0")) {
            rejects { edit.verifyReceipt(receipt + (k to v)) }
        }
        rejects { edit.verifyReceipt(receipt - "saved_gpu") }
        val on = b.activate(true)
        on.verifyReceipt(receipt + mapOf("active_profile" to "balance", "saved_little" to "1200000"))
        on.verifyReadback(b.copy(active = "balance"))
        rejects { on.verifyReadback(b) }
        assertNull(on.restore(b))
    }

    @Test fun activationAndOffWaitForNewDaemonFrameWithoutRepeatingTheWrite() {
        val cfg = mapOf("STRATEGY" to "cap")
        val off = read()
        val on = read("active_profile" to "balance", "config_stamp" to "d".repeat(64))
        for ((change, expected) in listOf(off.activate(true) to on, on.activate(false) to off)) {
            var calls = 0
            val result = profileReadback(change) {
                when (++calls) {
                    1 -> error("KIN_UNSAFE")
                    2 -> Triple(cfg, status, expected.copy(loaded = change.before.active))
                    else -> Triple(cfg, status, expected)
                }
            }
            assertEquals(expected, result?.third)
            assertEquals(3, calls)
            calls = 0
            assertNull(profileReadback(change) { calls++; error("KIN_STALE") })
            assertTrue(calls in 2..5)
            assertNull(profileReadback(change) { Triple(mapOf("STRATEGY" to "smart"), status, expected) })
        }
    }

    @Test fun undoUsesFreshCasAndOnlyRestoresOriginalValuesWhenStillSafe() {
        val b = read()
        val edit = b.edit(mapOf("gpu" to 400))
        val next = "ce".repeat(32)
        val fresh = read("current_gpu" to "400", "config_stamp" to next, "generation" to "1")
        edit.verifyReadback(fresh)
        rejects { edit.verifyReadback(b) }
        rejects { edit.verifyReadback(fresh.copy(active = "balance")) }
        assertEquals(listOf("kin_apply", "kind=profile", "target=balance", "generation=1", "config_stamp=$next", "gpu=400:500"),
            edit.restore(fresh)!!.command().toList())
        assertNull(edit.restore(b))
        assertNull(edit.restore(fresh.copy(allowRaise = false)))
        assertNull(edit.restore(fresh.copy(target = "music")))
        val raised = b.edit(mapOf("gpu" to 600))
        assertNull(raised.restore(read("current_gpu" to "600", "min_gpu" to "500")))
    }
}
