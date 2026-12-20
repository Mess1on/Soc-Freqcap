// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.text.input.KeyboardType
import com.mess1on.socfreqcap.coui.resources.*
import io.github.suqi8.coui.kmp.basic.Icon
import io.github.suqi8.coui.kmp.basic.IconButton
import io.github.suqi8.coui.kmp.basic.cardListPositionOf
import io.github.suqi8.coui.kmp.icon.COUIIcons
import io.github.suqi8.coui.kmp.icon.extended.Close
import io.github.suqi8.coui.kmp.layout.DialogButtonBar
import io.github.suqi8.coui.kmp.layout.DialogButtonBarAction
import io.github.suqi8.coui.kmp.layout.ListDialogItem
import io.github.suqi8.coui.kmp.overlay.OverlayBottomSheet
import io.github.suqi8.coui.kmp.overlay.OverlayDialog
import io.github.suqi8.coui.kmp.overlay.OverlayInputDialog
import io.github.suqi8.coui.kmp.overlay.OverlaySingleChoiceDialog
import io.github.suqi8.coui.kmp.preference.RadioButtonLocation
import io.github.suqi8.coui.kmp.preference.RadioButtonPreference
import io.github.suqi8.coui.kmp.theme.COUITheme
import io.github.suqi8.coui.kmp.utils.rememberCOUIFlingBehavior
import org.jetbrains.compose.resources.stringResource

/** Keep this beside the list inside the page Scaffold so COUI owns back, IME and blur. */
@Composable
internal fun PanelOverlay(
    panel: Panel?,
    dismiss: () -> Unit,
    icon: suspend (String) -> ImageBitmap?,
    modifier: Modifier = Modifier,
) {
    // Keep the closing frame until COUI has hidden the keyboard and finished its exit animation.
    var retained by remember { mutableStateOf<Panel?>(null) }
    if (panel != null) SideEffect { retained = panel }
    val current = panel ?: retained ?: return
    val show = panel != null
    key(current) {
        var consumed by remember { mutableStateOf(false) }
        // Dismiss BEFORE invoking the callback: it may synchronously open a new dialog.
        fun submit(action: () -> Unit) {
            if (!show || consumed) return
            consumed = true
            dismiss()
            action()
        }
        val close: () -> Unit = { submit {} }
        val finished: () -> Unit = { if (retained === current) retained = null }
        val title = localized(current.title)
        val cancel = DialogButtonBarAction(stringResource(Res.string.panel_cancel), onClick = close)
        when (current) {
            is Panel.Confirm -> OverlayDialog(
                show = show,
                modifier = modifier,
                title = title,
                summary = localized(current.detail).ifBlank { null },
                onDismissRequest = close,
                onDismissFinished = finished,
            ) {
                val label = if (current.positive.isBlank()) stringResource(Res.string.panel_ok) else localized(current.positive)
                val action = DialogButtonBarAction(label, recommended = !current.destructive) { submit(current.yes) }
                DialogButtonBar(
                    negative = cancel,
                    positive = if (current.destructive) null else action,
                    neutral = if (current.destructive) action else null,
                )
            }
            is Panel.Input -> {
                // Input is user data. Keep it verbatim, including spaces and line breaks.
                var draft by remember { mutableStateOf(current.initial) }
                OverlayInputDialog(
                    show = show,
                    modifier = modifier,
                    title = title,
                    label = localized(current.hint),
                    value = draft,
                    onValueChange = { draft = it },
                    keyboardOptions = if (current.numeric) {
                        KeyboardOptions(keyboardType = KeyboardType.Number)
                    } else {
                        KeyboardOptions.Default
                    },
                    negative = cancel,
                    positive = DialogButtonBarAction(stringResource(Res.string.panel_ok), recommended = true) {
                        submit { current.done(draft) }
                    },
                    onDismissRequest = close,
                    onDismissFinished = finished,
                )
            }
            is Panel.Choice -> {
                val options = current.options
                val selected = current.selected.takeIf { it in options.indices } ?: -1
                val pick: (Int) -> Unit = { index ->
                    if (index in options.indices) submit { current.choose(index) }
                }
                if (options.size <= PANEL_LAZY_THRESHOLD) {
                    OverlaySingleChoiceDialog(
                        show = show,
                        modifier = modifier,
                        title = title,
                        summary = if (options.isEmpty()) stringResource(Res.string.panel_no_options) else null,
                        items = options.map { ListDialogItem(text = localized(it)) },
                        selectedIndex = selected,
                        onSelectedIndexChange = pick,
                        negative = cancel,
                        onDismissRequest = close,
                        onDismissFinished = finished,
                    )
                } else {
                    // OverlaySingleChoiceDialog eagerly composes every option in a Column.
                    OverlayDialog(
                        show = show,
                        modifier = modifier,
                        title = title,
                        onDismissRequest = close,
                        onDismissFinished = finished,
                        customContent = {
                            LazyColumn(
                                state = rememberLazyListState(initialFirstVisibleItemIndex = selected.coerceAtLeast(0)),
                                flingBehavior = rememberCOUIFlingBehavior(),
                            ) {
                                items(options.size) { index ->
                                    RadioButtonPreference(
                                        title = localized(options[index]),
                                        selected = index == selected,
                                        radioButtonLocation = RadioButtonLocation.End,
                                        cardListPosition = cardListPositionOf(index, options.size),
                                        onClick = { pick(index) },
                                    )
                                }
                            }
                        },
                    ) {
                        DialogButtonBar(negative = cancel, positive = null)
                    }
                }
            }
            is Panel.Content -> OverlayBottomSheet(
                show = show,
                modifier = modifier,
                title = title,
                endAction = {
                    IconButton(onClick = close) {
                        Icon(
                            imageVector = COUIIcons.Close,
                            contentDescription = stringResource(Res.string.panel_close),
                            tint = COUITheme.colorScheme.labelPrimary,
                        )
                    }
                },
                onDismissRequest = close,
                onDismissFinished = finished,
            ) {
                LazyColumn(modifier = Modifier.fillMaxWidth(), flingBehavior = rememberCOUIFlingBehavior()) {
                    panelItems(current.rows, icon)
                }
            }
        }
    }
}
