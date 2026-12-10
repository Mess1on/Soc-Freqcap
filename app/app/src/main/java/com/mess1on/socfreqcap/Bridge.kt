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

    private val callback = Regex("cb_[a-z0-9]{1,48}")
    private val packageName = Regex("[A-Za-z0-9_]+(?:\\.[A-Za-z0-9_]+)+")
    private val sampling = java.util.concurrent.atomic.AtomicBoolean()

    @JavascriptInterface
    fun cloudAsync(action: String?, payload: String?, cbId: String?) {
        if (action == null || payload == null || cbId == null || !callback.matches(cbId)) return
        SocCloud.submit(activity, action, payload) { replyJson(cbId, it) }
    }

    /** Only the explicitly selected installed app is handed to the foreground sampler. */
    @JavascriptInterface
    fun workloadAsync(pkg: String?, cbId: String?) {
        if (cbId == null || !callback.matches(cbId)) return
        val root = moduleRoot()
        if (pkg == null || pkg.length > 160 || !packageName.matches(pkg) || root !in ModuleBackend.moduleRoots) {
            reply(cbId, 2, "", "BAD_TARGET")
            return
        }
        val installed = try {
            @Suppress("DEPRECATION")
            activity.packageManager.getApplicationInfo(pkg, 0).enabled
        } catch (_: Exception) { false }
        if (!installed) { reply(cbId, 78, "", "BAD_TARGET"); return }
        if (!sampling.compareAndSet(false, true)) { reply(cbId, 80, "", "SAMPLE_BUSY"); return }
        val script = "$root/scripts/ai_workload.sh"
        RootShell.exec("[ -f '$script' ] || exit 78; exec /system/bin/sh '$script' '$pkg'", 20000) { r ->
            sampling.set(false)
            reply(cbId, if (r.timeout) -1 else r.code, r.out.orEmpty(), "")
        }
    }

    /** Sample the main process of the locally chosen app, not an arbitrary shell command. */
    @JavascriptInterface
    fun fpsAsync(pkg: String?, cbId: String?) {
        if (cbId == null || !callback.matches(cbId)) return
        val root = moduleRoot()
        if (pkg == null || pkg.length > 160 || !packageName.matches(pkg) || root !in ModuleBackend.moduleRoots) {
            reply(cbId, 2, "", "BAD_TARGET")
            return
        }
        if (!sampling.compareAndSet(false, true)) {
            reply(cbId, 2, "", "SAMPLE_BUSY")
            return
        }
        val script = "$root/scripts/fps_probe.sh"
        val cmd = "[ -f '$script' ] && [ -x '$root/ktufps' ] || exit 78; " +
            "/system/bin/sleep 5; pid=\$(/system/bin/pidof -s '$pkg') || exit 79; " +
            "exec /system/bin/sh '$script' \"\$pid\""
        RootShell.exec(cmd, 17000) { r ->
            sampling.set(false)
            reply(cbId, if (r.timeout) -1 else r.code, r.out.orEmpty(), "")
        }
    }

    private fun reply(cbId: String, code: Int, out: String, err: String) {
        replyJson(cbId, JSONObject().put("code", code).put("stdout", out).put("stderr", err))
    }

    private fun replyJson(cbId: String, json: JSONObject) {
        val key = JSONObject.quote("__sfcb_$cbId")
        val data = JSONObject.quote(json.toString()).replace("\u2028", "\\u2028").replace("\u2029", "\\u2029")
        ui.post {
            if (!activity.isDestroyed && webView.url?.startsWith(AssetClient.HOME + "?") == true) {
                webView.evaluateJavascript("if (window[$key]) window[$key]($data)", null)
            }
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
