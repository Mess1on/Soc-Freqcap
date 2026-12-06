# UI 与核心对齐规范

> 后续维护者必读。**任何**新增/删除/改名配置项，都必须同时满足本文的三条铁律，否则视为不完整的提交。

---

## 一、三条铁律

### 1. 一个键，一个入口

同一个 `socfreq.conf` 键**只允许一个 UI 入口**。出现第二处就是 bug——两处各自显示缓存值，用户改 A 处、B 处不变，会以为是配置没生效。

历史踩坑记录：

| 键 | 曾经的错误做法 | 现在 |
|---|---|---|
| `CPU_PCT_*` / `GPU_PCT` | 性能强度卡 + 常态封顶卡 + 全局「日用调速」三处 | 只在「限频策略 → 性能强度卡」 |
| `BIG_OFFLINE` | 智能策略「允许分类关核」+ 全局「核心控制」 | 限频策略「核心控制」；智能策略只留分类语义 |
| `TH_*` | 全局配置 + 温控与省电页 | 只在「智能设置 → 温度控制」 |
| `QUIET_NIGHT*` | 智能设置 + 全局配置 | 只在「全局配置 → 低电与夜间」 |

### 2. UI 删掉的入口，核心必须同步停用

UI 不再暴露的键，核心要在 `load_cfg()` 末尾**固定默认值、不再读取 conf**，否则用户把旧 conf 带过来会得到「界面上找不到、但行为还在」的幽灵配置。

当前固定在 `load_cfg()` 末尾的（"UI 已移除的功能"段）：

```
CHG_UNCAP = 0        充电不限制（已移除功能）
TH_CAP    = 0        主动温控（已移除功能）
FSM_GAME_HINT = 1    游戏放开（固定开，不可配）
BG_LIGHT  = 0        后台压制（KTU 对齐固定关，不再写 cpuset/uclamp）
CAP_MIN_FOLLOW / CAP_MIN_LO/HI/PCT_LO/PCT_HI
CPU_MIN_PCT_BIG/MID2/MID/LITTLE
CPU_FLOOR_M / CAP_BACKEND
FSM_CPU_HI_IN/OUT、FSM_CPU_MOD_IN/OUT
FSM_GPU_GAME_IN/OUT、FSM_GPU_HI_IN/OUT
FSM_UP_S / FSM_DOWN_S / FSM_PAIR_S / FSM_WARMUP_S
FSM_DWELL_HEAVY_S / GAME_S / SUSTAIN_S / FSM_THERMAL_HOLD_S
FSM_JOINT / FSM_CUR_HEAVY / FSM_CUR_MOD
FSM_SKIN_HI/LO / FSM_ADPF_HI / FSM_HR_SOFT / FSM_HR_HARD
```

> **例外：`LIMITER` 不在这份清单里。** 它是活的配置项——界面「全局配置 → 辅助调速器」
> 有开关，`load_cfg()` 会读 conf 覆盖默认值。默认 0 只表示"默认关"，不是"固定关"。
> 早期版本把它误列进来，文档（说不读）和实现（在读）就打架了。

### 3. UI 放出来的开关，核心必须有实现

反向也一样：UI 上能点的项，`socfreqd.c` 里必须有对应字段和逻辑。不允许「只写 conf、核心不读」的假开关。

判断方法：在 `socfreqd.c` 里搜 `cfg_get("<键>"`，搜不到就是假开关，要么补核心，要么把 UI 项置灰并标注「当前核心未接入」。

---

## 二、字段归属（当前版本）

分组的依据是**谁在用它**，不是谁看起来相关。

### 全局配置（两种模式共用）

| UI | 键 |
|---|---|
| 辅助调速器 | `LIMITER` |
| 在 APP 中启用 | `LIMITER_APPS` |
| 在游戏中启用 | `LIMITER_GAMES` |
| 采样方式 | `LIMITER_SAMPLE` |
| 低电自动省电 | `AUTO_BATT` |
| 低电触发量 | `BATT_LOW` |
| 极低电阈值 | `BATT_CRIT` |
| 极低电降档 | `BATT_CRIT_CUT` |
| 夜间安静 | `QUIET_NIGHT` |
| 夜间巡检间隔 | `QUIET_NIGHT_S` |
| 夜间开始 / 结束 | `QUIET_NIGHT_START` / `QUIET_NIGHT_END` |
| WiFi / 网络 / 内存调优 | `SYS_TUNE` |
| 开机精简 | `BOOT_TRIM` |
| 后台内存回收 | `BG_TRIM` |
| 回收间隔 | `BG_TRIM_INTERVAL` |
| 高级阈值 | `ADV_THRESH` |

### 智能模式 → 智能设置

| UI | 键 |
|---|---|
| 智能模式 | `STRATEGY` |
| 主动调频 | `FSM_BOUNDS` |
| 低温性能 | `COOL_PERF` |
| 充电时也省电 | `CHARGE_SAVER` |
| 学习强度 | `FSM_LEARN_RATE` |
| 智能省电偏向 | `FSM_ALPHA` |
| 高耗电判定 | `DRAIN_HIGH` |
| 决策周期 | `FSM_TICK_S` |
| 开始降温温度 | `TH_HIGH` |
| 热保护温度 | `TH_PROTECT` |
| 压频起始 / 松手 | `FSM_TEMP_IN` / `FSM_TEMP_OUT` |
| 冷静 / 清凉 / 高温 / 极热 / 热否决 | `WARM_TEMP` / `COOL_TEMP` / `HOT_TEMP` / `VHOT_TEMP` / `VETO_TEMP` |

