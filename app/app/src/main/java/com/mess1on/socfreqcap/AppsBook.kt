// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.view.Gravity
import android.widget.LinearLayout
import com.mess1on.socfreqcap.coui.Element
import com.mess1on.socfreqcap.coui.Entry
import java.util.WeakHashMap

// Main-thread state only. The index stores data, never an Activity, View or AppBook key.
private class BookUi(val session: ModuleBackend.Connection, val preview: Boolean) {
    val index = BookIndex(AppEntry::pkg, AppEntry::source, AppEntry::mode, if (preview) previewNames else null)
    var query = ""
    var whiteQuery = ""
    var multi = false
    var limit = 30
    var whiteLimit = 30
    var group = "all"
    val selected = linkedSetOf<String>()
    var ds: Fields = emptyMap()
    var scenes = SceneSnapshot()
    val local = LocalBookState()
    var labels: Fields = emptyMap()
    var builtin: Fields = emptyMap()
    var fresh = ""
}

private val books = WeakHashMap<AppBook, BookUi>()
private fun MainActivity.bookUi(): BookUi {
    val old = books[appsState]
    if (old != null && old.session === link && old.preview == demo) return old
    if (!demo) {
        appsState.entries = emptyList()
        appsState.whitelist = emptyList()
        appsState.installed = emptyList()
        appsState.loaded = false
    }
    return BookUi(link, demo).also { books[appsState] = it }
}

private val packagePattern = Regex("[A-Za-z0-9_]+(?:\\.[A-Za-z0-9_]+)+")
private fun validPackage(s: String) = s.length in 3..255 && packagePattern.matches(s)
private data class SceneSnapshot(
    val entries: List<AppEntry> = emptyList(),
    val manual: Fields = emptyMap(),
    val raw: List<String> = emptyList(),
    val extended: Boolean = false
)

private const val extendedCategoryMarker = "cat_extended=1"
private val extendedBookCategoryIds = setOf("news", "audio")

private fun hasExtendedCategories(raw: String): Boolean = raw.lineSequence()
    .map { it.trim().removeSuffix("\r") }
    .any { it == extendedCategoryMarker }

private fun MainActivity.sceneSnapshot(): SceneSnapshot {
    val games = api("games_list")
    val modes = api("modes_list")
    val groups = api("cat_get")
    val extended = status["kin_protocol"] == "3" && hasExtendedCategories(groups)
    val manual = fields(modes).filterKeys(::validPackage)
    return SceneSnapshot(parseSceneEntries(games, modes, groups, extended), manual, listOf(games, modes, groups), extended)
}

private val bookScenes = listOf(
    "none" to "默认",
    "game" to "游戏",
    "video" to "视频",
    "social" to "社交",
    "reading" to "阅读",
    "news" to "新闻",
    "audio" to "音频"
)

private fun MainActivity.availableBookScenes(): List<Pair<String, String>> {
    val extended = demo || bookUi().scenes.extended
    return if (extended) bookScenes else bookScenes.filter { it.first !in extendedBookCategoryIds }
}

private fun lines(raw: String): List<String> = raw.lineSequence()
    .map { it.trim().removeSuffix("\r") }
    .filter { it.isNotEmpty() && !it.startsWith("#") }
    .toList()

private fun packageValue(value: String): String = value.substringAfter('=', "").trim()

