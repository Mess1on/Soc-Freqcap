// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap

/** 仅描述业务数据和事件，不保存 Android View，不改变模块协议。 */
sealed interface Element
class Section(val title: String, val note: String = "") : Element
class Caption(val text: String) : Element
class Group(val rows: List<Element>) : Element
class Action(val title: String, val enabled: Boolean, val secondary: Boolean, val click: () -> Unit) : Element
class Entry(
    val title: String, val summary: String = "", val value: String = "", val icon: String = "",
    val enabled: Boolean = true, val danger: Boolean = false, val link: Boolean = false,
    val click: (() -> Unit)? = null, val toggle: ((Boolean) -> Unit)? = null, val checked: Boolean = false,
    val pkg: String? = null, val selected: Boolean = false, val mark: Boolean = false,
    val options: List<String> = emptyList(), val index: Int = -1, val pick: ((Int) -> Unit)? = null,
) : Element
class RangeRow(
    val title: String, val summary: String, val value: Int, val range: IntRange, val step: Int,
    val unit: String, val enabled: Boolean, val change: (Int) -> Unit,
) : Element
class Picture(val image: ImageBitmap, val description: String, val height: Int, val crop: Boolean = false) : Element
class Readout(val label: String, val amount: String, val fraction: Float, val alert: Boolean, val click: () -> Unit) : Element
class HeroText(val status: String, val badge: String, val label: String, val detail: String, val hint: String)
class Telemetry(
    val badge: String, val battery: String, val temperature: String, val status: String,
    val sampleCount: Int, val preview: Boolean, val monitor: () -> Unit, val showHistory: Boolean,
    val trace: @Composable (Modifier, String) -> Unit,
    val hero: @Composable (Modifier, HeroText) -> Unit,
) : Element
class Document(val text: String) : Element

sealed class Panel(val title: String) {
    class Confirm(title: String, val detail: String, val positive: String, val yes: () -> Unit, val destructive: Boolean) : Panel(title)
    class Choice(title: String, val options: List<String>, val selected: Int, val choose: (Int) -> Unit) : Panel(title)
    class Input(title: String, val hint: String, val initial: String, val numeric: Boolean, val done: (String) -> Unit) : Panel(title)
    class Content(title: String, val rows: List<Element>) : Panel(title)
}

class PageModel(
    val id: String, val route: String, val title: String, val tab: Int, val root: Boolean,
    val rows: List<Element>, val wallpaper: ImageBitmap? = null, val wallpaperAlpha: Float = 1f,
    val focusX: Float = 0f, val focusY: Float = 0f, val cardOpacity: Float = 1f,
    val onTab: (Int) -> Unit, val onBack: () -> Unit, val onRefresh: (() -> Unit)? = null,
    val onAppearance: (() -> Unit)? = null, val onAi: (() -> Unit)? = null,
    val search: ((String) -> List<Element>)? = null,
    val icon: suspend (String) -> ImageBitmap?,
)
