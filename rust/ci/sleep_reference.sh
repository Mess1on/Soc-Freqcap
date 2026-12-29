#!/usr/bin/env bash
# Frozen pre-migration reference, sourced only by the offline CI fixtures.
[[ ${BASH_SOURCE[0]} != "$0" && ( ${SOCFREQ_DATA_DIR:-} == /*/sf-* || ${SIM:-} == /*/sfc-uninstall-* ) ]] || exit 2
# V2.5 Beta6 的低功耗时序：熄屏放电 20 秒准备名单，满 60 秒请求深度空闲。
# 只在保护条件通过时收口，按 1/5/30/60 分钟复查，维护窗口不重压。
# 屏幕、充电、闹钟、外部接管和媒体优先；频率仍由主守护按账本处理。
# 不再冻结任何进程（墓碑功能已移除）；旧版本留下的冻结只在启动/退出时按账本解开。
# 所有系统改动先写存档/账本，退出、启动、卸载都逐项逆操作。
#
# 本文件被 service.sh 以后台进程拉起，也被 api.sh source 一次用于按存档还原。
# 只认 $0 的基名：直接执行时进主循环，被 source 时只加载函数。

CONF_DIR=${SOCFREQ_DATA_DIR:-/data/adb/soc_freqcap}
DSLEEP_CONF=$CONF_DIR/dsleep.conf
DS_SNAP=$CONF_DIR/ds_snap.conf
DS_STATS=$CONF_DIR/ds_stats.conf
DS_WAKES=$CONF_DIR/ds_wakes.conf
STATE_FILE=$CONF_DIR/ds_state
DS_IDLE_FILE=$CONF_DIR/run/ds_idle
# 主守护发布的状态（前台是谁、命中的游戏是谁）。只读不改。
DS_STATUS=${DS_STATUS:-$CONF_DIR/run/status}
LOG=$CONF_DIR/dsleep.log
PIDFILE=$CONF_DIR/run/dsleep.pid

SCREEN_OFF_DELAY=20
# 未激活时检查开关和屏幕；激活后接收 R4 的亮屏、供电及退出提示。
POLL_INTERVAL=10
# 事件只提示重新验证，不授予降频许可；无需本脚本再反复拉起 logcat 或看门子进程。
DS_ACTIVE_TICK=300
DS_ACTIVE_FALLBACK=30
# Doze 时序：熄屏满 60 秒尝试收口，之后按 1/5/30/60 分钟复查，不干扰系统维护。
# 冻结（墓碑）已从深睡里移除：本模块不再冻结任何进程，只保留 Doze。
# 这里保留一个恒为 0 的开关，是为了让下面"解冻清理"的代码还能跑 ，
# 升级上来的机器可能有旧版本留下的冻结账本/冻结组，必须照样解开。
DS_FREEZE_ENABLED=0
# 冻结移除之后，深睡只剩 Doze 这一件事，所以不再单设 Doze 开关：
# 打开「自动深度睡眠」就是做 Doze，关掉就是什么都不做。恒为 1。
DS_DOZE_ENABLED=1
DS_FREEZE_WINDOW=180
DS_FREEZE_RESCAN=60
# Doze 时序（对齐 AOSP DeepDoze）：
#   熄屏满 DS_DOZE_AT 秒 → 请求 force-idle deep；只认实际回读；
#   之后按 DS_DOZE_CHECK_MIN 里的分钟数复查，允许时才重新收口，
#   走完最后一项以后每 60 分钟一次。时间单位：延迟是秒，复查是分钟。
DS_DOZE_AT=60
DS_DOZE_CHECK_MIN="1 5 30 60"
# 进 Doze 被闹钟守卫挡下时，隔这么久再试一次（避免每轮 tick 都问 dumpsys alarm）。
DS_DOZE_RETRY=60
DS_FREEZE_BATCH=8
DS_FREEZE_GROUP_NAME=${DS_FREEZE_GROUP_NAME:-socfreq_ds}
DS_FREEZE_LEDGER=$CONF_DIR/run/freeze.saved
DS_FREEZE_QUEUE=$CONF_DIR/run/freeze.queue
DS_SCAN_PS=$CONF_DIR/run/freeze.ps
DS_SCAN_META=$CONF_DIR/run/freeze.meta
DS_SCAN_CAND=$CONF_DIR/run/freeze.cand
DS_EVENT_TMP=$CONF_DIR/run/ds_event.tmp
DS_EVENT_FIFO=$CONF_DIR/run/ds_event.fifo
# 脚本只发布本轮 IDLE 的核验结果，频率写入和恢复只由主守护执行。
# nice= 不碰；push= 只放行指定进程（pkg[:proc]）并注入 Doze 白名单。
DS_OPS_LEDGER=$CONF_DIR/run/ops.saved
# 白名单应用的 appops 账本：格式 pkg|op|old。
DS_APP_OPS_LEDGER=$CONF_DIR/run/ds_appops.saved
DS_LOCK_DIR=$CONF_DIR/run/dsleep.lock.d
# 唤醒统计 15 分钟、媒体名单 5 分钟维护一次；发布信号另需当轮媒体状态。
WAKE_SAMPLE_INTERVAL=${DS_WAKE_INTERVAL:-900}
MEDIA_CHECK_INTERVAL=${DS_MEDIA_INTERVAL:-300}
# 深睡期间每 5 分钟确认一次白名单还在：ColorOS 等 ROM 可能清掉系统白名单。
WHITE_RECHECK_INTERVAL=300
# 半小时内优先避让；系统更长的临近窗口仍由 DeviceIdleController 自己执行。
ALARM_GUARD_SEC=1800
MAX_WHITE=167
MAX_WAKE_APPS=63

ds_enabled=0
ds_active=0
ds_screen_off_ts=0
ds_added=""
# 本轮深睡里"已经处理过的用户白名单包"。不能拿 ds_added 代替：
# Doze 关掉时 ds_added 永远是空的，用它做守卫会让这段每轮都重跑一遍、每轮刷一行日志。
ds_white_seen=""
ds_alarm_checked=0
ds_alarm_logged=0
ds_alarm_wait=0
ds_alarm_reason=""
ds_alarm_status=unknown
ds_idle=0
ds_phase=waiting
ds_unforce_pending=0
ds_force_boot=''
ds_game_checked=0
ds_was_charging=0
ds_state_last=""
ds_quit=0
# 由主守护向本轮 FIFO 写入提示；不存在或打开失败时仍保留有界复查。
ds_event_ok=0
ds_event_on=0
ds_wait_pid=""
DS_NICE=""
DS_PUSH=""
# 冻结状态：冻结功能已移除，只剩"按账本把旧版本留下的冻结解开"这套还原用的状态。
ds_freeze_backend=""
ds_freeze_root=""
ds_freeze_group=""
ds_freeze_frozen=0
ds_freeze_done=0
ds_frozen=""
ds_doze_sent=0
ds_doze_checked=0
# Doze 复查阶梯：走到第几步、下一次复查的时刻、本轮维护最多睡多久。
ds_doze_step=0
ds_doze_next=0
ds_wait_sec=0
# 亮屏判定：节点优先，连续对不上就停用它，改问系统。
ds_scr_ok=1
ds_scr_bad=0
ds_scr_checked=0
ds_scr_hold=0
ds_scene_busy=0
ds_last_media=0
ds_last_white_check=0
ds_last_wake=0

# 双榜单：ds_cur_list 自上次拔电/开机累计；ds_run_list 每次进入深睡清零。
# 每行 "pkg count"，最多 MAX_WAKE_APPS 个应用。
ds_cur_list=""
ds_run_list=""
ds_wcsince=0
ds_cur_base=""

now() { date +%s; }
# dsleep.log 以前是全模块唯一没人裁的日志：service.log 有 tail -c 131072，
# socfreqd.log 有 log_trim，这份是裸追加。正常一天一百来行（约 10KB）不要紧，
# 但任何一条路径开始刷屏就再也收不住，这台机上出现过 5692 行重复日志、
# 一天涨 430KB，而且永不回收。口径和 service.sh 保持一致：超 256KB 只留最近
# 128KB，留下的必须是**新**的那一半（tail，不是 head）。
# 每 64 条才量一次大小，别在每条日志上都多跑一次 wc。
#
# shortcut: 不加锁。只有拿到运行锁的那个实例能把计数累加到 64 的倍数，
# 抢锁失败的进程只写一行就退出（api.sh source 本文件时也只写零星几条），
# 所以实际不存在两个进程同时裁剪、争同一个 $LOG.tmp。
ds_log_trim() {
    local n
    n=$(wc -c <"$LOG" 2>/dev/null)
    case "$n" in ''|*[!0-9]*) return 0 ;; esac
    [ "$n" -lt 262144 ] && return 0
    tail -c 131072 "$LOG" >"$LOG.tmp" 2>/dev/null && mv -f "$LOG.tmp" "$LOG" 2>/dev/null
    return 0
}
_ds_logn=0
log_ds() {
    echo "$(date '+%m-%d %H:%M:%S' 2>/dev/null) $*" >>"$LOG" 2>/dev/null
    _ds_logn=$((_ds_logn + 1))
    [ $((_ds_logn % 64)) -eq 0 ] || return 0
    ds_log_trim
    return 0
}

atomic_write() {
    local f="$1" perm="$2"
    # 管理器可能继承 umask 000；在发布前收紧权限，避免守护读到可写的租约。
    (umask 077; cat >"$f.tmp") 2>/dev/null &&
        chmod "$perm" "$f.tmp" 2>/dev/null &&
        mv -f "$f.tmp" "$f" 2>/dev/null && return 0
    rm -f "$f.tmp" 2>/dev/null
    return 1
}

# ============================ 基础检测 ========================================

# 返回 0=亮屏，1=熄屏。
#
# 主判据是背光/blank，直接读节点，不进 system_server。
#   - 节点说亮：直接信，不跑 dumpsys；
#   - 节点说灭：最多每 60 秒让 dumpsys 复核一次，防个别 ROM 亮度节点假归零；
#   - 节点连续 3 次和系统对不上：停用它，之后都问系统。
# 节点读不到时改问系统。无法确认熄屏时和亮屏一样让路。
DS_BL=${DS_BL:-/sys/class/backlight}
DS_FB_BLANK=${DS_FB_BLANK:-/sys/class/graphics/fb0/blank}

ds_screen_node() {
    local b v off=""
    if [ -r "$DS_FB_BLANK" ]; then
        IFS= read -r v < "$DS_FB_BLANK" || v=""
        case "$v" in 0) echo on; return ;; 1|2|3|4) off=off ;; esac
    fi
    for b in "$DS_BL"/*/brightness; do
        [ -r "$b" ] || continue
        IFS= read -r v < "$b" || v=""
        case "$v" in ''|*[!0-9]*) continue ;; esac
        if [ "$v" -gt 0 ]; then echo on; return; fi
        off=off
    done
    echo "$off"
}

# 大型系统快照直接走管道，避免外置 printf 的参数长度限制；末行校验命令退出码。
ds_probe_stream() {
    timeout 2 "$@" 2>/dev/null
    printf '\n__ds_probe_rc=%s\n' "$?"
}

# 系统口径：0=亮，1=灭，2=读不到。timeout 必须有，dumpsys 卡住不能带走整轮。
ds_dumpsys_awake() {
    local src w
    for src in power display; do
        w=$(ds_probe_stream dumpsys "$src" | LC_ALL=C awk '
            { s=tolower($0); gsub(/[ \t\r]/,"",s) }
            /Permission Denial|SecurityException|DUMP TIMEOUT/ { bad=1 }
            # 只认当前唤醒锁，不匹配历史日志。通话、导航和共享任务交给系统。
            s ~ /^mproximitypositive[:=]true$/ || s ~ /^proximity_screen_off_wake_lock/ ||
              (s ~ /^partial_wake_lock/ && s ~ /telecom|incall|voip|navigation|navigat|gnss|gpsprovider|tether|hotspot|mediaprojection|wifidisplay|miracast|screencast/) { busy=1 }
            s ~ /^(mwakefulness|minteractive|mscreenon|mscreenstate|displaypower:state)[:=]/ {
                wake=(s ~ /^mwakefulness[:=]/)
                sub(/^[^=]+=/,"",s); sub(/^[^:]+:/,"",s); sub(/[,;].*/,"",s)
                if (s ~ /^(awake|dreaming|on|on_suspend|true)$/ || (wake && s ~ /^[12]$/)) lit=1
                else if (s ~ /^(asleep|dozing|off|doze|doze_suspend|false)$/ || (wake && s ~ /^[03]$/)) dark=1
                else bad=1
            }
            END { if ($0!="__ds_probe_rc=0") exit 1; if (lit) print "on"; else if (bad) print "unknown"; else if (dark) print (busy ? "busy" : "off") }') || continue
        ds_scene_busy=0
        case "$w" in on) return 0 ;; off) return 1 ;; busy) ds_scene_busy=1; return 1 ;; unknown) return 2 ;; esac
    done
    return 2
}