private fun parseSceneEntries(gamesRaw: String, modesRaw: String, categoryRaw: String, extended: Boolean = false): List<AppEntry> {
    val result = linkedMapOf<String, AppEntry>()
    // The module's precedence is game list > explicit mode > category profile.
    lines(gamesRaw).forEach { pkg ->
        if (pkg.isNotEmpty()) result[pkg] = AppEntry(pkg, "full", "game")
    }
    lines(modesRaw).forEach { line ->
        val i = line.indexOf('=')
        if (i > 0) {
            val pkg = line.substring(0, i).trim()
            val mode = line.substring(i + 1).trim()
            if (pkg.isNotEmpty() && mode.isNotEmpty() && !result.containsKey(pkg)) {
                result[pkg] = AppEntry(pkg, mode, "mode")
            }
        }
    }
    lines(categoryRaw).forEach { line ->
        val i = line.indexOf('=')
        if (i <= 0) return@forEach
        val category = line.substring(0, i).trim().lowercase()
        val pkg = line.substring(i + 1).trim()
        val known = category in setOf("video", "social", "reading") || (extended && category in extendedBookCategoryIds)
        if (known && pkg.isNotEmpty() && !result.containsKey(pkg)) {
            result[pkg] = AppEntry(pkg, category, "category")
        }
    }
    return result.values.toList()
}

private fun parseWhite(raw: String): List<String> = lines(raw)
    .filter { it.startsWith("white=") }
    .map { packageValue(it) }
    .filter { it.isNotEmpty() }
    .distinct()

private fun MainActivity.bookConfig(key: String): String = conf[key].orEmpty()
private fun MainActivity.bookWriteEnabled(): Boolean = ready && !demo && !busy

private fun MainActivity.sceneText(entry: AppEntry?): String {
    if (entry == null) return "未设置"
    return when (entry.source) {
        "game" -> "游戏"
        "category" -> when (entry.mode) {
            "video" -> "视频"
            "social" -> "社交"
            "reading" -> "阅读"
            "news" -> "新闻"
            "audio" -> "音频"
            else -> entry.mode
        }
        "mode" -> when (entry.mode) {
            "full" -> "满血"
            "keep" -> "保持"
            "soff" -> "熄屏释放"
            else -> "自定义"
        }
        else -> entry.mode
    }
}

/** One set of labels and actions for the page, search results and liquid rows. */
private class BookItem(
    val pkg: String,
    val title: String,
    val trailing: String = "",
    val enabled: Boolean = true,
    val selected: Boolean = false,
    val onClick: (() -> Unit)? = null
) {
    fun entry() = Entry(
        title = title, summary = pkg,
        value = trailing, pkg = pkg, selected = selected, enabled = enabled,
        link = onClick != null && enabled, click = onClick
    )
}

private fun MainActivity.bookAppRow(box: LinearLayout, item: BookItem) {
    if (emitCoui(item.entry())) return
    val pkg = item.pkg
    val title = item.title
    val sub = pkg
    val trailing = item.trailing
    val enabled = item.enabled
    val selected = item.selected
    val onClick = item.onClick
    line(box, 64)
    val r = horizontal().apply {
        minimumHeight = dp(68)
        setPadding(dp(16), dp(10), dp(16), dp(10))
        isEnabled = enabled
        isSelected = selected
        if (onClick != null && enabled) {
            background = pressed(if (selected) alphaOf(accent, .08f) else 0)
            isFocusable = true
            contentDescription = "$title，$pkg，$trailing"
            setOnClickListener { onClick() }
        }
    }
    r.addView(bookIcon(pkg, title, selected), lp(dp(36), dp(36)))
    val text = column().apply { setPadding(dp(9), 0, dp(6), 0) }
    text.addView(label(title, 14.5f, if (enabled) ink else muted, true), lp())
    if (sub.isNotEmpty()) text.addView(label(sub, 11.5f, muted).apply {
        maxLines = 1
        ellipsize = android.text.TextUtils.TruncateAt.END
    }, lp())
    r.addView(text, lp(0, -2, 1f))
    if (trailing.isNotEmpty()) {
        r.addView(label(trailing, 12f, if (selected) accent else muted, true).apply {
            gravity = Gravity.CENTER_VERTICAL
            maxLines = 1
        }, lp(-2, -2))
    }
    if (onClick != null && enabled) r.addView(SymbolView(this, "right", muted, 19), lp(dp(25), dp(28)))
    box.addView(r, lp())
}

