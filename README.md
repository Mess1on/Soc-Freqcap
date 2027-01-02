<p align="center">
  <img src="https://raw.githubusercontent.com/Mess1on/Soc-Freqcap-APP/main/artwork/C3-Soc-round.svg" width="88" height="88" alt="Soc 标志">
</p>

<h1 align="center">Soc 智能限频</h1>

<p align="center">面向 Android 的 CPU / GPU 限频模块与原生控制端</p>

<p align="center">
  <a href="https://github.com/Mess1on/Soc-Freqcap/releases"><strong>下载发布版</strong></a> ·
  <a href="docs/README.md">模块文档</a> ·
  <a href="https://github.com/Mess1on/Soc-Freqcap-APP">控制端指南</a> ·
  <a href="CHANGELOG.md">更新日志</a> ·
  <a href="https://github.com/Mess1on/Soc-Freqcap/issues">问题反馈</a>
</p>

Soc-Freqcap 可分别限制各 CPU 簇和 GPU 的最高频率。当名单内的游戏或标记为「满血」的应用进入前台时，模块撤回自己设置的上限，将调度交还系统。

> [!IMPORTANT]
> 当前源码为 **R1.0.2 Next**（模块 2601231、App 26019）。下方为上一个已发布版本；新源码不等于线上 OTA。设置方法见 [FAS 帧感调频](docs/reference/fas.md)和[深度睡眠与频率上限](docs/guide/deep-sleep.md)。