ds_screen_on() {
    local n t
    if [ "$ds_scr_ok" = "1" ]; then
        n="$(ds_screen_node)"
        case "$n" in
            on)  ds_scr_bad=0; return 0 ;;
            off)
                t=$(now)
                # 刚对不上过：先按亮屏放过一分钟，别在两次复核之间反复进出深睡
                [ "$t" -lt "$ds_scr_hold" ] && return 0
                # 推进或续期时不能复用上一次的熄屏判断。
                [ "${1:-}" != verify ] && [ $((t - ds_scr_checked)) -lt 60 ] && return 1
                # 本轮入口已经流式核对过时，后续只重读背光，避免一轮重复 dump 大型 power。
                [ "${1:-}" = verify ] && [ "${ds_power_fresh:-0}" = 1 ] && [ "$t" -ge "$ds_scr_checked" ] && [ $((t - ds_scr_checked)) -le 2 ] && return 1
                ds_scr_checked=$t
                ds_power_fresh=1
                ds_dumpsys_awake
                case $? in
                  2) ds_scr_checked=0; return 0 ;;
                  0)
                    ds_scr_bad=$((ds_scr_bad + 1))
                    if [ "$ds_scr_bad" -ge 3 ]; then
                        ds_scr_ok=0
                        log_ds "亮屏节点连续 3 次和系统对不上，停用节点改问 dumpsys"
                    fi
                    ds_scr_hold=$((t + 60))
                    return 0
                    ;;
                esac
                ds_scr_bad=0
                return 1
                ;;
        esac
    fi
    ds_dumpsys_awake
    case $? in 1) return 1 ;; *) return 0 ;; esac
}

# 扫描所有电源节点：type 非 Battery 且 online=1 即充电中。
# 有些 ROM 的充电节点没有 online（或只有 battery/status），只看 online 会把
# "插着电"误判成"没充电"，那样深睡会在充电时照样压进 Doze。两个信号都看。
# DS_POWER_DIR 只给台架替换路径用；线上就是 /sys/class/power_supply。
DS_POWER_DIR=${DS_POWER_DIR:-/sys/class/power_supply}
ds_charging() {
    local d t o s unplugged=0 src result
    for d in "$DS_POWER_DIR"/*; do
        [ -r "$d/online" ] || [ -r "$d/status" ] || continue
        IFS= read -r t 2>/dev/null < "$d/type" || t=""
        if [ -r "$d/online" ] && [ "$t" != Battery ]; then
            IFS= read -r o < "$d/online" || o=""
            [ "$o" = 1 ] && return 0
        fi
        [ -r "$d/status" ] || continue
        IFS= read -r s < "$d/status" || s=""
        s=${s%$'\r'}
        case "$s" in
            Charging|Full|charging|full|Not\ charging|Not\ Charging) return 0 ;;
            Discharging|discharging)
                case "$t:${d##*/}" in Battery:*|*:battery|*:Battery) unplugged=1 ;; esac ;;
        esac
    done
    [ "$unplugged" = 1 ] && return 1
    # 没有可用的电池节点时，先查电池服务，再查电源服务。未知也要暂停。
    for src in battery power; do
        result=$(ds_probe_stream dumpsys "$src" | LC_ALL=C awk '
            { s=tolower($0); gsub(/[ \t\r]/,"",s) }
            /Permission Denial|SecurityException|DUMP TIMEOUT/ { bad=1 }
            s ~ /^(acpowered|usbpowered|wirelesspowered|dockpowered|mispowered|mplugtype)[:=]/ {
                key=s; sub(/[:=].*/,"",key); sub(/^[^:=]+[:=]/,"",s)
                if (s ~ /^(true|[1-9][0-9]*)$/) plugged=1
                else if (s ~ /^(false|0)$/) {
                    if (key=="mispowered" || key=="mplugtype") off=1
                    else unplugged[key]=1
                }
                else bad=1
            }
            s ~ /^status[:=](2|4|5|charging|full|notcharging)$/ { plugged=1 }
            s ~ /^status[:=](3|discharging)$/ { off=1 }
            END {
                if ($0!="__ds_probe_rc=0") exit 1
                if (plugged) print "on"
                else if (!bad && (off || (unplugged["acpowered"] && unplugged["usbpowered"] && unplugged["wirelesspowered"]))) print "off"
            }') || continue
        case "$result" in on) return 0 ;; off) return 1 ;; esac
    done
    return 2
}

# 默认短信应用：Doze 只会把它的 SMS 广播压到出 Doze 才发，用户看到的就是
# "解锁后一下收到半小时前的短信"。用户名单里没有它时，进入时临时加白，
# 退出时撤掉（和媒体保护同一套）。优先问系统角色，再退回旧 setting 和常见包名。
ds_sms_pkg() {
    local p
    p="$(cmd role get-role-holders android.app.role.SMS 2>/dev/null | tr -d '\r' | head -n 1)"
    case "$p" in ''|null) ;; *) echo "$p"; return 0 ;; esac
    p="$(settings get secure sms_default_application 2>/dev/null | tr -d '\r')"
    case "$p" in ''|null) ;; *) echo "$p"; return 0 ;; esac
    for p in com.hihonor.mms com.huawei.mms com.android.mms \
             com.google.android.apps.messaging com.samsung.android.messaging \
             com.oplus.mms com.coloros.mms com.miui.mms com.vivo.mms; do
        pm list packages "$p" 2>/dev/null | grep -qx "package:$p" && {
            echo "$p"; return 0
        }
    done
    return 1
}

# 墙钟既要像秒级时间戳，也要给 mksh 的 32 位运算留足余量。异常时不碰强制空闲。
ds_clock_valid() {
    case "$1" in *[!0-9]*|'') return 1 ;; 1*|2*) ;; *) return 1 ;; esac
    [ "${#1}" = 10 ] && [ "$1" -ge 1577836800 ] && [ "$1" -lt 2147400000 ]
}

# 一次合并各用户闹钟、唤醒计划和待发明细。仅有空标题不能放行。
# 末行附上采集退出码，避免管道吞掉超时（即使之前已有有效行）。
ds_alarm_scan() {
    { timeout 3 dumpsys alarm 2>/dev/null; printf '\n__ds_alarm_rc=%s\n' "$?"; } |
    LC_ALL=C awk -v now="$1" -v win="$ALARM_GUARD_SEC" '
    # 不在 shell 里算毫秒。过期、截断、单位不明不能当作没有闹钟。
    function stamp(v, t) {
        if (v !~ /^[1-9][0-9]*$/ || (length(v)!=10 && length(v)!=13)) return 0
        t=v+0
        if (length(v)==13) t/=1000
        return (t>=1577836800 && t<2147483648) ? t : 0
    }
    function clockrow(s, v,t) {
        # user:0 pendingSend:false time:... = 日期 = +偏移；也有 user 10: 数字、
        # AlarmClockInfo{triggerTime=...}、mNextAlarmClockForUser 的映射格式。
        sub(/^[ \t:=,{}]+/,"",s)
        sub(/^(for[ ]+)?(user(id)?|u)[ \t:=]*[0-9]+[ \t:=]*/,"",s)
        if (match(s,/^[0-9]+[ \t]*[:=]/) && RLENGTH<10) s=substr(s,RLENGTH+1)
        sub(/^[ \t]+/,"",s)
        if (s ~ /^pendingsend[ :=]+true/) bad=1
        sub(/^pendingsend[ :=]+false[ \t,]*/,"",s)
        sub(/^m?nextalarmclock[ \t:={]*/,"",s)
        sub(/^alarmclockinfo[ \t:={]*/,"",s)
        sub(/^(m?triggertime(millis)?|trigger|time)[ \t:=]+/,"",s)
        if (s ~ /^(none|null|\(none\))[ }]*$/) { known=1; return }
        if (!match(s,/^[0-9]+/)) { bad=1; return }
        v=substr(s,1,RLENGTH); t=stamp(v)
        if (!t || t<now || substr(s,length(v)+1,1) ~ /[a-z_.]/) bad=1
        else if (t-now<=win) soon=1
        else future=1
        known=1
    }
    # UserWakeupStore 输出相对于 nowELAPSED 的 +1d2h3m4s5ms，不是 RTC。
    function duration(s, total,u,k,rank,last) {
        if (s !~ /^[+][0-9]/) return -1
        s=substr(s,2); last=6
        while (match(s,/^[0-9]+(ms|d|h|m|s)/)) {
            u=substr(s,1,RLENGTH); s=substr(s,RLENGTH+1); k=u; sub(/^[0-9]+/,"",k)
            rank=(k=="d"?5:k=="h"?4:k=="m"?3:k=="s"?2:1)
            if (rank>=last || length(u)>10) return -1
            last=rank; total+=(u+0)*(rank==5?86400:rank==4?3600:rank==3?60:rank==2?1:0.001)
        }
        return (s=="" && total<=315360000) ? total : -1
    }
    # 普通 RTC 闹钟不一定注册为 AlarmClock。只在同一条待发记录内关联
    # 包名、组件、tag 和 origWhen；不把 task、*walarm*、统计榜当作用户提醒。
    function finish( s,v,t,strong,wake,allow,delta) {
        if (rec=="") return
        s=rec; rec=""
        gsub(/(^|[ \t])alarmclock[ :=]+(null|false)([ \t}]|$)/," ",s)
        # WAKE_FROM_IDLE 是唤醒能力，不是“马上要响”。仅在这条记录内找时间。
        wake=(s ~ /[ \t]flags[ :=]+0x[0-9a-f]*[2367abef]([ \t}]|$)/ || s ~ /^next wake from idle:/)
        allow=(wake || s ~ /[ \t]flags[ :=]+0x[0-9a-f]*[456789abcdef]([ \t}]|$)/ || s ~ /alarmclockinfo[{]/)
        if (match(s,/[ \t]flags[ :=]+[0-9]+([ \t}]|$)/)) {
            v=substr(s,RSTART,RLENGTH); sub(/^[ \t]flags[ :=]+/,"",v)
            if (int((v+0)/2)%2) wake=1
            if (wake || int((v+0)/4)%4) allow=1
        }
        # 原生明细的 triggerTime 是本地日期，不能把年份当作 Unix 秒。
        # 日期只提供闹钟身份，仍由同条 origWhen 判定时间，缺失一律避让。
        if (s ~ /alarm clock: *triggertime=/) wake=allow=1
        if (match(s,/m?triggertime(millis)?[ :=]+/)) {
            v=substr(s,RSTART+RLENGTH)
            if (v !~ /^[0-9][0-9][0-9][0-9]-[01][0-9]-[0-3][0-9] [0-2][0-9]:[0-5][0-9]:[0-5][0-9][.][0-9][0-9][0-9]([ \t},]|$)/) {
                sub(/[ \t},].*$/,"",v); t=stamp(v)
                if (!t || t<=now+win) { soon=1; return }
                future=1; allow=1
            }
        }
        # 宽窗周期维护不是提醒，但明确的唤醒标志永远优先。
        if (!wake && s ~ /^elapsed(_realtime)?_wakeup[ \t]/ &&
            s ~ /tag=[*]walarm[*]:com[.](android|coloros)[.]providers[.]calendar[.]intent[.](calendarprovider2|taskprovider)([ \t}]|$)/ &&
            s ~ /window[ :=]+[+]4h30m0s0ms([ \t}]|$)/ && s ~ /repeatinterval[ :=]+21600000([ \t}]|$)/ &&
            s !~ /alarmclock|deskclock|alert|remind|notify|notification|alarm_fired|闹钟|提醒/) return
        # 非唤醒 RTC 的刷新动作不等于响铃。去掉该动作后仍需检查同一记录的其它提醒证据。
        if (s ~ /^rtc[ \t]/ && s !~ /type[ :=]+[023]([^0-9]|$)/)
            gsub(/(tag=[*]alarm[*]:|action[ :=]+)com[.]google[.]android[.]gms[.]reminders[.]notification[.]action_refresh_time_reminders([ \t}]|$)/," ",s)
        # .alarm. / .clock. 常是普通定时器的命名空间，不能单凭这一段认作时钟。
        strong=(wake || s ~ /alarmclock|deskclock|bbkclock|clockpackage|reminder|alarmalert|alarm_alert|alarm_fired|event[_ .]?(alert|notify)|闹钟|提醒/ ||
                s ~ /com[.](android|miui|xiaomi|vivo|bbk|oplus|coloros)[.](alarm|clock)([ \/}:,]|$)/)
        if (!strong) {
            if (s !~ /calendar|todo|ticktick|com[.]google[.]android[.]apps[.]tasks|待办/) return
            # 日历/待办的同步、清理、刷新不是提醒。带明确提醒动作时仍以前者为准。
            if (s ~ /calendarsync|syncadapter|[._:]sync|cleanup|maintenance|widgetupdate|refreshwidget|jobscheduler/ && s !~ /alert|remind|notify|notification/) return
        }
        if (match(s,/origwhen[ :=]+[0-9]+([ \t},]|$)/)) {
            v=substr(s,RSTART,RLENGTH); sub(/^origwhen[ :=]+/,"",v); sub(/[ \t},]$/,"",v)
            if (s ~ /^elapsed|type[ :=]+[23]([^0-9]|$)/) {
                if (elapsed>0 && length(v)<=13 && v+0>elapsed) delta=(v+0-elapsed)/1000
            } else if (s ~ /^rtc|type[ :=]+[01]([^0-9]|$)/) delta=stamp(v)-now
            if (delta>win && delta<=315360000) {
                if (allow) future=1
                else reminder=1
                return
            }
        }
        # 只有相对时间、时基不明或无法解码的可靠提醒，宁可让路。
        soon=1
    }
    {
        s=tolower($0); sub(/^[ \t]+/,"",s); sub(/[ \t\r]+$/,"",s)
        if (s=="") next
        if (s ~ /permission denial|securityexception|dump timeout|timed out|exception occurred|error dumping|dump of service .* failed/) bad=1
        if (s ~ /^nowrtc[ :=]/) {
            v=s; sub(/^nowrtc[ :=]+/,"",v); sub(/[ =\t].*/,"",v)
            t=stamp(v); if (!t || t<now-10 || t>now+10) bad=1
            rtc=1
        }
        if (match(s,/nowelapsed[ :=]+[0-9]+/)) {
            v=substr(s,RSTART,RLENGTH); sub(/^nowelapsed[ :=]+/,"",v); elapsed=v+0
        }
        # 部分版本的下一闹钟段没有 none。独立核对用户唤醒计划、完整待发列表和每条标志。
        # “0 个用户唤醒”本身并不排除当前用户设置了闹钟。
        if (users_left>0) {
            if (s !~ /^userid: *[0-9]+, *userstarttime: /) { bad=1; users_left=0 }
            else {
                uid=s; sub(/^userid: */,"",uid); sub(/,.*/,"",uid)
                if (seen_user[uid]++) bad=1
                sub(/^.*userstarttime: */,"",s); dt=duration(s)
                if (dt<0) bad=1
                else if (dt<=win) soon=1
                else future=1
                users_left--; next
            }
        }
        if (s == "scheduled user wakeups:") { if (userstore++) bad=1; usersection=1; next }
        if (usersection && s ~ /^user wakeup store file path:/) next
        if (usersection) {
            usersection=0
            if (s ~ /^[0-9]+ user wakeups? scheduled:$/) {
                users_left=s+0; users_known=1
                if (!users_left) zero_users++
                next
            } else bad=1
        }
        if (counted && s == "lazyalarmstore stats:") { finish(); closed=1; next }
        if (s == "pending user blocked background alarms:") { blocked=1; next }
        # 部分 Android 版本没有跨用户启动功能。只在完整 UID 段后直接转入历史时认此布局。
        if (s ~ /^pending alarms per uid: *\[[^]]*\]$/ && closed && no_blocked) { uidtail=1; next }
        if (uidtail) {
            if (s=="app alarm history:" && !userstore) no_user_store=1
            uidtail=0
        }
        if (blocked) { blocked=0; if (s=="none") no_blocked=1; else unsafe=1 }
        if (s == "alarm stats:") complete=1
        # 部分系统在没有注册闹钟时直接换段。只有墙钟和逐条待发计数都吻合，
        # 才允许白名单阶段；不能把空段当成系统明确报告无闹钟。
        if (s ~ /^[0-9]+[ \t]+pending alarms?:$/) {
            finish(); history=0
            if (counted) bad=1
            if (section && !rows) ordinary=1
            section=0; counted=1; expected=s+0; records=0
            next
        }
        if (s ~ /^m?next[ ]*alarm[ ]*clock([ ]*information|foruser)?[ \t:=\[]/) {
            if (section && !rows) bad=1
            finish(); section=1; rows=0
            sub(/^m?next[ ]*alarm[ ]*clock([ ]*information|foruser)?[ \t:=]*/,"",s)
            if (s=="") next
        } else if (section && (s ~ /^(pending |batch |alarm stats|top alarms|last |next |__ds_alarm_rc=)/ || s ~ /alarm[{]/)) {
            if (!rows) bad=1
            section=0
        }
        if (section) {
            gsub(/\[[0-9]+\]/,"",s)
            n=split(s,a,/,[ \t]*([0-9]+[ ]*=|user[ :=]+[0-9]+[ :=]+)/)
            for (i=1;i<=n;i++) clockrow(a[i])
            rows++; next
        }
        if (s ~ /^(top alarms:|alarm stats|.*alarm history:|past.due alarms:|recent .*alarms:|last .*alarms:)/) { finish(); history=1; next }
        if (s ~ /^next wake from idle:/) {
            finish(); history=0
            if (s !~ /: *(null|none)$/) rec=s
            next
        }
        if (s ~ /^past.due non.wakeup alarms:/) { finish(); history=1; next }
        if (s ~ /^pending alarm/) history=0
        if (history) next
        if (s ~ /alarm[{]/ || s ~ /^(rtc|elapsed(_realtime)?)(_wakeup)?[ ]+#/) {
            finish(); rec=s
            if (counted && s ~ /^(rtc|elapsed(_realtime)?)(_wakeup)?[ ]+#[0-9]+: *alarm[{][^}]+[}]/) {
                records++; split(s,h,/[ \t]+/); sub(/^#/,"",h[2]); sub(/:$/,"",h[2])
                # 原生 Alarm.toString 在包名右括号处结束；有的厂商会额外输出 uid 和动作。
                if (closed || h[2]+0!=records || s !~ / type [0-3] origwhen [0-9]+ whenelapsed [0-9]+ [^}]+[}]( uid [0-9]+( |$)|$)/) unsafe=1
                typeid=(h[1]=="rtc_wakeup"?0:h[1]=="rtc"?1:h[1] ~ /_wakeup$/?2:3)
                if (!index(s," type " typeid " origwhen ")) unsafe=1
                kind=h[1]; needflag=1
            } else if (counted) unsafe=1
        } else if (s ~ /^(batch |pending |__ds_alarm_rc=)/) finish()
        else if (rec!="") {
            if (counted && !closed && s ~ /^type=/) {
                if (!needflag || index(s,"type=" kind " ")!=1 || s !~ / origwhen=.+ flags=0x[0-9a-f]+([ \t]|$)/) unsafe=1
                else flags++
                needflag=0
            }
            rec=rec " " s
        }
        else if (s ~ /^(alarmclock|alarmclockinfo)[ :={]/ && s !~ /[ :=](null|false)$/) soon=1
    }
    END {
        finish()
        proof=(rtc && elapsed>0 && expected>0 && flags==records && !unsafe && closed && no_blocked && complete)
        if ($0!="__ds_alarm_rc=0" || bad || usersection || users_left || (counted && records!=expected)) print "unknown"
        else if (soon) print "soon"
        else if (counted && (!proof || (ordinary && !users_known && !no_user_store))) print (ordinary && rtc ? "ordinary" : "unknown")
        else if (!known && !ordinary) print "unknown"
        else if (reminder) print "reminder"
        else if (future) print "future"
        else if (known || (ordinary && proof && (zero_users==1 || no_user_store))) print "clear"
        else print "unknown"
    }'
}

# 返回 0 表示让路。系统闹钟可由原生 Doze 提前唤醒；无此保障的普通提醒只观察。
ds_alarm_soon() {
    local nows result end
    ds_alarm_reason="闹钟信息不确定"
    ds_alarm_status=unknown
    nows=$(now) && ds_clock_valid "$nows" || return 0
    [ "$nows" -ge "$ds_alarm_checked" ] || return 0
    result=$(ds_alarm_scan "$nows") || return 0
    end=$(now) && ds_clock_valid "$end" || return 0
    [ "$end" -ge "$nows" ] && [ $((end - nows)) -le 10 ] || return 0
    ds_alarm_checked=$nows
    case "$result" in clear|soon|future|reminder|ordinary) ds_alarm_status=$result ;; *) return 0 ;; esac
    case "$result" in
        clear|future) return 1 ;;
        reminder) ds_alarm_reason="普通提醒未确认空闲豁免"; [ "${1:-}" = advance ] ;;
        ordinary) ds_alarm_reason="闹钟明细不完整"; [ "${1:-}" = advance ] ;;
        soon) ds_alarm_reason="闹钟或提醒临近" ;;
        *) return 0 ;;
    esac
}

