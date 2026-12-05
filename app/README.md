# Soc 智能限频 · Android App

从 V2.5 Beta5 开始，App 是**已刷入模块的控制界面**，不是第二份守护。安装模块、开机看护、停用与卸载由模块管理器负责；装 APK 不会更新守护，不会改管理器的启用状态，也不会写开机脚本。

| 项目 | 管理器 WebUI | App |
| --- | --- | --- |
| 页面 | 模块包的 `webroot/index.html` | 构建时使用同一个 `webroot/index.html` |
| 后端 | 已安装模块的 `webroot/api.sh` | 同一个 `api.sh`，通过 root 桥调用 |
| 状态、配置、应用场景和深睡 | `/data/adb/soc_freqcap` | 同一份数据，刷新可读到另一端的改动 |
| 主题与外壳 | 跟随管理器 WebView | App 内独立保存外观，使用原生顶栏/导航 |
| 前台识别 | 显示守护报告的来源 | 另外提供 Android 无障碍入口，可选地向任一端共用的守护提供包名 |

未刷入模块时，App 只显示演示数据，不运行设置命令。模块明明存在却连接失败时显示错误，不伪装成演示。停用、待删除、暂停和安全模式不会在打开 App 时被解除。刷入/更新模块后，按 App 顶栏的刷新重新检查。

## 从源码构建

JDK 17+，Android SDK platform 37，使用仓库的 Gradle Wrapper：

```sh
cd app
./gradlew :app:assembleRelease
# 或打包并按名称导出到仓库根目录
./gradlew :app:exportApk
```

Windows 可用 `gradlew.bat`。默认直接以仓库根目录为模块源码；CI 或拆开维护时可用 `-PmoduleDir=/path/to/module`。`:app:syncWebUi` 只打入页面与其静态图片，并检查所需资源存在。App 构建不需要 PowerShell、NDK 或先编译守护。模块 ZIP 发布规则另见仓库说明。

正式发版请用既有项目签名（`app/keystore.properties`，不要提交到仓库）；未配置时 release 构建用 debug 证书，只适合测试，不能覆盖不同证书的现有 APK。`exportApk` 默认同名会覆盖旧输出，验证时建议直接使用 `app/app/build/outputs/apk/release/` 的生成物。

## 核验

在仓库根目录运行：

```sh
node src/test_ui_parity.js
python3 src/test_parity_api.py
python3 src/test_apk_parity.py app/app/build/outputs/apk/release/app-release.apk
```

升级时应配对使用同一次构建的模块 ZIP 和 APK：页面相同，新增的后端接口也必须来自同一个版本。模块配置文件和应用场景不会被 APK 覆盖。
