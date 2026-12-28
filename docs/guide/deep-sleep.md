# 深度睡眠与 Standby（R4 Preview 4）

[文档目录](../README.md) · [项目首页](../../README.md)

打开配套 App 的 **应用 → 休眠**。这里有两个开关：

- **深睡开关**：管理本模块的 Doze 请求和通知白名单。新装默认开启，升级保留原值。关掉它不等于关闭 Android 自带的 Doze。
- **深睡 SoC 降频（Standby）**：默认关闭，旧配置没写这个键也算关闭。只有深睡和熄屏保持封顶都开启、系统已进入深度空闲时，才尝试把本模块持有的 CPU/GPU 上限再降一档。关闭 Standby 不改变深睡开关、日常限频或名单。

## 我该开还是关？

| 使用情况 | 建议 |
| --- | --- |
| 只用本模块限频和系统原生 Doze，没有其他后台接管工具 | 可以试开 Standby。先用一晚测试消息、非关键闹钟、媒体、导航和亮屏恢复，再比较相同条件下的待机耗电。 |
| 使用墓碑、冻结、冰箱、NoActive 等后台休眠工具，或不确定谁在接管 | **必须关闭 Standby**，避免后台任务恢复时还受到额外限频。 |
| NoActive 或其他工具已管理强制 Doze、白名单或休眠唤醒 | **两个开关都关**，只留一个工具管理 Doze。仅关 Standby 不会阻止深睡脚本请求 Doze。 |
| Scene 等调度器或脚本会写同一 CPU/GPU 上限、切换核心分组（cpuset） | **必须关闭 Standby**，并避免让两个工具同时控制同一节点。仅安装了监视工具不等于它在调频。 |
| 常熄屏导航、听歌、开热点、投屏、下载，或依赖即时消息、重要提醒 | 优先关 Standby。若通知仍延迟，再关深睡开关，检查厂商后台权限。 |

检测到 NoActive 或外部强制空闲时，本模块会让路。无法识别所有第三方冻结工具，未提示冲突不代表可以叠加。开启后如遇亮屏卡顿，先关 Standby，再对比一次。

## 设置和核对

开关修改无需重启。固定限频和智能调度共用同一个选择。旧版 App 没有入口时可用以下命令，按需执行其中一条：

```sh
# 关闭额外降频（默认）
su -c 'sh /data/adb/modules/soc_freqcap/api.sh conf_set DEEP_SLEEP_FREQ 0'
# 仅在没有冲突且希望试用时开启
su -c 'sh /data/adb/modules/soc_freqcap/api.sh conf_set DEEP_SLEEP_FREQ 1'
```

`DEEP_SLEEP_FREQ` 存在 `/data/adb/soc_freqcap/socfreq.conf`，只接受 `0` 或 `1`。重复、非法或缺失时不启用。配置导入、导出不转移这项选择。关闭深睡总开关时，Standby 偏好保留但不会生效。

```sh
su -c 'sh /data/adb/modules/soc_freqcap/api.sh conf_get | grep ^DEEP_SLEEP_FREQ='
su -c 'sh /data/adb/modules/soc_freqcap/api.sh status | grep ^standby_'
su -c 'sh /data/adb/modules/soc_freqcap/api.sh ds_state'
su -c 'sh /data/adb/modules/soc_freqcap/api.sh logs sleep 40'
su -c 'cmd deviceidle get deep'
su -c 'cmd deviceidle get force'
```

- `standby_enabled=1` 表示已允许，`standby_active=1` 表示本轮已确认至少一个额外限频请求。启用但未生效时先看 `dsphase`、`dsalarm` 和熄屏策略。
- `dsactive=1` 表示流程已启动，`dsidle=1` 表示最近一次确认系统 IDLE。两者都不能证明已降频、内核已挂起或实际省电。
- 深睡日志在 `/data/adb/soc_freqcap/dsleep.log`。频率日志在 `/dev/soc_freqcap/sleep.log`，重启后清空。比较 `screen_off`、`deep=IDLE` 和 `release` 的上限与瞬时频率（CPU 为 kHz，GPU 为 Hz，`-1` 表示未知）。`confirmed_axes` 是确认的降频项数，`external` 是外部改写项数，`pending` 是尚未交还的记录数。`handoff_ms` 只计交还耗时，不是完整亮屏耗时。