# 主守护熄屏时隐藏旧前台包，但用独立标志保留游戏交权；旧核心仍兼容包名对照。
ds_game_active() {
    [ -f "$DS_STATUS" ] || return 1
    awk -F= '$1=="soff_game" && $2=="1" {game=1}
             $1=="game_pkg" {gp=$2} $1=="fg" {fg=$2}
             END {exit !(game || (gp!="" && gp!="-" && gp==fg))}' "$DS_STATUS" 2>/dev/null
}

# ============================ 配置 ============================================

ds_conf_write() {
    mkdir -p "$CONF_DIR/run" 2>/dev/null
    cat - >"$DSLEEP_CONF.tmp" <<'EOF'
# 深度睡眠配置
# enable=1 打开；0 关闭。关闭停止推进 Doze，保留永久豁免。
# 新装默认开；升级用户保留原来的值，不会被安装包改掉。
# 打开后：熄屏放电满 60 秒且保护检查通过时请求系统深度空闲，
# 并把 push= / 默认短信 / 正在播放的媒体临时加进 Doze 白名单。
enable=1
# 各 CPU 簇和 GPU 自动选择低于省电档的真实频点，仅深度空闲时生效。
sleep_caps=auto
# 每行一条 white=包名：完全豁免，深睡时也不受 Doze 限制（等同系统的「无限制」）。
# white=com.tencent.mm
# nice=包名：深睡不碰它（只是保留项，不影响 Doze）。
# nice=com.tencent.mobileqq
# push=包名[:进程]：按包加入 Doze 白名单，减少消息延迟。
# push=com.tencent.mm:push
EOF
    mv -f "$DSLEEP_CONF.tmp" "$DSLEEP_CONF" 2>/dev/null
    chmod 0644 "$DSLEEP_CONF" 2>/dev/null
}

DS_WHITE=""
ds_conf_raw=""
# 读一个 0/1 的标量键；缺省或值不合法就退回默认值。
# 有了它，冻结和唤醒锁这两项可以在不动代码、不改环境变量的前提下单独关掉，
# 用来做"开/关"对照，待机耗电这种问题，只有对照才说得清是谁的账。
ds_conf_opt() {
    local k="$1" d="$2" v
    [ -f "$DSLEEP_CONF" ] || { echo "$d"; return 0; }
    v=$(awk -v k="$k" '
        $0 ~ "^[[:space:]]*" k "[[:space:]]*=" {
            v = $0
            sub(/^[^=]*=/, "", v)
            sub(/#.*/, "", v)
            gsub(/[[:space:]]/, "", v)
            print v
            exit
        }' "$DSLEEP_CONF" 2>/dev/null)
    case "$v" in 0|1) echo "$v" ;; *) echo "$d" ;; esac
}
# 按内容热重载。不用 mtime：/data 下面 stat 的秒级时间戳会让
# "同一秒内连改两下"的第二下永远读不到（开关刚开又加白名单就会漏）。
ds_conf_load() {
    local raw
    [ -f "$DSLEEP_CONF" ] || ds_conf_write
    raw="$(cat "$DSLEEP_CONF" 2>/dev/null)" || { ds_enabled=0; ds_conf_raw=""; return 1; }
    [ "$raw" = "$ds_conf_raw" ] && return 0
    ds_conf_raw="$raw"
    ds_enabled=$(awk '
        /^[[:space:]]*enable[[:space:]]*=/ {
            v = $0
            sub(/^[^=]*=/, "", v)
            sub(/#.*/, "", v)
            gsub(/[[:space:]]/, "", v)
            print v
            exit
        }' "$DSLEEP_CONF" 2>/dev/null)
    [ "$ds_enabled" = "1" ] || ds_enabled=0
    DS_WHITE=$(ds_conf_list white)
    DS_NICE=$(ds_conf_list nice)
    DS_PUSH=$(ds_conf_list push)
    return 0
}

# 取某一类列表：一行一条 key=值，值里去掉注释/空白，输出逗号串。
ds_conf_list() {
    awk -v key="$1" '
        $0 ~ "^[[:space:]]*" key "[[:space:]]*=" {
            v = $0
            sub(/^[^=]*=/, "", v)
            sub(/#.*/, "", v)
            gsub(/[[:space:]\r]/, "", v)
            if (v != "") print v
        }' "$DSLEEP_CONF" 2>/dev/null | tr '\n' ',' | sed 's/,$//'
    return 0
}

ds_list_has() {
    case ",$1," in *",$2,"*) return 0 ;; esac
    return 1
}

# 列表里出现包名即算（忽略 :proc 后缀）。
ds_pkg_in_push() {
    local e
    for e in $(echo "$DS_PUSH" | tr ',' ' '); do
        [ "${e%%:*}" = "$1" ] && return 0
    done
    return 1
}

# 进程名（cmdline 第一段，通常是 pkg 或 pkg:proc）命中 push 列表。
ds_push_match_proc() {
    local e
    for e in $(echo "$DS_PUSH" | tr ',' ' '); do
        case "$e" in
            *:*) [ "$e" = "$1" ] && return 0 ;;
            *) [ "${1%%:*}" = "$e" ] && return 0 ;;
        esac
    done
    return 1
}

# push 列表里的包（去重、去掉 :proc），用于注入 Doze 白名单。
ds_push_pkg_list() {
    echo "$DS_PUSH" | tr ',' '\n' | sed 's/:.*//' | grep -v '^$' | sort -u | tr '\n' ',' | sed 's/,$//'
}

# ============================ Doze 原语 =======================================

# 只收像包名的行，滤掉 dumpsys 的段头。
# 两种格式都要认：AOSP 老格式是裸包名，ColorOS/新 AOSP 是 "类型,包名,uid"，
# 例：user,com.android.contacts,10107。只认 $1 的话后者一个都匹配不上，
# 整个快照恒为空，模块就分不清"这个包本来就在白名单里"，
# 每次进入都重新加一遍，退出时再按自己的账本删，
# 连用户自己手动加的白名单也会被当成"我们加的"撤掉。
ds_white_snapshot() {
    { timeout 3 dumpsys deviceidle whitelist 2>/dev/null; printf '\n__ds_white_rc=%s\n' "$?"; } | awk '
        BEGIN { FS = "[,[:space:]]+" }
        /Permission Denial|SecurityException|DUMP TIMEOUT|Unknown command|timed out/ { bad=1 }
        /^__ds_white_rc=/ || NF==0 { next }
        $1 ~ /^[A-Za-z0-9][A-Za-z0-9_.]*$/ && index($1,".") > 1 { list=list $1 ","; next }
        $2 ~ /^[A-Za-z0-9][A-Za-z0-9_.]*$/ && index($2,".") > 1 { list=list $2 ","; next }
        END { if ($0!="__ds_white_rc=0" || bad) { print "?"; exit 1 }; printf "%s",list }'
}

