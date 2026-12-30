#!/system/bin/sh
# Soc智能限频 · 启动入口
MODDIR=${0%/*}

DAEMON="$MODDIR/socfreqd"

# KernelSU / APatch 开机早期 PATH 可能不完整：先补齐系统 bin。
# 不补的话 getprop / sleep / date / stat 会 not found，等待循环和看门狗会空转。
PATH=/system/bin:/system/xbin:/vendor/bin:/odm/bin:/data/adb/ksu/bin:/data/adb/magisk${PATH:+:$PATH}
export PATH
GETPROP=/system/bin/getprop
[ -x "$GETPROP" ] || GETPROP=getprop
SLEEP=/system/bin/sleep
[ -x "$SLEEP" ] || SLEEP=sleep
PIDOF=/system/bin/pidof
[ -x "$PIDOF" ] || PIDOF=pidof
# 管理器已经标记卸载（remove）：即使 service.sh 还被调到，也绝不拉起守护。
# 否则卸载到重启之间会继续写频率节点，看起来像"删了还在限频"。
[ -f "$MODDIR/remove" ] && exit 0
# 管理器里"停用"会写 disable：停用期间不能再把守护拉回来，
# 否则用户看到的是"停用了还在限频"。
[ -f "$MODDIR/disable" ] && exit 0
# 可变状态位于模块目录之外，升级模块不会把它一起删掉。
# 路径需与守护的 SF_DATADIR、api.sh 的 DATA 三处一致。
DATA=/data/adb/soc_freqcap
LOCK="$DATA/socfreqd.lock"
PAUSE="$DATA/pause"
HB="$DATA/run/heartbeat"
SAFEMODE="$DATA/safemode"
allowed() {
  for marker in "$PAUSE" "$SAFEMODE" "$MODDIR/disable" "$MODDIR/remove"; do
    [ ! -e "$marker" ] && [ ! -L "$marker" ] || return 1
  done
  return 0
}
DS_PID="$DATA/run/dsleep.pid"
DS_SH="$MODDIR/scripts/deep_sleep.sh"

# This gate runs before APK retry, legacy sleep handling and the watchdog.
if [ -e "$MODDIR/.sfc-upgrade-boot" ] || [ -L "$MODDIR/.sfc-upgrade-boot" ]; then
  [ "${1:-}" != --monitor ] || exit 1
  . "$MODDIR/scripts/soc_preset.sh" || exit 1
  sfc_finish_upgrade || { echo 'Soc智能限频：等待完整重启或旧运行记录核验，未启动新版守护。' >&2; exit 1; }
fi

# A paused daemon still needs its companion APK after a recovery install.
if [ -f "$PAUSE" ] && [ -f "$MODDIR/.apk_pending" ] && [ ! -f "$DATA/safemode" ]; then
  (
    i=0
    while [ "$("$GETPROP" sys.boot_completed 2>/dev/null)" != 1 ] && [ "$i" -lt 150 ]; do
      "$SLEEP" 2; i=$((i+1))
    done
    [ ! -f "$MODDIR/disable" ] && [ ! -f "$MODDIR/remove" ] && [ ! -f "$DATA/safemode" ] &&
      sh "$MODDIR/scripts/install_app.sh" "$MODDIR"
  ) >> "$DATA/install.log" 2>&1 &
fi
[ -f "$PAUSE" ] && exit 0
# 安全模式：数据目录里放一个 safemode 文件，守护就不再启动。
# 万一某个版本在某台机器上把系统带坏，或者你只想彻底停掉它：
#   touch /data/adb/soc_freqcap/safemode && reboot
# 不用卸载模块、不用改开机脚本；删掉这个文件再重启就恢复。
# tools/safemode.sh 是它的开关。
[ -f "$DATA/safemode" ] && exit 0

# 再次恢复只补监护；不能延长满血窗口或改短启动记录。
boot_guard() {
  BOOT_GUARD="$DATA/boot_guard"
  _same_boot=0
  _bid=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)
  _now=$(date +%s 2>/dev/null)
  [ -n "$_bid" ] && [ -n "$_now" ] || { rm -f "$DATA/run/boot_boost_until"; return 0; }
  _old=$(cat "$BOOT_GUARD" 2>/dev/null)
  _obid=${_old%% *}
  _rest=${_old#* }
  _ots=${_rest%% *}
  _ocnt=${_rest#* }
  case "$_ots" in ''|*[!0-9]*) _ots=0 ;; esac
  case "$_ocnt" in ''|*[!0-9]*) _ocnt=0 ;; esac
  if [ "$_bid" = "$_obid" ]; then
    _same_boot=1; return 0
  elif [ "$_ots" -gt 0 ] && [ "$_now" -gt "$_ots" ] &&
       [ $((_now - _ots)) -lt 120 ]; then
    _cnt=$((_ocnt + 1))
  else
    _cnt=1
  fi
  rm -f "$DATA/run/boot_boost_until"
  printf '%s %s %s\n' "$_bid" "$_now" "$_cnt" > "$BOOT_GUARD" 2>/dev/null
  if [ "$_cnt" -ge 3 ]; then
    : > "$DATA/safemode" 2>/dev/null
    echo "连续 $_cnt 次快速重启，已进入安全模式；在独立 App「维护」或 action.sh 里可一键退出" \
      >> "$DATA/service.log" 2>/dev/null
    exit 0
  fi
}

# 开机先清一次旧版本留下的冻结：冻结功能已移除，但升级上来的机器可能还留着
# 账本或 socfreq_ds 组。那些进程会一直停着、收不到消息 —— 深睡开关关着也一样，
# 因为清理解冻和"要不要深睡"是两件事，必须无条件做。
if [ "${1:-}" != --monitor ] && { [ -f "$DATA/run/freeze.saved" ] || [ -d /dev/freezer/socfreq_ds ] \
   || [ -d /sys/fs/cgroup/apps/socfreq_ds ]; }; then
  ( . "$DS_SH" >/dev/null 2>&1; ds_freeze_restore_if_any; ds_ops_restore_if_any ) >/dev/null 2>&1
fi

# 启动看门狗日志：原生 App 的日志页通过根目录 API 读取。
# 超过 256KB 砍半，和守护日志同一个规矩。
SVC_LOG="$DATA/service.log"
mkdir -p "$DATA" 2>/dev/null
if [ -f "$SVC_LOG" ]; then
  _sz=$(wc -c < "$SVC_LOG" 2>/dev/null)
  case "$_sz" in ''|*[!0-9]*) _sz=0 ;; esac
  if [ "$_sz" -gt 262144 ]; then
    tail -c 131072 "$SVC_LOG" > "$SVC_LOG.tmp" 2>/dev/null && mv -f "$SVC_LOG.tmp" "$SVC_LOG"
  fi
fi
exec >>"$SVC_LOG" 2>&1
# 仅持监护锁时记录状态变化。重启风暴中每 32 条复查一次大小；
# 按路径追加，避免另一次 service.sh 已裁剪日志而仍写旧 inode。
svc_log() {
  local n tmp
  _svc_lines=$(((_svc_lines + 1) % 32))
  if [ "$_svc_lines" = 0 ]; then
    n=$(stat -c %s "$SVC_LOG" 2>/dev/null)
    case "$n" in
      ''|*[!0-9]*) ;;
      *) if [ "$n" -gt 262144 ]; then
           tmp=$(mktemp "$SVC_LOG.XXXXXX" 2>/dev/null) || return 0
           tail -c 131072 "$SVC_LOG" >"$tmp" && mv -f "$tmp" "$SVC_LOG" || rm -f "$tmp"
         fi ;;
    esac
  fi
  printf '%s watchdog pid=%s %s\n' "$(date '+%m-%d %H:%M:%S' 2>/dev/null)" "$_svc_pid" "$*" 2>/dev/null >>"$SVC_LOG" || :
}

# 只 wait 自己启动且已消失的子进程；不等待活进程、不接管外部启动者。
svc_collect() {
  local rc
  [ -n "$_svc_child" ] || return 0
  if kill -0 "$_svc_child" 2>/dev/null &&
     ! grep -q '^State:[[:space:]]*Z' "/proc/$_svc_child/status" 2>/dev/null; then
    return 0
  fi
  wait "$_svc_child" 2>/dev/null; rc=$?
  # 127 也可能表示 shell 已丢失作业状态，不能断言是守护返回值。
  [ "$rc" != 127 ] || rc=unknown_or_127
  svc_log "child_exit child=$_svc_child rc=$rc"
  _svc_child=
}
echo "===== service.sh $(date '+%m-%d %H:%M:%S' 2>/dev/null) ====="

# 守护是否真的活着。
# 不能只看锁文件在不在：守护被 kill -9 时不会走 cleanup，锁文件会残留，
# 那样看门狗会永远认为"有人在跑"而再也不拉起，只能重启手机。
# 正确判据是锁文件里的 pid 是否还存在于 /proc。
alive() {
  [ -f "$LOCK" ] || return 1
  PID=$(cat "$LOCK" 2>/dev/null)
  case "$PID" in ''|0*|1|*[!0-9]*) return 1 ;; esac
  [ -d "/proc/$PID" ] || return 1
  # pid 可能已被系统回收给别的进程，再确认一下进程名
  [ -r "/proc/$PID/comm" ] && grep -Fxq socfreqd "/proc/$PID/comm" 2>/dev/null
}

# KernelSU hot-install can replace the inode while the old worker keeps its
# flock and a healthy heartbeat. Treat that as a stale owner, not as alive.
# Handoff is cooperative and verified by api.sh; no kill-by-name fallback.
reconcile_stale_owner() {
  local _disk _proc
  _disk=$(stat -Lc '%d:%i' "$DAEMON" 2>/dev/null) || return 1
  _proc=$(stat -Lc '%d:%i' "/proc/$PID/exe" 2>/dev/null) || return 1
  [ -n "$_disk" ] && [ "$_disk" = "$_proc" ] && return 0
  [ "$(readlink "/proc/$PID/exe")" = "$DAEMON (deleted)" ] || return 1
  allowed && sh "$MODDIR/api.sh" reconcile_owner "$PID" || return 1
  # The old PID is no longer evidence. Re-sample before any further action.
  return 2
}

# 心跳过期：没有文件 / 读不到 mtime / 超过 90 秒。
# 比 alive 多抓一种情况：进程还在但主循环卡死，pid 检查永远认为它活着。
stale() {
  [ -f "$HB" ] || return 0
  _now=$(date +%s 2>/dev/null)
  # $HB 是指向 /dev/soc_freqcap/heartbeat 的软链；toybox stat 默认按
  # 链接本身取 mtime，会把"软链创建时间"当成心跳，永远判过期，
  # 看门狗于是每分钟 kill 一次健康守护。先解析到真实文件再 stat。
  _hb=$(readlink -f "$HB" 2>/dev/null)
  [ -n "$_hb" ] || _hb=$HB
  _mt=$(stat -c %Y "$_hb" 2>/dev/null | head -n 1)
  case "$_now" in ''|*[!0-9]*) return 0 ;; esac
  case "$_mt" in ''|*[!0-9]*) return 0 ;; esac
  # 合法睡眠包括 SOFF/IDLE_INTERVAL、游戏态 INTERVAL*2，以及夜间静默
  # QUIET_NIGHT_S（缺键时守护默认 300，最高 1800）。阈值必须覆盖最大值，
  # 否则看门狗会把正常长睡的健康守护反复 kill -9。
  _lim=90
  if [ -f "$DATA/socfreq.conf" ]; then
    _v=$(awk -F= '
      BEGIN { m = 0; q = 300; en = 1 }
      $1 == "SOFF_INTERVAL" || $1 == "IDLE_INTERVAL" {
        v = $2; gsub(/[^0-9]/, "", v); if (v + 0 > m) m = v + 0
      }
      $1 == "INTERVAL" {
        v = $2; gsub(/[^0-9]/, "", v); v = v * 2; if (v + 0 > m) m = v + 0
      }
      $1 == "QUIET_NIGHT" {
        v = $2; gsub(/[^0-9]/, "", v); en = v + 0
      }
      $1 == "QUIET_NIGHT_S" {
        v = $2; gsub(/[^0-9]/, "", v); q = v + 0
      }
      END { if (en != 0 && q > m) m = q; print m + 0 }' "$DATA/socfreq.conf" 2>/dev/null)
    case "$_v" in
      ''|*[!0-9]*) ;;
      *) _v=$((_v + 60)); [ "$_v" -gt "$_lim" ] && _lim="$_v" ;;
    esac
  fi
  # 深睡期间墙钟在走，守护的 poll 和心跳使用的单调时钟却暂停。
  # 只在表面过期时复核，避免夜间误杀；旧守护不支持时沿用 mtime。
  if [ "$((_now - _mt))" -gt "$_lim" ]; then
    _mono=$("$DAEMON" monotonic 2>/dev/null)
    _beat=$(cat "$_hb" 2>/dev/null)
    case "$_mono:$_beat" in
      *[!0-9:]*|:*|*:) ;;
      *) if [ "$_mono" -ge "$_beat" ] && [ "$((_mono - _beat))" -le "$_lim" ] && alive; then return 1; fi ;;
    esac
  fi
  [ "$((_now - _mt))" -gt "$_lim" ]
}

# 兼容旧脚本交接；新进程必须持有目录锁、出生时间和当前 ELF 身份。
ds_alive() { "$DAEMON" sleep-owner >/dev/null 2>&1; }

ds_start() {
  allowed || return 0
  [ -x "$DAEMON" ] && [ -f "$DS_SH" ] || return 0
  ds_alive && return 0
  if [ -e "$DATA/ds_snap.conf" ]; then "$DAEMON" sleep-recover || return 1; fi
  # 外部墓碑已接管冻结/Doze：本模块不再拉起深睡进程，避免抢白名单。
  if [ -d "/data/adb/modules/NoActive" ] || [ -d "/data/adb/modules/noactive" ]; then
    return 0
  fi
  # 总开关是关的就不常驻；用户在页面上打开时 api.sh 会立刻拉起。
  [ -f "$DATA/dsleep.conf" ] || return 0
  _e=$(awk '
    /^[[:space:]]*enable[[:space:]]*=/ {
      v = $0
      sub(/^[^=]*=/, "", v)
      sub(/#.*/, "", v)
      gsub(/[[:space:]]/, "", v)
      print v
      exit
    }' "$DATA/dsleep.conf" 2>/dev/null)
  [ "$_e" = "1" ] || return 0
  allowed || return 0
  if [ ! -e "$DATA/builtin_white.base.txt" ] && [ -f "$MODDIR/scripts/builtin_white.txt" ]; then
    sh "$MODDIR/api.sh" ds_seed_builtin >/dev/null 2>&1 && cp "$MODDIR/scripts/builtin_white.txt" "$DATA/builtin_white.base.txt"
  fi
  if command -v setsid >/dev/null 2>&1; then
    setsid sh "$DS_SH" >/dev/null 2>&1 < /dev/null &
  else
    nohup sh "$DS_SH" >/dev/null 2>&1 < /dev/null &
  fi
}