## 时序

1. 沿用 [V2.5 Beta6](https://github.com/Mess1on/Soc-Freqcap/tree/v2.5-beta6) 的请求节奏。熄屏放电满 **20 秒**，检查挂机游戏和提醒后准备名单。
2. 满 **60 秒**且保护检查通过后，系统已处于深层等待时才请求 `cmd deviceidle force-idle deep`。命令不受支持时尝试 `dumpsys`。ACTIVE、维护、外部接管或深层空闲被禁用时不强制。
3. 读回 `deep=IDLE` 且强制状态与本轮请求一致才报告空闲。自然进入的 IDLE 不认领。不修改全局常量、不冻结进程、不主动断网。
4. 成功后按 **1、5、30、60 分钟**复查，之后每小时一次。每轮最多等待 300 秒做维护，失败后 60 秒重试。挂起会延迟复查，不申请唤醒锁、不设唤醒闹钟。
5. 亮屏、插电、暂停、关闭或保护条件变化时撤销本轮请求。请求前登记快照和启动标识，解除失败保留快照。Android 只提供全局 force 标志，无法区分同时操作的两个工具。

## 闹钟与提醒

**设置明早的闹钟不等于今晚不能深睡。** Android 的 `setAlarmClock()` 可从 Doze 唤醒；普通 `RTC_WAKEUP`、`ELAPSED_WAKEUP` 或 `setExact()` 不保证按时送达。即便允许空闲执行，仍可能受配额、权限及厂商策略影响。

脚本分别核对墙钟和开机时间，合并各用户的下一闹钟、待发记录、下一次从空闲唤醒时间与用户启动计划。只有下一闹钟标题、零用户唤醒或无关定时任务，都不足以证明没有闹钟。

| `dsalarm` | 含义与动作 |
| --- | --- |
| `clear` | 明确无闹钟，或完整列表等证据共同通过。继续其他检查。 |
| `future` | 系统闹钟、允许空闲执行的提醒或用户启动计划在保护窗口之外。继续其他检查。 |
| `soon` | 30 分钟内有闹钟、提醒或无法可靠解码的提醒记录。撤回附加策略；系统保护窗口可以更长。 |
| `reminder` | 远期普通提醒未确认空闲豁免。只维护名单。 |
| `ordinary` | 明细不完整，只有部分旁证。只维护名单。 |
| `unknown` | 尚未检查、时钟异常、读取或解析失败。不放行。 |

## 频率和唤醒

深睡脚本不写频率。Rust 守护复核本次开机、脚本进程、空闲状态、放电和快速亮屏信号。按各簇与 GPU 的真实频表选下一档，不写固定 MHz，不改最低频率。节点归属、频表、下限或亮屏信号无法核实时跳过；复查不会逐次继续降档。不同 SoC 和系统按能力工作，不要求厂商私有接口。

检测到亮屏时，守护优先交还仍匹配本模块写入值的上限，不等待前台应用识别，不抬高厂商或温控已降低的上限。通过 `run/ds_event.fifo` 提示脚本退出。未确认恢复的记录保留待重试。游戏、媒体、可识别的通话、导航、热点和投屏优先。

## 配置、状态与排查

`/data/adb/soc_freqcap/dsleep.conf` 的 `enable` 控制深睡流程。`white=包名` 为永久豁免，`push=包名[:进程]` 按包处理，`nice=` 为保留项。旧 `doze=`、`appops=`、`freeze=` 不再控制功能。默认短信应用和识别到的播放应用按需临时加白。退出仅清理本轮临时项；关闭后保留原有永久名单、推送基包和 IM 同步规则。白名单不代替厂商后台权限。

仓库根目录运行 `bash rust/ci/test_sleep.sh` 可模拟验证时序、避让和恢复。真机对照时保持设备、网络、温度、时长和起始电量相近，一次只改一个开关。
