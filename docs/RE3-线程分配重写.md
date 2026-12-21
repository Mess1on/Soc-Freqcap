# Soc RE3 线程分配独立重写版

**使用范围**：原 `V2.6Alpha-RE3` 模块的线程分配，不是 JZzz 或 AppOpt 的独立替代品。安装文件是 `Soc-Freqcap-V2.6Alpha-RE3-thread-rewrite.zip`，`-source.zip` 是源码，不能刷入。上一版模块可用于回退。

## 保留什么，改了什么

- 模块仍是 `soc_freqcap` / `V2.6Alpha-RE3` / `261223`。原签名控制端 `com.mess1on.socfreqcap.prism` 2.6.11（26016）和独立帧探针未替换。与上一版比，28 个 ZIP 条目中只有 `socfreqd`、校验清单、修改说明的内容不同。
- 旧版 R3 读入配置后，构建阶段生成的代码把 `THREAD_ALLOC` 和 `THREAD_ALLOC_GAME` 同时清零。这版移除了这处覆盖。**默认仍都关闭**；要使用，请到原 App 的「调控 → 限频模式 → 线程分配」选择日常或游戏。六个高级选项、配置的保存方式、状态字段均不变。
- 重新实现了角色匹配、CPU 分组、线程负载差分、候选发现和分配决策。亮屏、可信前台、名单游戏/满血/相机保护、智能模式暂停、限频交权、原归属账本和系统回读仍用 Soc 已有机制。不改 nice、实时优先级、cpuset 组或 CPU 频率，不新增后台进程、模板编辑器或另一套用户配置。
- 日常只处理已识别的维护/读写角色；游戏只处理已识别的图形提交/轻量作业。主线程、未知池、提权或实时线程仍归系统。先采样，再处理**全部**待撤回分配，最后才允许新的写入；撤回失败时保留凭据，本轮不再向其他候选写入。

## 平台适配与实际边界

不查 SoC 型号，也不套固定核号。按在线 CPU 的 `cpu_capacity` 排档；资料不全时改用完整的硬件峰频或有明确成员的 policy，绝不混用量纲。相近核心归入同档，保留所有实际中间档，不给双簇设备虚构中间档。每个目标都要与当前 cpuset 及原亲和性相容，并且至少有两个核心。没有可核验的合适范围就不写。外部接管、PID/TID 复用、切场景或压力上升时按原授权撤回或让位。

交付包仍针对 **Android 10+ / ARM64**。兼容稀疏、乱序和离线核；沿用 RE3 的 64 位 CPU 集合（核号 0–63）。遇到不可表示的集合不会截断后强绑。同构、能力缺失或厂商拒绝设置时可能没有任何线程被分配，这是正常降级，不是「已经调优」。没有全机型实测，不保证提升帧率或能效。

## 参考与独立性

| 来源 | 参考的外部行为 | 没有引入 |
|---|---|---|
| 用户提供的 JZzz v14，`module.prop`、`applist.conf` 使用说明、WebUI 的可见控件；ZIP SHA-256 `01f179d3593c1e9a6769b002a47d5c90dceaaf610b9d27edbe8ee8953c84c34c` | 区分应用与游戏，把线程角色对应到一组可选核心 | 未运行或反编译其 ELF；未移植其脚本、模板、界面、应用规则表或数字核号 |
| [Comet-Thread-Opt](https://github.com/AkiHaza/Comet-Thread-Opt)（README） | 日用/游戏分场景；适配应以线程与帧时间证据验证 | 未嵌入其配置文件；不把单台测试设备的效果当成普遍结论 |
| [AppOpt_Aloazny](https://aloazny.github.io/AppOpt_Aloazny/)（公开使用文档） | 明确匹配应优于泛匹配；发现间隔与应用策略分开 | 未引入其引擎、通配规则库、实时优先级或额外模式 |

第三方行为观察与新实现分开。实现按 Soc 的现有契约编写，主文件为 `src/re_thread_policy.h`、`src/re_thread_dispatch.h`。Soc 上游的前台识别、sysfs/proc 适配、恢复凭据与许可证保留；这不是声称整个项目由零写成，也不是法律上的合规证明。

## 验证

- 实际以 NDK r27c / API 29 从源码重新构建 ARM64 守护。对发布构建生成的代码启用 `SF_TEST`，在独立的 4 核 AArch64 Linux 虚拟机中运行 `threads`：**175 通过，0 失败**。含原 171 项及新增 4 项：日常/游戏独立开关与同轮撤回失败时阻止新分配。proc、cpuset、应用线程为隔离夹具，亲和性真实系统调用仅操作测试进程自身。详见 `docs/verification/threads-guest.log`。
- 独立策略测试运行了 64 种核号排列 × 256 种允许掩码，另测少核、同档、不可表示的掩码、异常计数、角色保护。WebUI 回归 60/60，模块识别用例 8/8。
- 从**成品 ZIP**取出的 `socfreqd version` 在隔离 ARM64 虚拟机中输出 `socfreqd 2.6 R3 Down Only`，退出码 0；未启动正式守护。成品通过 ARM64 静态 ELF 和 16 KB 页对齐、ZIP CRC、23 条内容校验及权限检查。APK 原字节一致，`apksigner` 的 v1/v2 验签通过。
- 没有连接 Android 真机。未实测真实 ROM 的前台识别、SELinux 授权、热插拔或耗电；建议先备份配置，再用测试机验证「打开 → 状态/数量 → 切走或关闭 → 交还」。待恢复数量非零时不要把它当成已交还。

模块 ZIP SHA-256：`8cca0e9970a38f08cfac13246c9bc7707be1523bf6b5aafcf57e32e96645f4a1`。内置 APK SHA-256：`87fd9bb8953cec63f476b0890fb983303a660053a75c680470db9007cfa3338f`。APK 证书 SHA-256：`af8de62ede8893ec143b0aa920085634af9eb9651bff2d6ee35a14577e0e7269`。

## 重建

源码根有 `rebuild_re3.ps1` 和 `package_re3.py`。使用 Python 3、Node.js、PowerShell 7、Rust (`aarch64-linux-android`)、`rust-anything 6.3.0`、NDK r27c 和 Android Build Tools。从解压的源码目录执行，输出指定为新文件：

```powershell
$env:PI_SCRATCH_DIR = 'C:\work\tmp'  # 已存在的临时目录，不放在源码目录内
.\rebuild_re3.ps1 -Source . -Ndk C:\android\android-ndk-r27c `
  -OriginalZip C:\inputs\original-re3.zip -ApkSigner C:\android\build-tools\37.0.0\apksigner.bat `
  -OutputZip C:\work\Soc-RE3-threads.zip
```

`-OriginalZip` 指最初提供的 Soc RE3 包，用于提取并校验原签名 APK，不是 JZzz 附件。上游基线：`Mess1on/Soc-Freqcap@b63786003d2ff1f793b63d85a837c6796bad4c83`。