**R1 Next 下载**：[夸克网盘](https://pan.quark.cn/s/6ac60896e81f) · [GitHub 发布页](https://github.com/Mess1on/Soc-Freqcap/releases/tag/r1-next)。完整 ZIP 已包含配套 App。

## R1.0.2 Next 源码更新

- 动态封顶只在固定限频模式下按需短暂收紧一个 CPU 频域。默认关闭，升级后需在「调控 → 动态封顶」手动开启并保存。旧开关和导入配置不授予新写入权限。连续轻载至少 3 秒，并连续两次检测到频率高于相邻低档，才有可能触发。按本机常规频率表选择一档，不固定 MHz，不碰最低频、GPU 或调度参数。单次试验窗口为 1.2 秒，不续期、不叠加。触摸、负载反弹、窗口切换、充电或证据失效时优先撤回；系统已有更低上限时不抬高。
- 统计默认显示使用曲线、概览和场景汇总。应用列表与技术详情按需展开。
- 减少无可用相邻档位时的无效采样，不修改日常限频档位。
- 区分 CPU 硬件最低与实时系统下限，补充按需诊断。R1 不写 CPU 最低频率，旧下限选项不再作为有效设置。
- 改善固定限频稳定窗口的巡检成本；跳过没有已安装目标的线程扫描，不改变亲和性授权或游戏交权规则。

- 参考 [KTU 的 GPU 探测](https://github.com/kktwo2923-creator/powerd-freqcap/blob/2bdc45661179230b39b236acd7745e23dba27a71/ktu/src/gpu_cap.c) 增强设备名、温控档位和 GMU 回读核验。空闲仅表示采样瞬间，不等于手机休眠。
- 禁止 GPU Boost 按平台处理频率下限。区分短时请求和稳定下限，切换前台时重新核验，不改最高频、热控、权限或调速器。旧开关需重新手动开启。
- 补充天玑 gpufreqv2 的 PPM 综合上限与 STACK 实时档位读取。仅供展示，不向驱动写入；休眠、冲突或无法核对时不以目标频率补值。
- 配套 App 在「我的 → 设备与维护」增加「导出适配包」，仅保存本机硬件诊断信息，不自动上传。

## CPU 限频与交权更新

- 常态 CPU 上限参考 [KTU 的基线与上限取低原则](https://github.com/kktwo2923-creator/powerd-freqcap/tree/dd930ff/ktu)，但不沿用整个场景的让步锁。比较 `scaling_max_freq`，不是瞬时运行频率：系统上限较低就跟随，外部同值不写、不认领；同一应用内再次超过目标时，按当时合法上限重新记账、下压、核对读回。已启用的半差阶梯仍分步处理。
- 仅降低可验证上限，不改 CPU Min、温控或调度器。只有账本、节点身份和回读一致才恢复原基线。有效上限不等于单个 QoS 请求，无法辨认外部同值覆写。非标准档、熄屏、游戏、离线和临时试降不扩大权限。
- 离线要求唯一最高频域（最多两核）与完整容量证据；日志区分历史和当前状态。打包沿用原签名 App，稳定 OTA 独立维护。

## R1.0.1 Next 源码更新

- 增加只读 GPU 频点探测、实时频率和档数；候选节点不授予写入能力。
- 仅对重复、确认未持有的同域 MSM 投票事件合并提前巡检，不延后常规截止时间。
- 配套 App 统计页展示限频归属、守护开销与有效放电能量估算；限频策略展示本机预设落档。估算值不是节电率，未更改默认频率。

## 主要功能

| 功能 | 使用方式 |
| --- | --- |
| 分簇限频 | 按百分比设置各 CPU 簇的上限，模块根据硬件最高频率和可用频点选档。GPU 上限可单独设置。 |
| 调度模式 | 在「调控 → 调度模式」选择固定限频或智能调度。 |
| 应用策略 | 在「应用」中为应用指定场景，在「调控 → 分类上限」设置各类应用的上限。 |
| 游戏帧感调频 | 固定限频模式下打开 FAS 即可自动识别帧档。按呈现帧和线程负载逐档试降 CPU 上限，优先于该游戏的线程分配。 |
| 状态监测 | 查看频率、负载、温度和能耗，区分采样、已确认调频和等待恢复。 |
| 深度睡眠 | 在「应用 → 休眠」统一管理 Doze 和深睡频率，不冻结应用。各 CPU 簇与 GPU 可分别调节，0% 自动选择比本机省电档低一档的可用频点。 |

### AI 调节与界面

控制端支持液态玻璃和 COUI 两种风格。内置 AI 调节免登录，按安装标识每天免费提供 3 次有效建议，北京时间零点重置。发送前可核对数据，建议需预览并确认后才会写入。也可使用自己的 HTTPS 兼容服务，费用按服务商规则计算。

## 安装与升级

需要 **Android 10 或更高版本、ARM64（`arm64-v8a`）和 Root 权限**。内核须提供 `cpufreq` 调频接口，GPU 限频能力取决于设备驱动开放的接口与权限。

1. **准备设备**：备份配置和名单。如果启用了 KTU 动态智能限频（`powerd_freqcap`）等同类模块，请先停用并重启，确保旧守护进程已停止。
2. **安装模块**：在 KernelSU、Magisk 或 APatch 管理器中选择完整的模块 ZIP。不要解压，也不要刷入 GitHub 自动生成的 `Source code` 压缩包。
3. **重启设备**：完整包内含配套 APK，安装脚本会尝试自动安装。仅安装 APK 不会安装或更新模块。
4. **连接控制端**：打开「Soc智能限频」，按提示授权 Root 并连接本机模块。在「调控 → 上限明细」核对目标与实际读数。

升级时保留 `/data/adb/soc_freqcap/` 下的配置和名单。卸载模块时，请在管理器中移除模块并重启；独立 App、配置和名单会保留。仅卸载 App 不会停用模块。

**R4 同系列热更新**可以不重启手机，但不能直接覆盖运行中的守护。先核验机型、版本和 App 签名，备份模块、配置、名单、暂停状态与原 APK；停止旧守护和深睡进程并确认已交还频率，再切换校验过的文件，同签名覆盖安装 App，恢复原运行状态并核验新进程。出现交权失败、版本冲突或未知接管时停止更新。管理器仅写入待生效目录、首次安装或跨系列升级时，仍按管理器提示重启。

## 如何判断限频是否生效

请比较 **目标上限** 和 **实际上限**，不要用实时频率判断。只有实际上限高于目标时，模块才尝试下调并重新读取结果。CPU 最低频率、调速器和 WALT CAP 由系统管理。

例如，某个 CPU 簇的目标上限为 **2.4 GHz**：

- 读回上限为 2.4 GHz（`matched`）：已达到目标。此时 CPU 实际运行在 800 MHz 也正常。
- 读回上限为 1.8 GHz（`lower`）：系统或温控已有更低的限制，模块不会将它抬到 2.4 GHz。
- 显示 `unconfirmed`：尚未确认实际结果，不能把目标值当作已生效的上限。

<details>
<summary>命令行诊断（R4，只读）</summary>

在 Root 终端中执行。若模块安装在其他目录，请按实际路径调整 `D`。

```sh
D=/data/adb/modules/soc_freqcap
"$D/socfreqd" version
"$D/socfreqd" status
"$D/socfreqd" export
"$D/socfreqd" cap-probe auto 8
```

最后一条命令在 8 秒内检查 CPU 上限事件。守护优先使用 eBPF，条件不足时改用 perf 事件或轮询。事件只触发复查，不直接决定写入值。

</details>

## 开发

- [Android 控制端](https://github.com/Mess1on/Soc-Freqcap-APP)：Kotlin 实现，支持 COUI 和液态玻璃两种界面，通过 [api.sh](api.sh) 与模块通信。
- [Rust R4 守护](r4/)：由 9 个 Rust crate 直接构建 ARM64 独立 ELF，主线生产图不编译或链接项目 C。
- [构建与测试](docs/development/build.md) · [预览 APK 与后端](docs/development/r4-preview.md)：分别说明模块和控制端的构建、检查及产物。
- [C 参考与迁移历史](docs/archive/legacy-c-reference.md)：查看旧版守护、差分测试和历史日志，或单独检出归档版本。

<details>
<summary>构建 Android 控制端</summary>

控制端源码已拆分到 [Soc-Freqcap-APP](https://github.com/Mess1on/Soc-Freqcap-APP)。使用 JDK 21 和 Android SDK 37，在该仓库根目录执行：

```sh
sh gradlew --no-daemon \
  :app:testDebugUnitTest :app:exportApk
```

默认包名为 `com.mess1on.socfreqcap`。未配置正式签名时，导出的 APK 未签名，不能直接安装。预览包使用 `.prism` 后缀；R4 [预览合包脚本](r4/package/seal.py)会校验[预览渠道签名](rust/signing/channel.json)。详见[控制端构建说明](https://github.com/Mess1on/Soc-Freqcap-APP#构建)。

</details>

## R1.0.2 Next 构建与验收

[模块描述](module.prop)和[预览打包配置](rust/ci/bundle.py)对应 **R1.0.2 Next**。安装后用 `socfreqd version` 核对实际版本。预览构建使用 JDK 21、Android SDK 37、Gradle 9.6.1、AGP 9.3.1、Kotlin 2.4.10 和 Compose Multiplatform 1.11.1；控制端保留 COUI 17 与液态玻璃两种渲染器，共用同一套配置和 Kin 授权逻辑。

- R4 守护从白名单 Rust 源码直接构建，不链接项目自有 C。冻结的 C 对照实现和迁移台架保存在 [`legacy/c-reference`](https://github.com/Mess1on/Soc-Freqcap/tree/legacy/c-reference)，用于历史复核，不属于 main 生产构建。
- FAS 由同一个 Rust 守护采样和执行，不引入独立帧探针。高级选项只有目标帧率微调（‰）、实时修正、余量偏移（MHz）。
- AI 调节先核对 `kin_context`、`kin_prepare`、`kin_fresh`、`kin_tune_axes`、配置加载戳、双 CPU 簇、GPU 回读和温电保护，再允许预览和写入。
- [预览 CI](.github/workflows/soc-rust.yml)只验证模块候选包。此前迁移检查仍有 29 项未覆盖，`app lift` 未通过；完整的[发布前验收](docs/development/build.md#发布前验收)需另行核对。

模块、APK、签名和 OTA 不因合并自动发布；刷机包仍需从受控构建和原签名流程生成。

## 问题反馈

请在 [Issues](https://github.com/Mess1on/Soc-Freqcap/issues) 中提供设备型号、SoC、Android 与内核版本、Root 管理器、模块和 App 版本，以及复现步骤、预期和实际结果。涉及限频时，请附「上限明细」截图或 `/data/adb/soc_freqcap/socfreqd.log` 的相关片段，提交前请隐去个人信息。

## 许可

Copyright © 2026 梦笙Mess1on & Ktwo

本项目采用 [PolyForm Noncommercial License 1.0.0](LICENSE)，仅限非商业用途。商业使用须事先取得版权人的书面授权。第三方组件保留各自许可，当前树已移除独立 `ktufps` 探针；历史发布包中的第三方组件仍按其发布时的许可证处理。来源、版权及再分发要求见 [NOTICE.md](NOTICE.md)。
