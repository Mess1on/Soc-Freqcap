# 开发与自检

（返回 [README](../README.md)）

## R4 Preview 2

独立候选：`bash rust/ci/module.sh`（Linux Actions），只接受 9 个 Rust crate、锁文件和固定资源；`r4/package/cleanroom.py --check` 仅列验输入。`preview-evidence` 存放 `preview-inputs.json` 及 `r4/flash/` 的依赖、链接图、ELF 指纹与载荷清单。`candidate/r4-preview.bin` 仅为 60 项暂存包，非可刷 ZIP。配套签名主机从项目根执行：

```sh
python3 r4/package/seal.py candidate/r4-preview.bin preview-evidence/r4/flash signed.apk "$ANDROID_HOME/build-tools/35.0.0" Soc-2601221-Preview.zip
```

检查原预览包名和证书，核验签名，合并为 24 项、19 条校验记录。默认数据和适配文件合为 36 段。独立帧探针已移除，FAS 只作观测。旧版安装器与热安装说明不能用于此包。只允许管理器刷包并重启。本分支 CI 不发布生产包。下面的数据目录、旧台架与历史编译命令仅用于维护、对照；历史文件名与新版不必相同。

数据目录（`/data/adb/soc_freqcap`，0700，升级不动它）：

```
socfreq.conf           当前配置（用户在页面上改的就是这一份）
games.txt              当前名单
app_modes.conf         分应用档位（pkg=full / keep / pkg=NN / pkg=NN:NN）
vendors.txt            发行商词典（只给 WebUI 挑候选用）
games.base.txt         上次装机时"包里那份名单"的留档，只用于名单合并
socfreqd.lock          单实例锁（里面是 pid）
socfreqd.log           日志
state                  守护状态快照
run/heartbeat          软链 → /dev/soc_freqcap/heartbeat（心跳/状态在 tmpfs，避免每轮弄脏 F2FS）
run/status             软链 → /dev/soc_freqcap/status（game/normal、前台、pid 等运行侧字段）
run/*.saved            还原账本，必须留在 /data（崩溃/重启后靠它还原节点）
pause                  存在 = 看门狗不再拉起守护
labels.tsv             应用名缓存（pkg<TAB>apk路径<TAB>名字）：按 APK 路径判新装/升级
                       （路径里那个随机后缀每次更新都会变），所以不需要时间型过期
dsleep.conf            深度睡眠配置：enable=0/1 + 每行 white=包名（新装默认开）
ds_state               深睡状态与两张唤醒榜（dsactive / dsw / dswc / wcsince）
ds_wakes.conf          唤醒榜持久化（boot= / since= / A=当次 / S=累计）
ds_snap.conf           深睡中才存在；里面是本次临时加白的名单（旧版还有 Doze 常量原值）。
                       正常退出会删掉，启动时发现它还在 = 上次被杀，按它还原
ds_stats.conf          上次深睡退出时的当次榜快照
dsleep.log             深度睡眠日志（进出、被系统弹出、加白、拔电重置）
override.conf          机型适配表（自动探测扑空时才按它兜底）。正常来源是装机脚本
                       从包里的 adapt/ 按 #match 命中后装进来的，第一行带 #from adapt/ 标记
adapt.conf             装机按 #match（brand/model/soc/cores）选中的运行时适配表
                       （cpuset_ / gov_ 行）；守护优先读它，没有才退回模块内 adapt/<soc>.conf
icon/                  WebUI 图标缓存（<包名>.<APK 的 mtime>.<取图算法版>.b64
                       外加同名 .via 来源标记；改选图规则时把 api.sh 里的 ICON_ALGO +1，
                       老缓存里选错的那些会自然失效，不用叫用户手动清）
run/                   journal 与运行时文件
  nodes.saved            数值节点原值 + 权限
  perms.saved            只记权限（游戏期放宽到 666 的那批）
  govs.saved             调速器名字
  ppm.saved              MTK PPM 每个 cluster 的原值（第二道锁）
  msm.saved              高通 msm_performance 的原始整串（第二道锁）
  status                 首页读的状态
  boot_boost_until       开机满血窗口的截止秒（/proc/uptime 口径）
  dsleep.pid             深度睡眠守护的 pid（看护和停止都按它 + /proc cmdline 认人）
  freeze.saved           冻结账本（后端/组路径 + pid|starttime|包名）；解冻的唯一依据
  freeze.queue           待冻结队列（pid|starttime|包名），冻结窗口结束就清空
```

