package com.mess1on.socfreqcap

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.material3.Text
import com.kyant.backdrop.Backdrop
import com.kyant.backdrop.drawBackdrop
import com.kyant.backdrop.effects.blur
import com.kyant.backdrop.effects.lens
import com.kyant.backdrop.effects.vibrancy

/**
 * miuix × Liquid Glass 的设计令牌与基础组件。
 *
 * 颜色与 WebUI 的 tokens.css 一一对应；玻璃只用于顶栏、卡片、Sheet、遮罩，
 * 内容区保持不透明（和网页端同一套规则）。
 */
object Miuix {

    // 浅色
    val BgLight = Color(0xFFF2F2F7)
    val SurfaceLight = Color(0xFFFFFFFF)
    val TextLight = Color(0xE0000000)
    val Text2Light = Color(0x94000000)
    val LineLight = Color(0x14000000)
    val AccentLight = Color(0xFF0066CC)
    val DangerLight = Color(0xFFD32F2F)
    val OkLight = Color(0xFF00A64B)
    val WarnLight = Color(0xFFE08A00)

    // 深色
    val BgDark = Color(0xFF000000)
    val SurfaceDark = Color(0xFF1C1C1E)
    val TextDark = Color(0xEBFFFFFF)
    val Text2Dark = Color(0x99FFFFFF)
    val LineDark = Color(0x1FFFFFFF)
    val AccentDark = Color(0xFF0A84FF)
    val DangerDark = Color(0xFFFF6B6F)
    val OkDark = Color(0xFF2FD07A)
    val WarnDark = Color(0xFFF0B23C)

    fun bg(dark: Boolean) = if (dark) BgDark else BgLight
    fun surface(dark: Boolean) = if (dark) SurfaceDark else SurfaceLight
    fun text(dark: Boolean) = if (dark) TextDark else TextLight
    fun text2(dark: Boolean) = if (dark) Text2Dark else Text2Light
    fun line(dark: Boolean) = if (dark) LineDark else LineLight
    fun accent(dark: Boolean) = if (dark) AccentDark else AccentLight
    fun danger(dark: Boolean) = if (dark) DangerDark else DangerLight
    fun ok(dark: Boolean) = if (dark) OkDark else OkLight
    fun warn(dark: Boolean) = if (dark) WarnDark else WarnLight
}

/** 玻璃面板：顶栏、卡片、Sheet、遮罩都用它，只是圆角和透明度不同。 */
@Composable
fun GlassPanel(
    backdrop: Backdrop,
    dark: Boolean,
    modifier: Modifier = Modifier,
    radius: Int = 20,
    alpha: Float = 0.42f,
    contentPadding: Int = 16,
    content: @Composable ColumnScope.() -> Unit
) {
    val shape = RoundedCornerShape(radius.dp)
    val base = if (dark) Color(0xFF1C1C1E) else Color(0xFFFFFFFF)
    Column(
        modifier
            .clip(shape)
            .drawBackdrop(
                backdrop = backdrop,
                shape = { shape },
                effects = {
                    vibrancy()
                    blur(6.dp.toPx())
                    lens(
                        refractionHeight = 12.dp.toPx(),
                        refractionAmount = 24.dp.toPx()
                    )
                }
            )
            .background(base.copy(alpha = if (dark) alpha + 0.12f else alpha))
            .border(1.dp, Miuix.line(dark), shape)
            .padding(contentPadding.dp),
        content = content
    )
}

@Composable
fun GlassIconButton(
    text: String,
    dark: Boolean,
    backdrop: Backdrop,
    onClick: () -> Unit
) {
    val shape = RoundedCornerShape(percent = 50)
    Box(
        Modifier
            .size(38.dp)
            .clip(shape)
            .drawBackdrop(
                backdrop = backdrop,
                shape = { shape },
                effects = {
                    vibrancy()
                    blur(4.dp.toPx())
                    lens(
                        refractionHeight = 8.dp.toPx(),
                        refractionAmount = 16.dp.toPx()
                    )
                }
            )
            .background(
                if (dark) Color(0x40FFFFFF) else Color(0x40FFFFFF)
            )
            .border(1.dp, Miuix.line(dark), shape)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center
    ) {
        Text(text, color = Miuix.text2(dark), fontSize = 17.sp)
    }
}

