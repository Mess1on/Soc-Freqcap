package com.mess1on.socfreqcap

import android.content.Context
import android.content.Intent
import android.content.res.AssetManager
import android.net.Uri
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import java.io.ByteArrayInputStream
import java.io.IOException

/**
 * 把 APK 里的 WebUI 以 https://appassets.local/ 的形式提供给 WebView。
 *
 * 为什么不用 file://：file:// 源下 localStorage 默认被禁用，而 WebUI 用它存主题；
 * 现代 WebView 对 file:// 的 XHR/模块加载限制也越来越多。用假 https 源，
 * 页面看到的是正常同源环境，行为与管理器里的 WebUI 一致。
 */
class AssetClient(private val ctx: Context) : WebViewClient() {

    companion object {
        const val ORIGIN = "https://appassets.local"
        const val HOME = "$ORIGIN/webroot/index.html"
    }

    override fun shouldInterceptRequest(
        view: WebView,
        request: WebResourceRequest
    ): WebResourceResponse? {
        val u = request.url
        // 图标通过模块/PackageManager 返回的 data:image URL 渲染，不走网络。
        if (!request.isForMainFrame && u.scheme == "data" && u.schemeSpecificPart.startsWith("image/")) return null
        if (u.scheme != "https" || u.host != "appassets.local" || (u.port != -1 && u.port != 443)) return notFound()
        val path = u.path ?: return notFound()
        if (!path.startsWith("/webroot/") || path.split('/').any { it == ".." }) return notFound()
        if (request.isForMainFrame && path != "/webroot/index.html") return notFound()
        return try {
            val input = ctx.assets.open(path.removePrefix("/"), AssetManager.ACCESS_STREAMING)
            val encoding = if (path.endsWith(".html") || path.endsWith(".js") || path.endsWith(".css")) "utf-8" else null
            WebResourceResponse(mimeOf(path), encoding, input).apply {
                if (path.endsWith(".html")) responseHeaders = mapOf(
                    "Cache-Control" to "no-store",
                    "Content-Security-Policy" to "default-src 'none'; script-src 'self' 'unsafe-inline'; " +
                        "style-src 'self' 'unsafe-inline'; img-src 'self' data:; " +
                        "connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'; " +
                        "frame-ancestors 'none'"
                )
            }
        } catch (_: IOException) {
            notFound()
        }
    }

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean =
        if (request.isForMainFrame) openOutside(request.url) else true

    @Deprecated("Deprecated in Java")
    @Suppress("DEPRECATION")
    override fun shouldOverrideUrlLoading(view: WebView, url: String): Boolean =
        openOutside(Uri.parse(url))

    /**
     * 外链交给系统浏览器；带本地桥的 WebView 只装载打包资源，账号网络调用由原生 Transport 发出。
     */
    private fun openOutside(u: Uri?): Boolean {
        if (u == null) return true
        val scheme = (u.scheme ?: "").lowercase()
        if (scheme == "https" && u.host == "appassets.local") return false
        if (scheme == "http" || scheme == "https" || scheme == "mailto" || scheme == "tel") {
            try {
                val i = Intent(Intent.ACTION_VIEW, u)
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                ctx.startActivity(i)
            } catch (ignored: Exception) {
                // 没有浏览器 / 没有处理该 scheme 的应用：什么都不做
            }
        }
        return true
    }

    private fun notFound(): WebResourceResponse = WebResourceResponse(
        "text/plain", "utf-8", 404, "Not Found", emptyMap(),
        ByteArrayInputStream("not found".toByteArray())
    )

    private fun mimeOf(path: String): String {
        val p = path.lowercase()
        return when {
            p.endsWith(".html") || p.endsWith(".htm") -> "text/html"
            p.endsWith(".js") -> "application/javascript"
            p.endsWith(".css") -> "text/css"
            p.endsWith(".png") -> "image/png"
            p.endsWith(".jpg") || p.endsWith(".jpeg") -> "image/jpeg"
            p.endsWith(".webp") -> "image/webp"
            p.endsWith(".svg") -> "image/svg+xml"
            p.endsWith(".json") -> "application/json"
            else -> "application/octet-stream"
        }
    }
}