**名单怎么跟着版本升级。** 上面那句"升级不动数据目录"会带来一个副作用：
包里精选名单新增的游戏，升级时进不了用户机器，数据目录里那份是装机那天的旧版，
新条目一个都盖不进去。所以装机脚本做的是三方合并，基准就是 `games.base.txt`：

| 情况 | 结果 |
|---|---|
| 包里有、基准里没有 | 补进用户名单（这就是升级通道） |
| 基准里有、包里没有 | 从用户名单删掉（上游下架的条目） |
| 用户自己加的 | 基准和包里都没有它 → 两个差集都不含，不动 |
| 用户自己删的 | 包和基准都还有 → 不属于"新增"，不会被塞回去 |

从没有基准的老版本直升时只做"补新增"、不做删除：那种情况下分不清
"用户自己加的"和"上游删掉的"，宁可多留几条，也不能把人自己加进去的包删掉。

## 自检

先跑当前共用 WebUI 的回归（不连接设备、不写真实节点）：

```sh
node src/test_ui_parity.js
python3 src/test_parity_api.py
bash src/test_v25_api.sh
bash src/test_deep_sleep.sh
# App 构建完成后检查实际 APK，而不是只看 Gradle 声明
python3 src/test_apk_parity.py /path/to/Soc-Freqcap-APP/app/build/outputs/apk/release/app-release.apk
```

V2.5：`bash src/test_install_merge.sh --beta9` 检查新装及升级保留封顶/调优设置。用 Android NDK 加 `-DSF_TEST -static` 编译自检版，在设备临时目录运行 `test_real v25 <临时目录>`；不启动守护、不写实际频率节点。`test_real perf` 可只读验证硬件计数器是否可用。

内核调优专项：以相同参数构建自检版，在设备空的临时目录运行 `test_real ktune <临时目录>`。测试使用模拟 policy 与调速器节点，不启动线上守护。只读实机诊断使用 `socfreqd ktune_info`。

下方部分旧 WebUI 台架基于早期页面的源码锚点。它们仍保留旧协议用例，但页面改版后已有锚点不匹配，不作为现行双端验收门槛；改版后新增的功能回归在 `test_ui_parity.js` 集中维护。

```sh
bash src/test_api.sh      # 配置写入校验与图标取图链路（PC 上可跑）
sh src/test_watchdog.sh   # 看门狗存活判据（PC 上可跑）
sh src/test_deep_sleep.sh # 深睡状态机：进入/媒体加白/亮屏还原/崩溃快照 + 巡检开销（桩 dumpsys）
sh src/test_hotinstall.sh # 热安装脚本：停旧/起新、暂停保持、深睡按开关拉起
sh src/test_install_merge.sh  # 装机迁移段台架：配置搬家/补键 + 名单三方合并
sh src/test_action_keys.sh    # action.sh 音量键状态机（假 getevent 喂剧本）
node src/test_contract.js # 跨文件契约（导出键、协议、接线），要七个参数，见下
node src/test_ovr_ui.js webroot/index.html   # 芯片适配卡片：同样喂真 api.sh 的 ovr_show/pkg/ovr_clear
node src/test_func_ui.js webroot/index.html webroot/api.sh  # 功能页档位：档位值要落在后端校验区间内
node src/test_ds_ui.js webroot/index.html   # 睡眠页：state 解析、状态条、双榜、豁免名单与开关调用
node src/test_about_ui.js webroot/index.html # 关于页：标记被 shell 吃掉时从 module.prop 行恢复
node src/test_theme_ui.js webroot/index.html # 主题：保存优先 / 系统偏好兜底 / localStorage 禁用
node src/test_gpu_preview.js webroot/index.html # GPU 预览：设定值吸附 + 最低频点回落
node src/test_icons_ui.js webroot/index.html  # 应用名字/图标：labels 串行、图标小批失败重试、不误记"没图"
node src/test_pkgrow_ui.js webroot/index.html # 行构造：缓存命中的名字/图标要在插入文档前就画上
node src/test_apps_search.js webroot/index.html # 应用搜索：中文别名（相机 → camera）与不误伤
node src/test_mutation.js # 变异测试：证明用例真能抓到解析 bug
node src/test_bridge.js webroot/index.html   # 三种管理器的桥接
node tools/test_appinfo.js # 应用名/图标读法对着 SDK 的 aapt2 比答案（见下）
# 下面这两份要在手机上跑（PC 上跑不了 aarch64 二进制）：
sh   tools/smoke_ondevice.sh   # 装机后的现场核对
sh   tools/sandbox_probe.sh    # 芯片适配兜底路径（造一台探测不到的假机器，见上）
```

