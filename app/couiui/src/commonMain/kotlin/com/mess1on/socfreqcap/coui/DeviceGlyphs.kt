// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/** COUI 2.3.0 未收录的设备图标。24dp 单色蒙版交由 COUI Icon 统一着色。 */
internal object DeviceGlyphs {
    private fun glyph(name: String, outline: String) = ImageVector.Builder(
        name = name, defaultWidth = 24.dp, defaultHeight = 24.dp,
        viewportWidth = 24f, viewportHeight = 24f,
    ).apply {
        addPath(
            pathData = addPathNodes(outline),
            stroke = SolidColor(Color.Black), // 仅提供不透明蒙版，不是最终显示颜色。
            strokeLineWidth = 1.65f, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round,
        )
    }.build()

    // 概览：能耗统计是电池柱状图，守护管理是标准电源符号，不能借用拨号图标。
    val energy by lazy { glyph("EnergyStats",
        "M5 5.5H16.5Q19.5 5.5 19.5 8.5V15.5Q19.5 18.5 16.5 18.5H5Q2 18.5 2 15.5V8.5Q2 5.5 5 5.5Z" +
            "M22 10V14M6.25 14.6V12.8M10.75 14.6V9.2M15.25 14.6V11") }
    val power by lazy { glyph("DaemonPower",
        "M12 2.1V11.3M6.55 5.3A9 9 0 1 0 17.45 5.3") }
    val battery by lazy { glyph("Battery",
        "M5 6H16.5Q19.5 6 19.5 9V15Q19.5 18 16.5 18H5Q2 18 2 15V9Q2 6 5 6ZM22 10V14M6 10V14M10 10V14") }
    val leaf by lazy { glyph("EcoPreset",
        "M20.6 3.15C18.1 5 11.8 3.65 7.65 6.1C3.3 8.7 2.8 14.3 6.5 17.6C10.3 20.9 16.2 19.55 18.7 14.7Q21.2 9.95 20.6 3.15ZM3 21L14.5 10.5") }
    val chip by lazy { glyph("CpuChip",
        "M8.5 5H15.5Q19 5 19 8.5V15.5Q19 19 15.5 19H8.5Q5 19 5 15.5V8.5Q5 5 8.5 5Z" +
            "M10 9H14Q15 9 15 10V14Q15 15 14 15H10Q9 15 9 14V10Q9 9 10 9Z" +
            "M9 2V5M15 2V5M9 19V22M15 19V22M2 9H5M2 15H5M19 9H22M19 15H22") }
    val gpu by lazy { glyph("GpuDisplay",
        "M6 3.5H18Q22 3.5 22 7.5V13.5Q22 17.5 18 17.5H6Q2 17.5 2 13.5V7.5Q2 3.5 6 3.5Z" +
            "M8 21H16M6 13L10 9L13.25 12.25L18 7.5") }
    val game by lazy { glyph("Gamepad",
        "M7 5.75H17C20.25 5.75 20.7 9.1 21.7 14.7C22.45 19.6 19.5 20.4 16 16H8C4.5 20.4 1.55 19.6 2.3 14.7C3.3 9.1 3.75 5.75 7 5.75Z" +
            "M5.2 10.95H9.4M7.3 8.85V13.05M14.5 11.8H14.9M17.3 9.7H17.7") }
    val spark by lazy { glyph("SmartTuning",
        "M9.5 4.4C10.55 10.5 11.9 11.95 17.2 13C11.9 14.05 10.55 15.5 9.5 21.6C8.45 15.5 7.1 14.05 1.8 13C7.1 11.95 8.45 10.5 9.5 4.4Z" +
            "M18.3 2V8.6M15 5.3H21.6") }
    val moon by lazy { glyph("Sleep",
        "M20.85 14A9.5 9.5 0 1 1 10 3.15A8.1 8.1 0 0 0 20.85 14Z") }
    val shield by lazy { glyph("Protection",
        "M12 2L20 5.1V11.1C20 16.85 15.4 20.2 12 22C8.6 20.2 4 16.85 4 11.1V5.1ZM8.5 11.7L10.9 14.1L15.8 9.2") }
    val chart by lazy { glyph("Statistics",
        "M7 3H17Q21 3 21 7V17Q21 21 17 21H7Q3 21 3 17V7Q3 3 7 3ZM8 16V12M12 16V7.5M16 16V10") }
    val pulse by lazy { glyph("FrameSample", "M2 12H6L9.5 4L14 20L17.4 10.2L19 12H22") }
    val bolt by lazy { glyph("Boost", "M14 2L4 14H11L10 22L20 10H13Z") }
    val gauge by lazy { glyph("FrequencyGauge", "M4.1 18A9.45 9.45 0 1 1 19.9 18H4.1ZM11 15L16 9M6.5 11.5L7 11.75M12 7V7.65") }
    val temp by lazy { glyph("Temperature", "M9 13V5A3 3 0 0 1 15 5V13A5 5 0 1 1 9 13ZM12 10V17M18 5H21M18 9H20") }
}
