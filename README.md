<div align="center">

# Soc智能限频

**按百分比给 CPU / GPU 封顶，进游戏自动交还系统**

[![License](https://img.shields.io/badge/License-GPL--3.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/Version-V2.5%20Beta7-2f6bff.svg)](CHANGELOG.md)
[![Platform](https://img.shields.io/badge/Platform-Android%20%C2%B7%20arm64--v8a-3ddc84.svg)](#安装)
[![Root](https://img.shields.io/badge/Root-KernelSU%20%7C%20Magisk%20%7C%20APatch-orange.svg)](#安装)

适用于 KernelSU / Magisk / APatch 的调频模块，附带 WebUI、深度睡眠与 Android 控制端。

作者：梦笙Mess1on & Ktwo　·　[文档](#文档)　·　[配置](#配置)　·　[来源与许可](#来源与许可)

</div>

---

## 它做什么

- **平时限频**：按百分比封顶 CPU 各簇与 GPU，封顶值向下吸附到真实频点，绝不超过设定比例。
- **游戏放开**：识别到游戏、满血应用或请求开机满血时撤掉模块自己的上限，把节点交还系统调度。
- **什么 SoC 都能用**：按 `policy*` 频率表自动分档，不写死核心编号；内置主流骁龙 / 天玑平台的省电、均衡落档参数。
- **两种策略**：固定百分比封顶，或按六态负载自动给目标的智能调度。

## 核心特性

| 特性 | 说明 |
|---|---|
| 按簇自动分档 | 读每个 `policy*` 的频率表自动分档，不写死 CPU 编号；封顶值向下吸附到频点，绝不超过设定百分比 |
| 芯片预设 | 全新安装默认「均衡」档；一键套「省电 / 均衡」，覆盖多套骁龙 / 天玑落档参数；预设只写各簇与 GPU 上限，不再附带动态封顶 |
| GPU Boost | 默认允许厂商 GPU 抬频；关闭后压制 boost 源并把 GPU 下限压回最低档。只写 GPU 上限与 boost 节点，不改权限 |
| 超大核离线 | 常态关掉最高频簇；游戏、满血应用、开机满血窗口先拉回在线（最多 2.5 秒）再交还，熄屏保持离线；开机完成前不执行，退出 / 停用按账本还原 |
| 应用分类 | 视频 / 社交 / 阅读自动归类，可手动调整；每类可按 BIG / MID2 / MID / LITTLE 分别设 CPU 上限，GPU 0 = 跟随当前封顶。分类只收紧，不会抬高当前上限 |
| 智能调度 | 「限频 / 智能」随时切换；智能按六态给目标，PSI、皮肤温、ADPF 只作辅助输入；可逐状态调 CPU / GPU 上限、阈值与驻留 |
| 游戏与分应用放开 | `games.txt` 认包名，进游戏解除封顶并交还节点权限（只撤模块自己的帽，厂商已压低的游戏 / 热控上限保留）；`app_modes.conf` 支持 `full` / `keep` / 单独数值 |
| 辅助调速器 | 按实测负载给每簇算上限（当前频率 × 负载 + 固定余量），绕开内核调速器过冲 / 过钝；低载自动交还，游戏 / 满血 / 熄屏不参与 |
| GPU 多后端 | 高通 KGSL、MTK Mali devfreq、天玑 `gpufreqv2 limit_table`，以及老 MTK 的 `gpufreq_opp_dump` + GED `custom_upbound_gpu_freq` |
| WebUI + 深度睡眠 | 页面调参 / 名单 / 建议；熄屏后 Doze 收口（force-idle + 白名单），可配豁免与唤醒榜 |
| 参数导入 / 导出 | 一键导出 `socfreq.conf`，粘贴导入；逐项校验、原子替换，失败不留半份配置 |

## 模块与 App

模块 ZIP 负责全部判频与限频逻辑；Android App 只是它的**控制端**，不内置第二份守护。

| | 模块版 | App |
|---|---|---|
| 限频、游戏识别、深睡 | `socfreqd` + `scripts/` | 调用已安装模块的同一份后端 |
| 界面 | 管理器注入的 WebUI | 同一页面，原生外壳 |
| 安装 / 卸载 | 模块管理器 | 由管理器负责，App 不代劳 |
| 数据 | `/data/adb/soc_freqcap` | 同一份数据，两端改动互相同步 |

- **先刷模块，再装 App。** 没刷模块时 App 只显示演示数据，不执行任何调频命令。
- 装全新的 APK **不会**更新模块核心；核心只随模块 ZIP 发布。
- 模块与 APK 建议使用同一版本，避免新页面调用旧后端不存在的接口。
- App 另外提供 Android 无障碍入口，可把前台包名推给守护；管理器 WebUI 没有这项能力。

## 安装

需要 root（KernelSU / Magisk / APatch）。CPU / GPU 封顶不挑 Android 版本；深睡的 60 秒收口依赖 Android 12+ 的 DeviceIdleController shell 接口。

| 管理器 | 安装 |
|---|---|
| KernelSU / SukiSU Ultra | 模块页「从本地安装」选 zip；SukiSU ≥ v4.2.1-r2 可热安装。KernelSU 稳定版 3.3.1 尚未包含热安装，需重启或等后续正式版 |
| Magisk | 模块页「从本地安装」选 zip，重启生效 |
| APatch | 模块页安装到 `/data/adb/ap/modules`，重启生效 |

升级不会覆盖 `/data/adb/soc_freqcap` 里的配置和名单。WebUI 需要管理器注入 root 桥：KernelSU / APatch 已验证；Magisk 的 WebUI 很可能不可用，命令行仍可用。

> **装不上、提示 `Installation Blocked / A metamodule with custom installer is active`？**
> 这不是本模块的问题：你装过声明 `metamodule=1` 的模块（常见是 Hybrid Mount）又把它停用了，
> 管理器会拒绝安装任何新模块。重新启用或卸载它、重启后再装即可。
> 详细步骤见 [docs/troubleshooting.md](docs/troubleshooting.md)（「装不上：Installation Blocked」一节），
> 模块内也带了修复脚本 `tools/fix_metamodule.sh`。

## 更新

管理器通过 `module.prop` 里的 `updateJson` 读 [update.json](update.json)，线上 `versionCode` 更大时在模块卡片标出新版。

模块**只负责报版本号，不下载、不安装**；安装包统一放网盘，地址写在 `update.json` 的 `zipUrl`，并同步置顶在 [CHANGELOG.md](CHANGELOG.md)。

当前下载地址：[https://pan.quark.cn/s/ee8cc937ae5e](https://pan.quark.cn/s/ee8cc937ae5e)。
点管理器里的「更新」会下载失败，这是预期行为：GitHub 只放版本号，安装包在夸克网盘，复制地址下载 zip 后手动安装。

历史版本安装包归档在 [releases/](releases/)。发版流程见 [docs/cli.md](docs/cli.md) 的「版本检查」一节。

## 快速开始

```sh
D=/data/adb/modules/soc_freqcap       # APatch: /data/adb/ap/modules/soc_freqcap
$D/socfreqd status                    # 守护在不在、当前档位
$D/socfreqd probe                     # 会封到多少（只读，不改任何东西）
$D/socfreqd cores                     # 各簇当前频点与封顶
```

- **WebUI**：管理器模块页 → 打开 WebUI。首页徽标显示「常态限频中」「游戏中 · 已解锁」等状态。
- **日志**：`/data/adb/soc_freqcap/socfreqd.log`；深睡日志在同目录 `dsleep.log`。
- **暂停**：页面暂停会停止限频并还原节点；恢复后重新接管。停用、安全模式与暂停状态不会被打开 App 或 WebUI 自动解除。

## 配置

配置在 `/data/adb/soc_freqcap/socfreq.conf`，每项带注释。常用项：

| 键 | 默认 | 说明 |
|---|---|---|
| `CPU_PCT_BIG` / `CPU_PCT_MID2` / `CPU_PCT_MID` / `CPU_PCT_LITTLE` | 65 / 64 / 66 / 65 | 四簇封顶百分比；没有的簇忽略 |
| `CPU_MIN_PCT_*` | 0 | 进阶最低频百分比，0 = 跟随系统 |
| `CPU_FLOOR_M` | 0 | M 簇封顶下限（Hz，0 = 不设）；智能 / 温控 / 电量偏移都不会压到该值以下 |
| `GPU_PCT` | 45 | GPU 封顶百分比 |
| `STRATEGY` | cap | `cap` 固定百分比封顶；`smart` 六态智能调度，百分比只当天花板 |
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
├── webroot/                       # WebUI 与 api.sh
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
| [深度睡眠](docs/deep-sleep.md) | Doze 时序、豁免、唤醒榜、待机耗电排查 |
| [芯片适配包](docs/adaptation.md) | 自动探测扑空时怎么导出、修改、验证 |
| [WebUI](docs/webui.md) | 页面、主题、发行商词典、图标边界 |
| [命令行与音量键](docs/cli.md) | `socfreqd` 子命令、`action.sh` 按键菜单、版本检查与发版流程 |
| [排查与恢复](docs/troubleshooting.md) | 卸载残留、管理器输出、已知边界 |
| [开发与自检](docs/development.md) | 文件清单、测试命令、从源码编译 |

## 反馈

- 问题与建议：[GitHub Issues](https://github.com/Mess1on/Soc-Freqcap/issues)
- 提交问题请附：机型 / 系统 / 管理器版本、`socfreqd status` 输出、`socfreqd.log` 末尾若干行，以及复现步骤。
- 涉及具体的应用名单或账号信息，请先自行删减。

## 来源与许可

本项目以 **GNU General Public License v3.0（GPL-3.0）** 发布，版权归 梦笙Mess1on & Ktwo 所有。
完整条款见 [LICENSE](LICENSE)，来源、派生关系与再分发要求见 [NOTICE.md](NOTICE.md)。

- **[Kin](https://github.com/kktwo2923-creator/Kin)**（GPL-3.0）：智能调度交互、应用画像与前台检测思路对齐其实现。
- **「动态智能限频」分支**（自适配动态限频 / `powerd_freqcap`）：限频策略、六态调度与前台检测调整来自该分支。
- **上游模块 [Mess1on/Soc-Freqcap](https://github.com/Mess1on/Soc-Freqcap)**：模块外壳、WebUI 与守护的原始实现。

再分发时请保留版权与许可证声明、提供完整对应源码，并让修改版继续以 GPL-3.0 授权。本软件不提供任何担保。