# 等待、启动、看门狗整体放在 ( ... ) & 里，脚本本身立刻返回。
# KernelSU / Magisk 同步执行 service.sh，前台阻塞会占住 runner，
# 拖住排在本模块之后的所有 service；等开机的轮询最长 150×2+5 秒，
# 只把 while true 挪进子 shell 不够。
(
  _svc_rc=0
  _svc_paused=0
  _svc_child=
  # mksh keeps the launcher PID in $$ inside a background subshell.
  read -r _svc_pid _svc_rest </proc/self/stat || _svc_pid=unknown
  _svc_lines=0
  trap '_svc_rc=$?; svc_log "exit rc=$_svc_rc"' EXIT
  mkdir -p "$DATA/run" || exit 1
  # /data is a private stable directory. Use different inodes for API and
  # supervisor. No deleting by age, no inherited lock in a detached worker.
  exec 9<"$DATA/run" || exit 1
  flock -n 9 9>&9 || exit 0
  svc_log "enter mode=${1:---boot}"
  if [ "${1:-}" != --monitor ]; then
  boot_guard
  # 等开机完成，让厂商调度先跑起来，本模块再接管。
  # 守护写 sysfs 前必须先拿到原始值快照，否则还原的是已被自己改过的值。
  i=0
  while [ "$("$GETPROP" sys.boot_completed 2>/dev/null)" != "1" ] && [ "$i" -lt 150 ]; do
    "$SLEEP" 2
    i=$((i + 1))
  done
  "$SLEEP" 5
  # 等包管理器就绪再补装。旧包的数据不会被卸载或清除。
  [ ! -f "$MODDIR/remove" ] && [ ! -f "$MODDIR/disable" ] &&
    [ ! -e "$SAFEMODE" ] && [ -f "$MODDIR/.apk_pending" ] && sh "$MODDIR/scripts/install_app.sh" "$MODDIR"

  # 深睡关闭时，永久豁免/push/IM 仍要落到系统 Doze 白名单。
  # 旧迁移撤掉了微信/QQ，white= 只在 ds_enter 里加；不补这一步，
  # 熄屏后通知会被系统 Doze 压到维护窗口甚至直接丢。
  if allowed && [ -f "$DATA/dsleep.conf" ] && [ -f "$DS_SH" ]; then
    _ds_en=$(awk '
      /^[[:space:]]*enable[[:space:]]*=/ {
        v=$0; sub(/^[^=]*=/, "", v); sub(/#.*/, "", v);
        gsub(/[[:space:]]/, "", v); print v; exit
      }' "$DATA/dsleep.conf" 2>/dev/null)
    if [ "$_ds_en" != "1" ]; then
      sh "$DS_SH" --keep >/dev/null 2>&1
    fi
  fi

  # ── 开机满血窗口 ────────────────────────────────────────────
  # 只写"到第几秒结束"的时间戳，用 /proc/uptime 口径而不用墙钟
  # （开机阶段时间要等 NTP 校准，date +%s 会跳）。
  # 判定、交权、到点压回都由守护做：service.sh 跑得很早，
  # cpufreq 节点和厂商调度未必就绪，此处直接写 sysfs 会静默失败。
  mkdir -p "$DATA/run" 2>/dev/null
  BOOT=$(sed -n 's/^BOOT_FULL_S=//p' "$DATA/socfreq.conf" 2>/dev/null \
         | head -n 1 | tr -d ' \r\t')
  # 键缺失时按守护的默认值 60 处理：conf / 守护 dflt / App 滑杆 / 这里四处默认值需一致。
  # 值为 0 时不写文件，表示用户在 App 中明确关掉；最终判定在守护（再查 cfg.boot_full_s > 0）。
  case "$BOOT" in ''|*[!0-9]*) BOOT=60 ;; esac
  [ "$BOOT" -gt 600 ] && BOOT=600
  if [ "$BOOT" -eq 0 ] || ! allowed; then
    rm -f "$DATA/run/boot_boost_until"
  elif [ "$_same_boot" = 0 ] && [ -n "$_bid" ]; then
    UP=$(cut -d' ' -f1 /proc/uptime 2>/dev/null | cut -d. -f1)
    case "$UP" in ''|*[!0-9]*) UP='' ;; esac
    if [ -n "$UP" ]; then
      echo $((UP + BOOT)) > "$DATA/run/boot_boost_until" 2>/dev/null
    else
      rm -f "$DATA/run/boot_boost_until" 2>/dev/null
    fi
  fi

  fi
  # Only the verified owner may be asked to stop. A dead owner does not
  # need a heartbeat timeout. Never truncate the worker lock from here.
  _suspect=; _delay=5; _svc_state=starting
  while [ -d "$MODDIR" ] && [ ! -e "$MODDIR/remove" ] && [ ! -e "$MODDIR/disable" ]; do
    svc_collect
    if ! allowed; then
      if [ "$_svc_state" != paused ]; then svc_log "paused"; _svc_state=paused; fi
      _suspect=; "$SLEEP" 15; continue
    fi
    if [ "$_svc_state" = paused ]; then svc_log "resumed"; _svc_state=running; fi
    if [ -e "$DATA/.scene.pending" ] || [ -L "$DATA/.scene.pending" ] ||
       [ -e "$DATA/.reset.pending" ] || [ -L "$DATA/.reset.pending" ]; then
      sh "$MODDIR/api.sh" scene_recover 9<&- || { "$SLEEP" 10; continue; }
    fi
    if alive; then
      reconcile_stale_owner 9<&- || {
        _suspect=; "$SLEEP" "$_delay"; [ "$_delay" -ge 60 ] || _delay=$((_delay+5)); continue
      }
      _delay=5
      if stale; then
        # Never hard-kill on a missing first frame. Require two stale
        # observations of the same process and revalidate under the API lock.
        if [ "$_suspect" = "$PID" ] && allowed; then
          svc_log "worker_stale pid=$PID action=recover_stalled"
          sh "$MODDIR/api.sh" recover_stalled "$PID" 9<&- || echo 'worker not verified; retrying'
        fi
        _suspect=$PID
      else
        _suspect=
        allowed && ds_start 9<&-
      fi
    else
      _suspect=
      if ! "$PIDOF" socfreqd >/dev/null 2>&1 && allowed && [ -x "$DAEMON" ]; then
        TZ=$(getprop persist.sys.timezone 2>/dev/null); [ -z "$TZ" ] || export TZ
        nohup "$DAEMON" start 9<&- >/dev/null 2>&1 </dev/null &
        _svc_child=$!
        svc_log "child_start child=$_svc_child kind=socfreqd"
      fi
      svc_collect
      "$SLEEP" 5;continue
    fi
    "$SLEEP" 60
  done
) </dev/null &
exit 0
