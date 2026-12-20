// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.github.suqi8.coui.kmp.basic.*
import io.github.suqi8.coui.kmp.effect.LocalCOUIMaterialEffectEnabled
import io.github.suqi8.coui.kmp.icon.COUIIcons
import io.github.suqi8.coui.kmp.icon.extended.*
import io.github.suqi8.coui.kmp.preference.*
import io.github.suqi8.coui.kmp.squircle.squircleClip
import io.github.suqi8.coui.kmp.theme.COUIRoundCorner
import io.github.suqi8.coui.kmp.theme.COUITheme
import kotlinx.coroutines.CancellationException
import kotlin.math.roundToLong

internal const val PANEL_LAZY_THRESHOLD = 24
internal val LocalCardOpacity = staticCompositionLocalOf { 1f }

@Composable
internal fun panelColors(): CardColors {
    val scheme = COUITheme.colorScheme
    val opacity = LocalCardOpacity.current
    return if (opacity >= 1f) CardDefaults.defaultColors() else CardDefaults.defaultColors(
        color = scheme.backgroundElevated.copy(alpha = opacity),
    )
}

private val PanelInset = 16.dp
private val PanelCardModifier = Modifier.fillMaxWidth().padding(horizontal = PanelInset).padding(bottom = PanelInset)

// A search result or a sheet can also supply preference rows without an explicit Group.
private inline fun List<Element>.blocks(emit: (Element) -> Unit) {
    var i = 0
    while (i < size) {
        val start = i
        while (i < size && (this[i] is Entry || this[i] is RangeRow)) i++
        if (i == start) emit(this[i++]) else emit(Group(subList(start, i)))
    }
}

@Composable
internal fun PanelRows(
    rows: List<Element>,
    icon: suspend (String) -> ImageBitmap?,
    modifier: Modifier = Modifier,
) {
    Column(modifier.fillMaxWidth()) {
        rows.blocks { PanelBlock(it, icon) }
    }
}

internal fun LazyListScope.panelItems(rows: List<Element>, icon: suspend (String) -> ImageBitmap?) {
    rows.blocks { block ->
        if (block is Group && block.rows.size > PANEL_LAZY_THRESHOLD) {
            val children = block.rows
            items(count = children.size, contentType = { children[it]::class }) { index ->
                val position = cardListPositionOf(index, children.size)
                val top = if (index == 0) CardDefaults.CornerRadius else 0.dp
                val bottom = if (index == children.lastIndex) CardDefaults.CornerRadius else 0.dp
                val edge = if (position == CardListPosition.Middle) Modifier else {
                    Modifier.squircleClip(top, top, bottom, bottom, COUIRoundCorner.Normal.Weight)
                }
                // A single visual card: round only its two outer edges, never the internal seams.
                Card(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = PanelInset)
                        .padding(bottom = if (index == children.lastIndex) PanelInset else 0.dp).then(edge),
                    cornerRadius = 0.dp,
                    colors = panelColors(),
                ) {
                    CompositionLocalProvider(LocalCardListPosition provides position) {
                        PanelRow(children[index], icon)
                    }
                }
            }
        } else {
            item(contentType = block::class) { PanelBlock(block, icon) }
        }
    }
}

@Composable
private fun PanelBlock(block: Element, icon: suspend (String) -> ImageBitmap?) {
    when (block) {
        is Group -> if (block.rows.isNotEmpty()) {
            Card(modifier = PanelCardModifier, colors = panelColors()) {
                CardListGroup {
                    block.rows.forEach { row -> item { PanelRow(row, icon) } }
                }
            }
        }
        is Picture, is Document -> Card(modifier = PanelCardModifier, colors = panelColors()) {
            CardListGroup { item { PanelRow(block, icon) } }
        }
        else -> PanelRow(block, icon)
    }
}

@Composable
private fun PanelRow(row: Element, icon: suspend (String) -> ImageBitmap?) {
    when (row) {
        is Section -> PreferenceCategory(
            title = localized(row.title),
            endWidget = if (row.note.isBlank()) null else {
                {
                    PreferenceCategoryDefaults.TextWithIcon(
                        text = localized(row.note),
                        modifier = Modifier.fillMaxWidth(.5f).wrapContentWidth(Alignment.End),
                    )
                }
            },
        )
        is Caption -> SmallTitle(text = localized(row.text))
        is Action -> TextButton(
            text = localized(row.title),
            onClick = row.click,
            enabled = row.enabled,
            modifier = PanelCardModifier,
            maxLines = 2,
            colors = if (row.secondary) ButtonDefaults.textButtonColors() else ButtonDefaults.textButtonColorsPrimary(),
        )
        is Entry -> EntryRow(row, icon)
        is RangeRow -> RangePreference(row)
        is Picture -> Image(
            bitmap = row.image,
            contentDescription = localized(row.description).ifBlank { null },
            modifier = Modifier.fillMaxWidth().height(row.height.coerceAtLeast(1).dp),
            contentScale = if (row.crop) ContentScale.Crop else ContentScale.Fit,
        )
        is Document -> BasicComponent {
            SelectionContainer {
                Text(text = row.text, style = COUITheme.textStyles.bodyM, color = COUITheme.colorScheme.labelPrimary)
            }
        }
        is Telemetry -> TelemetryItem(row)
        is Readout -> ReadoutItem(row)
        is Group -> PanelBlock(row, icon)
    }
}

