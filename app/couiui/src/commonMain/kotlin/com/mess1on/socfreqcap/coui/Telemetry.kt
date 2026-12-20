// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.mess1on.socfreqcap.coui.resources.*
import io.github.suqi8.coui.kmp.basic.BasicComponent
import io.github.suqi8.coui.kmp.basic.Card
import io.github.suqi8.coui.kmp.basic.CardListGroup
import io.github.suqi8.coui.kmp.basic.LinearProgressIndicator
import io.github.suqi8.coui.kmp.basic.Text
import io.github.suqi8.coui.kmp.theme.COUITheme
import org.jetbrains.compose.resources.stringResource

@Composable
internal fun TelemetryItem(item: Telemetry, modifier: Modifier = Modifier) {
    val text = HeroText(
        localized(item.status), localized(item.badge), stringResource(Res.string.shell_peak),
        stringResource(Res.string.shell_environment, item.temperature, item.battery),
        stringResource(Res.string.biz_dashboard_read_only_preview_tap_to_connect_to),
    )
    // 原版主卡和频率轨迹直接复用同一份 Android 实现；分组、文字和点击仍由 COUI 管理。
    item.hero(modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 10.dp), text)
    if (!item.showHistory) return
    val title = stringResource(Res.string.shell_trace)
    val count = when {
        item.sampleCount == 0 -> stringResource(Res.string.shell_wait_samples)
        item.preview -> stringResource(Res.string.biz_dashboard_sample_chart)
        item.sampleCount == 1 -> stringResource(Res.string.shell_sample_one)
        else -> stringResource(Res.string.shell_sample_count, item.sampleCount)
    }
    Card(modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 16.dp), colors = panelColors()) {
        CardListGroup {
            item {
                BasicComponent(
                    title = title,
                    onClick = item.monitor,
                    endActions = {
                        Text(count, style = COUITheme.textStyles.bodyS, color = COUITheme.colorScheme.labelSecondary)
                    },
                    bottomAction = { item.trace(Modifier.fillMaxWidth().height(59.dp), "$title · $count") },
                )
            }
        }
    }
}

@Composable
internal fun ReadoutItem(item: Readout, modifier: Modifier = Modifier) {
    BasicComponent(
        title = localized(item.label),
        modifier = modifier,
        onClick = item.click,
        endActions = {
            Text(
                text = item.amount,
                style = COUITheme.textStyles.bodyS,
                color = if (item.alert) COUITheme.colorScheme.error else COUITheme.colorScheme.labelSecondary,
            )
        },
        bottomAction = {
            LinearProgressIndicator(modifier = Modifier.fillMaxWidth(), progress = item.fraction.coerceIn(0f, 1f))
        },
    )
}
