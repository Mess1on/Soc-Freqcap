// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import kotlin.math.roundToInt

/** Navigation, heading and accessibility all consume this same ordered list. */
internal data class MainTab(val route: String, val title: String, val icon: String)
internal val mainTabs = listOf(
    MainTab("home", "首页", "gauge"),
    MainTab("features", "功能", "app"),
    MainTab("apps", "应用", "app"),
    MainTab("about", "关于", "info"),
)

/** Recreate only the three legal paths into the image picker. Never restore arbitrary routes. */
internal fun wallpaperStack(viaSettings: Boolean, viaTheme: Boolean): MutableList<Screen> {
    val path=mutableListOf(roots.single { it.name=="about" }.copy())
    if(viaSettings)path.add(Screen("settings","设置"))
    if(viaTheme || !viaSettings)path.add(Screen("theme","主题设置"))
    path.add(Screen("wallpaper","自定义背景"))
    return path
}

/** Dimensions in px except where marked. Width excludes both system side insets. */
internal class TabLayout(safeWidth: Int, private val density: Float, fontScale: Float) {
    private fun px(dp: Int) = (dp * density).roundToInt()
    val docked = safeWidth < px(220)
    val width = if (docked) safeWidth.coerceAtLeast(0) else (safeWidth - px(20)).coerceAtMost(px(336))
    val height = px(if (fontScale > 1.3f) 76 else 64)
    val gap = if (docked) 0 else px(12)
    val gutter = maxOf(px(16), (safeWidth - px(600)) / 2)
    val header = px(64)
    val clearance = height + gap
    companion object {
        fun iconDp(fontScale: Float) = if (fontScale > 1.5f) 20 else 24
        fun columns(widthDp: Int, fontScale: Float) =
            if (widthDp < 300 || fontScale > 1.35f || (widthDp < 350 && fontScale > 1.15f)) 1 else 2
    }
}

internal data class Feature(val route: String, val title: String, val detail: String, val icon: String)
internal data class FeatureGroup(val name: String, val items: List<Feature>)

/** These are links, never switches. Editing and capability checks stay on the target screens. */
internal fun featureGroups(
    mode: String?, capOnly: Boolean, restricted: Boolean, systemCpu: Boolean,
    frequencyTitle: String, frequencyDraft: String,
): List<FeatureGroup> {
    val modeLabel = when (mode) {
        "smart" -> "当前：智能调度"
        "cap" -> "当前：固定限频"
        else -> "固定限频或智能调度"
    }
    return listOf(
        FeatureGroup("智能调度", listOf(
            Feature("policy", "调度模式", modeLabel, "gauge"),
            Feature("apps", "应用策略", "游戏、满血与应用场景", "app"),
            Feature("smart", "智能策略", if (mode != "smart") "六态与温控 · 只读" else if (restricted) "GPU 六态与温控" else "六态、学习与温控", "spark"),
            Feature("cfg_freq", frequencyTitle, frequencyDraft.ifEmpty { "选择频点或百分比" }, if (systemCpu) "gpu" else "cpu"),
        )),
        FeatureGroup("设备监测", listOf(
            Feature("monitor", "智能监控", "频率、负载与温度", "chart"),
            Feature("energy", "能耗统计", "亮屏与待机耗电", "battery"),
            Feature("readback", "上限明细", "核对目标与实际读回", "log"),
            Feature("fps", "帧提交采样", "采集应用提交帧率", "pulse"),
        )),
        FeatureGroup("设备调优", buildList {
            add(Feature("cap", "限频策略", if (capOnly) "频率上限、熄屏与交权" else "性能强度与核心控制", "sliders"))
            add(Feature("ai_profiles", "性能画像", if (restricted) "额外限制 GPU 上限" else "编辑、预览与启用", "layers"))
            add(Feature("categories", "分类上限", "按应用类别设置", "app"))
            add(Feature("global", "全局配置", if (restricted) "低电与夜间设置" else "辅助调速、低电与夜间", "bolt"))
            add(Feature("fas", if (capOnly) "FAS 帧率观察" else "FAS 帧感调频", if (capOnly) "只观察，不接管调频" else "游戏帧率与调频", "game"))
            add(Feature("sleep", "后台与休眠", "深睡设置与白名单", "moon"))
            if (!capOnly && !restricted) {
                add(Feature("threads", "线程分配", "游戏线程与核心分配", "cpu"))
                add(Feature("tuning", "内核参数调优", "查看和调整内核参数", "gear"))
            }
        }),
    )
}
