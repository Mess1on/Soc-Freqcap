<div align="center">

# Soc智能限频

**按百分比给 CPU / GPU 封顶，进游戏自动交还系统**

[![License](https://img.shields.io/badge/License-PolyForm--Noncommercial--1.0.0-orange.svg)](LICENSE)
[![Version](https://img.shields.io/badge/Version-V2.6%20Beta5-2f6bff.svg)](CHANGELOG.md)
[![Platform](https://img.shields.io/badge/Platform-Android%20%C2%B7%20arm64--v8a-3ddc84.svg)](#安装)
[![Root](https://img.shields.io/badge/Root-KernelSU%20%7C%20Magisk%20%7C%20APatch-orange.svg)](#安装)

适用于 KernelSU / Magisk / APatch 的调频模块，附带深度睡眠与独立 Android 控制端。

最新测试版：[V2.6 Beta5（26005）](https://github.com/Mess1on/Soc-Freqcap/releases/tag/v2.6-beta5)

作者：梦笙Mess1on & Ktwo　·　[文档](#文档)　·　[配置](#配置)　·　[许可](#许可)

</div>

> 版本：V2.6 Beta5。本分支保留 Beta4 控制端和相应守护，供本次 GitHub 预发布使用。主线原生客户端与 OTA 不随本分支切换。

---

## 它做什么

- **平时限频**：按百分比封顶 CPU 各簇与 GPU，封顶值向下吸附到真实频点，绝不超过设定比例。
- **游戏默认放开**：识别到游戏、满血应用或开机满血时先撤掉日用限制。只有打开 [FAS](docs/fas.md) 且没有排除该游戏，才会在交权后自动识别帧档、评估是否试降一档 CPU 上限。
- **按设备能力适配**：按 `policy*` 和实际频率表分档，不写死核心编号；内置主流骁龙 / 天玑平台的省电、均衡落档参数。帧源、内核接口或保护信号不足时，FAS 不控制频率。
- **两种策略**：固定百分比封顶，或按六态负载自动给目标的智能调度。

## 核心特性

| 特性 | 说明 |
|---|---|
| 按簇自动分档 | 读每个 `policy*` 的频率表自动分档，不写死 CPU 编号；封顶值向下吸附到频点，绝不超过设定百分比 |
| 芯片预设 | 全新安装按对应 SoC 套用省电预设；可选省电 / 均衡；升级保留用户设置 |
| 禁止 GPU Boost | 默认关闭。固定封顶亮屏日用时撤销额外抬频请求，按驱动能力降低启动档和下限。低载复核被重置的控制，仍允许按需升频；不改温控、调速器和用户目标 |
| 超大核离线 | 常态关掉最高频簇；游戏、满血应用、开机满血窗口先拉回在线（最多 2.5 秒）再交还，熄屏保持离线；开机完成前不执行，退出 / 停用按账本还原 |
| 应用分类 | 视频 / 社交 / 阅读自动归类，可手动调整；每类可按 BIG / MID2 / MID / LITTLE 分别设 CPU 上限，GPU 0 = 跟随当前封顶。分类只收紧，不会抬高当前上限 |
| 智能调度 | 按六态负载、热样本和学习结果实时调整上限；可查看实际状态与采样 |
| 游戏与分应用放开 | `games.txt` 识别游戏，归还模块持有的上限与调优参数，保留厂商限制；`app_modes.conf` 支持 `full` / `keep` / 单独数值 |
| 日用内核调优 | 可选关闭、均衡、省电和自定义；只写当前系统支持的参数 |
| 自动线程分配 | 日常与游戏各自开关，默认关闭。按本机算力分档，结合线程执行、排队和逐核空闲选择可用范围。支持[按应用设置角色与延迟](docs/configuration.md#按应用偏好)。不绑单核，不接管主线程或音视频。智能模式暂停，FAS 控制会话优先 |
| [FAS 帧感调频](docs/fas.md) | 以 [Smart-FAS](https://github.com/kktwo2923-creator/Smart-FAS) 为主要上游，基于其控制机制优化。默认关闭。全局自动识别或手动选择 24–240 FPS；游戏列表可单独设置均帧和 1% Low，选择动态调频与自动换挡。只尝试单域相邻一档 CPU 上限，不改最低频、GPU 或刷新率 |
| 应用专属限频 | 在「应用」页点选单个应用，独立设置本机各 CPU 档与 GPU 上限。0 表示跟随原策略；恢复跟随不删除分类。仅日常固定限频生效 |
| 动态封顶 | 亮屏固定限频下可选。持续低载才进中档、静置档；触控、忙核反弹或到期直接退回基础上限。只收紧已确认由模块持有的上限，厂商更低时让位。默认关闭 |
| 辅助调速器 | 亮屏日用固定封顶可选整簇平均、最忙单核或 perf 事件。默认关闭，低载稳定后才浅收一个频点 |
| GPU 多后端 | 高通 KGSL、MTK Mali devfreq、天玑 `gpufreqv2 limit_table`，以及老 MTK 的 `gpufreq_opp_dump` + GED `custom_upbound_gpu_freq` |
| 深度睡眠 | 熄屏放电时有限推进原生 Doze，区分临近提醒与远期闹钟；确认空闲后按实际频表降一档，亮屏事件优先撤回 |
| 参数导入 / 导出 | 一键导出 `socfreq.conf`，粘贴导入；逐项校验、原子替换，失败不留半份配置 |

## 模块与 App

模块 ZIP 负责全部判频与限频逻辑；Android App 只是它的**控制端**，不内置第二份守护。

| | 模块版 | App |
|---|---|---|
| 限频、游戏识别、深睡 | `socfreqd` + `scripts/` | 调用已安装模块的同一份后端 |
| 界面 | 无管理器 WebUI | 独立 App 控制台 |
| 安装 / 卸载 | 模块管理器 | 由管理器负责，App 不代劳 |
| 数据 | `/data/adb/soc_freqcap` | 调用模块 API 读取、修改同一份配置 |

- **刷模块时自动安装配套 App**，不再等待音量键。包管理器未就绪会在开机后重试；没装模块时 App 只展示演示界面。
- 装全新的 APK **不会**更新模块核心；核心只随模块 ZIP 发布。
- 模块与 APK 建议使用同一版本，避免新页面调用旧后端不存在的接口。
- App 可选用 Android 无障碍入口，将前台包名提交给守护。

## 安装

需要 root（KernelSU / Magisk / APatch）。禁止 GPU Boost 和 perf 采样是否可用，以内核实际提供的节点或计数器为准。

| 管理器 | 安装 |
|---|---|
| KernelSU / SukiSU Ultra | 模块页「从本地安装」选 zip；SukiSU ≥ v4.2.1-r2 可热安装。KernelSU 稳定版 3.3.1 尚未包含热安装，需重启或等后续正式版 |
| Magisk | 模块页「从本地安装」选 zip，重启生效 |
| APatch | 模块页安装到 `/data/adb/ap/modules`，重启生效 |

升级保留 `/data/adb/soc_freqcap` 内的用户封顶与调优选择；从 Beta8 / Beta8 Fix 升级请重启一次，清除旧版未保存原值的调优节点状态。

> **装不上、提示 `Installation Blocked / A metamodule with custom installer is active`？**
> 这不是本模块的问题：你装过声明 `metamodule=1` 的模块（常见是 Hybrid Mount）又把它停用了，
> 管理器会拒绝安装任何新模块。重新启用或卸载它、重启后再装即可。
> 详细步骤见 [docs/troubleshooting.md](docs/troubleshooting.md)（「装不上：Installation Blocked」一节），
> 模块内也带了修复脚本 `tools/fix_metamodule.sh`。

## 更新

**V2.6 Beta5（26005）**：[模块 ZIP](https://github.com/Mess1on/Soc-Freqcap/releases/download/v2.6-beta5/Soc._V2.6_Beta5.zip) · [控制端 APK](https://github.com/Mess1on/Soc-Freqcap/releases/download/v2.6-beta5/Soc._V2.6_Beta5.apk) · [全部历史版本](https://github.com/Mess1on/Soc-Freqcap/releases)。

本次 Beta5 基于 Beta4 独立控制端，单独发布在 `beta5` 分支，不切换主线与 [OTA 清单](update.json)。仅安装 APK 不会升级守护。请使用同版本模块和控制端，不要覆盖安装版本码更高的原生客户端。

历史版本请在 [GitHub Releases](https://github.com/Mess1on/Soc-Freqcap/releases) 按版本号下载附件。模块请选 `Soc-Freqcap` 或 `Soc` 开头的 ZIP，不要刷入 GitHub 自动生成的 Source code。发布流程见 [版本检查](docs/cli.md#版本检查)。

## 快速开始

```sh
D=/data/adb/modules/soc_freqcap       # APatch: /data/adb/ap/modules/soc_freqcap
$D/socfreqd status                    # 守护在不在、当前档位
$D/socfreqd probe                     # 会封到多少（只读，不改任何东西）
$D/socfreqd cores                     # 各簇当前频点与封顶
```

- **App**：打开独立控制台，查看「常态限频中」「游戏中 · 已解锁」等状态。
- **日志**：`/data/adb/soc_freqcap/socfreqd.log`；深睡日志在同目录 `dsleep.log`。
- **暂停**：App 内暂停会让守护停止并还原节点；打开 App 不会自动解除暂停、安全模式或停用状态。

### App 需要保活吗？

- **未开启无障碍**：等待配置保存成功后，可以划掉最近任务卡片。限频和游戏识别由独立守护 `socfreqd` 执行，App 不需要自启动或常驻。划掉卡片与在面板中点击「暂停」不同。
- **开启「Soc智能限频 · 游戏识别」**：需要保持系统无障碍服务连接，不需要一直打开面板。面板会自动隐藏最近任务卡片，桌面图标保留。关闭服务后重新打开面板即可恢复卡片。
- 隐藏卡片只防误划，不能保证系统不回收进程。若首页「前台来源」显示已授权但长期未连接，请检查系统无障碍、自启动和后台省电限制。服务断开时守护仍可通过 top-app、窗口和输入焦点识别。

## 配置

配置在 `/data/adb/soc_freqcap/socfreq.conf`，每项带注释。常用项：

| 键 | 默认 | 说明 |
|---|---|---|
| `CPU_PCT_BIG` / `CPU_PCT_MID2` / `CPU_PCT_MID` / `CPU_PCT_LITTLE` | 65 / 64 / 66 / 65 | 四簇封顶百分比；没有的簇忽略 |
| `CPU_MIN_PCT_*` | 0 | 进阶最低频百分比，0 = 跟随系统 |
| `CPU_FLOOR_M` | 0 | M 簇封顶下限（Hz，0 = 不设）；智能 / 温控 / 电量偏移都不会压到该值以下 |
| `GPU_PCT` | 45 | GPU 封顶百分比 |
| `STRATEGY` | cap | `cap` 固定百分比封顶；`smart` 六态智能调度，百分比只当天花板 |
| `DYNAMIC_CAP` | 0 | 「限频策略 → 动态封顶」，`1` 开启。与辅助调速器互斥，内核调优独立。见[档位和撤回条件](docs/configuration.md#动态封顶) |
| `THREAD_ALLOC` | 0 | 「限频模式 → 线程分配 → 日常应用」，`1` 开启；只处理固定封顶下的轻量维护/读写线程。详见[适配与撤回规则](docs/daily-profiles.md#自动线程分配) |
| `THREAD_ALLOC_GAME` | 0 | 「限频模式 → 线程分配 → 游戏应用」，`1` 开启；只处理名单游戏经窗口和负载确认的图形提交与轻量作业线程。线程分配不改频率，FAS 接管时暂停 |
| `APP_SWITCH_TIER` | 0 | 智能模式切前台首拍预热档：0 = 关、1 = 轻载、2 = 中载、3 = 重载 |
| `SCREEN_POLICY` | cap | 熄屏保持封顶；`uncap` 熄屏交还系统；高级用户可手工写 `keep` |
| `CAP_BACKEND` | auto | CPU 封顶第二道锁：自动叠加 MTK PPM；`sysfs` 退回只写 sysfs。隐藏项，无页面开关 |
| `INTERVAL` | 5 | 巡检间隔（秒） |

数值会被夹回合法区间，调速器名只认白名单。完整键表、分应用档位、实时偏移（PSI / 温控 / 电量阶梯）见 [配置文档](docs/configuration.md)。

## 智能调度

首页「调度策略」可在「限频 / 智能」间切换，对应 `STRATEGY=cap|smart`。

| 负载状态 | 目标（通用比例） |
|---|---|
| 空闲 | 天花板 ×45% |
| 轻载 | 天花板 ×65% |
| 中载 | 天花板 ×85% |
| 重载 | 天花板 ×100% |

每个簇按自己的 `CPU_PCT_*` 算，重载就是天花板；部分机型对超大核与主簇另有细分比例。
切换带驻留与回差，参数可在页面调整。
智能模式由 FSM 独占：PSI 借额度和实时温控都不生效；电量阶梯仍保留。
插电时充电地板仍会把目标抬高，省电对比请拔电。游戏、满血、熄屏交还三条路径两种策略完全一样。

## 模块目录

```text
/data/adb/modules/soc_freqcap/     # 模块本体（升级会重建）
├── socfreqd                       # 守护（静态 aarch64）
├── api.sh                         # App 调用的模块后端
├── scripts/deep_sleep.sh          # 深睡脚本
├── adapt/                         # 芯片适配表
└── module.prop

/data/adb/soc_freqcap/             # 可变数据（升级保留）
├── socfreq.conf                   # 运行配置
├── games.txt / app_modes.conf / app_categories.conf
├── dsleep.conf                    # 深睡与白名单
├── run/                           # 状态、账本、pid
└── socfreqd.log / dsleep.log
```

卸载会先停止守护、按账本还原被改过的节点，再删除模块目录和整个 `/data/adb/soc_freqcap`
（配置、名单、日志一并删除）。需要保留配置请先导出或自行备份。

## 文档

| 文档 | 内容 |
|---|---|
| [设计与行为](docs/design.md) | 按簇分档、封顶吸附、与系统调度相处 |
| [视觉语言](docs/design-language.md) | G2 连续圆角、材质分层、控件与验收 |
| [安装、升级与卸载](docs/install.md) | 兼容性、KernelSU 热安装、卸载 |
| [配置](docs/configuration.md) | 全部配置键、分应用档位、实时偏移、SoC 频率表 |
| [日用内核调优](docs/kernel-tune.md) | 均衡、省电和调优边界 |
| [深度睡眠](docs/deep-sleep.md) | Doze 时序、豁免、唤醒榜、待机耗电排查 |
| [芯片适配包](docs/adaptation.md) | 自动探测扑空时怎么导出、修改、验证 |
| [界面](docs/webui.md) | 页面资源、主题、发行商词典与图标 |
| [命令行与音量键](docs/cli.md) | `socfreqd` 子命令、`action.sh` 按键菜单、版本检查与发版流程 |
| [排查与恢复](docs/troubleshooting.md) | 卸载残留、管理器输出、已知边界 |
| [开发与自检](docs/development.md) | 文件清单、测试命令、从源码编译 |

## 反馈

- 问题与建议：[GitHub Issues](https://github.com/Mess1on/Soc-Freqcap/issues)
- 提交问题请附：机型 / 系统 / 管理器版本、`socfreqd status` 输出、`socfreqd.log` 末尾若干行，以及复现步骤。
- 涉及具体的应用名单或账号信息，请先自行删减。

## 许可

本项目以 **PolyForm Noncommercial License 1.0.0（PolyForm 非商业许可 1.0.0）** 发布，仅允许非商业用途，**禁止商用**。完整条款见 [LICENSE](LICENSE)，版权与许可声明见 [NOTICE.md](NOTICE.md)。

再分发时请保留版权与许可证声明并注明修改；商业使用须事先取得版权人书面授权。本软件不提供任何担保。