ds_white_add() {
    local pkg="$1" old="$2"
    [ "$old" != '?' ] || return 1
    case "$pkg" in ''|*[!A-Za-z0-9._]*) return 1 ;; esac
    case ",$old," in *",$pkg,"*) return 0;; esac
    timeout 2 dumpsys deviceidle whitelist "+$pkg" >/dev/null 2>&1
    # 部分 ROM 只认 cmd 这一路；两条都发，幂等。
    timeout 2 cmd deviceidle whitelist "+$pkg" >/dev/null 2>&1
    case " $ds_added " in *" $pkg "*) ;; *) ds_added="$ds_added $pkg" ;; esac
}

# 用户白名单里的包永远不移除（那是永久豁免）。
ds_white_del() {
    local pkg="$1"
    case ",$DS_WHITE," in *",$pkg,"*) return 0 ;; esac
    timeout 2 dumpsys deviceidle whitelist "-$pkg" >/dev/null 2>&1
    timeout 2 cmd deviceidle whitelist "-$pkg" >/dev/null 2>&1
}

# ============================ 快照 ============================================

ds_snap_write() {
    {
        for p in $ds_added; do echo "added=$p"; done
        # 记下这一轮有没有真的 force-idle 过。退出/崩溃还原时只撤销我们自己
        # 发起的 Doze：无条件 unforce 会把系统自己的（或者别的工具发起的）
        # 深度空闲一起取消，等于替别人反复重置 Doze 状态机。
        echo "dozed=${ds_doze_sent:-0}"
        [ "${ds_doze_sent:-0}" != 1 ] || printf 'boot=%s\n' "$ds_force_boot"
    } | atomic_write "$DS_SNAP" 0644
}

# 仅识别明确的深层状态。轻度空闲 mLightState、历史记录或错误文本不能冒充 IDLE。
ds_idle_get() {
    local key="$1" src value
    for src in cmd dumpsys dump; do
        value=$({
            if [ "$src" = dump ]; then
                ds_probe_stream dumpsys deviceidle
            else
                ds_probe_stream "$src" deviceidle get "$key"
            fi
        } | LC_ALL=C awk -v key="$key" -v src="$src" '
            function take(v) {
                if (key=="force") {
                    if (v=="TRUE" || v=="1") v="true"
                    else if (v=="FALSE" || v=="0") v="false"
                    else bad=1
                } else if (v !~ /^(ACTIVE|INACTIVE|IDLE_PENDING|SENSING|LOCATING|IDLE|IDLE_MAINTENANCE|MAINTENANCE|QUICK_DOZE_DELAY)$/) bad=1
                if (result!="" && result!=v) bad=1
                result=v
            }
            {
                if ($0 ~ /^__ds_probe_rc=/) next
                s=toupper($0); sub(/^[ \t]+/,"",s); sub(/[ \t\r]+$/,"",s)
                if (!length(s)) next
                if (s ~ /PERMISSION DENIAL|SECURITYEXCEPTION|DUMP TIMEOUT|TIMED OUT|ERROR DUMPING/) bad=1
                gsub(/[ \t]*[:=][ \t]*/,"=",s)
                if (src!="dump" && s !~ /=/) { take(s); next }
                n=split(s,a,/[ \t,]+/)
                for (i=1;i<=n;i++) {
                    if ((key=="force" && a[i] ~ /^MFORCEIDLE=/) || (key=="deep" && a[i] ~ /^M(DEEP)?STATE=/)) {
                        sub(/^[^=]*=/,"",a[i]); take(a[i])
                    } else if (src!="dump") bad=1
                }
            }
            END { if ($0=="__ds_probe_rc=0" && !bad && result!="") print result }') || continue
        [ -n "$value" ] && { echo "$value"; return 0; }
    done
    return 1
}

ds_force_state() { ds_idle_get force; }

ds_idle_clear() {
    ds_idle=0
    if [ -e "$DS_IDLE_FILE" ] || [ -e "$DS_IDLE_FILE.tmp" ]; then
        rm -f "$DS_IDLE_FILE" "$DS_IDLE_FILE.tmp" 2>/dev/null
    fi
}

# 仅在本轮验证通过后原子替换；不用墙钟，也不在正常续期之间删除信号。
ds_idle_publish() {
    local up rest start boot
    if [ "$ds_active:$ds_verified:$ds_unforce_pending" = 1:1:0 ] &&
       { [ "$ds_alarm_status" = clear ] || [ "$ds_alarm_status" = future ]; } &&
       read -r up rest < /proc/uptime; then
        up=${up%%.*}
        case "$up" in
            ''|*[!0-9]*) ;;
            *) start=$(ds_proc_start "$$"); boot=$(ds_boot_id)
               if [ -n "$start" ] && [ -n "$boot" ] &&
                  printf 'idle-v1 %s %s %s %s %s %s\n' "$$" "$start" "$boot" "$up" "$ds_doze_sent" "$ds_alarm_status" | atomic_write "$DS_IDLE_FILE" 0600; then
                   ds_idle=1
                   return 0
               fi ;;
        esac
    fi
    ds_idle_clear
}

ds_boot_id() { cat /proc/sys/kernel/random/boot_id 2>/dev/null; }

# 只有本次启动、本模块登记的请求才可撤销。系统已自行清除时不再发命令。
ds_unforce() {
    local current state src
    ds_idle_clear
    [ "$ds_doze_sent" = 1 ] || return 0
    # A legacy or damaged record with no unique boot cannot prove ownership.
    # Keep it for inspection; never unforce another controller's request.
    if [ -z "$ds_force_boot" ]; then
        ds_unforce_pending=1; return 1
    fi
    current=$(ds_boot_id)
    if [ -n "$ds_force_boot" ] && [ -z "$current" ]; then
        ds_unforce_pending=1; return 1
    fi
    if [ -n "$ds_force_boot" ] && [ "$current" != "$ds_force_boot" ]; then
        state=false
    else
        state=$(ds_force_state)
        for src in cmd dumpsys; do
            [ "$state" = true ] || break
            timeout 2 "$src" deviceidle unforce >/dev/null 2>&1
            state=$(ds_force_state)
        done
    fi
    if [ "$state" = false ]; then
        ds_doze_sent=0; ds_unforce_pending=0; ds_force_boot=''
        return 0
    fi
    [ "$ds_unforce_pending" = 1 ] || log_ds "解除强制 Doze 未确认，保留快照重试"
    ds_unforce_pending=1
    return 1
}

ds_snap_finish() {
    if [ "$ds_unforce_pending" = 1 ]; then
        { echo dozed=1; printf 'boot=%s\n' "$ds_force_boot"; } | atomic_write "$DS_SNAP" 0644
        return 1
    fi
    rm -f "$DS_SNAP"
}

# 快照还在 = 上次没走正常退出。启动时立即还原。
ds_snap_restore_if_any() {
    local c="" a added="" dozed="" boot="" nd=0 nb=0
    ds_idle_clear
    [ -f "$DS_SNAP" ] || return 0
    while IFS='=' read -r k v; do
        case "$k" in
            constants) c="$v" ;;
            added) [ -n "$v" ] && added="$added $v" ;;
            dozed) dozed="$v"; nd=$((nd+1)) ;;
            boot) boot=$v; nb=$((nb+1)) ;;
        esac
    done <"$DS_SNAP" 2>/dev/null
    if [ "$nd" -gt 1 ] || [ "$nb" -gt 1 ] || { [ "$dozed" = 1 ] && [ -z "$boot" ]; }; then
        # Preserve the *original* ambiguous snapshot, including legacy entries.
        ds_quit=1
        log_ds "强制空闲归属不明，保留快照，未发起解除请求"
        return 1
    fi
    if [ "$dozed" = 1 ]; then
        ds_doze_sent=1; ds_force_boot=$boot
        ds_unforce
    fi
    if [ "$c" = "@none" ]; then
        settings delete global device_idle_constants >/dev/null 2>&1
    elif [ -n "$c" ]; then
        settings put global device_idle_constants "$c" >/dev/null 2>&1
    fi
    for a in $added; do ds_white_del "$a"; done
    ds_snap_finish || return 1
    log_ds "检测到上次未正常退出，已按存档还原"
}

# ============================ 唤醒统计 ========================================

# 解析 dumpsys alarm 的 Top Alarms 段，输出 pkg=count。
# 段头在不同 ROM 上可能带前导空格（实测 OPPO/ColorOS 是 "  Top Alarms:"），
# 所以两个锚点都按行首空白容忍。同一应用会有多行（不同 alarm 类型），
# 必须按包名求和：逐行输出会让差分的基线和当前值一个取最后一行、一个取总和。
ds_wakes_collect() {
    timeout 3 dumpsys alarm 2>/dev/null | awk -v max="$MAX_WAKE_APPS" '
        /^[[:space:]]*Top Alarms:/ { in_top=1; next }
        in_top && /^[[:space:]]*Alarm Stats/ { exit }
        in_top && index($0," wakeups")>0 {
            line=$0
            pos=index(line," wakeups"); n=""
            for (i=pos-1; i>0; i--) {
                ch=substr(line,i,1)
                if (ch>="0" && ch<="9") n=ch n
                else if (ch==",") continue
                else break
            }
            if (n=="") next
            anchor=index(line,"alarms:")
            if (anchor>0) rest=substr(line,anchor+7)
            else { w=index(line," wakeups"); rest=substr(line,w+9) }
            sub(/^[[:space:]]*/,"",rest)
            if (rest ~ /^[A-Za-z0-9_]+:/) sub(/^[A-Za-z0-9_]+:/,"",rest)
            split(rest,x," "); pkg=x[1]
            gsub(/[^A-Za-z0-9._]/,"",pkg)
            if (pkg=="" || index(pkg,".")<=0 || n+0<=0) next
            if (!(pkg in sum)) {
                if (k >= max) next
                order[++k] = pkg
            }
            sum[pkg] += n
        }
        END { for (i = 1; i <= k; i++) print order[i] "=" sum[order[i]] }'
}

# 多行榜单不用 awk -v 传：toybox awk 遇到值里的换行会直接报
# "newline in string"，Android 上每轮都会失败。走环境变量，ENVIRON 原样取回。
ds_board_merge() {
    DS_BOARD_OLD="$1" awk -v max="$MAX_WAKE_APPS" '
        BEGIN {
            old = ENVIRON["DS_BOARD_OLD"]
            n=split(old, L, "\n")
            for (i=1; i<=n; i++) if (L[i] != "") { split(L[i], f, " "); board[f[1]]=f[2]+0; bcount++ }
        }
        { inc[$1]+=$2; if (!($1 in seen)) { order[++o]=$1; seen[$1]=1 } }
        END {
            for (i=1; i<=o; i++) {
                p=order[i]
                if (p in board) board[p]+=inc[p]
                else if (bcount<max) { board[p]=inc[p]; bcount++ }
            }
            for (p in board) print p, board[p]
        }'
}

# 负增量 = 系统计数器重置，丢弃该包本轮数据。
ds_wakes_delta() {
    DS_WAKES_BASE="$1" awk '
        BEGIN {
            base = ENVIRON["DS_WAKES_BASE"]
            n=split(base, L, "\n")
            for (i=1; i<=n; i++) if (L[i] != "") { split(L[i], f, "="); b[f[1]]=f[2]+0 }
        }
        { split($0, kv, "="); d=kv[2]-b[kv[1]]; if (d>=1) print kv[1], d }'
}

ds_wakes_save() {
    {
        echo "boot=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)"
        echo "since=$ds_wcsince"
        [ -n "$ds_run_list" ] && echo "$ds_run_list" | awk '{print "A "$1"="$2}'
        [ -n "$ds_cur_list" ] && echo "$ds_cur_list" | awk '{print "S "$1"="$2}'
    } | atomic_write "$DS_WAKES" 0644
}

# boot_id 变化 = 跨重启，两榜清零；读不到时按匹配处理，宁可续算不误删。
ds_wakes_load() {
    ds_cur_list=""; ds_wcsince=0
    [ -f "$DS_WAKES" ] || { ds_wcsince=$(now); return 0; }
    local saved_boot cur_boot
    saved_boot="$(awk -F= '$1=="boot" {print $2}' "$DS_WAKES" 2>/dev/null)"
    cur_boot="$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)"
    if [ -z "$saved_boot" ] || [ -z "$cur_boot" ] || [ "$saved_boot" = "$cur_boot" ]; then
        ds_cur_list="$(awk '$1=="S" { n=split($2, kv, "="); if (n==2) print kv[1], kv[2] }' "$DS_WAKES" 2>/dev/null)"
        ds_wcsince="$(awk -F= '$1=="since" {print $2}' "$DS_WAKES" 2>/dev/null)"
    fi
    [ -n "$ds_wcsince" ] || ds_wcsince=$(now)
}

ds_wakes_reset_on_unplug() {
    ds_cur_list=""
    ds_wcsince=$(now)
    ds_cur_base="$(ds_wakes_collect)"
    ds_wakes_save
    log_ds "唤醒统计：检测到拔电，榜单重新累计"
}

ds_wakes_update() {
    local cur delta
    cur="$(ds_wakes_collect)"
    [ -n "$ds_cur_base" ] && [ -n "$cur" ] && {
        delta="$(echo "$cur" | ds_wakes_delta "$ds_cur_base")"
        if [ -n "$delta" ]; then
            ds_cur_list="$(echo "$delta" | ds_board_merge "$ds_cur_list")"
            ds_run_list="$(echo "$delta" | ds_board_merge "$ds_run_list")"
            ds_wakes_save
        fi
    }
    ds_cur_base="$cur"
}

