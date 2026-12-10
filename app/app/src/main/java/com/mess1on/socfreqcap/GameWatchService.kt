package com.mess1on.socfreqcap

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.content.Context
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityWindowInfo
import android.view.inputmethod.InputMethodManager
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.util.Locale

/**
 * 游戏识别：把「当前前台是谁」告诉守护。
 *
 * 无障碍的 TYPE_WINDOW_STATE_CHANGED / TYPE_WINDOWS_CHANGED 带的是系统认的窗口包名，
 * 比 top-app cpuset 和 dumpsys 可靠；不读窗口内容（canRetrieveWindowContent=false）。
 *
 * 通信方式：写自己 files 目录下的 fg_acc（一行包名），守护以 root 读、按 mtime 判新鲜；
 * 每 20 秒刷一次 mtime 当心跳。服务被关后文件不再更新，守护自动回退原有探测。
 */
class GameWatchService : AccessibilityService() {

    companion object {
        /** 与 socfreqd.c 的 FG_ACC_FILE 最后一段必须一致。 */
        const val FILE_NAME = "fg_acc"
        private const val HEARTBEAT_MS = 20_000L
        private const val TAG = "sf-acc"

        /** 服务是否已在系统里启用。 */
        @JvmStatic
        fun enabled(c: Context): Boolean {
            return try {
                val am = c.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager
                    ?: return false
                val list = am.getEnabledAccessibilityServiceList(
                    AccessibilityServiceInfo.FEEDBACK_ALL_MASK
                ) ?: return false
                list.any { i ->
                    i.resolveInfo?.serviceInfo?.packageName == c.packageName
                }
            } catch (e: Exception) {
                false
            }
        }

        /** 最近一次写出去的包名（没写过返回空串）。 */
        @JvmStatic
        fun lastPkg(c: Context): String {
            return try {
                val f = File(c.filesDir, FILE_NAME)
                if (!f.exists()) return ""
                val input = FileInputStream(f)
                val b = ByteArray(128)
                val n = input.read(b)
                input.close()
                if (n <= 0) return ""
                val s = String(b, 0, n, Charsets.UTF_8).trim()
                val nl = s.indexOf('\n')
                if (nl >= 0) s.substring(0, nl) else s
            } catch (e: Exception) {
                ""
            }
        }
    }

    private val ui = Handler(Looper.getMainLooper())
    private var lastPkg: String? = null
    private var lastEvalMs = -300L
    private var trailingQueued = false
    private val trailing = Runnable {
        trailingQueued = false
        if (interactive()) {
            lastEvalMs = android.os.SystemClock.uptimeMillis()
            mainAppFromWindows()?.let { write(it, false) }
        }
    }

    /** 这些包频繁触发窗口事件却不是「前台应用」，推了会盖掉真实前台。 */
    private val ignore = HashSet<String>()
    private var power: PowerManager? = null

    private val heartbeat = object : Runnable {
        override fun run() {
            if (interactive()) {
                // 先重新枚举窗口：切换瞬间的事件可能被系统丢掉
                val cur = mainAppFromWindows()
                if (cur != null) write(cur, true)
            }
            ui.postDelayed(this, HEARTBEAT_MS)
        }
    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        ignore.add("com.android.systemui")
        ignore.add("com.oplus.systemui")
        ignore.add("com.coloros.systemui")
        ignore.add("android")
        ignore.add("com.android.incallui")
        ignore.add("com.android.phone")
        ignore.add("com.android.intentresolver")
        try {
            val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
            imm?.inputMethodList?.forEach { ignore.add(it.packageName) }
        } catch (ignored: Throwable) {
        }
        power = getSystemService(Context.POWER_SERVICE) as? PowerManager
        ui.removeCallbacks(heartbeat)
        ui.removeCallbacks(trailing)
        trailingQueued = false
        ui.post(heartbeat)
    }

    /**
     * 主应用 = 所有应用窗口里面积最大的那个。
     * 只看事件包名会被浮窗/对话框/输入法骗到；按面积选才是用户正在看的界面。
     */
    private fun mainAppFromWindows(): String? {
        val ws = try {
            windows
        } catch (t: Throwable) {
            return null
        } ?: return null

        var best: String? = null
        var bestArea = 0L
        for (w in ws) {
            if (w.type != AccessibilityWindowInfo.TYPE_APPLICATION) continue
            val root = w.root ?: continue
            val p = root.packageName ?: continue
            val pkg = p.toString()
            if (shouldIgnore(pkg)) continue
            val r = Rect()
            w.getBoundsInScreen(r)
            val area = r.width().toLong() * r.height()
            if (area > bestArea) {
                bestArea = area
                best = pkg
            }
        }
        return best
    }

    private fun shouldIgnore(pkg: String?): Boolean {
        if (pkg.isNullOrEmpty() || pkg.indexOf('.') < 0) return true
        if (pkg.contains("gamespace") || pkg.contains("gameassist")) return true
        return ignore.contains(pkg)
    }

    private fun interactive(): Boolean = try {
        power?.isInteractive ?: true
    } catch (t: Throwable) {
        true
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event == null) return
        val type = event.eventType
        if (type != AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED &&
            type != AccessibilityEvent.TYPE_WINDOWS_CHANGED
        ) return
        if (!interactive()) return
        val now = android.os.SystemClock.uptimeMillis()
        if (now - lastEvalMs < 300) {
            if (!trailingQueued) {
                trailingQueued = true
                ui.postDelayed(trailing, 300)
            }
            return
        }
        lastEvalMs = now
        var pkg = mainAppFromWindows()
        if (pkg == null) {
            val p = event.packageName ?: return
            if (shouldIgnore(p.toString())) return
            pkg = p.toString()
        }
        write(pkg, false)
    }

    override fun onInterrupt() {
        // 不需要反馈，也没有中断时的清理动作
    }

    override fun onDestroy() {
        ui.removeCallbacks(heartbeat)
        ui.removeCallbacks(trailing)
        File(filesDir, FILE_NAME).delete()
        super.onDestroy()
    }

    private fun write(pkg: String?, heartbeatOnly: Boolean) {
        if (pkg.isNullOrEmpty()) return
        if (!heartbeatOnly && pkg == lastPkg) return
        var out: FileOutputStream? = null
        try {
            // 先写临时文件再 rename：守护是另一个进程，直接截断重写会让它读到 0 字节
            val dir = filesDir
            val tmp = File(dir, "$FILE_NAME.tmp")
            out = FileOutputStream(tmp)
            out.write((pkg + "\n").toByteArray(Charsets.UTF_8))
            // Volatile hint, not persistent policy; atomic rename is sufficient.
            out.close()
            out = null
            if (!tmp.renameTo(File(dir, FILE_NAME))) {
                Log.w(TAG, "rename fg_acc 失败")
            } else {
                lastPkg = pkg
            }
        } catch (e: Exception) {
            Log.w(TAG, "写前台包名失败", e)
        } finally {
            try {
                out?.close()
            } catch (ignored: Exception) {
            }
        }
    }
}