`test_install_merge.sh` 是把 `customize.sh` 里那段**抠出来**在临时目录里跑的，
不是照抄一份逻辑到测试里：装机脚本只在刷机的时侯跑一次，
PC 上其余自检碰不到它，抄一份就会和原脚本各自漂移。

`tools/test_appinfo.js` 解决的是另一类问题：`src/appinfo.c` 那份 AXML /
`resources.arsc` 的读法，在这台 Windows 上**根本执行不了**
（NDK 只产 arm64 的安卓二进制，本机没有 host gcc、也没装 WSL），
所以"偏移抄对没有"没法靠跑一遍确认。做法是先有一份能跑的参照实现
（`tools/apklabel.js`，同一套算法的 JS 版），拿本机 SDK 的
`aapt2 dump badging` 当权威答案比：两边的 `application: label=` 和 `icon=`
必须一致，C 那份才是照着已经验过的偏移抄的。
本地没有可测的 APK 或没有 aapt2 时这组会整组跳过并明说"没验"，不会假绿。
代价也要写在这儿：**参照实现和 C 是两份**，改了格式判定要两边一起改，
所以两边的注释里都标了同一组实测样本。

`test_contract.js` 要**七个**参数，顺序固定：

```sh
node src/test_contract.js src/socfreqd.c webroot/index.html \
     socfreq.conf webroot/api.sh README.md games.txt src/icon.c \
     [比对基准脚本]
```

少传这七个里的任何一个都会在开头就报"参数不对"并打印用法（`exit 2`），
不会跑到一半才崩在某个 `readFileSync(undefined)` 上。

末尾还有一个**可选**参数：同类接口脚本，用来做相似度对比。
它不随本包发布，没传就跳过那两条，其余检查照跑：

```sh
node src/test_contract.js ... src/icon.c
```

可选参数只用于本地相似度自检；不传就跳过，不影响其余检查。

各项的具体条数以脚本最后一行打印的 `全部通过 (N)` 为准，
这里不写死数字：每加一批断言它就会烂一次，写在文档里的数必然比代码旧。

> 这条当初是必填的。当时的想法是"少一个输入还假装全绿，比报错更糟"，
> 但它挡住的不是自己的自检，而是别人的：外部用户手上根本没有
> 别人的 `api.sh`，照着 README 敲第一步就 `exit 2`，后面一条都跑不到。
> 缺输入该跳过还是该报错，取决于那个输入是不是只有作者才有，
> 前七个是本仓库自己的文件，必须齐全；第八个不是。

接口约定：成功输出数据到 stdout，失败输出 `E/<原因码>` 到 stderr 并返回非零。
原因码（`BAD_PKG` / `RANGE` / `VERIFY` / `NO_CONF` / `WRITE` …）是给程序看的，
不混进 stdout，因为 WebUI 拿 stdout 当数据解析，错误信息混进去整段就废了。

### 名单必须是 LF 结尾

`games.txt` 存成 CRLF 的话，游戏一个都列不出来，页面显示「本机已装 0 个」，
也不报错。原因：`grep -x` 要求整行相等，而 CRLF 的行尾多一个 `\r`，
和来自 `pm` 的包名永远对不上。安装时会自动去掉一次 `\r`，
但**平时用 Windows 编辑器改名单记得存成 LF**（VS Code 右下角点一下编码换）。

顺带说明为什么这类问题能在测试全绿的情况下溜到手机上：
开发机上跑的是 MSYS，它读文件时会翻译行尾、把 `\r` 吃掉，
于是「CRLF 匹配不上」在 PC 上根本不会发生。同类的还有 `mktemp`，
它在 PC 上有 `/tmp` 可写，在设备的 root shell 里没有。

```sh
# 装完在手机上查一遍（PC 上的测试替不掉这一步）
adb push tools/smoke_ondevice.sh /data/local/tmp/
su -c 'sh /data/local/tmp/smoke_ondevice.sh'
```

