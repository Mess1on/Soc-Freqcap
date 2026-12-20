# Soc 智能限频

[![CI](https://github.com/Mess1on/Soc-Freqcap/actions/workflows/soc-rust.yml/badge.svg?branch=rust%2Fsocfreqd-b41d)](https://github.com/Mess1on/Soc-Freqcap/actions/workflows/soc-rust.yml)
[![Platform](https://img.shields.io/badge/Android-arm64--v8a-3ddc84)](#兼容性)
[![Root](https://img.shields.io/badge/Root-KernelSU%20%7C%20Magisk%20%7C%20APatch-orange)](#安装)
[![License](https://img.shields.io/badge/License-PolyForm%20Noncommercial-orange)](LICENSE)

面向 Android arm64 设备的 CPU/GPU 频率控制模块与原生 Android 控制端。

主线保留 [PR #2](https://github.com/Mess1on/Soc-Freqcap/pull/2) 的 R3 MTK / Oplus FQM 读回保护和 [双风格控制端](app/README.md)。COUI 17 与液态玻璃共用同一套调节授权与配置。历史 R3 正式包为 `com.mess1on.socfreqcap` 2.6.11 / 26016，和下述独立预览渠道不同。根目录旧 ELF 不是本次构建产物；应使用经过校验的完整模块包。

Rust 分支的可刷候选为 **R4 Preview 2 / 2601221**，配套预览 App **2.6.12 / 26017**。原预览包早于双风格合并，不能据此推断安装包包含合并后的界面。这是预览通道，不代表正式发布、整应用 `app lift` 或真机切换。稳定行为基线仍为 R3 / 2601219。

- 独立帧提交探针及控制端入口已移除；FAS 仅观察，不试降、不接管游戏。
- AI 调节区分学习、智能状态、分类、画像；读取守护授权和加载戳，预览后确认。旧版模块或保护态只能查看。单应用仍可采集前台负载，不含帧提交值。
- CPU 与 GPU 采用 **down-only（只向下压）** 语义；
- 当前上限高于目标时才写入；当前上限等于或低于目标时不写入、不抬高；
- CPU Min、Governor、WALT CAP 和节点权限由系统管理；
- CPU Max 与 GPU Max 只在超限时收紧；
- 游戏、满血场景、暂停和停止时撤回模块自己持有的请求；
- CPU Max 变化可通过 eBPF 监听，自动降级到 perf tracepoint，再降级到低频轮询。

> 当前 R3 已合入 [`main`](https://github.com/Mess1on/Soc-Freqcap/commit/5a54f8e7f1a11e916035fb8c7c3391aeea6bf367)。仓库尚未发布对应的 GitHub Release 或 OTA；刷机包和 APK 属于构建产物，不把本地文件冒充公开下载地址。

## 目录

- [功能概览](#功能概览)
- [CPU 控制语义](#cpu-控制语义)
- [事件后端与 eBPF](#事件后端与-ebpf)
- [架构说明](#架构说明)
- [兼容性](#兼容性)
- [安装](#安装)
- [控制端](#控制端)
- [命令行](#命令行)
- [构建与测试](#构建与测试)
- [仓库结构](#仓库结构)
- [已知边界](#已知边界)
- [许可](#许可)

## 功能概览

| 功能 | 当前状态 | 说明 |
| --- | --- | --- |
| CPU Max | 支持 | 按簇计算目标频点，超限时只向下压 |
| CPU Min | 系统管理 | 守护只读，不写 `scaling_min_freq` |
| CPU Cur | 系统管理 | 仅读回展示，不把当前频率当作控制目标 |
| GPU Max | 支持 | 超限时向下压；已存在更低外部值时不抬高 |
| WALT CAP | **不启用** | 不写 `sched_high_perf_cluster_freq_cap` |
| Governor | 系统管理 | 不切换调速器 |
| 权限 | 保持不变 | 不执行 `chmod` / `chown` 改变系统节点权限 |
| 游戏 / 满血 | 支持 | 交还模块自己持有的 CPU/GPU 请求 |
| CPU Max 事件 | 支持 | eBPF → perf tracepoint → polling 三级降级 |
| 深度睡眠 | 保留 | 由模块脚本和原生状态机负责 |
| FAS / Kin / 应用策略 | 保留 | 具体效果以设备节点和前台能力为准 |

## CPU 控制语义

R3 不把“目标频率”写成永久硬锁，而是执行以下判断：

```text
当前 scaling_max_freq > 目标频点
    → 尝试向下压，并回读确认

当前 scaling_max_freq == 目标频点
    → 不写

当前 scaling_max_freq < 目标频点
    → 不写，不抬高外部或系统限制
```

目标频点由真实频率表向下吸附得到。例如，硬件最高频为 `4608000 kHz`、设置比例为 `46%` 时：

```text
4608000 × 46% = 2119680
实际目标 = 2112000 kHz
```

当前 Max 已低于目标时，守护不会因为配置目标改变而把 Max 抬高。CPU Min 始终只读；如果系统、温控、QoS、厂商服务或 UFS 请求改变 Min，守护不会覆盖它。

### CPU 状态字段

状态接口按真实 policy 编号返回：

```text
cpu_downonly=1
cpu_control=downonly
min_control=system
cpu_min_khz_0=...
cpu_max_khz_0=...
cpu_cur_khz_0=...
cpu_goal_0=...
cpu_result_0=matched|lower|pending|floor|locked|rejected|unconfirmed
```

`cpu_max_khz_*`、`cpu_min_khz_*` 和 `cpu_cur_khz_*` 是实时读回值；`cpu_goal_*` 是守护计算的目标，不代表写入一定成功。

## 事件后端与 eBPF

R3 只监听 `power:cpu_frequency_limits`，关注 `max_freq` 超过目标的事件，不监听每一次 `cpu_frequency` 当前频率变化，避免高频无效唤醒。

后端优先级：

1. **eBPF tracepoint + ring buffer**：内核过滤 CPU 编号和目标上限，用户态只收到需要复核的提示；
2. **perf tracepoint**：eBPF 加载、验证器、SELinux 或内核能力不满足时降级；
3. **polling**：事件流不可用时使用低频巡检；
4. **off**：节点、事件格式或权限不安全时关闭事件监听，不绕过系统权限。

事件后端只负责唤醒和提示，最终写入仍由守护在用户态完成，并且必须重新读取节点、检查 Min、检查节点身份，再执行向下写入。

只读诊断命令：

```sh
/data/adb/modules/soc_freqcap/socfreqd cap-probe auto 8
/data/adb/modules/soc_freqcap/socfreqd cap-probe ebpf 8
/data/adb/modules/soc_freqcap/socfreqd cap-probe perf 8
/data/adb/modules/soc_freqcap/socfreqd cap-probe poll 8
```

诊断输出包含后端、事件数、丢失数、错误码、唤醒次数、检查次数和进程自身 CPU 时间。命令不会打开 tracepoint 开关、不会 pin BPF 对象、不会读取任务内存，也不会改频率节点。

### 为什么不使用 WALT CAP

本机实测将 WALT 向量临时写为 `2227200 2438400` 后观察约 30 秒，向量始终保持该值，系统没有自动恢复到 `2147483647 2147483647`。测试结束后由脚本显式恢复，恢复成功。

因此 R3 不写 WALT CAP。WALT CAP 不是当前设备上可靠的可撤销 `freq_qos` 请求，不能当作 CPU Max 的硬上限，也不能把“写入后系统会自动接管”当作已验证行为。

## 架构说明

```text
Android 原生控制端 → api.sh → 守护状态与受控配置
                          ↓
r4/runtime → core-crate、device、events、sensors、foreground、fas、resources、diagnostics
```

预览任务在空目录中仅复制白名单源码、模块资源与审计工具。`candidate/socfreqd` 由 Cargo 直接生成，`candidate/r4-preview.bin` 直接包含同一 ELF，**没有 R3 载荷替换环节**。不使用仓库根目录的预编译守护。Android NDK 提供链接器、启动对象和系统库；“无项目自有 C”不等于“不用系统 ABI”。

`src/`、`rust/app` 与旧版构建工具保留作历史对照，Linux `parity` 任务仍编译参考 C。冻结参照是 `05157a21` 的 post-parity R3，而不是原始 Beta4。保留真实语言统计，不改 Linguist，不以测试通过代替全量迁移。详见 [门禁](r4/whole-app-gate.md) 和 [迁移台账](rust/MAP.md)。

## 兼容性

### 已验证环境（R3 真机基线，不代表 R4 已装机）

- SoC：OnePlus PLK110 / SM8850
- Android：Android 17，SDK 37
- ABI：`arm64-v8a`
- Kernel：`6.12.69-android16-6-g5fd39602326e-ab16372235-4k`
- CPU policy：`policy0`（0–5）、`policy6`（6–7）
- Governor：WALT
- Root：KernelSU / Magisk / APatch（以实际节点权限为准）

### 适配原则

- 通过 `policy*`、`related_cpus` 和真实频率表识别 CPU 簇；
- 不写死 CPU 核心编号；
- 只在频率表和节点身份验证通过时写入；
- 不把 QEMU、静态 ELF 检查或 CI 结果当成所有真机都支持；
- eBPF/perf 不可用时必须安全降级，不绕过 SELinux 或 tracefs 权限。

## 安装

仅在接受预览风险时通过模块管理器刷入签封后的 ZIP，**刷后重启，不要热替换**。不要使用源码包、CI 暂存包、旧根目录 ELF 或未签名 APK。保留原 R3 包和用户配置备份；旧版未恢复的账本应先由原版交还。

升级会保留：

```text
/data/adb/soc_freqcap/
```

该目录包含用户配置、游戏名单、应用模式、分类、深睡设置和日志。模块与 App 必须尽量使用同一版本；只安装 APK 不会更新模块守护。

> 请勿将 GitHub 自动生成的 `Source code.zip` 当作可刷模块。发布模块必须是项目生成并经过 `payload.sha256` 校验的 ZIP。

## 控制端

Android 控制端使用 Kotlin 原生 Views / Canvas，通过已安装模块的 `api.sh` 读取状态和写入允许的配置。它不包含第二份守护，不会单独控制 CPU Min、Governor 或 WALT CAP。

- 包名：`com.mess1on.socfreqcap.prism`
- 版本：`2.6.12 / 26017`
- 渠道：preview
- 证书 SHA-256：`af8de62ede8893ec143b0aa920085634af9eb9651bff2d6ee35a14577e0e7269`
- CPU 页面显示 Max / Min / Cur / Goal / Result；缺失读数显示 `—`；
- 全局设置允许编辑 CPU 百分比和 GPU 百分比，但不提供 CPU Min、WALT、Governor、线程或核心在线状态的写入口；
- 游戏、满血、暂停和交权状态不会把历史目标冒充为当前生效值。

## 命令行

```sh
D=/data/adb/modules/soc_freqcap

# 状态与实时读回
$D/socfreqd status
$D/socfreqd export

# 查看 CPU Min：只读，不写节点
$D/socfreqd probe_min

# 事件后端诊断
$D/socfreqd cap-probe auto 8

# 守护控制
$D/socfreqd start
$D/socfreqd stop
$D/socfreqd restart
```

日志位置：

```text
/data/adb/soc_freqcap/socfreqd.log
```

当前运行状态还会发布到：

```text
/dev/soc_freqcap/status
/dev/soc_freqcap/caps.saved
```

## 构建与测试

移动端不承担编译任务。守护和 Rust 差分应在 Linux/CI 构建机完成；Android App 使用 JDK 21、Android SDK 37、Gradle 9.6.1、AGP 9.3.1、Kotlin 2.4.10 和 Compose Multiplatform 1.11.1。

### 守护与 Rust

受控 Linux Actions 在独立 checkout 分别执行：

```sh
# preview：不需要 C 参考程序或旧载荷
python3 -B r4/package/cleanroom.py --check
bash rust/ci/module.sh
# controller：未签名，签名只在原受控主机完成
bash rust/ci/app.sh
# parity：冻结 R3、差分及整应用验收，不产出待刷包
bash rust/ci/baseline.sh
bash rust/ci/verify.sh
```

关键验收包括：

- Rust 单元测试；
- C/Rust 记录差分；
- CLI 回放；
- ARM64 静态链接、TLS 和 16 KiB 页对齐；
- eBPF / perf / polling 事件后端专项；
- CPU/GPU down-only、外部低值保护、CPU Min 不写、WALT 不写；
- 安装迁移、签名覆盖、看门狗和 QEMU ARM64 台架。

R3 的已验证结果：

| 项目 | 结果 |
| --- | ---: |
| Rust | 38 passed / 0 failed |
| App JVM | 113 tests / 11 suites |
| C/Rust 差分 | 8015 / 8015 |
| CLI 回放 | 12 / 12 |
| 安装迁移 | 178 / 178 |
| 看门狗 | 15 / 15 |
| ARM64 隔离台架 | profiles、api、install、live 全部通过 |

### Android App

```sh
cd app
./gradlew --no-daemon :app:testReleaseUnitTest :app:exportApk

# 预览渠道
./gradlew --no-daemon -PsocPreview=true :app:testReleaseUnitTest :app:exportApk
```

请使用 `apksigner verify --verbose --print-certs`、`zipalign -c 4` 和 `aapt2 dump badging` 验证 APK。私钥、密码、keystore 不提交到仓库。

## 仓库结构

```text
r4/                  独立 Rust 守护、预览打包和回放
src/                 C 行为对照与回归测试
rust/app/            Rust 策略、账本、频点和 down-only 规则
rust/adaptive/       电池、PSI、温控和状态转换
rust/smart/          智能状态机与决策逻辑
rust/frames/         FAS 计算和帧样本解析
rust/ledger/         CPU/GPU/WALT 账本桥接与安全恢复
rust/ci/             post-parity 生成、事件后端、差分和构建门禁
app/                 Kotlin Android 控制端
scripts/             安装、深睡、Kin、适配和配置脚本
docs/                配置、设计、安装、开发和排障文档
```

## 已知边界

- eBPF/perf 后端是否可用取决于设备内核、BTF、tracepoint、perf 权限和 SELinux；不可用时会降级；
- 当前 eBPF 监听的是 CPU Max 限制事件，不是每一次 CPU Cur 变化；
- WALT CAP 已验证不能可靠自动交还系统，因此 R3 不使用它；
- GPU 可能被温控、厂商 QoS、KGSL 或其他服务覆盖，`gpu_result=unconfirmed` 时不能把目标频率当成已生效；
- QEMU 和 CI 只证明隔离台架行为，不替代具体设备的冷启动、游戏切换、功耗和温控实测；
- R4 可刷候选独立构建，但仓库仍保留历史 C。剩余导出、生命周期命令和整应用验收以对应 CI 的 `wired-check.json` 和 `lift.json` 为准。

## 许可

本项目使用 **PolyForm Noncommercial License 1.0.0**，仅允许非商业用途。完整条款见 [LICENSE](LICENSE)，第三方和版权说明见 [NOTICE.md](NOTICE.md)。

再分发时请保留版权与许可证声明并注明修改；商业使用须事先取得版权人的书面授权。本软件不提供任何担保。
