package com.mess1on.socfreqcap

import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.sign
import kotlin.math.sin

/**
 * 连续曲率圆角（超椭圆，n=4）。
 *
 * 与 RoundedCornerShape 的差别在接点：圆弧的曲率会从 0 跳到 1/R，
 * 这里曲率从 0 连续升到峰值，和 Android 控件、WebUI 的 corner-shape:squircle 对齐。
 */
class SquircleShape(
    private val radius: Dp,
    private val topLeft: Boolean = true,
    private val topRight: Boolean = true,
    private val bottomRight: Boolean = true,
    private val bottomLeft: Boolean = true,
    private val exponent: Float = 4f
) : Shape {

    override fun createOutline(
        size: Size,
        layoutDirection: LayoutDirection,
        density: Density
    ): Outline {
        val r = with(density) { radius.toPx() }
            .coerceIn(0f, minOf(size.width, size.height) / 2f)
        val path = Path().apply { build(size.width, size.height, r) }
        return Outline.Generic(path)
    }

    private fun Path.build(w: Float, h: Float, r: Float) {
        fun edge(x: Float, y: Float) {
            if (isEmpty) moveTo(x, y) else lineTo(x, y)
        }

        fun corner(cx: Float, cy: Float, from: Float, to: Float) {
            val steps = 20
            for (i in 0..steps) {
                val a = Math.toRadians((from + (to - from) * i / steps).toDouble())
                val c = cos(a).toFloat()
                val s = sin(a).toFloat()
                val x = cx + r * sign(c) * abs(c).pow(2f / exponent)
                val y = cy + r * sign(s) * abs(s).pow(2f / exponent)
                lineTo(x, y)
            }
        }

        edge(if (topLeft) r else 0f, 0f)
        edge(w - if (topRight) r else 0f, 0f)
        if (topRight) corner(w - r, r, -90f, 0f)
        edge(w, h - if (bottomRight) r else 0f)
        if (bottomRight) corner(w - r, h - r, 0f, 90f)
        edge(if (bottomLeft) r else 0f, h)
        if (bottomLeft) corner(r, h - r, 90f, 180f)
        edge(0f, if (topLeft) r else 0f)
        if (topLeft) corner(r, r, 180f, 270f)
        close()
    }

    private fun Float.pow(p: Float): Float = this.toDouble().pow(p.toDouble()).toFloat()
}
