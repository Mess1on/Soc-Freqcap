# WebView 通过 @JavascriptInterface 反射调用，名字不能改
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
-keep class com.mess1on.socfreqcap.Bridge { *; }

# WebView 里 addJavascriptInterface 挂的对象，类名也保留一份便于排查
-keep class com.mess1on.socfreqcap.AssetClient { *; }

# Compose 运行时自带的 consumer rules 已覆盖大部分，这里只关掉无关告警
-dontwarn org.jetbrains.annotations.**

# 新版 UI 在 onAttachedToWindow / setOnReadyForComposition 阶段崩溃：
# Compose 运行时里有反射与方法名依赖，R8 裁剪后直接抛异常。
-keep class androidx.compose.runtime.** { *; }
-keep class androidx.compose.ui.platform.** { *; }
-keep class androidx.compose.ui.node.** { *; }
