// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.mess1on.socfreqcap.coui.resources.*
import io.github.suqi8.coui.kmp.basic.BasicComponent
import io.github.suqi8.coui.kmp.basic.Card
import io.github.suqi8.coui.kmp.basic.CardListGroup
import io.github.suqi8.coui.kmp.basic.CardListGroupScope
import io.github.suqi8.coui.kmp.blur.isRuntimeShaderSupported
import io.github.suqi8.coui.kmp.layout.DialogButtonBar
import io.github.suqi8.coui.kmp.layout.DialogButtonBarAction
import io.github.suqi8.coui.kmp.overlay.OverlayDialog
import io.github.suqi8.coui.kmp.preference.ArrowPreference
import io.github.suqi8.coui.kmp.preference.OverlayDropdownPreference
import io.github.suqi8.coui.kmp.preference.PreferenceCategory
import io.github.suqi8.coui.kmp.preference.SwitchPreference
import org.jetbrains.compose.resources.stringResource

@Immutable
data class Appearance(
    val mode: Int,
    val accent: Int,
    val blur: Boolean,
    val motion: Boolean,
    val level: Int,
    val canAnimate: Boolean,
    val busy: Boolean,
    val blurAvailable: Boolean,
    val taskLabel: String? = null,
)

@Composable
fun CouiAppearance(
    state: Appearance,
    onChange: (Appearance) -> Unit,
    onBack: () -> Unit,
    onLiquid: () -> Unit,
    onWallpaper: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var confirm by rememberSaveable { mutableStateOf(false) }
    val supported = state.blurAvailable && isRuntimeShaderSupported()
    val material = state.blur && supported
    CouiPage(
        title = stringResource(Res.string.ap_title),
        modifier = modifier,
        wide = isWideWindow(),
        onBack = onBack,
        overlays = {
            OverlayDialog(
                show = confirm,
                title = stringResource(Res.string.ap_liquid),
                summary = stringResource(Res.string.ap_confirm),
                onDismissRequest = { confirm = false },
            ) {
                DialogButtonBar(
                    negative = DialogButtonBarAction(stringResource(Res.string.ap_cancel)) { confirm = false },
                    positive = DialogButtonBarAction(stringResource(Res.string.ap_switch), enabled = !state.busy) {
                        confirm = false
                        onLiquid()
                    },
                )
            }
        },
    ) {
        item(key = "style") {
            Group(stringResource(Res.string.ap_style)) {
                item {
                    BasicComponent(
                        title = stringResource(Res.string.ap_liquid),
                        summary = stringResource(Res.string.ap_current),
                        enabled = !state.busy,
                        onClick = { confirm = true },
                    )
                }
                item {
                    SwitchPreference(
                        title = stringResource(Res.string.ap_blur),
                        summary = if (supported) null else stringResource(Res.string.ap_unsupported),
                        checked = material,
                        enabled = supported,
                        onCheckedChange = { onChange(state.copy(blur = it)) },
                    )
                }
            }
        }
        item(key = "color") {
            Group(stringResource(Res.string.ap_color)) {
                item {
                    OverlayDropdownPreference(
                        title = stringResource(Res.string.ap_mode),
                        items = listOf(stringResource(Res.string.ap_auto), stringResource(Res.string.ap_light), stringResource(Res.string.ap_dark)),
                        selectedIndex = state.mode,
                        onSelectedIndexChange = { onChange(state.copy(mode = it)) },
                    )
                }
                item {
                    OverlayDropdownPreference(
                        title = stringResource(Res.string.ap_accent),
                        items = listOf(stringResource(Res.string.ap_blue), stringResource(Res.string.ap_green), stringResource(Res.string.ap_purple)),
                        selectedIndex = state.accent,
                        onSelectedIndexChange = { onChange(state.copy(accent = it)) },
                    )
                }
                item { ArrowPreference(title = stringResource(Res.string.ap_wallpaper), onClick = onWallpaper) }
            }
        }
        item(key = "motion") {
            Group(stringResource(Res.string.ap_effects)) {
                item {
                    SwitchPreference(
                        title = stringResource(Res.string.ap_motion),
                        checked = state.motion,
                        onCheckedChange = { onChange(state.copy(motion = it)) },
                    )
                }
                item {
                    OverlayDropdownPreference(
                        title = stringResource(Res.string.ap_level),
                        items = listOf(stringResource(Res.string.ap_soft), stringResource(Res.string.ap_balanced), stringResource(Res.string.ap_lively)),
                        selectedIndex = state.level,
                        enabled = state.canAnimate,
                        onSelectedIndexChange = { onChange(state.copy(level = it)) },
                    )
                }
            }
        }
    }
}

@Composable
private fun Group(title: String, rows: CardListGroupScope.() -> Unit) {
    PreferenceCategory(title = title)
    Card(modifier = Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
        CardListGroup(content = rows)
    }
}
