// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
@file:Suppress("DEPRECATION")
package com.mess1on.socfreqcap

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.drawable.Drawable
import android.os.Handler
import android.os.Looper
import android.util.LruCache
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import java.util.concurrent.Executors
import kotlin.math.min
import kotlin.math.roundToInt

/** Per Activity. The worker uses the application context only, never the root or network channels. */
internal class AppIcons(context: Context, lowRam: Boolean) {
    private val pm = context.applicationContext.packageManager
    private val handler = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor { job ->
        Thread(job, "Soc-Icons").apply { isDaemon = true }
    }
    private val icons = object : LruCache<IconKey, Bitmap>((if (lowRam) 2 else 6) * 1024 * 1024) {
        override fun sizeOf(key: IconKey, value: Bitmap) = value.allocationByteCount
    }
    private val requests = IconRequests<Bitmap>()
    private var launchers = emptyMap<String, ComponentName>()
    @Volatile private var closed = false
    @Volatile private var revision = 0L
    private var scan = 0L
    // 包名不变时，Compose 仍要在目录刷新后重新请求图标。
    val generation: Long get() = revision

    private fun invalidateImages() {
        revision++
        requests.reset()
        icons.evictAll()
    }

    fun clear() {
        scan++
        invalidateImages()
        launchers = emptyMap()
    }

    fun close() {
        closed = true
        clear()
        handler.removeCallbacksAndMessages(null)
        worker.shutdownNow()
    }

    fun scanLocal(done: (List<Pair<String, String>>) -> Unit) {
        if (closed) return
        val version = ++scan
        worker.execute {
            val found = linkedMapOf<String,ComponentName>()
            val list = mutableListOf<Pair<String,String>>()
            val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
            val resolved = runCatching { pm.queryIntentActivities(launcher, 0) }.getOrNull().orEmpty()
            for (r in resolved) {
                if (closed) return@execute
                val activity = r.activityInfo ?: continue
                val pkg = activity.packageName ?: continue
                if (pkg in found || !activity.enabled || !activity.applicationInfo.enabled) continue
                found[pkg] = ComponentName(pkg, activity.name)
                list.add(pkg to runCatching { r.loadLabel(pm).toString() }.getOrDefault(pkg))
            }
            // Some ROMs return an empty launcher query even for visible third-party apps.
            if (list.isEmpty()) {
                val apps = runCatching { pm.getInstalledApplications(0) }.getOrNull().orEmpty()
                for (a in apps) {
                    if (closed) return@execute
                    if (a.enabled && a.flags and ApplicationInfo.FLAG_SYSTEM == 0) {
                        list.add(a.packageName to runCatching { a.loadLabel(pm).toString() }.getOrDefault(a.packageName))
                    }
                }
            }
            val rows = localBookRows(list)
            handler.post {
                if (!closed && version == scan) {
                    invalidateImages()
                    launchers = found
                    done(rows)
                }
            }
        }
    }

    fun cached(key: IconKey): Bitmap? = icons.get(key)

    fun request(key: IconKey, done: (Bitmap?) -> Unit) {
        if (closed) return
        cached(key)?.let { done(it); return }
        if (!requests.join(key, done)) return
        val generation = requests.generation
        val rev = revision
        val activity = launchers[key.pkg]
        worker.execute {
            if (closed || revision != rev) return@execute
            val icon = load(key, activity)
            handler.post {
                if (closed || revision != rev) return@post
                if (icon != null) icons.put(key, icon)
                requests.complete(key, generation, icon)
            }
        }
    }

    private fun load(key: IconKey, entry: ComponentName?): Bitmap? {
        // Rasterise into a new software bitmap. Never share a mutable Drawable
        // between ImageViews, nor draw hardware bitmaps into the glass canvas.
        fun render(icon: Drawable?): Bitmap? {
            if (icon == null) return null
            val side = key.pixels
            val result = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
            val w = icon.intrinsicWidth.takeIf { it > 0 } ?: side
            val h = icon.intrinsicHeight.takeIf { it > 0 } ?: side
            val scale = min(side.toFloat() / w, side.toFloat() / h)
            val dx = ((side - w * scale) / 2f).roundToInt()
            val dy = ((side - h * scale) / 2f).roundToInt()
            icon.mutate().apply { setBounds(dx, dy, side - dx, side - dy); draw(Canvas(result)) }
            return result
        }
        if (entry != null) runCatching { render(pm.getActivityIcon(entry)) }.getOrNull()?.let { return it }
        runCatching { render(pm.getApplicationIcon(key.pkg)) }.getOrNull()?.let { return it }
        return runCatching {
            val launch = pm.getLaunchIntentForPackage(key.pkg)?.component ?: return@runCatching null
            render(pm.getActivityIcon(launch))
        }.getOrNull()
    }
}

/** The same package appears in scenes, filters and the sleep whitelist. */
internal fun MainActivity.bookIcon(pkg: String, title: String, selected: Boolean): View {
    val key = IconKey(pkg, dp(38).coerceIn(36, 160))
    val frame = FrameLayout(this).apply {
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
    }
    val fallback = label(iconFallback(title, pkg), 16, accent, true).apply {
        gravity = Gravity.CENTER
        maxLines = 1
        background = round(alphaOf(accent, if (dark) .20f else .09f), 12)
    }
    val image = object : ImageView(this) {
        private var pendingIcon = false
        private var failed = false
        init { scaleType = ScaleType.FIT_CENTER }

        override fun onDraw(canvas: Canvas) {
            super.onDraw(canvas)
            if (drawable != null || pendingIcon || failed || !isAttachedToWindow) return
            pendingIcon = true
            // Only request icons Android actually draws. Posting also avoids
            // changing the view tree during the software backdrop capture.
            post {
                if (!isAttachedToWindow || isDestroyed || isFinishing) {
                    pendingIcon = false
                } else {
                    appIcons.request(key) { result ->
                        pendingIcon = false
                        if (!isAttachedToWindow || isDestroyed || isFinishing) return@request
                        if (result == null) { failed = true; return@request }
                        setImageBitmap(result)
                        fallback.visibility = INVISIBLE
                        dock.changed()
                    }
                }
            }
        }
    }
    appIcons.cached(key)?.let { image.setImageBitmap(it); fallback.visibility = View.INVISIBLE }
    frame.addView(fallback, FrameLayout.LayoutParams(-1, -1))
    frame.addView(image, FrameLayout.LayoutParams(-1, -1))
    if (selected) {
        val badge = SymbolView(this, "check", Color.WHITE, 12).apply {
            background = round(accent, 10).also { it.setStroke(dp(1), surface) }
        }
        frame.addView(badge, FrameLayout.LayoutParams(dp(17), dp(17), Gravity.BOTTOM or Gravity.END))
    }
    return frame
}

internal class LocalBookState {
    var rows: List<Pair<String,String>>? = null
        private set
    var loading = false
        private set
    private var generation = 0L
    fun begin(): Boolean {
        if (loading) return false
        loading = true; generation++; return true
    }
    fun finish(value: List<Pair<String,String>>) { if (loading) { rows=value; loading=false } }
    fun clear() { generation++; rows=null; loading=false }
}