# ============================ 媒体保护 ========================================

# 仍只输出原有的媒体白名单包。另用退出码表示能否确认静音，分行的播放状态也要拦。
ds_media_playing() {
    local rc
    { timeout 2 dumpsys media_session 2>/dev/null; printf '\n__ds_media_rc=%s\n' "$?"; } | LC_ALL=C awk '
        /Permission Denial|SecurityException|DUMP TIMEOUT|timed out/ { bad=1 }
        {
            s=tolower($0); gsub(/[ \t\r]/,"",s)
            # 兼容 Sessions Stack - have N sessions 与 Media Sessions Stack - N sessions。
            if (s ~ /^((media)?sessions?stack-(have)?)?[0-9]+sessions?:?$/ || s ~ /^(mediasessions|sessions|sessioncount)[:=][0-9]+$/) {
                sub(/^[^0-9]*/,"",s); sub(/[^0-9].*/,"",s); count+=s+0; known=1
            }
            # 只有空状态导致歧义时才读音频服务；正在播放、缺会话和超时一律不放行。
            if (s ~ /^(state|playbackstate)[:=]null$/) { if (known) empty++; ambiguous=1 }
            if (s ~ /^(state|playbackstate)[:=]playing/) bad=1
            if (s ~ /playbackstate[{]/) {
                if (s ~ /playbackstate[{].*playbackstate[{]/) bad=1
                seen++
                if (s !~ /playbackstate[{]state=([012]|none(\(0\))?|stopped(\(1\))?|paused(\(2\))?)([,}]|$)/) bad=1
            }
        }
        index($0,"PlaybackState") && index($0,"{state=3") && index($0,"package=") {
            line=$0
            pos=index(line,"package=")
            pkg=substr(line,pos+8)
            split(pkg,x," ")
            sub(/[^A-Za-z0-9._].*$/,"",x[1])
            if (x[1]!="") print x[1]
        }
        END {
            if ($0!="__ds_media_rc=0" || bad || (!known && !seen) || (known && count!=seen+empty)) exit 1
            if (ambiguous) exit 7
        }'
    rc=$?
    # 无媒体会话不代表没有通话、音频导航或直接播放的播放器。
    case "$rc" in 0|7) ;; *) return "$rc" ;; esac
    ds_probe_stream dumpsys audio | LC_ALL=C awk '
        /Permission Denial|SecurityException|DUMP TIMEOUT/ { bad=1 }
        { s=tolower($0); gsub(/[ \t\r]/,"",s) }
        s ~ /^-?((actual|requested)mode|mmode)[:=](mode_(in_call|in_communication|ringtone|call_screening|communication_redirect|call_redirect)|[1-6])$/ { bad=1 }
        /^[ \t]*players:[ \t]*$/ { if (started) bad=1; started=1; next }
        started && !done && /ducked players piids:/ { done=1; next }
        started && !done && /[^ \t]/ {
            if ($0 !~ /AudioPlaybackConfiguration piid:/ || $0 !~ / state:(idle|stopped|paused|released)([ \t]|$)/) bad=1
        }
        END { if ($0!="__ds_probe_rc=0" || !done || bad) exit 1 }'
}

# 只查看服务当前的共享/投屏状态，不匹配历史。读不全就让系统自行 Doze。
ds_sharing_clear() {
    ds_probe_stream dumpsys tethering | LC_ALL=C awk '
        /Permission Denial|SecurityException|DUMP TIMEOUT/ { bad=1 }
        /^[ \t]*Tether state:/ { state=1; next }
        state && /^[ \t]*[^ \t]+ - (Available|Unavailable)State - / { next }
        state && /^[ \t]*Upstream wanted: *false[ \t]*$/ { state=0; done=1; next }
        state && /[^ \t]/ { bad=1 }
        END { if ($0!="__ds_probe_rc=0" || !done || bad) exit 1 }' || return 1
    ds_probe_stream dumpsys media_projection | LC_ALL=C awk '
        { s=tolower($0); gsub(/[ \t\r]/,"",s) }
        s ~ /^mediaprojection[:=]/ { sub(/^mediaprojection[:=]/,"",s); pending=1 }
        pending && length(s) { if (s=="null" || s=="none") empty=1; else bad=1; pending=0 }
        END { if ($0!="__ds_probe_rc=0" || !empty || bad || pending) exit 1 }'
}

# ============================ 后台冻结 ========================================
# 冻结第三方后台进程，替代“熄屏 20 秒就把整机压进 Doze”的高频做法：
#   T0 进入 → T+60s 收口 → 之后按 1/5/30/60 分钟复查。
# 只操作 /dev/freezer（或 v2 freezer）里的自有子组，不碰别的模块建的组。
# 所有改动先写 run/freeze.saved 账本；亮屏、关开关、启动、卸载都按账本解冻。

ds_proc_stat_after_comm() {
    local s
    s="$(cat "/proc/$1/stat" 2>/dev/null)" || return 1
    case "$s" in *") "*) s="${s##*) }" ;; *) return 1 ;; esac
    printf '%s\n' "$s"
}

ds_proc_start() {
    local s
    s="$(ds_proc_stat_after_comm "$1")" || return 1
    printf '%s\n' "$s" | awk '{print $20}'
}

# 选冻结后端：优先 v2（每进程原地冻结），其次 v1（独立 freezer 层级），最后 SIGSTOP。
#
# 为什么 v2 优先：cgroup v2 里冻结是**核心功能**（cgroup.freeze），它不会出现在
# cgroup.controllers 里，拿 controllers 去找 'freezer' 在任何 v2 系统上都不成立，
# 老代码就是这么一路掉到 SIGSTOP 的。判据改成"某个真实 cgroup 的 cgroup.freeze 可写"。
#
# 为什么 v2 上不另建顶层组：Android 已经按 uid / 进程分好了组，把进程搬出自己的
# uid 组会让 LMKD / PSI 看不见它的内存。v2 只能原地冻它自己那个 cgroup。
ds_freeze_probe() {
    ds_freeze_backend=""
    ds_freeze_root=""
    ds_freeze_group=""
    if [ "$DS_FREEZE_ENABLED" != "1" ]; then
        ds_freeze_backend="off"
        return 0
    fi
    local p m
    if [ -f /sys/fs/cgroup/cgroup.controllers ]; then
        for p in /sys/fs/cgroup/apps/cgroup.freeze /sys/fs/cgroup/cgroup.freeze; do
            if [ -w "$p" ]; then
                ds_freeze_backend="v2"
                ds_freeze_root="/sys/fs/cgroup"
                return 0
            fi
        done
    fi
    m="$(awk '$3=="cgroup" && $4 ~ /(^|,)freezer(,|$)/ {print $2; exit}' /proc/mounts 2>/dev/null)"
    if [ -n "$m" ] && [ -d "$m" ] && [ -w "$m" ]; then
        ds_freeze_backend="v1"
        ds_freeze_root="$m"
        ds_freeze_group="$m/$DS_FREEZE_GROUP_NAME"
        return 0
    fi
    # 两套 cgroup 都用不了就干脆不冻结。
    # 以前的兜底是 SIGSTOP：它能把任意进程按死在原地，一旦按到系统正在
    # 同步调用的进程（content provider / bound service），system_server 会
    # 卡在 binder 上，watchdog 60 秒后直接把整机重启，那正是"用着用着
    # 突然强制重启"最像的一条路径。宁可这次不冻，也不冒这个险。
    ds_freeze_backend="none"
    return 0
}

# ── v2：原地冻结 ────────────────────────────────────────────────────
# 只写进程自己那个 cgroup 的 cgroup.freeze，不迁移、不建组。
# 路径来自 /proc/<pid>/cgroup 里 "0::/..." 那一行（v2 统一层级）。
ds_v2_path_of() {
    awk -F: '$1 == "0" { print $3; exit }' "/proc/$1/cgroup" 2>/dev/null
}
ds_v2_file_of() {
    case "${1:-}" in ''|/) return 1 ;; esac
    printf '%s%s/cgroup.freeze\n' "${ds_freeze_root:-/sys/fs/cgroup}" "$1"
}
# 「现在是否真的冻住了」看 cgroup.events 的 frozen，而不是看 cgroup.freeze：
# 后者只是我们写下去的请求值；前者才是内核回报的实际状态。
# 也不能看 /proc 的进程状态，本来就在睡眠的进程被冻住后仍然是 S。
ds_v2_is_frozen() {
    local cg="$1" f
    case "$cg" in ''|/) return 1 ;; esac
    f="${ds_freeze_root:-/sys/fs/cgroup}${cg}/cgroup.events"
    if [ -r "$f" ]; then
        grep -q '^frozen 1' "$f" 2>/dev/null && return 0
        return 1
    fi
    f="$(ds_v2_file_of "$cg")" || return 1
    [ -r "$f" ] && [ "$(cat "$f" 2>/dev/null)" = "1" ]
}
ds_v2_write() {
    local f
    f="$(ds_v2_file_of "$1")" || return 1
    [ -w "$f" ] || return 1
    printf '%s\n' "$2" > "$f" 2>/dev/null
}

ds_freeze_move_root() {
    local pid="$1"
    case "$ds_freeze_backend" in
        v1)
            # 先 cgroup.procs：tasks 只搬主线程，别的线程留在冻结组里会解不干净。
            if [ -w "$ds_freeze_root/cgroup.procs" ]; then
                printf '%s\n' "$pid" > "$ds_freeze_root/cgroup.procs" 2>/dev/null
            elif [ -w "$ds_freeze_root/tasks" ]; then
                printf '%s\n' "$pid" > "$ds_freeze_root/tasks" 2>/dev/null
            fi
            ;;
        v2)
            printf '%s\n' "$pid" > "$ds_freeze_root/cgroup.procs" 2>/dev/null
            ;;
    esac
}

# pid 是不是还待在我们自己建的那个组里。
# 解冻不能只看账本：ColorOS 自带的冻结器（HANS）在同一个 /dev/freezer 层级上
# 运转，会把进程在 frozen/thaw/根组之间搬。账本记着"这个 pid 是我冻的"，
# 它其实早被系统搬走了；这时再按账本搬一次，等于把系统刚冻上的进程解开，
# 系统下一轮又冻回去，两边对着搬，待机时反复进出冻结最费电。
ds_pid_in_group() {
    local pid="$1" g="$2"
    [ -n "$pid" ] && [ -n "$g" ] && [ -f "$g/cgroup.procs" ] || return 1
    grep -qx -- "$pid" "$g/cgroup.procs" 2>/dev/null
}

# 这个 pid 是不是已经被别的冻结器冻住了。
# 两边都冻同一个进程没有意义，只会互相把对方刚冻上的解开。

# 清掉自己的残留组：先解冻，再把组里的进程迁回根组，最后删组。
ds_freeze_group_reset() {
    local g="$ds_freeze_group" p
    [ -n "$g" ] && [ -d "$g" ] || return 0
    case "$ds_freeze_backend" in
        v1)
            [ -w "$g/freezer.state" ] && echo THAWED > "$g/freezer.state" 2>/dev/null
            for p in $(cat "$g/cgroup.procs" 2>/dev/null; cat "$g/tasks" 2>/dev/null); do
                ds_freeze_move_root "$p"
            done
            rmdir "$g" 2>/dev/null
            ;;
        v2)
            [ -w "$g/cgroup.freeze" ] && echo 0 > "$g/cgroup.freeze" 2>/dev/null
            for p in $(cat "$g/cgroup.procs" 2>/dev/null); do
                ds_freeze_move_root "$p"
            done
            rmdir "$g" 2>/dev/null
            ;;
    esac
}






# 按账本/当前内存解冻。启动时也走这里：先 THAWED，再把进程迁回根组，
# 最后删自己的组；SIGSTOP 后端只发 CONT。
ds_freeze_thaw_all() {
    local b r g line pid st pkg cg led=""
    b="$ds_freeze_backend"; r="$ds_freeze_root"; g="$ds_freeze_group"
    if [ -f "$DS_FREEZE_LEDGER" ]; then
        b="$(awk -F= '$1=="backend"{print $2; exit}' "$DS_FREEZE_LEDGER" 2>/dev/null)"
        r="$(awk -F= '$1=="root"{print $2; exit}' "$DS_FREEZE_LEDGER" 2>/dev/null)"
        g="$(awk -F= '$1=="group"{print $2; exit}' "$DS_FREEZE_LEDGER" 2>/dev/null)"
        while IFS= read -r line; do
            case "$line" in *"|"*) led="$led$line
" ;; esac
        done < "$DS_FREEZE_LEDGER"
        # 账本每批都落盘，比内存里的 ds_frozen 全；两边并集会重复解冻同一 PID。
        [ -n "$led" ] && ds_frozen="$led"
    fi
    ds_freeze_backend="$b"; ds_freeze_root="$r"; ds_freeze_group="$g"
    [ "$b" = "v1" ] && [ -n "$g" ] && [ -w "$g/freezer.state" ] \
        && echo THAWED > "$g/freezer.state" 2>/dev/null
    for line in $ds_frozen; do
        # 不能用 ${line%%|*}：mksh 把 | 当成 ksh 模式的“或”，会切出空串。
        # 第 4 段是 cgroup 路径（v2 原地冻结靠它，v1 记的是自己的组）。
        IFS='|' read -r pid st pkg cg <<EOF
