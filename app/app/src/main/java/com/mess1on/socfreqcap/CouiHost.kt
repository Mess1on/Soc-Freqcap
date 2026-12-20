// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.Build
import android.widget.LinearLayout
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.ComposeView
import com.mess1on.socfreqcap.coui.*
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.math.roundToInt

/** 同一个 Activity、会话、配置草稿和确认回调，切换的是渲染器。 */
internal class CouiHost(private val ui: MainActivity) {
    private val modes = listOf("auto", "light", "dark")
    private fun read() = Appearance(
        mode = modes.indexOf(ui.prefs.getString("scheme", "auto")).coerceAtLeast(0),
        accent = ui.style.color,
        blur = Build.VERSION.SDK_INT >= 33 && !ui.isLowRam() && ui.prefs.getBoolean("couiBlur", true),
        motion = ui.prefs.getBoolean("motion", true),
        level = ui.level.ordinal,
        canAnimate = ui.motion,
        busy = ui.busy,
        blurAvailable = Build.VERSION.SDK_INT >= 33 && !ui.isLowRam(),
        taskLabel = ui.taskLabel,
    )
    private val state = mutableStateOf(read())
    private val pages = mutableStateOf<List<PageModel>>(emptyList())
    private val dialog = mutableStateOf<Panel?>(null)
    private val feedback = mutableStateOf<Pair<Long,String>?>(null)
    private var serial = 0L
    private var collecting: MutableList<Element>? = null
    private var iconGeneration = ui.appIcons.generation
    private var loadIcon = iconLoader(iconGeneration)
    private fun iconLoader(generation: Long): suspend (String) -> ImageBitmap? = { pkg ->
        suspendCancellableCoroutine { next ->
            if (generation != ui.appIcons.generation) next.resume(null)
            else ui.appIcons.request(IconKey(pkg, ui.dp(38).coerceIn(36,160))) { bitmap ->
                if (next.isActive) next.resume(bitmap?.asImageBitmap())
            }
        }
    }
    val view = ComposeView(ui).apply {
        setContent {
            SocPanel(
                pages = pages.value,
                appearance = state.value,
                onAppearance = ::update,
                onLiquid = { ui.chooseStyle("liquid") },
                onWallpaper = ui.paper::open,
                panel = dialog.value,
                dismiss = ::dismiss,
                message = feedback.value,
                consume = { if (feedback.value?.first == it) feedback.value = null },
            )
        }
    }

    fun refresh() { state.value = read() }
    fun show(panel: Panel) { dialog.value = panel }
    fun dismiss() { dialog.value = null }
    fun notifyUser(message: String) { feedback.value = ++serial to message }
    val showing get() = dialog.value != null
    fun emit(element: Element): Boolean {
        val target = collecting ?: return false
        target.add(element)
        return true
    }
    fun collect(block: () -> Unit): List<Element> {
        val parent = collecting
        val result = mutableListOf<Element>()
        collecting = result
        try { block() } finally { collecting = parent }
        return result
    }
    fun group(block: LinearLayout.() -> Unit): Boolean {
        if (collecting == null) return false
        // 仅复用原有声明块的接收者；不构建或显示第二份设置列表。
        val rows = collect { block(ui.page) }
        if (rows.isNotEmpty()) emit(Group(rows))
        return true
    }

    fun render() = with(ui) {
        refresh()
        val current = history.last()
        val root = history.size == 1
        val key = if (root) "root" else "${history.size}:$route:$args"
        val prior = pages.value
        val stack = prior.takeWhile { it.id != key }.take(history.size - 1).toMutableList()
        if (root) stack.clear()
        val content = collect {
            if (route !in listOf("home", "wallpaper", "theme", "features", "about", "support") && !ready) {
                val title = when { demo -> "只读预览"; connected -> "模块已停用"; else -> "模块未连接" }
                card { row(this, title, if (demo) "示例数据，不写入设备" else currentError.take(72),
                    if (!connected) "连接" else "", icon = "info", action = if (!connected) ({ requestConnection() }) else null) }
            }
            when (route) {
                "home" -> couiHome()
                "theme" -> Unit
                else -> drawRoute()
            }
        }
        if (iconGeneration != appIcons.generation) {
            iconGeneration = appIcons.generation
            loadIcon = iconLoader(iconGeneration)
        }
        val paper = pagePaper
        val from = epoch
        stack += PageModel(
            id = key, route = current.name, title = when(route){ "cfg_freq" -> frequencyTitle; "apps" -> "应用策略"; else -> current.title }, tab = index, root = root, rows = content,
            wallpaper = paper?.display?.asImageBitmap(), wallpaperAlpha = (paper?.style?.visible ?: 100) / 100f,
            focusX = ((paper?.style?.focusX ?: 50) - 50) / 50f,
            focusY = ((paper?.style?.focusY ?: 50) - 50) / 50f,
            cardOpacity = (paper?.style?.cards ?: 100) / 100f,
            onTab = { if (epoch == from) tab(it) }, onBack = { if (epoch == from) back() },
            onAppearance = if (route == "settings") ({ go("theme", "主题设置") }) else null,
            onAi = if (route == "home") ({ go("ai", "AI 调节") }) else null,
            onRefresh = if (route in setOf("home", "features", "monitor", "energy", "logs", "policy", "readback", "cfg_freq")) ::refreshPage else null,
            search = when {
                route == "apps" || route == "white" -> { q ->
                    if (epoch == from) couiBookSearch(q) else emptyList()
                }
                route == "ai_pick" || (route == "cfg_games" && policyData.games != null) -> { q ->
                    content.filterIsInstance<Group>().flatMap { it.rows }.filterIsInstance<Entry>().filter {
                        it.pkg != null && (it.title.contains(q, true) || it.pkg.orEmpty().contains(q, true))
                    }
                }
                else -> null
            },
            icon = loadIcon,
        )
        pages.value = stack
    }