@Composable
private fun EntryRow(row: Entry, icon: suspend (String) -> ImageBitmap?) {
    val colors = COUITheme.colorScheme
    val title = if (row.pkg != null) row.title else localized(row.title)
    val summary = when {
        row.summary.isBlank() -> null
        row.summary == row.pkg -> row.summary
        else -> localized(row.summary)
    }
    val titleColor = if (row.danger) {
        BasicComponentDefaults.titleColor(colors.error, colors.errorDisabled)
    } else {
        BasicComponentDefaults.titleColor()
    }
    val start: (@Composable () -> Unit)? = if (row.pkg.isNullOrBlank() && row.icon.isBlank()) null else {
        { EntryIcon(row, icon) }
    }
    val end: (@Composable RowScope.() -> Unit)? = if (row.value.isBlank()) null else {
        {
            Text(
                text = if (row.value == row.pkg) row.value else localized(row.value),
                textAlign = TextAlign.End,
                style = COUITheme.textStyles.bodyS,
                color = when {
                    !row.enabled -> colors.disabledNeutral
                    row.danger -> colors.error
                    else -> colors.labelSecondary
                },
            )
        }
    }
    when {
        row.mark -> MarkPreference(
            title = title, summary = summary, checked = row.checked,
            startAction = start, enabled = row.enabled, onClick = row.click,
        )
        row.pick != null && row.index in row.options.indices -> OverlayDropdownPreference(
            title = title, summary = summary, items = row.options.map { localized(it) },
            startAction = start, selectedIndex = row.index, enabled = row.enabled,
            onSelectedIndexChange = row.pick,
        )
        row.toggle != null && row.click != null -> SwitchWithDividerPreference(
            title = title, summary = summary, titleColor = titleColor,
            startAction = start, endActions = end, enabled = row.enabled,
            checked = row.checked, onCheckedChange = row.toggle, onClick = row.click,
            holdDownState = row.selected,
        )
        row.toggle != null -> SwitchPreference(
            title = title, summary = summary, titleColor = titleColor,
            startAction = start, endActions = { end?.invoke(this) }, enabled = row.enabled,
            checked = row.checked, onCheckedChange = row.toggle, holdDownState = row.selected,
        )
        row.link -> ArrowPreference(
            title = title, summary = summary, titleColor = titleColor,
            startAction = start, endActions = { end?.invoke(this) }, enabled = row.enabled,
            selected = row.selected, onClick = row.click,
        )
        else -> BasicComponent(
            title = title, summary = summary, titleColor = titleColor,
            startAction = start, endActions = end, enabled = row.enabled,
            selected = row.selected, onClick = row.click,
        )
    }
}

@Composable
private fun EntryIcon(row: Entry, icon: suspend (String) -> ImageBitmap?) {
    // 搜索复用行或刷新目录时丢弃旧图，普通页面刷新不重启请求。
    val pkg = row.pkg
    val bitmap = if (pkg.isNullOrBlank()) null else key(pkg, icon) {
        val image by produceState<ImageBitmap?>(null, pkg, icon) {
            value = try {
                icon(pkg)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                null // The package may have been removed since the list was read.
            }
        }
        image
    }
    val size = Modifier.size(24.dp)
    if (bitmap != null) {
        Image(bitmap = bitmap, contentDescription = null, modifier = size)
    } else if (!pkg.isNullOrBlank()) {
        val name = row.title.trim().ifEmpty { pkg }
        val length = if (name.length > 1 && name[0].isHighSurrogate() && name[1].isLowSurrogate()) 2 else 1
        Text(
            text = name.take(length).uppercase(),
            modifier = size.wrapContentSize(Alignment.Center).clearAndSetSemantics { },
            style = COUITheme.textStyles.headlineXS, color = COUITheme.colorScheme.primary,
            maxLines = 1,
        )
    } else {
        val colors = COUITheme.colorScheme
        Icon(
            imageVector = panelGlyph(row.icon),
            contentDescription = null,
            modifier = size,
            tint = when {
                !row.enabled -> colors.disabledNeutral
                row.danger -> colors.error
                else -> colors.primary
            },
        )
    }
}