**前面那个 `sh` 不能省。** `adb push` 推过去的文件是 0644，没有执行位；
直接 `su -c '/data/local/tmp/smoke_ondevice.sh'` 会被内核拒绝，报
`Permission denied`。而这行报错出现在自检脚本的第一条命令之前，
看起来像是脚本本身坏了，实际上一条检查都还没跑到。
交给 `sh` 解释执行不需要执行位。（想直接跑也行，
`adb push` 之后补一句 `adb shell chmod 755 /data/local/tmp/smoke_ondevice.sh`。）

目录名取自 `module.prop` 里的 `id`（**不是**模块显示名 `Soc智能限频`）：
APatch 装在 `/data/adb/ap/modules/soc_freqcap`，就作为参数传进去。

```sh
su -c 'sh /data/local/tmp/smoke_ondevice.sh /data/adb/ap/modules/soc_freqcap'
```

> 目录写错时脚本会立刻退出并打出上面的用法。早退是有意的：
> 硬跑下去，`api.sh` 不存在 → `sh: cannot open` → `2>/dev/null` 吞掉 →
> 最后只剩一句"名单匹配不上"，把人往完全错的方向带。

**脚本内部调 `socfreqd` 时不能写成 `sh "$D/socfreqd"`。** shell 对"脚本操作数"
是读进来当命令解析、不是 `execve`，把 ELF 当脚本解析只会得到
`cannot execute binary file`，stdout 一行都没有，于是上面第 3 到 6 项
全都变成恒空判断，**代码全对也报 FAIL**。
`api.sh` 是真脚本，那几处 `sh "$API"` 保留才对。

只查七件事：游戏列表有没有内容、名单条数对不对、守护认不认得 SoC、
逐核频率表读没读到（`ncores` / `coremax_0` / `corepol_*`）、
新键接上了没有 + 守护读的是不是搬家后的配置、守护活着没有、
**这台机上的真 APK 读不读得出应用名和声明的图标**（前六项 PC 上都能验，
只有这一项必须上真机，酷安那种资源名被缩短过的包，
在临时目录里造不出第二个来）。

任何一项不合格就非零退出，并把接口的原样输出打出来。

算法与前台包名解析的自检要跑 aarch64 二进制，在设备上执行：

```sh
# 构建自检版（与守护同一批源文件，SF_TEST 下不编 main）
aarch64-linux-android21-clang -DSF_TEST -static -s -O1 \
     -Wall -Wno-unused-function -Wl,-z,max-page-size=16384 -o test_real \
     src/socfreqd.c src/icon.c src/appinfo.c src/adapt.c -lz
# 必须过一遍 TLS 对齐，否则推上手机直接 Abort：
#   executable's TLS segment is underaligned: alignment is 8, needs 64
node tools/fix_tls_align.js test_real
adb push test_real /data/local/tmp/
adb shell su -c /data/local/tmp/test_real
```

**这一份要在真机上跑，不能只 `-fsyntax-only`。** 构建脚本里那步只编译不执行，
所以曾经有一条断言（`snap_from_list` 低于最低频点时该返回什么）和实现各说各话了很久：
实现返回原值（写 0 会被内核拒、整档不封顶），用例却写着 0，只有真跑一次才会红出来。

`icon.c`、`appinfo.c` 和 `-lz` 都不能省：图标和名字都是从 APK 的 zip 条目里读的，
需要 `inflate`；少了 `src/icon.c` 会报 `undefined symbol: icon_from_apk`，
少了 `src/appinfo.c` 会报 `undefined symbol: appinfo_label`，
少了 `-lz` 会报 `undefined symbol: inflateInit2_`。

这里测试直接 include 守护源码，跑的就是线上那份代码，
刻意不把逻辑抄一份到测试里：两份实现会各自漂移，
抄的那份全绿而线上那份早已失效的情况很难被发现。

## Rust 迁移构建与边界

`rust/socfreqd-b41d` 的 R4 预览守护从 `r4/runtime/Cargo.toml` 直接构建 Rust-only ARM64 ELF；`r4/oracle/` 和 `src/` 仍是冻结行为对照，不能把对照 C 当成已完成的生产迁移。只有同一次 CI 同时证明 `obligations --check` 清零、`app lift` 通过、CLI/安装/恢复/真机 A/B 验收通过后，才可以切换默认生产入口；此前默认 R3 不变。

R4 App 的 AI 调节使用 Kin v3：先读 `kin_context`/`kin_prepare`，核对 `kin_tune_axes=1`、`kin_fresh=1`、双 CPU 簇、GPU 读回、温电和学习参数，再提交 `kin_apply`。CPU Min、Governor、WALT CAP 仍由系统管理。独立 `ktufps`/FPS probe 已移除；FAS 观察不是该探针，仍按原协议保留。