private fun MainActivity.commitBookConfig(key: String, value: String) {
    if (!bookWriteEnabled()) return
    if (key !in conf) {
        toast("当前模块不支持该选项")
        return
    }
    save(mapOf(key to value))
}

private fun MainActivity.chooseScene(packages: List<String>) {
    val pkgs = packages.distinct().filter { it.isNotBlank() }
    if (pkgs.isEmpty()) return
    val current = if (pkgs.size == 1) bookUi().index.entry(appsState.entries, pkgs[0]) else null
    val currentId = when {
        current?.source == "game" -> "game"
        current?.source == "category" -> current.mode
        else -> ""
    }
    val choices = availableBookScenes()
    val selected = choices.indexOfFirst { it.first == currentId }.takeIf { it >= 0 } ?: -1
    val tune = pkgs.singleOrNull()?.takeIf { studioTarget(it) && currentId != "game" &&
        current?.mode !in listOf("full", "keep", "soff") && !bookUi().multi }
    val items = choices.map { it.second } + if (tune != null) listOf("AI 调节此应用") else emptyList()
    choose("应用场景", items, selected) { index ->
        if (index == choices.size && tune != null) {
            if (studioReady && route == "apps") go("ai", "单应用调节", tune)
            return@choose
        }
        if (index !in choices.indices) return@choose
        commitBookScene(choices[index].first, pkgs)
    }
}

private fun MainActivity.commitBookScene(scene: String, packages: List<String>) {
    val pkgs = packages.distinct().filter { it.isNotBlank() }
    if (pkgs.isEmpty()) return
    if (!bookWriteEnabled()) {
        toast(if (demo) "预览只读" else "模块未连接")
        return
    }
    val state = bookUi()
    if (scene in extendedBookCategoryIds && !state.scenes.extended) {
        toast("当前模块不支持新闻或音频分类")
        return
    }
    if(!canChange(state,"apps") || pkgs.any{!validPackage(it)}) return toast("请刷新应用列表后重试")
    val manual = pkgs.filter { it in state.scenes.manual }
    val warning = if (manual.isEmpty()) "" else "\n\n${manual.size} 个应用已有手工档位；切换场景会清除这些档位。"
    ask("确认设置场景", "将为 ${pkgs.size} 个应用设置「${bookScenes.firstOrNull { it.first == scene }?.second ?: "默认"}」。$warning", "继续") {
        if(!canChange(state,"apps"))return@ask
        val chunks = pkgs.chunked(300)
        fun next(at: Int) {
            if (at >= chunks.size) {
                val b = bookUi(); b.selected.clear(); b.multi = false
                return
            }
            mutate(if (chunks.size == 1) "设置应用场景" else "设置应用场景 ${at + 1}/${chunks.size}", "app_scene_set", scene, *chunks[at].toTypedArray()) { next(at + 1) }
        }
        next(0)
    }
}

internal fun MainActivity.drawBook() {
    when (route) {
        "apps" -> drawAppsBook()
        "sleep" -> drawSleepBook()
        "white" -> drawWhiteBook()
    }
}

// A read-only catalogue is never assigned to installed or to the module's scene list.
private fun MainActivity.scanBook(b: BookUi) {
    if (ready || route != "apps" || !b.local.begin()) return
    appIcons.clear()
    appIcons.scanLocal { items ->
        if (isDestroyed || isFinishing || b !== books[appsState]) return@scanLocal
        b.local.finish(items)
        if (route == "apps" && !ready && b.session === link && b.preview == demo) render()
    }
}

