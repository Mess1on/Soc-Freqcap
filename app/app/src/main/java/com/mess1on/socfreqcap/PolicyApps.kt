// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

private val gamePackage = Regex("[A-Za-z][A-Za-z0-9_]*(?:\\.[A-Za-z][A-Za-z0-9_]*)+")
private fun MainActivity.scanGames(expected: Pair<String, String>? = null) {
    if (!pWritable || !fasSupported) return
    val data = policyData
    data.games = null
    fetch("读取参与游戏", { api("fas_games") }) { raw ->
        val entries = fields(raw)
        if (entries.size > 512 || entries.size != raw.lineSequence().count { it.isNotBlank() } ||
            entries.any { (pkg, on) -> pkg.length > 160 || !gamePackage.matches(pkg) || on !in listOf("0", "1") }) {
            toast("游戏名单不完整，请重新扫描")
        } else {
            data.games = entries
            if (expected != null && entries[expected.first] != expected.second) toast("参与状态已变化，请核对回读")
        }
        render()
    }
}

internal fun MainActivity.fasGames() {
    modeHint()
    val data = policyData
    val games = data.games
    val supported = fasSupported
    if (!supported) note("需要支持 FAS 的配套模块。")
    section("名单游戏", games?.let { "${it.values.count { v -> v == "1" }} / ${it.size} 参与" }.orEmpty())
    card {
        row(this, if (games == null) "扫描游戏" else "重新扫描", "主用户已启用且列为游戏的应用", icon = "refresh", enabled = supported && pWritable) {
            data.count = 32; scanGames()
        }
        row(this, "管理游戏名单", icon = "app", link = true) { go("apps", "应用") }
    }
    if (games == null) return
    note("关闭即排除，仅改变该游戏的参与标记。总开关关闭时也可预先设置。")
    if (games.isEmpty()) return note("没有可参与的游戏，可在「功能 → 应用策略」补录。")
    val labels = installed.toMap()
    card {
        (if (coui) games.entries else games.entries.take(data.count)).forEach { (pkg, value) ->
            val name = labels[pkg].orEmpty().ifEmpty { pkg }
            val summary = if (name == pkg) "" else pkg
            val enabled = pWritable && pCap && supported
            val change: (Boolean) -> Unit = { checked ->
                if (pWritable && pCap && fasSupported && data.games === games && route == "cfg_games") {
                    val target = if (checked) "1" else "0"
                    data.games = null
                    mutate("更新参与状态", "fas_game", pkg, target) { scanGames(pkg to target) }
                } else render()
            }
            if (coui && emitCoui(com.mess1on.socfreqcap.coui.Entry(
                    name, summary, pkg = pkg, checked = value == "1", enabled = enabled,
                    toggle = { if (enabled && !busy) change(it) },
                ))) return@forEach
            toggle(this, name, summary, value == "1", enabled, change)
        }
    }
    if (!coui && data.count < games.size) button("显示更多", !busy, true) { data.count += 32; render() }
}

private val legacyCategories = linkedMapOf("video" to "视频", "social" to "社交", "reading" to "阅读")
private val extendedCategories = linkedMapOf("news" to "新闻", "audio" to "音频")
private val categories get() = legacyCategories + extendedCategories
private val categoryKeys = listOf("cpu_little", "cpu_big", "gpu")
private val MainActivity.categoryBasis get() = "${conf["STRATEGY"]}:${conf["PERF_STRENGTH"]}"
private fun MainActivity.supportedCategories(): Map<String, String> =
    if (status["kin_protocol"] == "3") legacyCategories + extendedCategories else legacyCategories
private fun Fields.categoryValues(id: String, gpuOnly: Boolean): Fields? {
    val values = (if (gpuOnly) listOf("gpu") else categoryKeys).associateWith { key ->
        val v = get("${id}_$key") ?: if (key != "gpu") get("${id}_cpu") else null
        v?.takeIf { it.matches(Regex("[0-9]{1,3}")) }?.toIntOrNull()?.takeIf { it in 0..100 }?.toString() ?: return null
    }
    return values
}

private fun MainActivity.readCategories(id: String = "", expected: Fields = emptyMap()) {
    if (!pWritable) return
    val data = policyData
    data.category = null
    val basis = categoryBasis
    fetch("读取分类上限", { api("cat_get") }) { raw ->
        val allowed = supportedCategories()
        val caps = fields(raw).filterKeys { it.substringBefore('_') in allowed && '_' in it }
        data.category = caps
        data.categoryBasis = basis
        if (expected.isNotEmpty()) {
            if (expected.all { (k, v) -> caps["${id}_$k"] == v }) data.drafts.remove("cat:$id")
            else toast("分类读回不一致，已保留草稿")
        }
        render()
    }
}

internal fun MainActivity.categoryPage() {
    val data = policyData
    if (data.categoryBasis != categoryBasis) { data.clearCategories(); data.categoryBasis = categoryBasis }
    val caps = data.category
    val edit = route == "cfg_category"
    val id = args
    val allowed = supportedCategories()
    if (edit && id !in allowed) return note("未知分类")
    if (caps == null || !edit) {
        card {
            row(this, if (caps == null) "读取分类上限" else "刷新分类上限", "使用当前策略对应的分类基线", icon = "refresh", enabled = pWritable) { readCategories() }
        }
    }
    if (caps == null) return
    if (!edit) {
        section("应用分类", if (restrictedCpu) "GPU 上限" else "小核 / 超大核 / GPU")
        card {
            allowed.forEach { (cat, name) ->
                val values = caps.categoryValues(cat, restrictedCpu)
                val line = values?.values?.joinToString(" / ") { if (it == "0") "不限" else "$it%" }
                row(this, name, line ?: "未读到完整上限，请刷新", data.hint("cat:$cat"), "app", enabled = values != null, link = true) {
                    go("cfg_category", "${name}分类", cat)
                }
            }
            row(this, "设置应用分类", icon = "app", link = true) { go("apps", "应用") }
        }
        return
    }
    val source = caps.categoryValues(id, restrictedCpu) ?: return note("上限缺失，返回并刷新分类。")
    val f = PolicyForm(this, true, "cat:$id", source)
    section("分类上限", "0 表示不限")
    card {
        if (!restrictedCpu) {
            f.bar(this, "cpu_little", "小核", 0..100, 0, "%")
            f.bar(this, "cpu_big", "超大核", 0..100, 0, "%")
        }
        f.bar(this, "gpu", "GPU", 0..100, 0, "%")
    }
    if (downOnlyCpu && pSmart) card { row(this,"调节此分类","按已核实的 CPU / GPU 频域预览",icon="spark",enabled=!busy && !f.pending,link=true){go("ai_kin","应用分类","category:$id")} }
    note(if(restrictedCpu) "本页只保存此分类的 GPU 上限，不修改 CPU 配置。" else "分类向下选档。保存会一并设置这三个上限，不改中间簇和应用名单。")
    val target = source.keys.associateWith { f.value(it) }
    f.finish(custom = {
        if (data.category === caps && data.categoryBasis == categoryBasis && f.canEdit) {
            data.category = null
            if(restrictedCpu) mutate("保存分类", "cat_set", id, "gpu", target.getValue("gpu")) { readCategories(id, target) }
            else mutate("保存分类", "cat_set_many", id, *target.values.toTypedArray()) { readCategories(id, target) }
        }
    })
}