@Composable
fun MiuixButton(
    text: String,
    dark: Boolean,
    primary: Boolean = false,
    danger: Boolean = false,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val shape = RoundedCornerShape(12.dp)
    val bgColor = when {
        danger -> Miuix.danger(dark)
        primary -> Miuix.accent(dark)
        else -> if (dark) Color(0x22FFFFFF) else Color(0x0F000000)
    }
    val fg = when {
        danger || primary -> Color.White
        else -> Miuix.text(dark)
    }
    Box(
        modifier
            .height(44.dp)
            .clip(shape)
            .background(bgColor)
            .clickable(onClick = onClick)
            .padding(horizontal = 18.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(text, color = fg, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    }
}

/** 遮罩里的进度条 + 状态点。 */
@Composable
fun StatusDot(color: Color, size: Int = 8) {
    Box(
        Modifier
            .size(size.dp)
            .clip(CircleShape)
            .background(color)
    )
}

@Composable
fun TinyProgress(dark: Boolean) {
    CircularProgressIndicator(
        modifier = Modifier.size(28.dp),
        color = Miuix.accent(dark),
        strokeWidth = 2.5.dp
    )
}

/** 列表行：标题 + 副标题 + 右侧值。 */
@Composable
fun MiuixRow(
    title: String,
    subtitle: String?,
    dark: Boolean,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null
) {
    Row(
        Modifier
            .fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, color = Miuix.text(dark), fontSize = 15.sp, fontWeight = FontWeight.Medium)
            if (!subtitle.isNullOrEmpty()) {
                Spacer(Modifier.height(2.dp))
                Text(subtitle, color = Miuix.text2(dark), fontSize = 12.sp)
            }
        }
        if (trailing != null) {
            Spacer(Modifier.width(12.dp))
            trailing()
        }
    }
}

/** 分隔线（最后一行不画）。 */
@Composable
fun RowDivider(dark: Boolean) {
    Box(
        Modifier
            .fillMaxWidth()
            .height(1.dp)
            .background(Miuix.line(dark))
    )
}

/** 加载中的骨架块（首屏用）。 */
@Composable
fun Skeleton(dark: Boolean, width: Int = 120, height: Int = 14) {
    Box(
        Modifier
            .width(width.dp)
            .height(height.dp)
            .alpha(0.5f)
            .clip(RoundedCornerShape(7.dp))
            .background(Miuix.line(dark))
    )
}

/** 全屏遮罩：半透明底 + 居中玻璃卡片。 */
@Composable
fun OverlayScrim(dark: Boolean, content: @Composable () -> Unit) {
    Box(
        Modifier
            .fillMaxSize()
            .background(
                if (dark) Color(0xF2000000) else Color(0xF2F7F7F9)
            ),
        contentAlignment = Alignment.Center
    ) {
        content()
    }
}

/** 简单的横向占位。 */
@Composable
fun Gap(w: Int = 0, h: Int = 0) {
    Spacer(Modifier.width(w.dp).height(h.dp))
}

/**
 * 静态装饰背景：给玻璃提供可折射的颜色。
 * 这里不要放任何会动的元素 —— 它被 layerBackdrop 采样，动了玻璃就会跟着重绘。
 */
@Composable
fun DecorativeBackground(dark: Boolean) {
    Canvas(Modifier.fillMaxSize()) {
        drawRect(
            Brush.verticalGradient(
                listOf(
                    if (dark) Color(0xFF0B1120) else Color(0xFFF0F5FF),
                    if (dark) Color(0xFF000000) else Color(0xFFF7F7F9)
                )
            )
        )
        val base = size.minDimension
        val c1 = Offset(size.width * 0.18f, size.height * 0.08f)
        drawCircle(
            brush = Brush.radialGradient(
                0f to (if (dark) Color(0x55007AFF) else Color(0x6693C5FD)),
                0.55f to (if (dark) Color(0x33007AFF) else Color(0x3393C5FD)),
                1f to Color.Transparent,
                center = c1,
                radius = base * 0.9f
            ),
            radius = base * 0.9f,
            center = c1
        )
        val c2 = Offset(size.width * 0.92f, size.height * 0.82f)
        drawCircle(
            brush = Brush.radialGradient(
                0f to (if (dark) Color(0x44A855F7) else Color(0x55C4B5FD)),
                1f to Color.Transparent,
                center = c2,
                radius = base * 0.85f
            ),
            radius = base * 0.85f,
            center = c2
        )
    }
}