$line
EOF
        case "$pid" in ''|*[!0-9]*) continue ;; esac
        if [ "$b" = "sigstop" ]; then
            kill -CONT "$pid" 2>/dev/null
        elif [ "$b" = "v2" ]; then
            # 只解冻我们当初冻的那个 cgroup，且只在这个 pid 还是当初那个进程时
            # （pid 会被回收，starttime 变了就不是它了）。
            [ -n "$cg" ] || continue
            if [ -n "$st" ] && [ "$(ds_proc_start "$pid")" != "$st" ]; then continue; fi
            ds_v2_write "$cg" 0
        else
            # 只搬还在我们组里的。被系统冻结器搬走的就别抢回来：
            # 那不是我们的冻结，解了它等于逼系统重新冻一遍。
            ds_pid_in_group "$pid" "$g" && ds_freeze_move_root "$pid"
        fi
    done
    # 账本可能漏掉后来进组的子进程：按组里的实际 PID 再搬一遍，否则组删不掉，
    # 下一轮深睡会把这些进程连带冻上。（v1 专有，v2 没有组）
    if [ -n "$g" ] && [ -d "$g" ]; then
        for pid in $(cat "$g/cgroup.procs" 2>/dev/null; cat "$g/tasks" 2>/dev/null); do
            case "$pid" in ''|*[!0-9]*) continue ;; esac
            ds_freeze_move_root "$pid"
        done
    fi
    [ -n "$g" ] && [ -d "$g" ] && rmdir "$g" 2>/dev/null
    rm -f "$DS_FREEZE_LEDGER" "$DS_FREEZE_QUEUE" 2>/dev/null
    ds_frozen=""
    ds_freeze_frozen=0
    ds_freeze_done=0
    [ "$b" != "off" ] && [ "$b" != "none" ] && log_ds "冻结已还原（$b）"
}

# 启动/停止兜底：账本在就按账本解冻；只有自己的组在也要解冻清空。
# 冻结功能已移除，这里唯一的作用是"把旧版本留下的冻结解开"。
# 所以探测时临时把开关当 1：不是要冻，是要让 probe 找出组和挂载点，
# 否则开关关着时 probe 直接返回 off，残留组就永远没人清。
ds_freeze_restore_if_any() {
    local _en="$DS_FREEZE_ENABLED"
    DS_FREEZE_ENABLED=1
    ds_freeze_probe
    DS_FREEZE_ENABLED="$_en"
    if [ -f "$DS_FREEZE_LEDGER" ]; then
        ds_freeze_thaw_all
        return 0
    fi
    if [ -n "$ds_freeze_group" ] && [ -d "$ds_freeze_group" ]; then
        ds_freeze_group_reset
        log_ds "发现残留冻结组，已解冻并清理"
    fi
    return 0
}

# 第 i 步复查要等多少秒（i 从 0 开始）。走完列表就固定用最后一项。
ds_doze_interval() {
    local want="${1:-0}" i=0 v last=60
    for v in $DS_DOZE_CHECK_MIN; do
        last=$v
        [ "$i" -eq "$want" ] && { echo $((v * 60)); return 0; }
        i=$((i + 1))
    done
    echo $((last * 60))
}

# 发命令前保存本次启动的恢复凭据。无论命令超时还是进程退出，均能回收。
ds_doze_once() {
    local from="$1" src=cmd reply rc enabled at
    [ "$DS_DOZE_ENABLED:$ds_enabled:$ds_active:$ds_doze_sent:$ds_unforce_pending" = 1:1:1:0:0 ] || return 1
    case "$ds_alarm_status" in clear|future) ;; *) return 1 ;; esac
    case "$from" in INACTIVE|IDLE_PENDING|SENSING|LOCATING|QUICK_DOZE_DELAY) ;; *) return 1 ;; esac
    enabled=$(timeout 2 cmd deviceidle enabled deep 2>/dev/null) || enabled=''
    case "$enabled" in
        0|false) ds_phase=disabled; return 1 ;;
        1|true) ;;
        *) src=dumpsys; enabled=$(timeout 2 dumpsys deviceidle enabled deep 2>/dev/null) || return 1
           case "$enabled" in 1|true) ;; *) ds_phase=disabled; return 1 ;; esac ;;
    esac
    ds_force_boot=$(ds_boot_id) || return 1
    [ -n "$ds_force_boot" ] || return 1
    while :; do
        [ "$(ds_force_state)" = false ] && [ "$(ds_idle_get deep)" = "$from" ] || return 1
        if ds_screen_on verify || { ds_charging; [ $? != 1 ]; } || ds_game_active; then return 1; fi
        [ "$ds_scene_busy" = 0 ] && [ ! -e "$CONF_DIR/pause" ] && [ ! -e "$CONF_DIR/safemode" ] || return 1
        [ "$(ds_conf_opt enable 0)" = 1 ] || return 1
        at=$(now) && ds_clock_valid "$at" && [ "$at" -ge "$ds_alarm_checked" ] && [ $((at - ds_alarm_checked)) -le 15 ] || return 1
        ds_doze_sent=1
        ds_snap_write || { ds_doze_sent=0; return 1; }
        reply=$(timeout 2 "$src" deviceidle force-idle deep 2>&1); rc=$?
        case "$src:$reply" in
            cmd:*'Unknown command'*|cmd:*'not found'*)
                [ "$(ds_force_state)" = false ] || return 1
                ds_doze_sent=0; ds_snap_write || return 1
                src=dumpsys; continue ;;
        esac
        [ "$rc" = 0 ] && [ "$(ds_force_state)" = true ] && [ "$(ds_idle_get deep)" = IDLE ]
        return $?
    done
}

# 与亮屏退出走同一还原路径，不能只改标志位；退出后不复用之前的放行结果。
ds_alarm_yield() {
    local at="$1" why="$2"
    ds_idle_clear
    if [ "$ds_active" = 1 ]; then
        ds_exit "$ds_alarm_reason"
    elif [ -f "$DS_FREEZE_LEDGER" ]; then
        ds_freeze_thaw_all
    fi
    ds_alarm_wait=1
    ds_phase=alarm
    ds_alarm_checked=$at
    if [ $((at - ds_alarm_logged)) -ge 600 ]; then
        ds_alarm_logged=$at
        log_ds "$ds_alarm_reason，$why"
    fi
    ds_state_write
}

# 每轮先核对保护条件。自然 IDLE 不认领；被其他工具接管时只观察。
ds_doze_check() {
    local st t force due=0 previous="$ds_phase" end expected=false
    t=$(now) && ds_clock_valid "$t" || { ds_exit "时钟异常"; return 1; }
    ds_verified=0; ds_doze_checked=$t
    if ds_alarm_soon advance; then
        case "$ds_alarm_status" in
            ordinary|reminder) ds_doze_yield observe; return $? ;;
        esac
        ds_alarm_yield "$t" "暂不进入系统 Doze"
        return 1
    fi
    [ "$t" -lt "$ds_doze_next" ] || due=1
    if ! force=$(ds_force_state) || ! st=$(ds_idle_get deep); then
        ds_doze_yield unavailable; return $?
    fi
    if [ "$force" = true ]; then
        [ "$ds_doze_sent" = 1 ] || { ds_doze_yield external; return $?; }
        expected=true
    elif [ "$ds_doze_sent" = 1 ]; then
        # 系统已解除：先撤销本地所有权；不能把后来的外部请求当成自己的。
        ds_doze_sent=0; ds_force_boot=''
        ds_snap_write || { ds_exit "无法更新快照"; return 1; }
    fi
    case "$st" in
        *MAINTENANCE) ds_doze_yield maintenance; return $? ;;
        IDLE) ;;
        INACTIVE|IDLE_PENDING|SENSING|LOCATING|QUICK_DOZE_DELAY)
            [ "$due" = 1 ] || { ds_doze_yield system; return $?; } ;;
        *) ds_doze_yield system; return $? ;;
    esac
    media_read=1
    if ! media=$(ds_media_playing) || ds_game_active || ! ds_sharing_clear; then ds_doze_yield busy; return $?; fi
    if ds_screen_on verify || { ds_charging; [ $? != 1 ]; }; then
        ds_exit "亮屏、充电或状态未知"; ds_screen_off_ts=0; return 1
    fi
    if [ "$ds_scene_busy" = 1 ]; then ds_doze_yield busy; return $?; fi
    if [ "$st" != IDLE ]; then
        if [ "$ds_doze_sent" = 1 ]; then ds_doze_yield system; return $?; fi
        ds_phase=system
        if ! ds_doze_once "$st"; then ds_doze_yield "$ds_phase"; return $?; fi
        expected=true; ds_power_fresh=0
        if ds_screen_on verify || { ds_charging; [ $? != 1 ]; }; then
            ds_exit "请求期间亮屏或插电"; ds_screen_off_ts=0; return 1
        fi
        if [ "$ds_scene_busy" = 1 ]; then ds_doze_yield busy; return $?; fi
    fi
    if [ "$(ds_force_state)" != "$expected" ] || [ "$(ds_idle_get deep)" != IDLE ] ||
       ! end=$(now) || ! ds_clock_valid "$end" || [ "$end" -lt "$ds_alarm_checked" ] ||
       [ $((end-ds_alarm_checked)) -gt 15 ]; then
        ds_doze_yield unavailable; return $?
    fi
    if [ "$due" = 1 ]; then
        ds_doze_next=$((end + $(ds_doze_interval "$ds_doze_step")))
        [ "$ds_doze_step" -ge 3 ] || ds_doze_step=$((ds_doze_step + 1))
    fi
    ds_phase=idle; ds_verified=1
    ds_idle_publish
    if [ "$previous" != idle ] || [ "$due" = 1 ]; then
        log_ds "已确认深度空闲（deep=IDLE，dsidle=$ds_idle，模块请求=$ds_doze_sent，闹钟=$ds_alarm_status）"
    fi
    return 0
}

ds_doze_yield() {
    ds_idle_clear
    if [ "$ds_doze_sent" = 1 ]; then
        ds_unforce && ds_snap_write || { ds_exit "恢复 Doze"; return 1; }
    fi
    ds_phase=$1; ds_doze_step=0
    ds_doze_next=$((ds_doze_checked + DS_DOZE_RETRY))
    return 0
}

# ============================ 唤醒锁（appops） ===============================

ds_ops_get() {
    # stdin 要断开：调用方常在 `while read < 账本` 里，cmd 继承账本 fd 会读到空结果。
    cmd appops get "$1" WAKE_LOCK 2>/dev/null < /dev/null \
        | awk '$1 == "WAKE_LOCK:" { sub(/;.*/, "", $2); print $2; exit }'
}


ds_ops_restore_all() {
    local line pkg old now keep=""
    [ -f "$DS_OPS_LEDGER" ] || return 0
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        IFS='|' read -r pkg old <<EOF
$line
EOF
        case "$pkg" in ''|*[!A-Za-z0-9._]*) continue ;; esac
        case "$old" in allow|deny|ignore|default) ;; *) old=default ;; esac
        # 在 while read < 账本 里，cmd 会继承账本 fd，appops 事务会直接失败；
        # 必须断开 stdin，否则旧值永远写不回去。
        cmd appops set "$pkg" WAKE_LOCK "$old" >/dev/null 2>&1 < /dev/null
        # 设置失败、被系统改回，或 AppOps 缓存还没刷新时保留账本，下次启动再试；
        # 否则会留下 ignore。最多等 0.6 秒让缓存跟上。
        now=""
        _i=0
        while [ "$_i" -lt 3 ]; do
            now="$(ds_ops_get "$pkg")"
            [ "$now" = "$old" ] && break
            sleep 0.2
            _i=$((_i + 1))
        done
        [ "$now" = "$old" ] || keep="$keep$pkg|$old
"
    done < "$DS_OPS_LEDGER"
    if [ -n "$keep" ]; then
        printf '%s' "$keep" | atomic_write "$DS_OPS_LEDGER" 0644
    else
        rm -f "$DS_OPS_LEDGER" 2>/dev/null
    fi
    ds_ops_done=""
}

ds_ops_restore_if_any() {
    [ -f "$DS_OPS_LEDGER" ] || return 0
    ds_ops_restore_all
    if [ -f "$DS_OPS_LEDGER" ]; then
        log_ds "唤醒锁还原未完成，账本保留到下次启动再试"
    else
        log_ds "唤醒锁设置已按账本还原"
    fi
}

# 只为还原旧版本留下的后台权限账本读取 AppOps。新会话不覆盖用户的后台限制。
ds_appops_get() {
    cmd appops get "$1" "$2" 2>/dev/null < /dev/null \
        | awk -v o="$2" '$1 == o":" { sub(/;.*/, "", $2); print $2; exit }'
}

ds_appops_restore_if_any() {
    local pkg op old now keep=""
    [ -f "$DS_APP_OPS_LEDGER" ] || return 0
    while IFS='|' read -r pkg op old; do
        [ -n "$pkg" ] && [ -n "$op" ] || continue
        case "$old" in allow|deny|ignore|default) ;; *) old=default ;; esac
        cmd appops set "$pkg" "$op" "$old" >/dev/null 2>&1 < /dev/null
        now="$(ds_appops_get "$pkg" "$op")"
        [ "$now" = "$old" ] || keep="$keep$pkg|$op|$old
"
    done < "$DS_APP_OPS_LEDGER"
    if [ -n "$keep" ]; then
        printf '%s' "$keep" | atomic_write "$DS_APP_OPS_LEDGER" 0644
    else
        rm -f "$DS_APP_OPS_LEDGER" 2>/dev/null
        log_ds "白名单后台限制已按账本还原"
    fi
}

# ============================ 进入 / 退出 =====================================