private fun panelGlyph(name: String) = when (name) {
    "home" -> COUIIcons.Home
    "gear", "settings" -> COUIIcons.Settings
    "layers" -> COUIIcons.Layers
    "app", "apps" -> COUIIcons.GridView
    "game" -> DeviceGlyphs.game
    "star", "spark", "ai" -> DeviceGlyphs.spark
    "heart" -> COUIIcons.Favorites
    "person", "user" -> COUIIcons.ContactsCircle
    "gauge" -> DeviceGlyphs.gauge
    "bolt" -> DeviceGlyphs.bolt
    "clock" -> COUIIcons.Recent
    "temp" -> DeviceGlyphs.temp
    "sliders" -> COUIIcons.Tune
    "shield" -> DeviceGlyphs.shield
    "lock" -> COUIIcons.Lock
    "cpu" -> DeviceGlyphs.chip
    "threads" -> COUIIcons.MindMap
    "gpu" -> DeviceGlyphs.gpu
    "pulse" -> DeviceGlyphs.pulse
    "chart" -> DeviceGlyphs.chart
    "energy" -> DeviceGlyphs.energy
    "battery" -> DeviceGlyphs.battery
    "leaf" -> DeviceGlyphs.leaf
    "power" -> DeviceGlyphs.power
    "moon" -> DeviceGlyphs.moon
    "sun" -> COUIIcons.Theme
    "folder" -> COUIIcons.Folder
    "import" -> COUIIcons.Import
    "undo" -> COUIIcons.Undo
    "filter" -> COUIIcons.Filter
    "select" -> COUIIcons.SelectAll
    "photo", "image" -> COUIIcons.Photos
    "link", "wifi" -> COUIIcons.Link
    "log", "file" -> COUIIcons.File
    "play" -> COUIIcons.Play
    "pause" -> COUIIcons.Pause
    "refresh" -> COUIIcons.Refresh
    "check" -> COUIIcons.Ok
    "close" -> COUIIcons.Close
    "search" -> COUIIcons.Search
    "right" -> COUIIcons.ChevronForward
    "back" -> COUIIcons.Back
    "add" -> COUIIcons.Add
    "delete" -> COUIIcons.Delete
    "edit" -> COUIIcons.Edit
    "copy" -> COUIIcons.Copy
    "download" -> COUIIcons.Download
    "upload" -> COUIIcons.UploadCloud
    "reset" -> COUIIcons.Reset
    "help" -> COUIIcons.Help
    else -> COUIIcons.Info
}

@Composable
private fun RangePreference(row: RangeRow) {
    // Work in step indices. A partial step at the end is not a legal write. Long arithmetic also
    // handles a signed range that crosses zero without losing the low bits of a large offset.
    val first = row.range.first.toLong()
    val stride = row.step.coerceAtLeast(1).toLong()
    val lastIndex = (row.range.last - first).coerceAtLeast(0L) / stride
    val enabled = row.enabled && !row.range.isEmpty() && row.step > 0 && lastIndex > 0
    val current = ((row.value - first + stride / 2) / stride).coerceIn(0L, lastIndex)
    // COUI allocates a tick array for discrete steps. Very large ranges snap in our index mapper.
    val steps = if (lastIndex in 2L..4096L) lastIndex.toInt() - 1 else 0
    val sliderRange = 0f..lastIndex.coerceAtLeast(1).toFloat()
    val title = localized(row.title)
    val summary = localized(row.summary).ifBlank { null }
    val unit = localized(row.unit)
    var pending by remember(row.range, row.step, row.value, enabled) { mutableStateOf<Long?>(null) }
    val index = pending ?: current
    val valueText = "${first + index * stride}$unit"
    fun snap(raw: Float) = raw.roundToLong().coerceIn(0L, lastIndex)
    fun finish() {
        val target = pending ?: return
        pending = null
        if (enabled) row.change((first + target * stride).toInt())
    }
    SliderPreference(
        title = title,
        summary = summary,
        value = index.toFloat(),
        valueText = valueText,
        valueRange = sliderRange,
        enabled = enabled,
        steps = steps,
        showKeyPoints = lastIndex <= 12,
        material = LocalCOUIMaterialEffectEnabled.current,
        onValueChange = { if (enabled && it.isFinite()) pending = snap(it) },
        onValueChangeFinished = ::finish,
        // COUI 2.3.0's accessibility setProgress only invokes onValueChange, never Finished.
        // A discrete accessibility action is a complete gesture, not a drag preview.
        modifier = Modifier.clearAndSetSemantics {
            contentDescription = listOfNotNull(title, summary).joinToString("\n")
            stateDescription = valueText
            progressBarRangeInfo = ProgressBarRangeInfo(index.toFloat(), sliderRange, steps)
            if (!enabled) disabled() else setProgress { target ->
                if (!target.isFinite() || snap(target) == index) false else {
                    pending = snap(target)
                    finish()
                    true
                }
            }
        },
    )
}
