// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

/** 与 COUI 外观页相同：首行说明目标与当前风格，下一行控制本风格材质。 */
internal fun MainActivity.stylePicker() {
    card {
        row(this, "切换到 COUI 风格", "当前风格：液态玻璃", enabled = !busy) {
            ask("切换到 COUI 风格", "要切换到 COUI 17 界面吗？将保留液态玻璃的外观偏好。", "切换") {
                chooseStyle("coui")
            }
        }
        val lowRam = isLowRam()
        toggle(this, "液态玻璃", if (lowRam) "低内存设备已使用实色底栏" else "滚动时折射底栏下方的内容", glass, !lowRam) {
            prefs.edit().putBoolean("glass", it).apply()
            redress()
        }
    }
}