# 深睡关闭时也要把"永久豁免 + push 基包 + IM"落到系统 Doze 白名单。
# 旧迁移会把微信/QQ 从系统白名单撤掉，而 white= 只在 ds_enter 里加；
# 深睡一关，两者都不生效，熄屏后通知就会被 Doze 压掉或延迟。
# NoActive 接管时完全不碰，避免抢它的 Doze 控制权。
ds_keep_doze() {
    local installed pkgs p current
    [ -f "$DSLEEP_CONF" ] || return 0
    if [ -d "/data/adb/modules/NoActive" ] || [ -d "/data/adb/modules/noactive" ]; then
        return 0
    fi
    ds_conf_load
    installed="$(pm list packages 2>/dev/null | sed 's/^package://' | tr -d '\r')"
    [ -n "$installed" ] || return 0
    pkgs=""
    pkgs="$pkgs $(echo "$DS_WHITE" | tr ',' ' ')"
    # push=com.tencent.mm:push -> 取冒号前的包名
    for p in $(echo "$DS_PUSH" | tr ',' ' '); do pkgs="$pkgs ${p%%:*}"; done
    # 迁移撤掉的 IM：深睡关闭时把整包放回系统白名单，否则通知会被压。
    pkgs="$pkgs com.tencent.mm com.tencent.mobileqq com.tencent.tim com.tencent.wework com.alibaba.android.rimet"
    current=$(ds_white_snapshot)
    for p in $pkgs; do
        [ -n "$p" ] || continue
        case ",$current," in *",$p,"*) continue ;; esac
        printf '%s\n' "$installed" | grep -Fqx -- "$p" || continue
        current="$current,$p"
        timeout 2 dumpsys deviceidle whitelist "+$p" >/dev/null 2>&1
        timeout 2 cmd deviceidle whitelist "+$p" >/dev/null 2>&1
    done
    log_ds "永久豁免已同步到系统 Doze 白名单（深睡关闭也生效）"
}

ds_enter() {
    local old_white pkg n=0 sms
    old_white=""
    ds_added=""
    ds_white_seen=""
    # Doze 总闸关着就一个白名单都不动：白名单是"包级豁免"，加进去等于整包
    # 不受 Doze 限制，这本身就是一条耗电来源，得能单独关掉做对照。
    [ "$DS_DOZE_ENABLED" = "1" ] && old_white="$(ds_white_snapshot)"
    for pkg in $(echo "$DS_WHITE" | tr ',' ' '); do
        [ -n "$pkg" ] || continue
        n=$((n+1)); [ "$n" -gt "$MAX_WHITE" ] && break
        ds_white_seen="$ds_white_seen $pkg"
        [ "$DS_DOZE_ENABLED" = "1" ] || continue
        ds_white_add "$pkg" "$old_white"
    done
    if [ "$DS_DOZE_ENABLED" = "1" ]; then
        # push= 的包要进 Doze 白名单：现在已经不冻进程了，Doze 是唯一会压后台的
        # 机制，不把它放进白名单，熄屏后消息会被压到维护窗口才进来。
        # 代价是这台机上那个应用不受 Doze 限制，和"只留 Doze"的取舍就是这个。
        for pkg in $(ds_push_pkg_list | tr ',' ' '); do
            [ -n "$pkg" ] || continue
            case " $ds_added " in *" $pkg "*) continue ;; esac
            ds_white_add "$pkg" "$old_white"
        done
        # 默认短信应用不在名单里也要临时加白：否则 SMS 广播会被压到出 Doze 才发。
        # 退出时按 ds_added 撤掉；用户名单里的那条不会被撤。
        sms="$(ds_sms_pkg)"
        if [ -n "$sms" ]; then
            case ",$DS_WHITE," in
                *",$sms,"*) : ;;
                *) ds_white_add "$sms" "$old_white"
                   log_ds "短信应用 $sms 已临时加白" ;;
            esac
        fi
        # 正在放媒体的应用（可能在 nice=）进入时也临时进 Doze 白名单，
        # 播放期间只维护名单，不推进系统空闲；退出时按 ds_added 撤销。
        for pkg in $(ds_media_playing); do
            [ -n "$pkg" ] || continue
            case " $ds_added " in *" $pkg "*) continue ;; esac
            ds_white_add "$pkg" "$old_white"
            log_ds "媒体应用 $pkg 已临时加白"
        done
        # 校验一次：有些 ROM 会拒绝 whitelist 写入，或只对主用户生效。
        # 这行日志能直接区分“模块没加”和“系统没认”。
        {
            _snapv=$old_white
            [ -z "$ds_added" ] || _snapv=$(ds_white_snapshot)
            _miss=""
            _check="$ds_white_seen $(ds_push_pkg_list | tr ',' ' ') $ds_added"
            for pkg in $_check; do
                [ -n "$pkg" ] || continue
                case ",$_snapv," in *",$pkg,"*) ;; *) _miss="$_miss $pkg" ;; esac
            done
            if [ -n "$_miss" ]; then
                _wm="$CONF_DIR/run/ds_white_miss"
                _old="$(cat "$_wm" 2>/dev/null)"
                if [ "$_old" != "$_miss" ]; then
                    log_ds "深睡白名单未生效（系统拒绝或非主用户）：$_miss"
                    printf '%s\n' "$_miss" > "$_wm" 2>/dev/null
                fi
            fi
        }
    fi
    ds_snap_write
    # 深睡只做 Doze：冻结（墓碑）已移除，这里不再建冻结组、不再扫候选、不再冻进程。
    ds_doze_sent=0
    ds_doze_checked=0
    ds_doze_step=0
    ds_doze_next=0
    ds_wait_sec=0
    ds_frozen=""
    ds_freeze_done=1
    ds_alarm_wait=0
    ds_events_begin
    ds_last_media=$(now)
    ds_last_white_check=$ds_last_media
    ds_last_wake=$ds_last_media
    ds_run_list=""
    ds_cur_base="$(ds_wakes_collect)"
    ds_wakes_save
    ds_active=1
    ds_phase=prepare
    log_ds "已准备通知白名单（$n 个配置项），等待系统深度空闲"
}

ds_exit() {
    local pkg
    ds_idle_clear
    ds_events_end
    # 先解除自己的强制空闲，不等可能阻塞的 appops 和白名单操作。
    [ "$ds_doze_sent" = 1 ] && ds_unforce
    # 先尝试恢复唤醒锁；冻结中的进程可能让 appops 写不进去，解冻后再按留下的账本重试。
    ds_ops_restore_all
    ds_freeze_thaw_all
    [ -f "$DS_OPS_LEDGER" ] && ds_ops_restore_all
    ds_appops_restore_if_any
    for pkg in $ds_added; do ds_white_del "$pkg"; done
    ds_wakes_update
    [ -n "$ds_run_list" ] && echo "$ds_run_list" | awk '{print "A "$1"="$2}' \
        | atomic_write "$DS_STATS" 0644
    ds_snap_finish
    rm -f "$DS_FREEZE_QUEUE" 2>/dev/null
    ds_active=0
    ds_phase=waiting
    ds_added=""
    DS_THIRD=""
    DS_FREEZE_SKIP=""
    [ "$ds_unforce_pending" = 1 ] || ds_doze_sent=0
    ds_doze_checked=0
    ds_doze_step=0
    ds_doze_next=0
    ds_wait_sec=0
    ds_alarm_wait=0
    log_ds "结束深睡流程（$1）"
}

# ============================ 状态文件 ========================================
# dsactive 仅指流程运行；dsphase 说明等待原因，dsidle 表示可供主守护复核的信号。
ds_state_write() {
    local new dsw dswc
    dsw=""
    [ -n "$ds_run_list" ] && dsw="$(echo "$ds_run_list" | sort -k2 -rn -k1,1 | head -12 | awk -v w=",$DS_WHITE," '
        { sep=(NR>1)?",":""
          flag=(index(w, "," $1 ",")>0)?1:0
          printf "%s%s:%d:%d", sep, $1, $2, flag }')"
    dswc=""
    [ -n "$ds_cur_list" ] && dswc="$(echo "$ds_cur_list" | sort -k2 -rn -k1,1 | head -12 | awk -v w=",$DS_WHITE," '
        { sep=(NR>1)?",":""
          flag=(index(w, "," $1 ",")>0)?1:0
          printf "%s%s:%d:%d", sep, $1, $2, flag }')"
    new="enable=$ds_enabled
dsactive=$ds_active
dsidle=$ds_idle
dsalarm=$ds_alarm_status
dsphase=$ds_phase
dsforce=$ds_doze_sent
wcsince=$ds_wcsince
dsw=$dsw
dswc=$dswc"
    [ "$new" = "$ds_state_last" ] && [ -f "$STATE_FILE" ] && return 0
    if printf '%s\n' "$new" | atomic_write "$STATE_FILE" 0644; then
        ds_state_last="$new"
    fi
}

# ============================ 主循环 ==========================================

ds_tick() {
    local t media pkg charging verify="" ds_verified=0 media_read=0 ds_power_fresh=0
    [ "$ds_active" = 1 ] || { ds_idle_clear; ds_phase=waiting; }
    ds_conf_load
    if [ "$ds_unforce_pending" = 1 ]; then
        ds_unforce || { ds_state_write; return 0; }
        ds_snap_finish
        ds_doze_sent=0
    fi
    if ! t=$(now) || ! ds_clock_valid "$t" || [ "$t" -lt "$ds_alarm_checked" ] || [ "$t" -lt "$ds_screen_off_ts" ]; then
        [ "$ds_active" = 1 ] && ds_exit "时钟异常"
        ds_alarm_status=unknown
        ds_screen_off_ts=0; ds_alarm_checked=0; ds_alarm_wait=0; ds_scr_checked=0
        ds_state_write
        return 0
    fi
    ds_charging
    case $? in 0) charging=1 ;; 1) charging=0 ;; *) charging=2 ;; esac

    # 拔电重置与是否深睡无关：充电时拔线也要重计累计榜。
    if [ "$ds_was_charging" = "1" ] && [ "$charging" = "0" ] && [ "$ds_enabled" = "1" ]; then
        ds_wakes_reset_on_unplug
    fi
    ds_was_charging=$charging

    if [ "$ds_enabled" != 1 ] || [ -e "$CONF_DIR/pause" ] || [ -e "$CONF_DIR/safemode" ] ||
       [ -d /data/adb/modules/NoActive ] || [ -d /data/adb/modules/noactive ]; then
        [ "$ds_active" = "1" ] && ds_exit "关开关"
        ds_alarm_status=unknown
        ds_screen_off_ts=0
        ds_alarm_checked=0
        ds_alarm_wait=0
        ds_game_checked=0
        ds_state_write
        # 关着就不常驻：写完这一轮状态就退，重新打开时 api.sh 会立刻拉起。
        ds_quit=1
        return 0
    fi

    [ "$ds_doze_sent" = 1 ] && verify=verify
    if [ "$charging" != 0 ] || ds_screen_on "$verify"; then
        [ "$ds_active" = 1 ] && ds_exit "亮屏、充电或状态未知"
        ds_alarm_status=unknown
        ds_screen_off_ts=0
        ds_alarm_checked=0
        ds_alarm_wait=0
        ds_game_checked=0
        ds_state_write
        return 0
    fi

    if [ "$ds_active" != "1" ]; then
        [ "$ds_screen_off_ts" = "0" ] && ds_screen_off_ts=$t
        if [ $((t - ds_screen_off_ts)) -ge "$SCREEN_OFF_DELAY" ]; then
            # 游戏还在前台（熄屏挂机等）：先不让位给 Doze，否则游戏会被挂住，
            # 这段耗电也会被系统记成空闲/待机。日志每分钟最多一行。
            if ds_game_active; then
                if [ $((t - ds_game_checked)) -ge 60 ]; then
                    ds_game_checked=$t
                    log_ds "游戏在前台，暂不进入深睡"
                fi
                ds_state_write
                return 0
            fi
            # 只缓存“让路”，不缓存“安全”。每次重新进入都必须拿到新快照。
            if [ "$ds_alarm_wait" = "1" ] && [ $((t - ds_alarm_checked)) -lt "$DS_DOZE_RETRY" ]; then
                ds_phase=alarm
                ds_state_write
                return 0
            fi
            if ds_alarm_soon; then
                ds_alarm_yield "$t" "暂不进入深睡"
                return 0
            fi
            ds_alarm_wait=0
            ds_enter
        fi
        ds_state_write
        return 0
    fi

    # 状态确认和推进分开：自然进入 IDLE 也可发布；退出、维护时直接撤信号。
    if [ "$ds_doze_sent" = 1 ] || [ $((t - ds_screen_off_ts)) -ge "$DS_DOZE_AT" ]; then
        ds_doze_check || { ds_state_write; return 0; }
    fi
    # 深睡期间新加入的用户白名单立即生效，不用等下一次熄屏。
    # 白名单快照每轮只取一次：它是一次完整 dumpsys，按包名各取一次
    # 等于同一轮里把同一份清单 dump 了 N 遍。
    # 用 ds_white_seen 而不是 ds_added 做守卫：Doze 关着时 ds_added 恒空，
    # 用它会每轮重跑一遍并刷日志。
    _snap=""; _snap_done=0
    for pkg in $(echo "$DS_WHITE" | tr ',' ' '); do
        [ -n "$pkg" ] || continue
        case " $ds_white_seen " in *" $pkg "*) continue ;; esac
        ds_white_seen="$ds_white_seen $pkg"
        if [ "$DS_DOZE_ENABLED" = "1" ]; then
            [ "$_snap_done" = "1" ] || { _snap="$(ds_white_snapshot)"; _snap_done=1; }
            ds_white_add "$pkg" "$_snap"
        fi
        ds_snap_write
        log_ds "新加入白名单的应用已加白"
    done

    # 深睡期间每 5 分钟确认白名单还在：ColorOS 等 ROM 可能清掉系统条目。
    if [ $((t - ds_last_white_check)) -ge "$WHITE_RECHECK_INTERVAL" ]; then
        ds_last_white_check=$t
        if [ "$DS_DOZE_ENABLED" = "1" ]; then
            _re_snap="$(ds_white_snapshot)"
            for pkg in $(echo "$DS_WHITE" | tr ',' ' ') $(ds_push_pkg_list | tr ',' ' '); do
                [ -n "$pkg" ] || continue
                case ",$_re_snap," in
                    *",$pkg,"*) ;;
                    *) ds_white_add "$pkg" "$_re_snap"
                       ds_snap_write
                       log_ds "白名单被系统移除，已补回：$pkg" ;;
                esac
            done
        fi
    fi

    if [ $((t - ds_last_media)) -ge "$MEDIA_CHECK_INTERVAL" ]; then
        ds_last_media=$t
        if [ "$media_read" != 1 ]; then
            media_read=1
            media=$(ds_media_playing)
        fi
        for pkg in $media; do
            case " $ds_added " in *" $pkg "*) continue ;; esac
            # Doze 关着就不加白：加白是"整包豁免 Doze"，正是要能关掉的那部分。
            [ "$DS_DOZE_ENABLED" = "1" ] && ds_white_add "$pkg" "$(ds_white_snapshot)"
            ds_snap_write
            log_ds "检测到媒体播放，已临时加白保护"
        done
    fi

    # 计数器是累计量：隔一分钟读一次和每 2 秒读一次入账的增量完全一样。
    if [ $((t - ds_last_wake)) -ge "$WAKE_SAMPLE_INTERVAL" ]; then
        ds_last_wake=$t
        ds_wakes_update
    fi

    ds_state_write
}

