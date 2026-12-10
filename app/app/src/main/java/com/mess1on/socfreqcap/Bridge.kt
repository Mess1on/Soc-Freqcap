package com.mess1on.socfreqcap

import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.webkit.JavascriptInterface
import android.webkit.WebView
import org.json.JSONObject

/** Native adapter for the same WebUI root API used by module managers. */
class Bridge(private val webView: WebView, private val activity: MainActivity) {
    private val ui = Handler(Looper.getMainLooper())

    @JavascriptInterface
    fun setDark(dark: Int) = activity.fromWebDark(dark != 0)

    @JavascriptInterface
    fun setTab(tab: String) = activity.fromWebTab(tab)

    @JavascriptInterface
    fun setStatus(label: String, kind: String) = activity.fromWebStatus(label, kind)

    @JavascriptInterface
    fun moduleRoot(): String = activity.moduleRoot()

    @JavascriptInterface
    fun moduleApi(): String = activity.moduleApi()

    @JavascriptInterface
    fun isDemo(): Boolean = moduleRoot().isEmpty()

    @JavascriptInterface
    fun execAsync(cmd: String?, cbId: String?) {
        if (cmd == null || cbId == null || !Regex("cb_[a-z0-9]{1,48}").matches(cbId)) return
        if (isDemo()) {
            reply(cbId, -1, "", "E/NO_MODULE")
            return
        }
        RootShell.exec(cmd, 10000) { r ->
            reply(cbId, if (r.timeout) -1 else r.code, r.out.orEmpty(),
                if (r.timeout) "执行超时" else r.err.orEmpty())
        }
    }

    private fun reply(cbId: String, code: Int, out: String, err: String) {
        val json = JSONObject().put("code", code).put("stdout", out).put("stderr", err).toString()
        val key = JSONObject.quote("__sfcb_$cbId")
        val data = JSONObject.quote(json)
        ui.post {
            if (!activity.isDestroyed) webView.evaluateJavascript("if (window[$key]) window[$key]($data)", null)
        }
    }

    /** 本机已安装的第三方应用：pkg\t名称，一行一个。 */
    @JavascriptInterface
    fun apps(): String {
        return try {
            val pm = webView.context.packageManager
            pm.getInstalledApplications(0)
                .filter { (it.flags and android.content.pm.ApplicationInfo.FLAG_SYSTEM) == 0 }
                .map { it.packageName + "\t" + pm.getApplicationLabel(it).toString().replace(Regex("[\\t\\r\\n]+"), " ") }
                .sorted()
                .joinToString("\n")
        } catch (e: Throwable) {
            ""
        }
    }

    /** 应用图标：模块没装时 WebUI 也能显示真实图标。 */
    @JavascriptInterface
    fun iconOf(pkg: String?): String {
        if (pkg.isNullOrEmpty()) return ""
        return try {
            val ctx = webView.context
            val d = ctx.packageManager.getApplicationIcon(pkg)
            val w = d.intrinsicWidth.coerceAtLeast(1)
            val h = d.intrinsicHeight.coerceAtLeast(1)
            val bmp = android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888)
            val c = android.graphics.Canvas(bmp)
            d.setBounds(0, 0, w, h)
            d.draw(c)
            val out = java.io.ByteArrayOutputStream()
            bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 90, out)
            bmp.recycle()
            "data:image/png;base64," + android.util.Base64.encodeToString(
                out.toByteArray(), android.util.Base64.NO_WRAP
            )
        } catch (e: Throwable) {
            ""
        }
    }

    /** 无障碍服务是否已启用（关于页那一行用）。 */
    @JavascriptInterface
    fun accEnabled(): Boolean {
        return try {
            GameWatchService.enabled(webView.context)
        } catch (e: Throwable) {
            false
        }
    }

    /** 直接跳到系统的无障碍页面。 */
    @JavascriptInterface
    fun openAccSettings() {
        try {
            val i = Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            webView.context.startActivity(i)
        } catch (ignored: Throwable) {
        }
    }
}