## 历史 C 构建（仅供对照，不用于 R4）

用随包分发的构建脚本，它比手敲编译命令多做了加载期的检查：

```sh
powershell -File tools/build_daemon.ps1
powershell -File tools/build_daemon.ps1 -dynamic   # 动态链接，省 700KB
```

**Windows PowerShell 5.1 和 PowerShell 7 都能跑**，不必特意装新的，
5.1 是系统自带的，上面这条命令直接可用。

（5.1 读 `.ps1` 时若文件没有 BOM 会按系统 ANSI 编码解码，
中文机器上是 GBK，中文注释和字符串全成乱码、报 ParserError，
而且退出码是 1，看着像"检查没过"。所以 `tools/` 下的脚本一律存成
UTF-8 with BOM，`pack.ps1` 会在打包前断言这一点。）

脚本会自己找 NDK（PATH / `ANDROID_NDK_HOME` / 标准 SDK 路径都试），
路径全部按脚本自身位置推导，放在任何目录下都能跑。

等价的手工命令（**四个参数都不能省**）：

```sh
aarch64-linux-android21-clang -O2 -static -s -Wall -Wextra \
     -Wl,-z,max-page-size=16384 -o socfreqd \
     src/socfreqd.c src/icon.c src/appinfo.c src/adapt.c -lz
node tools/fix_tls_align.js socfreqd
llvm-readelf -lW socfreqd | awk '$1=="TLS"{print "TLS = "$NF}'
llvm-readelf -lW socfreqd | awk '$1=="LOAD"{print "LOAD = "$NF}'
```

| 缺了 | 结果 |
|---|---|
| `src/icon.c` | `undefined symbol: icon_from_apk` |
| `src/appinfo.c` | `undefined symbol: appinfo_label`（名单只剩包名，图标也回不到"按声明取"那一条） |
| `-lz` | `undefined symbol: inflateInit2_`（图标取自 APK 的 zip 条目，要 inflate） |
| `-Wl,-z,max-page-size=16384` | `PT_LOAD` 对齐停在 4KB，Android 15+ 的 16KB 页设备拒载 |
| `fix_tls_align.js` | `PT_TLS` 对齐是 8，Bionic 直接拒载 |

最后两条 `awk` 是加载期自检：TLS 段的 align 必须 ≥ `0x40`，
每个 LOAD 段的 align 必须 ≥ `0x4000`。这两项不对的话守护在 `exec` 之前就被
linker 拒绝，用户看到的只是「无法连接守护」，没有 logcat、没有 stderr、
没有 rc，只能把 `socfreqd` 捞出来跑 readelf 才能定位，
所以必须在构建阶段挡住，不能指望用户来报。

动态链接的产物用另一套判据：**不应有 `PT_TLS`**（`.tdata` 交给 libc.so）
且**必须有 `PT_INTERP`**。`tools/check_loadable.ps1` 会按产物实际的链接方式
自动选判据，两种都不合格都 `exit 1`。

`-s` 是去掉调试信息，包体积从 3.3 MB 降到 745 KB。
剩下的体积主要是静态链接的 libc，换来的是不依赖任何系统 .so。

### 没有 NDK 时的 musl 构建（Linux / Alpine on ARM64）

只有原生 `gcc`、没有 NDK 的环境也能编出能跑的产物，用 musl 静态链接
替代 bionic。宿主机本身就是 aarch64 时不需要交叉工具链：

```sh
gcc -O1 -static -s -Wall -Wextra -Wl,-z,max-page-size=16384 \
    -I tools/musl_shim -o socfreqd \
    src/socfreqd.c src/icon.c src/appinfo.c src/adapt.c \
    tools/musl_shim/prop_shim.c -lz
```

三个关键点：

1. **`tools/musl_shim/sys/system_properties.h`**，musl 没有 bionic 的
   `sys/system_properties.h`，这个头补上 `__system_property_get` 的声明。
2. **`tools/musl_shim/prop_shim.c`**，实现 `__system_property_get`：
   直接 mmap 解析 `/dev/__properties__/` 下的 `prop_area`（bionic 的
   btree + `prop_info` 二进制布局），解析不到才回退 `/system/bin/getprop`。
   `sys.boot_completed` 一旦为 1 就永久缓存（它在巡检里被反复调用）。
   实测 12 项属性与 `getprop` 逐字一致，含空值边界。