# 读写方式打开，不需要另一端常驻。固定描述符只在深睡进程的活动阶段占用。
ds_events_begin() {
    [ "$ds_event_ok" = 1 ] && return 0
    [ -d "$CONF_DIR/run" ] || return 1
    rm -f "$DS_EVENT_FIFO" 2>/dev/null
    (umask 077; mkfifo "$DS_EVENT_FIFO") 2>/dev/null || return 1
    if exec 8<>"$DS_EVENT_FIFO"; then ds_event_ok=1; fi
}

ds_events_end() {
    [ "$ds_event_ok" = 1 ] || return 0
    ds_event_ok=0
    exec 8>&-
    rm -f "$DS_EVENT_FIFO" 2>/dev/null
}

# 亮屏、插电或主守护退出均可打断等待。提示只能使本轮退出，不能授权进入。
ds_screen_event() {
    local hint rc
    ds_event_on=0
    if [ "$ds_event_ok" = 1 ] && [ -p "$DS_EVENT_FIFO" ]; then
        if ds_screen_on; then ds_event_on=1; return 0; fi
        if IFS= read -r -t "$ds_wait_sec" hint <&8; then
            case "$hint" in
                1) ds_event_on=1 ;;
                '?') ds_idle_clear; ds_scr_checked=0 ;;
            esac
            return 0
        else
            rc=$?
            [ "$rc" -gt 128 ] && return 1
            ds_events_end
        fi
    fi
    [ "$ds_wait_sec" -gt "$DS_ACTIVE_FALLBACK" ] && ds_wait_sec=$DS_ACTIVE_FALLBACK
    sleep "$ds_wait_sec" &
    ds_wait_pid=$!
    wait $!
    ds_wait_pid=""
    return 1
}

# 等待首收口、重试、闹钟或 Doze 复查中最早的一项。挂起会延迟执行，不能当唤醒源。
ds_active_wait() {
    local t left
    while [ "$ds_active" = "1" ] && [ "$ds_quit" != "1" ]; do
        if ! t=$(now) || ! ds_clock_valid "$t" || [ "$t" -lt "$ds_alarm_checked" ]; then
            ds_exit "时钟异常"
            ds_alarm_status=unknown
            ds_state_write
            return 0
        fi
        if [ "$ds_doze_checked" -gt 0 ]; then
            # Beta6：稳定空闲时按 5 分钟维护，不再每分钟重复采集全部系统快照。
            ds_wait_sec=$((ds_doze_checked + DS_ACTIVE_TICK - t))
            if [ "$ds_doze_next" -gt 0 ]; then
                left=$((ds_doze_next - t))
                [ "$left" -lt "$ds_wait_sec" ] && ds_wait_sec=$left
            fi
        else
            ds_wait_sec=$((ds_screen_off_ts + DS_DOZE_AT - t))
        fi
        [ "$ds_wait_sec" -gt "$DS_ACTIVE_TICK" ] && ds_wait_sec=$DS_ACTIVE_TICK
        [ "$ds_wait_sec" -lt 1 ] && ds_wait_sec=1
        ds_screen_event
        if [ "$ds_event_on" = "1" ]; then
            ds_exit "亮屏、插电或退出提示"
            ds_alarm_status=unknown
            ds_screen_off_ts=0; ds_alarm_checked=0; ds_scr_checked=0
            ds_state_write
            return 0
        fi
        ds_tick
        [ "$ds_quit" = "1" ] && return 0
    done
}

ds_lock_acquire() {
    local p i age
    i=0
    while [ "$i" -lt 10 ]; do
        if mkdir "$DS_LOCK_DIR" 2>/dev/null; then
            echo $$ > "$DS_LOCK_DIR/pid" 2>/dev/null
            return 0
        fi
        p="$(cat "$DS_LOCK_DIR/pid" 2>/dev/null)"
        case "$p" in
            ''|*[!0-9]*) ;;
            *)
                if [ -d "/proc/$p" ] && tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null | grep -q 'deep_sleep.sh'; then
                    # 把真身 pid 补回 pid 文件：service.sh 的看护只读它，
                    # 文件陈旧时会每 60 秒再拉起一个注定抢锁失败的实例，
                    # 日志就会一直刷"已有深睡实例"。
                    echo "$p" > "$PIDFILE" 2>/dev/null
                    log_ds "已有深睡实例在跑（pid $p），本次不重复启动"
                    return 1
                fi
                ;;
        esac
        sleep 0.2
        i=$((i + 1))
    done
    # 刚创建、还没写 pid 的锁是“另一个实例正在启动”，绝不能抢；只有陈旧锁才清。
    age=$(( $(now) - $(stat -c %Y "$DS_LOCK_DIR" 2>/dev/null || echo 0) ))
    if [ "$age" -lt 30 ]; then
        log_ds "运行锁刚被创建，按启动中处理，本次不重复启动"
        return 1
    fi
    rm -rf "$DS_LOCK_DIR" 2>/dev/null
    mkdir "$DS_LOCK_DIR" 2>/dev/null || return 1
    echo $$ > "$DS_LOCK_DIR/pid" 2>/dev/null
}

ds_lock_release() {
    [ "$(cat "$DS_LOCK_DIR/pid" 2>/dev/null)" = "$$" ] && rm -rf "$DS_LOCK_DIR" 2>/dev/null
}

ds_alive_pid() {
    local p
    [ -f "$PIDFILE" ] || return 1
    p="$(cat "$PIDFILE" 2>/dev/null)"
    case "$p" in ''|*[!0-9]*) return 1 ;; esac
    [ -d "/proc/$p" ] || return 1
    tr '\0' ' ' <"/proc/$p/cmdline" 2>/dev/null | grep -q 'deep_sleep\.sh'
}

ds_kill_children() {
    local p="$1" c
    [ -n "$p" ] || return 0
    for c in $(ps -A -o pid,ppid 2>/dev/null | awk -v pp="$p" '$2 == pp {print $1}'); do
        ds_kill_children "$c"
    done
    kill "$p" 2>/dev/null
}

ds_shutdown() {
    [ "$ds_shut" = "1" ] && exit 0
    ds_shut=1
    ds_idle_clear
    ds_alarm_status=unknown
    [ -n "$ds_wait_pid" ] && ds_kill_children "$ds_wait_pid"
    [ "$ds_active" = "1" ] && ds_exit "停止"
    # 入口失败/账本残留时也兜底还原；先解冻，再恢复冻结期间写不进去的 appops。
    ds_freeze_restore_if_any
    ds_ops_restore_if_any
    ds_appops_restore_if_any
    # 退出前把 dsactive 写回 0：api.sh 停止守护后页面还会读这份 state。
    ds_state_write
    rm -f "$PIDFILE" "$DS_EVENT_TMP" "$DS_EVENT_FIFO" 2>/dev/null
    ds_lock_release
    exit 0
}

# 新装时装机脚本没跑成（pm 不可用/管理器提前结束）也补一次内置豁免；
# base 存在就说明已处理过，用户后来删掉的条目不会被重新塞回。
ds_builtin_white_once() {
    local root="$1" new base inst pkg n=0
    new="$root/scripts/builtin_white.txt"
    base="$CONF_DIR/builtin_white.base.txt"
    [ -f "$new" ] && [ -f "$DSLEEP_CONF" ] && [ ! -f "$base" ] || return 0
    inst="$CONF_DIR/.bwinst.$$"
    pm list packages --user all 2>/dev/null | sed -n 's/^package://p' \
        | awk '{print $1}' | tr -d '\r' | sort -u > "$inst" 2>/dev/null
    [ -s "$inst" ] || { rm -f "$inst"; return 0; }
    [ -n "$(tail -c 1 "$DSLEEP_CONF" 2>/dev/null)" ] && printf '\n' >> "$DSLEEP_CONF"
    while IFS= read -r pkg; do
        case "$pkg" in ''|*[!A-Za-z0-9._]*) continue ;; esac
        grep -Fqx -- "$pkg" "$inst" 2>/dev/null || continue
        grep -Fxq -- "white=$pkg" "$DSLEEP_CONF" 2>/dev/null && continue
        printf 'white=%s\n' "$pkg" >> "$DSLEEP_CONF" 2>/dev/null && n=$((n + 1))
    done <<EOF
$(sed -n 's/^[[:space:]]*\([A-Za-z0-9_][A-Za-z0-9_.]*\).*/\1/p' "$new" | sort -u)
EOF
    rm -f "$inst"
    cp -f "$new" "$base" 2>/dev/null
    [ "$n" -gt 0 ] && log_ds "内置永久豁免已补入：$n 个"
    return 0
}

ds_main() {
    mkdir -p "$CONF_DIR/run" 2>/dev/null
    ds_alive_pid && exit 0
    ds_shut=0
    ds_lock_acquire || exit 0
    ds_idle_clear
    echo $$ > "$PIDFILE" 2>/dev/null
    trap 'ds_shutdown' 0 1 2 3 15
    ds_conf_load
    # 即使开关已关闭或另一模块接管，也先处理本模块崩溃留下的快照。
    ds_snap_restore_if_any || { [ "$ds_quit" != 1 ] || exit 1; }
    # 外部墓碑（NoActive）接管冻结/Doze 时，本模块不再做任何策略迁移。
    # 必须在同步名单之前拦截，避免两个控制器争用。
    if [ -d "/data/adb/modules/NoActive" ] || [ -d "/data/adb/modules/noactive" ]; then
        log_ds "检测到 NoActive 墓碑，深睡不接管 Doze"
        exit 0
    fi
    # 深睡开关关闭时只做退出清理（冻结/appops 账本），绝不改 Doze 白名单。
    if [ "$ds_enabled" != "1" ]; then
        log_ds "深睡开关关闭，跳过 Doze 策略迁移"
        exit 0
    fi
    # 旧冻结与上次的强制空闲先还原，不让策略迁移或 appops 查询拖住。
    ds_freeze_restore_if_any
    ds_builtin_white_once "$(cd "${0%/*}/.." 2>/dev/null && pwd)"
    ds_conf_load
    # 不能再按包名猜旧默认；保留用户现有 white/nice/push 及主动删除的名单。
    ds_freeze_probe
    ds_ops_restore_if_any
    ds_appops_restore_if_any
    ds_wakes_load
    # 启动时先量一次大小。光靠 log_ds 里那个"每 64 条"不够：_ds_logn 是
    # 每进程计数器，而守护会因为「退出（停止）」、看门狗重拉而重启，重启就
    # 从 0 数起。文件一旦在重启前就已经超标，可能永远凑不满 64 条 ，
    # 这台机上 520KB 就是这样挂了两小时没掉（两个生命周期分别只攒到 59 和 25 条）。
    ds_log_trim
    ds_wait_pid=""
    rm -f "$DS_EVENT_TMP" "$DS_EVENT_FIFO" 2>/dev/null
    while true; do
        ds_quit=0
        ds_tick
        [ "$ds_quit" = "1" ] && ds_shutdown
        if [ "$ds_active" = "1" ]; then
            # 深睡中不再 2 秒轮询：事件等待 + 维护轮。
            ds_active_wait
            [ "$ds_quit" = "1" ] && ds_shutdown
        else
            # 前台 sleep 时 TERM 要等它睡完才进 trap（实测 2 秒）。放到后台
            # 再 wait：wait 会被信号立刻打断，关开关时不用白等一个巡检周期。
            sleep "$POLL_INTERVAL" &
            ds_wait_pid=$!
            wait $!
            ds_wait_pid=""
        fi
    done
}

# No standalone entry point: tests supply synthetic clocks, queries and RPCs.
case "${0##*/}" in *) : ;; esac