private fun MainActivity.drawLocalApps(b: BookUi) {
    if (b.local.rows == null) scanBook(b)
    val local = b.local.rows.orEmpty()
    val rows = b.index.apps(emptyList(), local, emptyMap(), b.query, "all")
    section("本机应用", when {
        b.local.loading -> "正在读取…"
        b.query.isBlank() -> "${local.size} 个"
        else -> "${rows.size} / ${local.size}"
    })
    card {
        row(this, "刷新应用与图标", b.query.ifBlank { "名称和图标只在本机读取" }, icon="refresh",
            enabled=!busy && !b.local.loading) { scanBook(b); render() }
        when {
            local.isEmpty() && b.local.loading -> bodyText(this, "正在读取桌面应用…")
            local.isEmpty() -> bodyText(this, "未读取到应用，请在系统设置中检查本应用获取应用列表的权限，然后刷新。")
            rows.isEmpty() -> bodyText(this, "没有匹配的应用，请清除筛选后重试。")
            else -> {
                val shown=rows.bookPage(b.limit)
                for (item in shown) bookAppRow(this, BookItem(item.pkg, item.label))
                if (rows.size > shown.size) row(this, "加载更多", value="${shown.size} / ${rows.size}") {
                    b.limit += 30; render()
                }
            }
        }
    }
    card { row(this, "深度睡眠", "查看白名单与休眠设置", icon="moon", link = true) { go("sleep", "深度睡眠") } }
}

private fun MainActivity.drawAppsBook() {
    val b = bookUi()
    if (!ready) return drawLocalApps(b)
    val entries = appsState.entries
    appsState.installed = installed
    val filtered = b.index.apps(entries, installed, b.labels, b.query, b.group)
    val shown = filtered.bookPage(b.limit)

    section("应用场景", if (entries.isEmpty()) "未设置" else "${entries.size} 项")
    card {
        toggle(this, "画像自动匹配", "未显式设置的应用按系统识别归类", bookConfig("APP_PROFILE") == "1", bookWriteEnabled()) {
            commitBookConfig("APP_PROFILE", if (it) "1" else "0")
        }
        if (restrictedCpu) row(this, "游戏与满血应用", if (downOnlyCpu) "仅撤回模块持有的 CPU / GPU 上限，交还系统调度。" else "GPU 交还系统，CPU 始终只读。旧相机 CPU 上限不生效。", icon = "game")
        else toggle(this, "相机保持", "相机前台时按独立上限运行", bookConfig("CAMERA_HOLD") == "1", bookWriteEnabled()) {
            commitBookConfig("CAMERA_HOLD", if (it) "1" else "0")
        }
        if (!restrictedCpu) slider(
            this, "独立相机上限", "仅影响相机保持，不用于扫码保护",
            bookConfig("CAMERA_HOLD_PCT").toIntOrNull()?.coerceIn(40, 100) ?: 85,
            40..100, 1, "%", bookWriteEnabled()
        ) { commitBookConfig("CAMERA_HOLD_PCT", it.toString()) }
        row(this, "深度睡眠", "息屏空闲与通知白名单", icon = "moon", link = true, action = { go("sleep", "深度睡眠") })
    }

    val groups=listOf("all" to "全部应用","mode" to "手动档位")+availableBookScenes()
    section("应用", if(demo)"示例" else if (installed.isEmpty()) "按需读取" else "${installed.size} 个已读取")
    card {
        row(this,"按场景筛选",b.query.ifBlank { "可搜索应用名或包名" },groups.firstOrNull{it.first==b.group}?.second.orEmpty(),if(coui)"filter" else "layers"){
            choose("筛选场景",groups.map{it.second},groups.indexOfFirst{it.first==b.group}){i->b.group=groups[i].first;b.limit=30;render()}
        }
        row(
            this,
            if (installed.isEmpty()) "读取已安装应用" else "刷新已安装应用",
            "只读取应用名与包名，不改变配置",
            icon = "refresh",
            enabled = ready && !busy,
            action = { loadApps() }
        )
        row(
            this,
            if (b.multi) "退出多选" else "多选应用",
            if (b.multi) "已选 ${b.selected.size} 个" else "批量设置同一场景",
            value = if (b.multi && b.selected.isNotEmpty()) b.selected.size.toString() else "",
            icon = if (coui) "select" else "layers",
            enabled = canChange(b, "apps"),
            action = {
                b.multi = !b.multi
                if (!b.multi) b.selected.clear()
                render()
            }
        )
        if (b.multi && b.selected.isNotEmpty()) {
            row(this, "批量设置场景", "对已选应用一次写入，最多分批 300 个", value = "${b.selected.size}", icon = "sliders", enabled = bookWriteEnabled(), action = { chooseScene(b.selected.toList()) })
        }
        if (shown.isEmpty()) {
            bodyText(this,if (b.query.isEmpty()) "暂无已设置场景。读取应用后可选择单个或多个应用。" else "没有匹配的应用")
        } else {
            shown.forEach { item -> bookAppRow(this, sceneBookItem(b, item)) }
            if (filtered.size > shown.size) row(this,"加载更多",value="${shown.size} / ${filtered.size}"){b.limit += 30;render()}
        }
    }
}

