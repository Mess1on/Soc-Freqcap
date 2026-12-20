# Soc智能限频 · Android 控制端

这是 Kotlin 原生客户端，通过已安装模块的 `api.sh` 读取状态和保存设置。安装 APK 不会安装或更新守护。完整的状态、分类和性能画像调节需要配套的模块脚本与重新编译的 `socfreqd`；旧模块缺少相应接口时，不能通过更新 App 单独启用。

「应用」页从本机加载应用名称与图标。未连接模块时可以只读浏览、搜索和刷新；连接后才能编辑场景和白名单。图标异步读取，无法获取时显示首字符，不上传应用图标。

## 动效强度

「设置 → 外观 → 动效强度」可选轻柔、均衡（默认）和灵动。点选后当页预览，无需重启。继续尊重旧版的动效开关和系统动画设置。

- 底栏改为一颗可拖动的玻璃胶囊，轻微拉伸后收回；连续点击从当前帧转向，不超出目标。文字和图标保持原位。
- 均衡档下，切换标签时内容沿切换方向移动 6dp，详情页进退 11dp，面板上滑 18dp。界面标题、壁纸和底栏不跟着页面上下移动。刷新按钮使用四分之一圈的短反馈。
- 保留上一版的滚动惯性隔离和首帧位置恢复。轮询与普通刷新不重新播放导航转场。

## 原生界面

「设置 → 外观」可切换两套独立渲染器。液态玻璃使用 Android Views 与原生硬件图层；COUI 17 使用 `:couiui`、`COUITheme`、`NavDisplay`、`Scaffold`、官方分组控件、联动搜索和弹层，依赖 [suqi8/coui 2.3.0](https://github.com/suqi8/coui)。业务状态和配置授权共用。Android 13 以下、低内存或不支持运行时着色器时回退到不透明材质。中英文资源位于 `couiui/src/commonMain/composeResources/`。外部信息和动态业务文案可能保留原语言。

不载入 HTML，不需要 WebView 或 JavaScript 桥。旧版模块目录中的 `webroot/api.sh` 只是一个兼容的后端路径。项目级界面约定见 [AGENTS.md](../AGENTS.md)。

| 方形 | 圆形 |
|:--:|:--:|
| <img src="artwork/C3-Soc-square.svg" width="104" alt="Soc 方形图标"> | <img src="artwork/C3-Soc-round.svg" width="104" alt="Soc 圆形图标"> |

## 试用

- 默认构建的应用包名是 `com.mess1on.socfreqcap`，启动时会尝试连接已安装的模块。未连接时不能写入配置。独立测试包保留原有应用 ID 和本地设置，首次进入只读预览，点击刷新并确认后才申请 Root。连接失败时显示错误，打开 App 不会直接启动或恢复守护。
- 连接后两个客户端操作的是**同一份模块配置**。请避免并发修改；卸载预览版不会撤销已写入的参数。「设置 → 守护与配置」支持导出手动参数，不含各类独立名单和 AI 覆盖。预览版的无障碍服务禁用，避免两个服务同时工作。
- 「概览」显示实时最高核频率、最近 40 个有效样本和各域上限的节点读回。上限不是实时频率。支持浅色、深色、三种强调色和关闭玻璃效果。
- 底部四页为首页、功能、应用、关于。R3 下由「功能 → 调度模式」选择策略；超限只降、不抬升，CPU Min、WALT 和调速器由系统管理。FAS 仅观察帧率，不显示旧线程分配或内核调优入口。旧守护的可见能力与 R3 不同。主题入口为「关于 → 主题设置」。
- AI 调节免登录，沿用安装随机标识，每天 3 次有效建议，北京时间零点重置。采样、发送前核对和写入确认是独立操作。底层仍由已安装的模块负责调度；APK 不包含安装器、守护或 OTA。

## 自定义背景

进入「设置 → 自定义背景」或「外观 → 自定义背景」，通过系统选择器打开本机图片。选择「页面背景」「仅首页主卡」或「页面和首页主卡」，调节图片不透明度、模糊、卡片不透明度及取景位置。松开滑杆更新预览，点「应用背景」保存。返回可放弃更改；「恢复默认背景」只清除本应用内的副本。

选图不要求 Root、全盘存储或相册权限，预览模式同样可用。图片限 32 MiB，按设备内存缩放后存入应用私有、不参与备份的目录，不上传给 AI，不改动相册原图或系统壁纸。动态图片只取静态画面。主卡文字保留深色衬底；液态玻璃开启时底栏采样本应用的背景与滚动内容。

## 构建

当前工程使用 JDK 21、Android SDK 37、Build Tools 36/37、Gradle 9.6.1、AGP 9.3.1、Kotlin 2.4.10 与 Compose Multiplatform 1.11.1。无需 NDK。在当前目录执行（Windows 用 `gradlew.bat`）：

```sh
# 正式包名，不指定 socPreview
sh gradlew --no-daemon :app:testDebugUnitTest :app:exportApk
# 可选：生成可与正式包共存的同渠道测试版
sh gradlew --no-daemon -PsocPreview=true :app:testDebugUnitTest :app:exportApk
```

`:app:exportApk` 向仓库根目录导出 `Soc-Freqcap-<versionCode>.apk`。正式构建从本地 `keystore.properties` 读取既有签名设置，缺失时导出 `-unsigned.apk`，不能直接安装。独立测试包导出为 `-preview.apk`，使用构建环境的测试证书。仅同包名、同签名的版本可以直接覆盖升级。请勿提交签名材料。可用 `-PsocApiBase=` 禁用云服务。

发布前检查 `apksigner verify --verbose --print-certs`、`zipalign -c 4` 和 `aapt2 dump badging`。

## 桌面图标

此版使用 C3 芯片与手工轮廓字样 **Soc**（`#1559DA` / `#FFFFFF`）。`artwork/` 中的两张 SVG 是源稿；五档 PNG、自适应前景/背景、单色层已提交，正常编译不需要重新绘制。需要重新导出资源时，在 Windows 构建机执行：

```powershell
powershell.exe -NoProfile -STA -File .\tools\Render-SocIcon.ps1
```

旧系统使用方形和圆形位图。Android 8+ 由桌面选择遮罩，Android 13+ 可使用主题单色层。旧网页和网页测试不再是本客户端的构建输入或验收依据。

Copyright © 2026 梦笙 Mess1on & Ktwo。许可沿用 [LICENSE](../LICENSE) 及 [NOTICE.md](../NOTICE.md)。