    private fun update(next: Appearance) {
        val old = state.value
        when {
            old.mode != next.mode || old.accent != next.accent -> {
                ui.prefs.edit().putString("scheme", modes[next.mode]).putInt("color", next.accent).apply()
                ui.refreshCouiTheme()
            }
            old.blur != next.blur -> ui.prefs.edit().putBoolean("couiBlur", next.blur).apply()
            old.motion != next.motion -> ui.applyMotion(next.motion)
            old.level != next.level -> ui.changeLevel(MotionLevel.entries[next.level])
        }
        refresh()
    }
}

internal fun MainActivity.emitCoui(item: Element) = couiHost?.emit(item) == true

private fun MainActivity.couiHome() {
    val domains = readings
    val available = connected || demo
    val preview = demo
    val paper = heroPaper
    val reading = if (restrictedCpu) status.peak() else if (available && status.running()) corePeak else "—"
    val headline = if (available) status.summary() else if (currentError.isBlank()) "检查连接中" else "模块未连接"
    val badge = when { preview -> "只读预览"; !connected -> "连接"; else -> status["soc"]?.uppercase() ?: "设备" }
    val points = historyHz.toList()
    val ceiling = domains.traceCeilingGHz()
    emitCoui(Telemetry(
        badge, status.unitValue("batt", "%"), status.unitValue("temp", "°C"), headline,
        if (ceiling > 0f) points.size else 0, preview,
        { go("monitor", "实时监控") }, available,
        trace = { modifier, description ->
            AndroidView(factory = { Trace(this@couiHome) }, modifier = modifier) { chart ->
                chart.update(points, ceiling)
                chart.contentDescription = "$description · $reading GHz"
            }
        },
    ) { modifier, text ->
        // 切换主卡壁纸或预览模式时才更换实例。采样时只更新原卡上的文字。
        key(paper, preview, available) {
            val hero = remember { overviewHero() }
            AndroidView(factory = { hero.frame }, modifier = modifier) {
                if (hero.state.text != text.status) hero.state.text = text.status
                if (hero.badge.text != text.badge) hero.badge.text = text.badge
                if (hero.track.text != text.label) hero.track.text = text.label
                if (hero.peak.text != reading) hero.peak.text = reading
                val detail = if (available) text.detail else ""
                if (hero.detail.text != detail) hero.detail.text = detail
                if (preview) hero.badge.contentDescription = text.hint
            }
        }
    })
    if (!available) {
        note(currentError.ifBlank { "正在检查模块连接…" })
        button("重新连接", !busy) { requestConnection() }
        button("查看示例界面", !busy, true) { resetPreview() }
        return
    }
    if (restrictedCpu) restrictedCpuCard()
    section(if (restrictedCpu) "GPU 上限" else "当前上限", "读回值 / 硬件峰值")
    card {
        for (domain in domains) {
            if (restrictedCpu && domain.source != "GPU") continue
            val label = if (!restrictedCpu) domain.name else "GPU · " + when {
                status["handoff_pending"] == "1" -> "交权中"
                domain.result == "inactive" -> "未启用"
                else -> gpuResultLabel(domain.result)
            }
            val mismatch = domain.source == "GPU" && domain.targetKHz > 0 && domain.khz > 0 && domain.targetKHz != domain.khz
            val amount = "${domain.amount} / ${(domain.maxKHz / 1000.0).roundToInt()} MHz"
            emitCoui(Readout(label, amount, domain.pct, mismatch || domain.result in listOf("locked", "rejected")) {
                go("cfg_freq", frequencyTitle, domain.source)
            })
        }
        row(this, if (downOnlyCpu) "设置 GPU 上限" else frequencyTitle, "选择硬件档位或百分比", icon = if (restrictedCpu) "gpu" else "cpu", link = true) {
            go("cfg_freq", frequencyTitle, if (restrictedCpu) "GPU" else "")
        }
        row(this, "策略与读回明细", icon = "sliders", link = true) { go("readback", "上限明细") }
    }
    card {
        row(this, "调度模式", value = if (conf["STRATEGY"] == "smart") "智能调度" else "固定限频", icon = "layers", link = true) { go("policy", "调度模式") }
        row(this, "能耗统计", icon = "energy", link = true) { go("energy", "能耗统计") }
        row(this, "守护管理", icon = "power", link = true) { go("manage", "守护管理") }
    }
}