internal fun MainActivity.readBook() {
    val target = route
    if (target !in listOf("apps", "sleep", "white") || !ready || demo || busy) return
    val b = bookUi()
    b.fresh = ""
    var snapshot = SceneSnapshot()
    var ds: Fields = emptyMap()
    var white = emptyList<String>()
    var builtin: Fields = emptyMap()
    val labels = b.labels.toMutableMap()
    fetch("正在读取${if (target == "apps") "应用场景" else "深睡状态"}", {
        if (target == "apps") {
            snapshot = sceneSnapshot()
        } else {
            val raw = api("ds_get")
            ds = fields(raw).minus("white")
            check(listOf("enable", "alive", "noactive", "paused").all { ds[it] in listOf("0", "1") }) {
                "深睡状态不完整，请重试"
            }
            white = parseWhite(raw)
            if (target == "white") {
                builtin = api("builtin_white").lineSequence().filter { '\t' in it }
                    .associate { it.substringBefore('\t') to it.substringAfter('\t').trim() }
            }
        }
        if (target != "sleep") {
            val packages = if (target == "apps") snapshot.entries.map { it.pkg } else white
            packages.filter { validPackage(it) && it !in labels }.take(150).forEach { pkg ->
                val name = runCatching {
                    packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString().trim()
                }.getOrNull()
                if (!name.isNullOrBlank()) labels[pkg] = name
            }
        }
        ""
    }) {
        if (route != target || !ready || b !== bookUi()) return@fetch
        if (target == "apps") {
            b.scenes = snapshot
            if (appsState.entries != snapshot.entries) b.selected.clear()
            appsState.entries = snapshot.entries
            appsState.loaded = true
        } else {
            b.ds = ds
            appsState.whitelist = white
            if (target == "white") b.builtin = builtin
        }
        b.labels = labels
        b.fresh = target
        render()
    }
}

private fun MainActivity.sceneBookItem(b: BookUi, item: BookRow<AppEntry>): BookItem {
    val pkg = item.pkg
    val selected = pkg in b.selected
    val trailing = if (selected && b.multi) "已选" else sceneText(item.entry)
    return BookItem(pkg, item.label, trailing, canChange(b, "apps"), selected) {
        if (b.multi) {
            if (!b.selected.add(pkg)) b.selected.remove(pkg)
            render()
        } else chooseScene(listOf(pkg))
    }
}

private fun MainActivity.whiteBookItem(item: BookRow<Nothing>): BookItem {
    val pkg = item.pkg
    val name = item.label
    return BookItem(pkg, name, "移除", enabled = bookWriteEnabled()) {
        ask("移除白名单", "$name\n$pkg\n\n移除后，深睡可能限制该应用后台活动。", "移除") {
            mutate("移除白名单", "ds_white_del", pkg)
        }
    }
}