### 智能模式 → 智能策略

| UI | 键 |
|---|---|
| 六态上限（深度空闲…游戏） | `FSM_CPU_<状态>_BIG`、`FSM_CPU_<状态>_OTHER`、`FSM_GPU_<状态>` |
| 视频 / 社交 / 阅读各档封顶 | `app_categories.conf` 的各簇 / GPU 数值 |

应用归类在「应用策略」写入，`APP_PROFILE` 是未分类应用的兜底开关；`BIG_OFFLINE` 只在「限频策略」维护。

### 智能模式 → 智能监控

只读：`fsm`、`alpha`、`temp`、`psi`、`cur`、`batt`、`screen`、`cpucap_*`。

### 限频模式 → 限频策略

| UI | 键 |
|---|---|
| 性能强度（总滑杆 + 分簇 + GPU） | `CPU_PCT_BIG/MID2/MID/LITTLE`、`GPU_PCT` |
| 熄屏保持封顶 | `SCREEN_POLICY` |
| 超大核离线 | `BIG_OFFLINE` |
| 超大核最低频 | `BIG_MIN` |
| CPU 下限锁 | `CPU_MIN_LOCK` |

### 其他

| UI | 键 / 文件 |
|---|---|
| 应用策略 | `APP_PROFILE`、`CAMERA_HOLD` / `CAMERA_HOLD_PCT`；场景保存在 `games.txt` / `app_categories.conf`，既有手工 `app_modes.conf` 档位照常读取 |
| 后台与休眠 | `SOFF_INTERVAL`、`IDLE_INTERVAL`、`GAME_DND`、`GAME_CPUSET_FIX`；深睡及白名单在应用页「休眠」管理 |
| 诊断与日志 | `LOG_VERBOSE`、`PROBE_CADENCE` |
| 其他设置 | 导入 / 导出 / 重启 / 恢复默认 |

---

## 三、模式互斥规则

`STRATEGY` 只有两个值，两者写同一批键时必须互斥：

| 场景 | 规则 |
|---|---|
| 智能模式（`smart`） | 限频专属项（`CPU_PCT_*` 的批量修改、`BIG_MIN`、`CPU_MIN_LOCK`）**置灰只读** |
| 限频模式（`cap`） | 智能专属项（`FSM_*`、`TH_*`、`WARM~VETO`）**置灰只读** |
| 全局配置 | 两种模式都可改 |

实现方式：页面渲染时判断 `store.conf.STRATEGY === 'smart'`，把 `disabled` 传给 `cfgSwitch` / `cfgSlider` / `advSlider`，置灰并加 `.offrow`。

---

## 四、「使用场景」的语义

- 只有两个作者预设：`sav`（省电）、`bal`（均衡）。
- 点预设调用 `api.sh preset_apply <sav|bal>`，一次性写 `CPU_PCT_*`、`GPU_PCT`、`SUPPRESS`、`SUP_STYLE`、`TH_*` 等。
- 用户手动改动任意一簇上限后，`sceneOf()` 匹配不到预设，自动显示「自定义」——**自定义不是按钮，是推断出来的状态**。
- 不再提供「性能」档（全部 100%），需要时手动把滑杆拉满即可。

---

## 五、提交前检查清单

```
[ ] 新增的键：socfreqd.c 里有 cfg_get + 实际逻辑？没有就置灰
[ ] 删除的 UI 项：核心是否已固定默认、不再读 conf？
[ ] 同一个键是否只出现在一个页面的渲染函数里？（rg "<KEY>" webroot/index.html）
[ ] 改了 socfreqd.c：是否重新编译 aarch64 二进制并替换模块里的 socfreqd？
[ ] 改了 index.html：是否重新打模块包？App 的 assets 是构建时同步的，必须重编 APK
[ ] 页面标题、返回按钮：能否用系统返回手势回到上一级？
[ ] 深浅色：新增颜色是否用了 CSS 变量而不是硬编码？
```

检查命令：

```sh
# 键是否只在一处出现
rg -n "CPU_PCT_BIG" webroot/index.html

# 核心是否读取某个键
rg -n 'cfg_get\("LIMITER"' src/socfreqd.c

# 核心是否已固定某键（在「UI 已移除的功能」段内）
rg -n "UI 已移除的功能" -A 30 src/socfreqd.c
```

---

## 六、构建与发布

```bash
# 1) 核心（改过 socfreqd.c 才需要）
gcc -static -O2 -std=gnu11 -I tools/musl_shim \
  -o socfreqd src/socfreqd.c src/adapt.c src/appinfo.c src/icon.c \
  tools/musl_shim/prop_shim.c -lpthread -lm -lz

# 2) 模块包（WebUI + 核心）
zip -qr soc_module.zip module.prop service.sh customize.sh uninstall.sh \
  action.sh post-fs-data.sh socfreq.conf games.txt app_modes.conf \
  app_categories.conf vendors.txt socfreqd webroot scripts adapt META-INF \
  LICENSE NOTICE.md

# 3) App（WebUI 在 assets 里，必须重编）
cd app && ./gradlew assembleRelease
```

**App 与模块的关系**：仓库根 `webroot/` 是唯一界面来源，`:app:syncWebUi` 只同步页面和图片。App 调用已安装模块的同一份 `webroot/api.sh`，不附带核心或安装脚本，也不在启动时解除暂停。模块 ZIP 与 APK 应从同一提交构建。用 `src/test_apk_parity.py` 验证 APK 内的页面哈希。