3. **优化级别只能 `-O0` / `-O1`，不能用 `-O2` / `-Os`**，GCC 在
   `-O2`/`-Os` 下会把 `appinfo.c` 里的一处未定义行为优化成错误路径，
   表现是 `label` / `iconpath` 对真实 APK 全部返回空，而 `test_real`
   的合成夹具测不出来（自检仍然 480/480 全过）。同一份源码用
   `-O0`/`-O1` 编译立刻正常。`-O1` 与 `-O2` 产物体积只差 16 字节。

musl 静态产物**没有 `PT_TLS` 段**（TLS 由 musl 的 `__init_tls` 运行时分配），
所以不需要 `fix_tls_align.js`，Bionic 的 TLS 对齐检查只针对存在
`PT_TLS` 的 ELF。但 `PT_LOAD` 的 16KB 对齐仍然必须。

判据（`llvm-readelf` / `readelf`）：

| 项 | musl 静态版要求 |
|---|---|
| `PT_TLS` | 不存在（存在就得 ≥ 0x40） |
| `PT_LOAD` align | ≥ 0x4000 |
| 依赖 | 无 `PT_INTERP`、无 `DT_NEEDED` |

体积对参考：musl 331 KB vs bionic 928 KB。

### 两条只有真机才会暴露的加载期地雷

这两条都在 `exec` 之前被 Bionic 的 linker 拒绝，
守护一个字都没跑起来，页面上只显示「无法连接守护」，完全看不出真正原因。

**一、`PT_TLS` 的 `p_align` 是 8，而 Android 要求 >= 64。**

报错原文：

```
executable's TLS segment is underaligned:
alignment is 8, needs to be at least 64 for ARM64 Bionic
```

来源是 **NDK r25c 静态 libc 自带的 `.tdata`，不是本模块的代码**，
实测连 `int main(void){return 0;}` 编出来也一样是 `0x8`。
这个段是 `errno` 之类的东西，全静态链接的 C 程序都有。

r25c 的链接器没有 TLS 对齐的入口（`-z tlsalign=64` 被忽略，
`--tls-align=64` 直接报 unknown argument），所以只能在产物上补：

```sh
node tools/fix_tls_align.js socfreqd
```

只改 `p_align` 这 8 个字节，文件大小不变。
脚本改之前会核对 `p_offset % p_align == p_vaddr % p_align`
（loader 也会核对这一条，改完不自洽照样拒载），不自洽就报错退出。

**二、`PT_LOAD` 的 `p_align` 是 `0x1000`（4 KB），16 KB 页设备会拒载。**

Android 15+ 开始有 16 KB 页的机型。这个用链接器参数解决，
`-Wl,-z,max-page-size=16384` 实测在 r25c 上有效
（`p_align` 变成 `0x4000`，各段的 offset 和 vaddr 会一起重排，保持自洽）。

**两条都要在产物上核对，别信构建脚本自己说的"通过"：**

```sh
# 静态产物：TLS 对齐 >= 64，所有 LOAD 对齐 >= 0x4000
llvm-readelf -lW socfreqd | awk '$1=="TLS"{print "TLS align = "$NF}'
llvm-readelf -lW socfreqd | awk '$1=="LOAD"{print "LOAD align = "$NF}'
# 期望 TLS 那行 >= 0x40，所有 LOAD 那些 >= 0x4000
```

这两条不对的话，守护在 `exec` 之前就被 linker 拒绝，
用户看到的只是「无法连接守护」，没有 logcat、没有 stderr、没有 rc，
只能把 `socfreqd` 捞出来跑 readelf 才能定位。**这类问题要在构建阶段挡住，
不能指望用户来报。**

（`tools/build_daemon.ps1` 会自动跑上面那套 `awk` 断言，不合格时 `exit 1`；
`tools/check_loadable.ps1` 可以单独对任意 ELF 跑同一套判据。）

### 静态链接的取舍

动态链接（去掉 `-static`）确实没有 `PT_TLS`，体积还能从 745 KB 降到 37 KB
（`tools/build_daemon.ps1 -dynamic`，实测）。但本模块的 C 代码只用 libc
和系统调用，没有 pthread / dl / NSS，不存在必须运行时解析的符号。
为省 700 KB 换来"linker64 与 libc.so 版本对不上"这种失败模式，
对一个开机脚本不值得。只有想在 recovery 或极早期启动里跑才需要考虑。