/** UI thread only. Read the published catalogue; never scan, paginate or change the page query. */
internal fun MainActivity.couiBookSearch(query: String): List<Element> {
    val b = books[appsState]?.takeIf { it.session === link && it.preview == demo } ?: return emptyList()
    return when (route) {
        "white" -> {
            val white = if (demo) previewWhite else appsState.whitelist
            b.index.white(white, installed, b.labels, b.builtin, query).map { whiteBookItem(it).entry() }
        }
        "apps" -> if (ready) {
            b.index.apps(appsState.entries, installed, b.labels, query, b.group).map { sceneBookItem(b, it).entry() }
        } else {
            b.index.apps(emptyList(), b.local.rows.orEmpty(), emptyMap(), query, "all").map {
                BookItem(it.pkg, it.label).entry()
            }
        }
        else -> emptyList()
    }
}

internal fun MainActivity.searchBook() {
    if (route != "apps" && route != "white") return
    val b = bookUi()
    val target = route
    input("搜索应用", "应用名或包名，留空清除", if (target == "white") b.whiteQuery else b.query) { text ->
        if (target != route || b !== bookUi()) return@input
        val query = text.trim().take(128)
        if (target == "white") { b.whiteQuery = query; b.whiteLimit = 30 }
        else { b.query = query; b.limit = 30 }
        render(false)
    }
}

private fun sleepState(d: Fields): String = when {
    d["enable"] == null -> "状态未读取"
    d["enable"] != "1" -> "未开启 · 永久白名单仍保留"
    d["paused"] == "1" -> "已暂停"
    d["noactive"] == "1" -> "由 NoActive 接管"
    d["alive"] != "1" -> "深睡进程未运行"
    d["dsidle"] == "1" -> "最近已确认系统深度空闲"
    d["dsalarm"] == "soon" -> "临近闹钟或提醒，暂缓进入"
    d["dsalarm"] == "reminder" -> "普通提醒保护中"
    d["dsalarm"] == "ordinary" -> "闹钟明细不完整，仅维护名单"
    d["dsphase"] == "maintenance" -> "系统维护中"
    d["dsphase"] == "external" -> "其他工具正在控制空闲状态"
    d["dsphase"] == "busy" -> "设备忙碌或媒体状态不明"
    d["dsphase"] == "disabled" -> "系统未开启深层空闲"
    d["dsphase"] == "unavailable" -> "无法确认系统空闲状态"
    d["dsphase"] == "system" -> "等待系统进入深度空闲"
    d["dsphase"] == "alarm" -> "闹钟信息待确认"
    d["dsactive"] == "1" -> "通知白名单已准备"
    else -> "等待熄屏并断开充电"
}

private fun MainActivity.drawSleepBook() {
    val b = bookUi()
    val d = if (demo) mapOf("enable" to "1", "alive" to "1") else b.ds
    val canEdit = bookWriteEnabled() && b.fresh == "sleep"
    val count = if (demo) previewWhite.size else appsState.whitelist.size
    card {
        toggle(this, "深睡开关", sleepState(d), d["enable"] == "1", canEdit) { checked ->
            if (canChange(b, "sleep")) mutate("切换深睡", "ds_set", "enable", if (checked) "1" else "0")
            else render()
        }
        row(this, "永久白名单", value = if (d.isEmpty()) "—" else "$count 项", icon = "shield", link = true) {
            go("white", "深睡白名单")
        }
        row(this, "刷新状态", icon = "refresh", enabled = ready && !busy) { readBook() }
    }
    note("熄屏放电后等待系统空闲。重要提醒可能延迟，请先用非关键闹钟验证。")
    section("主守护巡检", "独立于深睡开关")
    card {
        bookSlider(this, "SOFF_INTERVAL", "熄屏巡检", 5..300, 15, " 秒")
        bookSlider(this, "IDLE_INTERVAL", "深度空闲巡检", 10..300, 30, " 秒")
        toggle(this,"游戏免打扰","游戏前台时只允许优先通知",conf["GAME_DND"]=="1",bookWriteEnabled() && "GAME_DND" in conf){
            commitBookConfig("GAME_DND",if(it)"1" else "0")
        }
    }
}

private fun MainActivity.canChange(b: BookUi, target: String): Boolean =
    bookWriteEnabled() && route == target && bookUi() === b && b.fresh == target

private val previewWhite = listOf("example.messages", "example.audio")
private val previewNames = mapOf("example.messages" to "消息", "example.audio" to "音乐", "example.video" to "视频", "example.play" to "游戏")

private fun MainActivity.bookSlider(box: LinearLayout, key: String, title: String, range: IntRange, fallback: Int, unit: String) {
    val value = bookConfig(key).toIntOrNull()?.coerceIn(range) ?: fallback
    slider(box, title, "模块配置 · 松手后写入", value, range, 1, unit, bookWriteEnabled()) {
        commitBookConfig(key, it.toString())
    }
}

private fun MainActivity.drawWhiteBook() {
    val b = bookUi()
    val white = if (demo) previewWhite else appsState.whitelist
    val filtered = b.index.white(white, installed, b.labels, b.builtin, b.whiteQuery)
    val shown = filtered.bookPage(b.whiteLimit)
    section("深睡白名单", if (white.isEmpty()) "空" else "${white.size} 项")
    card {
        row(this, "深睡状态", sleepState(b.ds), icon = "moon", enabled = false)
        row(this, "添加应用", "仅从已安装应用中选择", icon = "app", enabled = bookWriteEnabled(), action = { addWhiteBook() })
        row(this, "补录内置名单", "只补本机已安装且未存在的项目", icon = "shield", enabled = bookWriteEnabled(), action = {
            ask("补录内置名单", "只新增模块内置名单中的已安装应用，不会删除或覆盖人工配置。", "补录") {
                mutate("补录白名单", "ds_seed_builtin")
            }
        })
    }
    card {
        if (shown.isEmpty()) {
            bodyText(this,if (b.whiteQuery.isEmpty()) "暂无白名单项" else "没有匹配的应用")
        } else shown.forEach { item -> bookAppRow(this, whiteBookItem(item)) }
        if (filtered.size > shown.size) {
            row(this, "加载更多", "已显示 ${shown.size}/${filtered.size}", action = { b.whiteLimit += 30; render() })
        }
    }
    note("白名单只表示深睡豁免，不等于获得厂商后台权限。")
}

private fun MainActivity.addWhiteBook() {
    val b = bookUi()
    if (!canChange(b, "white")) return
    val current = appsState.whitelist.toSet()
    var all = emptyList<BookRow<Nothing>>()
    fetch("正在读取已安装应用", {
        val raw = api("apps_list")
        all = buildList<BookRow<Nothing>> {
            for (pkg in lines(raw)) {
                if (!validPackage(pkg) || pkg in current) continue
                val label = runCatching { packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString() }.getOrDefault(pkg)
                add(BookRow(pkg, label, null))
            }
            sortBy { it.labelKey }
        }
        ""
    }) {
        if (!canChange(b, "white")) return@fetch
        val key = b.whiteQuery.trim().lowercase()
        val options = if (key.isEmpty()) all else all.filter { it.matches(key) }
        if (options.isEmpty()) toast(if (key.isEmpty()) "没有可添加的应用" else "没有匹配的应用")
        else chooseWhiteBook(options, 0)
    }
}

private fun MainActivity.chooseWhiteBook(options: List<BookRow<Nothing>>, offset: Int) {
    val page = options.bookPage(40, offset)
    val next = offset + page.size
    val choices = page.map { "${it.label}\n${it.pkg}" } + if (next < options.size) listOf("下一页") else emptyList()
    choose("添加深睡白名单", choices) { index ->
        if (index == page.size && next < options.size) {
            chooseWhiteBook(options, next)
            return@choose
        }
        val pkg = page.getOrNull(index)?.pkg ?: return@choose
        ask("加入白名单", "将允许该应用在深睡时保持后台活动。", "加入") {
            mutate("加入白名单", "ds_white_add", pkg)
        }
    }
}
