#!/system/bin/sh
# Soc智能限频模块控制 API

set -u

# 定位模块目录
_self=$0
case "$_self" in
  */*) _d=${_self%/*} ;;
  *)   _d=. ;;
esac
case "$_d" in
  */webroot) _d=${_d%/webroot} ;; # 兼容旧版管理器调用路径
  webroot)   _d=. ;;              # 兼容旧版管理器调用路径
  .)         _d=$(pwd) ;;
esac
ROOT=$_d
[ -d "$ROOT" ] || { echo "E/MODDIR" >&2; exit 2; }

# 可变状态的家：不在模块目录里
# 配置和名单放里面会被新包的默认值覆盖；也不放 /sdcard（FUSE/media_rw 权限复杂）。
# 守护侧的同一路径见 r4/runtime/src/config.rs 的数据目录定义，两边必须一致。
DATA="${SOCFREQ_DATA_DIR:-/data/adb/soc_freqcap}"
CONF="$DATA/socfreq.conf"
LIST="$DATA/games.txt"
FAS_FILE="$DATA/fas_excluded.txt"
MODES="$DATA/app_modes.conf"
AI_CAPS_FILE="$DATA/ai_app_caps.conf"
CAT="$DATA/app_categories.conf"
CAT_DEFAULT="$ROOT/app_categories.conf"
# 发行商词典。只在 games_suggest 里用；守护完全不读它。
VENDORS="$DATA/vendors.txt"
LOG="$DATA/socfreqd.log"
RUN="$DATA/run"
PAUSE="$DATA/pause"
SAFEMODE="$DATA/safemode"
BOOT_GUARD="$DATA/boot_guard"
STATUS="$RUN/status"
BIN="$ROOT/socfreqd"          # 二进制仍然在模块目录里（那是解包出来的，不是用户数据）

# Diagnostic: bypass first-run data migration and call the read-only native path.
if [ "${1:-}" = ktune_info ]; then
  [ -x "$BIN" ] || { echo 'E/NO_BIN' >&2; exit 3; }
  exec "$BIN" ktune_info
fi

# AI operations only work on a configured installation, never trigger migration.
case "${1:-}" in
  ai_snapshot|ai_apply|ai_context|ai_mode|ai_app_apply|ai_cap_apply|ai_domain_get|ai_domain_apply)
    [ -f "$CONF" ] || { echo 'E/NO_CONF' >&2; exit 4; } ;;
esac

# 深度睡眠
DS_CONF="$DATA/dsleep.conf"
DS_STATE="$DATA/ds_state"
DS_PID="$DATA/run/dsleep.pid"
DS_SH="$ROOT/scripts/deep_sleep.sh"

# 首次（或迁移漏了）时把模块目录里的那份搬进数据目录。
# 搬而不是复制：模块目录里不留副本，升级时才不会拿旧默认值盖掉新数据。
# 排除名单操作（包括已移除的旧命令）不能顺带搬走或初始化任何配置。
_fas_cmd=0
case "${1:-}" in fas_*|kin_*|ai_domain_*) _fas_cmd=1 ;; esac
if [ "$_fas_cmd" = 0 ] && { [ ! -d "$DATA" ] || [ ! -f "$CONF" ]; }; then
  mkdir -p "$DATA" 2>/dev/null
  # 恢复默认要用出厂那份；模块目录里的 socfreq.conf 随后会被搬走/删掉，
  mkdir -p "$DATA/defaults" 2>/dev/null
  for _f in socfreq.conf app_modes.conf app_categories.conf; do
    [ -f "$ROOT/$_f" ] && [ ! -f "$DATA/defaults/$_f" ] \
      && cp -f "$ROOT/$_f" "$DATA/defaults/$_f" 2>/dev/null
  done
  for _f in socfreq.conf games.txt app_modes.conf app_categories.conf vendors.txt; do
    [ -f "$ROOT/$_f" ] && [ ! -f "$DATA/$_f" ] \
      && mv -f "$ROOT/$_f" "$DATA/$_f" 2>/dev/null
  done
  [ -f "$ROOT/socfreqd.log" ] && [ ! -f "$LOG" ] \
    && mv -f "$ROOT/socfreqd.log" "$LOG" 2>/dev/null
  chmod 0700 "$DATA" 2>/dev/null
fi
# run/ 由守护写（journal、status），list_installed 也要在此放临时文件，
case "${1:-}" in
  ai_snapshot|ai_apply|ai_context|ai_mode|ai_app_apply|ai_cap_apply|ai_domain_get|ai_domain_apply|fas_*|kin_*) ;;
  *)
    mkdir -p "$RUN" 2>/dev/null
    chmod 0700 "$RUN" 2>/dev/null ;;
esac

ICON_DIR="${SOCFREQ_ICON_DIR:-$DATA/icon}"
LABEL_CACHE="$DATA/labels.tsv"
ICON_MAX=200
# 取图算法的版本，进缓存文件名。改了选图规则就 +1，
ICON_ALGO=2

# 输出工具
die() { echo "E/$1" >&2; exit "${2:-1}"; }

# Serialize writers and legacy lock recovery on the stable data directory.
# fd 8 is explicitly passed to flock (mksh sets CLOEXEC on shell descriptors).
WRITE_LOCK="$DATA/.api-write.lock"
_API_LOCK_HELD=0
api_write_lock() {
  local n=0 owner now stamp
  [ -d "$DATA" ] && [ ! -L "$DATA" ] || die WRITE 5
  exec 8<"$DATA" || die WRITE 5
  while ! flock -n 8 8>&8 2>/dev/null; do
    n=$((n+1)); [ "$n" -lt 100 ] || die BUSY 8
    sleep 0.05
  done
  if ! mkdir "$WRITE_LOCK" 2>/dev/null; then
    [ -d "$WRITE_LOCK" ] && [ ! -L "$WRITE_LOCK" ] && [ ! -L "$WRITE_LOCK/pid" ] || die WRITE 5
    owner=$(cat "$WRITE_LOCK/pid" 2>/dev/null)
    case "$owner" in
      ''|0*|*[!0-9]*)
        now=$(date +%s) && stamp=$(stat -c %Y "$WRITE_LOCK") || die BUSY 8
        case "$now:$stamp" in :*|*:|*[!0-9:]*) die BUSY 8 ;; esac
        [ $((now-stamp)) -ge 30 ] || die BUSY 8 ;;
      *) [ ! -d "/proc/$owner" ] || die BUSY 8 ;;
    esac
    [ "$(cat "$WRITE_LOCK/pid" 2>/dev/null)" = "$owner" ] || die BUSY 8
    rm -f "$WRITE_LOCK/pid" && rmdir "$WRITE_LOCK" && mkdir "$WRITE_LOCK" || die BUSY 8
  fi
  printf '%s\n' "$$" > "$WRITE_LOCK/pid" || die WRITE 5
  _API_LOCK_HELD=1
  trap 'api_write_unlock' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 129' HUP
}
api_write_unlock() {
  [ "$_API_LOCK_HELD" = 1 ] || return 0
  if [ "$(cat "$WRITE_LOCK/pid" 2>/dev/null)" = "$$" ]; then
    rm -f "$WRITE_LOCK/pid" && rmdir "$WRITE_LOCK"
  fi
  _API_LOCK_HELD=0
  flock -u 8 8>&8 2>/dev/null || :
  exec 8<&-
}

# 从 conf 里取一个键的值。只认整行 "KEY=" 开头的，
# 最后剥掉**成对的**首尾引号：默认配置里的 "" 是给人看的"空"，守护视其为空，
conf_read() {
  [ -f "$CONF" ] || return 1
  sed -n "s/^$1=//p" "$CONF" 2>/dev/null | head -n 1 \
    | sed 's/[[:space:]]*#.*$//; s/^[[:space:]]*//; s/[[:space:]]*$//' \
    | sed "s/^\"\([^\"]*\)\"$/\1/; s/^'\([^']*\)'$/\1/"
}

# 可写的键。区间在 cfg_set 里按键名分支，键增删时这里必须同步。
KEYS='STRATEGY APP_SWITCH_TIER INTERVAL GAME_GRACE_SEC KERNEL_TUNE LIMITER LIMITER_APPS LIMITER_GAMES LIMITER_SAMPLE LIMITER_MARGIN LIMITER_SMOOTH LIMITER_PREFER GOV_UP_BIG GOV_DOWN_BIG GOV_UP_MID GOV_DOWN_MID GOV_UP_LITTLE GOV_DOWN_LITTLE GOV_WALT_FOLLOW FG_ACC CPU_PCT_BIG CPU_PCT_MID2 CPU_PCT_MID CPU_PCT_LITTLE CPU_MIN_PCT_BIG CPU_MIN_PCT_MID2 CPU_MIN_PCT_MID CPU_MIN_PCT_LITTLE GPU_PCT GPU_MIN_LOCK GPU_BOOST_OFF BG_LIGHT BIG_MIN BIG_OFFLINE CPU_MIN_LOCK CPU_FLOOR_M MIN_WINDOW_STEPS CAP_BACKEND SCREEN_UNCAP SCREEN_POLICY SOFF_INTERVAL SCREEN_STATE_PATH IDLE_CURRENT_MA IDLE_HOLD_CYCLE IDLE_INTERVAL WAKE_DELTA_MA BATT_CURRENT_PATH BATT_CURRENT_UNIT BOOT_FULL_S PSI_ADAPT PSI_GAIN PSI_STEP PSI_HOLD PSI_BACK TH_CAP TH_HIGH TH_LOW TH_STEP TH_MAX TH_BACK CHG_UNCAP CHG_PCT ADAPT_UP_MAX ADAPT_DOWN_MAX BATT_STEP BATT_LOW BATT_LOW_CUT BATT_CRIT BATT_CRIT_CUT FSM_CPU_DEEP_BIG FSM_CPU_DEEP_OTHER FSM_MIN_DEEP_BIG FSM_MIN_DEEP_OTHER FSM_GPU_DEEP FSM_CPU_LIGHT_BIG FSM_CPU_LIGHT_OTHER FSM_MIN_LIGHT_BIG FSM_MIN_LIGHT_OTHER FSM_GPU_LIGHT FSM_CPU_MOD_BIG FSM_CPU_MOD_OTHER FSM_MIN_MOD_BIG FSM_MIN_MOD_OTHER FSM_GPU_MOD FSM_CPU_HEAVY_BIG FSM_CPU_HEAVY_OTHER FSM_MIN_HEAVY_BIG FSM_MIN_HEAVY_OTHER FSM_GPU_HEAVY FSM_CPU_SUSTAIN_BIG FSM_CPU_SUSTAIN_OTHER FSM_MIN_SUSTAIN_BIG FSM_MIN_SUSTAIN_OTHER FSM_GPU_SUSTAIN FSM_CPU_GAME_BIG FSM_CPU_GAME_OTHER FSM_MIN_GAME_BIG FSM_MIN_GAME_OTHER FSM_GPU_GAME FSM_CPU_HI_IN FSM_CPU_HI_OUT FSM_CPU_MOD_IN FSM_CPU_MOD_OUT FSM_GPU_GAME_IN FSM_GPU_GAME_OUT FSM_GPU_HI_IN FSM_GPU_HI_OUT FSM_UP_S FSM_DOWN_S FSM_PAIR_S FSM_WARMUP_S FSM_DWELL_HEAVY_S FSM_DWELL_GAME_S FSM_DWELL_SUSTAIN_S FSM_THERMAL_HOLD_S FSM_TEMP_IN FSM_TEMP_OUT FSM_PSI_MOD FSM_PSI_HI FSM_SKIN_HI FSM_SKIN_LO FSM_ADPF_HI FSM_HR_SOFT FSM_HR_HARD FSM_GAME_HINT LOG_VERBOSE FSM_BOUNDS FSM_ALPHA FSM_CUR_HEAVY FSM_CUR_MOD FSM_LEARN FSM_LEARN_RATE PROBE_CADENCE QUIET_NIGHT QUIET_NIGHT_S IDLE_UCLAMP APP_PROFILE GAME_DND WIFI_PS CAMERA_HOLD CAMERA_HOLD_PCT CAMERA_HOLD_PKGS FSM_JOINT GAME_CPUSET_FIX AUTO_BATT BG_TRIM BG_TRIM_INTERVAL BOOT_TRIM CHARGE_SAVER COOL_PERF DRAIN_HIGH FSM_TICK_S QUIET_NIGHT_END QUIET_NIGHT_START SYS_TUNE'
KEYS="$KEYS THREAD_ALLOC THREAD_ALLOC_GAME FAS_ENABLED PERF_STRENGTH KT_CPUSET KT_HISPEED KT_UP0 KT_UP1 KT_UP2 KT_UP3 KT_DN0 KT_DN1 KT_DN2 KT_DN3"
KEYS="$KEYS FSM_BATTERY_BIAS FSM_LEARN_PROGRESS CPUMAX_RANDOM_EVIDENCE"
FAS_TUNE_KEYS='FAS_MARGIN_60_X10 FAS_TARGET_PM FAS_CORRECT FAS_LOW_FPS FAS_OBSERVE'
THREAD_TUNE_KEYS='THREAD_SCAN_SEC THREAD_DELAY_SEC THREAD_MAINT THREAD_IO THREAD_RENDER THREAD_WORK'
KEYS="$KEYS $FAS_TUNE_KEYS $THREAD_TUNE_KEYS"

# 只在配置入口构造场景白名单，不能让 cfg_set 的通用整数分支绕过授权事务。
SCENE_KEYS=
case "${1:-}" in
  conf_get|conf_sync|conf_export|conf_keys|conf_set|conf_set_many|conf_import_many)
    for _sc in VIDEO SOCIAL READING NEWS AUDIO DEEP LIGHT MOD HEAVY SUSTAIN GAME; do
      for _axis in BIG MID2 MID LITTLE GPU CORE; do
        SCENE_KEYS="$SCENE_KEYS SCENE_${_sc}_$_axis"
      done
    done ;;
esac

scene_validate() {
  case "$1" in *[!A-Z0-9_]*) die BAD_KEY ;; esac
  case "$SCENE_KEYS " in *" $1 "*) ;; *) die BAD_KEY ;; esac
  case "$1" in
    *_CORE) case "$2" in [0-3]) ;; *) die RANGE ;; esac ;;
    *) case "$2" in [0-9]|[1-9][0-9]|100) ;; *) die RANGE ;; esac ;;
  esac
}

is_tune_key() {
  for _ft in $FAS_TUNE_KEYS $THREAD_TUNE_KEYS; do [ "$1" = "$_ft" ] && return 0; done
  return 1
}

# 读取、写入和导入共用一份范围与默认值。只接受规范的十进制整数，
# 不允许先转成数值，否则前导零、负零、截断和溢出都可能伪装成合法输入。
TUNE_AWK='
  function tune_rule(k,a,b,d) { tune_min[k]=a; tune_max[k]=b; tune_default[k]=d }
  BEGIN {
    tune_rule("FAS_MARGIN_60_X10", 0, 30, 10)
    tune_rule("FAS_TARGET_PM", -50, 10, 0)
    tune_rule("FAS_CORRECT", 0, 1, 1)
    tune_rule("FAS_LOW_FPS", 0, 240, 0)
    tune_rule("FAS_OBSERVE", 0, 1, 0)
    tune_rule("THREAD_SCAN_SEC", 2, 30, 8)
    tune_rule("THREAD_DELAY_SEC", 0, 10, 0)
    tune_rule("THREAD_MAINT", 0, 2, 0)
    tune_rule("THREAD_IO", 0, 2, 0)
    tune_rule("THREAD_RENDER", 0, 2, 0)
    tune_rule("THREAD_WORK", 0, 2, 0)
  }
  function tune_valid(k,v) {
    return (k in tune_default) && v ~ /^(0|-?[1-9][0-9]?[0-9]?)$/ && v+0 >= tune_min[k] && v+0 <= tune_max[k] && (k!="FAS_LOW_FPS" || v==0 || v+0>=5)
  }'

is_key() {
  for k in $KEYS; do [ "$1" = "$k" ] && return 0; done
  return 1
}

# 只接受十进制整数，位数封顶 5（100000 以上没有意义，顺带挡畸形输入）
is_uint() {
  case "$1" in ''|*[!0-9]*) return 1 ;; esac
  # CPU_FLOOR_M 是 Hz，七位；其它键各自还有更窄的范围检查。
  [ "${#1}" -gt 8 ] && return 1
  return 0
}

is_switch() { [ "$1" = "0" ] || [ "$1" = "1" ]; }

# 调速器：空 = 不干预。用词表挡，不是词表里的一律拒绝。
# 特意不含 hmbird/scx，它们会把写权限从调度器手里夺走，
# 和本模块"游戏态把写权限交回系统"的设计直接冲突。
is_governor() {
  [ -z "$1" ] && return 0
  case "$1" in
    walt|schedutil|powersave|conservative|performance|ondemand|userspace) return 0 ;;
  esac
  return 1
}

# 包名：Android 包名的实际形态是 段(.段)+，段内允许字母数字下划线。
# 这里比"没有非法字符"更严：必须含点，且不允许首尾点和连续点
is_package() {
  [ "${#1}" -le 255 ] || return 1
  case "$1" in
    ''|*[!A-Za-z0-9._]*) return 1 ;;
    *..*|.*|*.) return 1 ;;
  esac
  case "$1" in *.*) return 0 ;; *) return 1 ;; esac
}

# 原子写入
# 临时文件必须和目标同一个目录：rename 只在同一文件系统内是原子的，
write_atomic() {
  _t=$1.tmp.$$
  if cat > "$_t"; then
    if mv -f "$_t" "$1" 2>/dev/null; then
      chmod 0644 "$1" 2>/dev/null
      return 0
    fi
  fi
  rm -f "$_t" 2>/dev/null
  return 1
}

# 追加之前补一个换行。
# 两个键同时失效，且 grep 每个键都"在"，页面看不出异常，所以必须补。
ensure_final_newline() {
  [ -s "$1" ] || return 0
  # tail -c 1 拿到末字节，命令替换会吃掉结尾的换行，所以还要 tr 一次才判得准：
  if [ -n "$(tail -c 1 "$1" 2>/dev/null | tr -d '\n')" ]; then
    printf '\n' >> "$1" 2>/dev/null
  fi
}

# 按 KEY=VALUE 更新 conf：命中就整行替换，没命中就追加。
conf_put() {
  [ -f "$CONF" ] || : > "$CONF" || return 1
  case "$1" in
    CHG_UNCAP|CPUMAX_RANDOM_EVIDENCE|R4_OPT_*|GPU_BOOST_OFF|BIG_OFFLINE|BIG_MIN|KERNEL_TUNE|KT_CPUSET|LIMITER|KT_*|FAS_*|THREAD_*|STRATEGY|CPU_PCT_BIG|CPU_PCT_MID2|CPU_PCT_MID|CPU_PCT_LITTLE|GPU_PCT)
      # 缩进或注释中的同名文本不能阻止写入；只有手动改百分比才清除相应的智能设置。
      awk -v k="$1" -v v="$2" '
        { line=$0
          sub(/^[[:space:]]+/,"",line)
          if(k=="CPUMAX_RANDOM_EVIDENCE") sub(/^CPUMAX_RANDOM_EVIDENCE[[:space:]]+=/,k "=",line)
          if(k ~ /^(CPU_PCT_|GPU_PCT)/ && index(line,"AI_CAP_" k "=")==1) next;
          if(index(line,k "=")==1) { if(!seen++) print k "=" v; next }
          print }
        END{ if(!seen) print k "=" v }' "$CONF" | write_atomic "$CONF"
      return $? ;;
  esac
  if grep -q -F "$1=" "$CONF" 2>/dev/null; then
    # 用 index() 判断行首，保证只在真正的赋值行上替换，
    awk -v k="$1" -v v="$2" \
      'index($0, k "=") == 1 { print k "=" v; next } { print }' "$CONF" \
      | write_atomic "$CONF"
  else
    ensure_final_newline "$CONF"
    { cat "$CONF"; printf '%s=%s\n' "$1" "$2"; } | write_atomic "$CONF"
  fi
}

list_count() {
  [ -f "$LIST" ] || { echo 0; return; }
  # 用 awk 数，不用 `grep -vc ... || echo 0`：后者在无匹配时退出码为 1，
  awk '!/^[[:space:]]*(#.*)?$/ { n++ } END { print n + 0 }' "$LIST" 2>/dev/null
}

# 状态

# 只核验白名单内的同一张状态快照，不能用历史结果或目标值推断生效。
fas_status() {
  # 与守护 CLOCK_BOOTTIME 一致，离线夹具复用已有的设备根目录前缀。
  read -r _up _idle 2>/dev/null < "${SOCFREQ_CONTEXT_ROOT:-}/proc/uptime" || _up=
  printf '%s\n' "$_st" | LC_ALL=C FAS_HW="$_hw" awk -v up="$_up" -v unavailable="$_disabled:$_safe" '
    function fresh(t, a,now) {
      if (t !~ /^[1-9][0-9]*$/ || length(t)>15 || up !~ /^[0-9]+([.][0-9]+)?$/) return 0
      split(up,a,/[.]/); now=a[1]*1000+substr(a[2] "000",1,3)
      return now>=t && now-t<=2000
    }
    function freq(x) { return x ~ /^[1-9][0-9]*$/ && length(x)<=10 }
    function fps(x) { return x ~ /^[1-9][0-9]*$/ && length(x)<=3 && x+0>=24 && x+0<=240 }
    function confirmed( p,t,b,c) {
      # 历史档位不能替代本次采样，频率必须同时得到守护和硬件确认。
      if (bad || unavailable!="0:0" || hw["alive"] !~ /^1$/ || hw["paused"] !~ /^0$/ ||
          v["fas_effective"] !~ /^1$/ || v["fas_mode"] !~ /^1$/ || !fps(v["fas_fps"]) || v["fas_pending"] !~ /^0$/ ||
          v["fas_exclusive"] !~ /^1$/ || v["handoff_pending"] !~ /^0$/ || caps!=1) return 0
      if (v["state"]!="game" || v["reason"]!="game" || v["screen"]!="on" || v["strat"] !~ /^0$/) return 0
      p=v["fas_policy"]; t=v["fas_target"]; b=v["fas_base"]
      if (p !~ /^policy(0|[1-9][0-9]*)$/ || !freq(t) || !freq(b) || !freq(v["fas_actual"]) ||
          v["fas_actual"]!=t || t+0>=b+0) return 0
      # cpu_cap 的序号是枚举下标，不是 policy 的数字后缀。另核对 export 的实时上限。
      sub(/^policy/,"",p)
      if (!freq(hw["cpucur_" p]) || hw["cpucur_" p]!=t) return 0
      return split(cap,c,",")==7 && c[1] ~ /^[0-3]$/ && freq(c[2]) && freq(c[3]) && freq(c[4]) &&
             c[2]==t && c[3]==t && c[4]==t && c[5]=="fas" && c[6] ~ /^0$/ && freq(c[7]) && b+0<=c[7]+0
    }
    BEGIN {
      n=split(ENVIRON["FAS_HW"],h,"\n")
      for (i=1;i<=n;i++) {
        parts=split(h[i],a,"=")
        if (a[1] ~ /^(alive|paused|cpucur_[0-9]+)$/ && (parts!=2 || a[1] in hw)) bad=1
        hw[a[1]]=a[2]
      }
    }
    {
      k=substr($0,1,index($0,"=")-1); key[NR]=k; row[NR]=$0
      # 能力只来自同一份状态文件的唯一声明，重复或错误值不能影响原有生效判断。
      if (k=="fas_tune_api") { tune_count++; tune_v2=($0=="fas_tune_api=2"); next }
      if (k=="fas_api") api_count++
      if (k in v && k ~ /^(fas_|cpu_cap|handoff_pending$|state$|reason$|screen$|strat$)/) bad=1
      v[k]=substr($0,length(k)+2)
      if (k ~ /^cpu_cap/ && split(v[k],fields,",")>=5 && fields[5]=="fas") {
        caps++; cap=v[k]; fas_row[NR]=1
      }
    }
    END {
      api=(v["fas_api"] ~ /^2$/); s=v["fas_state"]
      active=(s=="trial" || s=="hold")
      invalid=(s !~ /^(off|smart|waiting|warmup|blocked|baseline|trial|hold|pending|cooldown|observe)$/ || v["fas_mode"] !~ /^[01]$/)
      if (s=="observe" && (api_count!=1 || tune_count!=1 || !tune_v2 || bad || caps ||
          unavailable!="0:0" || hw["alive"] !~ /^1$/ || hw["paused"] !~ /^0$/ ||
          v["fas_effective"] !~ /^0$/ || v["fas_exclusive"] !~ /^0$/ || v["fas_mode"] !~ /^1$/ ||
          v["fas_pending"] !~ /^0$/ || v["handoff_pending"] !~ /^0$/ || v["fas_policy"]!="-" ||
          v["fas_base"] !~ /^0$/ || v["fas_target"] !~ /^0$/ || v["fas_actual"] !~ /^0$/ ||
          v["state"]!="game" || v["reason"]!="game" || v["strat"] !~ /^0$/ || v["screen"]!="on")) invalid=1
      stale=api && (active || s ~ /^(warmup|baseline|observe)$/) && !fresh(v["fas_at"])
      if (!fps(v["fas_fps"])) v["fas_fps"]="0"
      if (!fps(v["fas_last_fps"])) v["fas_last_fps"]="0"
      if (v["fas_mode"] !~ /^1$/) v["fas_mode"]="0"
      if (api && (invalid || stale || !active || !confirmed())) {
        v["fas_effective"]="0"
        if (invalid || stale || active) {
          v["fas_state"]="blocked"; v["fas_reason"]=stale?"timeout":"readback"
        }
        if (stale || (invalid && s=="observe")) {
          v["fas_fps"]=v["fas_frames"]=v["fas_base"]=v["fas_target"]=v["fas_actual"]="0"
          v["fas_avg"]=v["fas_low"]=v["fas_policy"]="-"
        }
      }
      for (i=1;i<=NR;i++) {
        k=key[i]
        if (k=="fas_tune_api") {
          if (api && api_count==1 && tune_count==1 && tune_v2) print row[i]
        } else if (k ~ /^fas_/) {
          if (api && !out[k]++) print k "=" v[k]
        } else if (!(stale && fas_row[i])) print row[i]
      }
      if (api) {
        if (!out["fas_mode"]) print "fas_mode=0"
        if (!out["fas_state"]) print "fas_state=blocked"
        if (!out["fas_fps"]) print "fas_fps=0"
        if (!out["fas_last_fps"]) print "fas_last_fps=0"
        if (!out["fas_effective"]) print "fas_effective=0"
        if (!out["fas_reason"] && (invalid || stale || active)) print "fas_reason=" v["fas_reason"]
      }
    }'
}

# 两段拼起来：
st_status() {
  [ -f "$BIN" ] || die "NO_BIN" 3
  # 用 -f 不用 -x：ELF 丢执行位时 sh 照样 Permission denied，
  # 而 -x 会把"权限不对"报成"程序不存在"，掩盖真正原因。
  _hw=$("$BIN" export 2>/dev/null) || die "DUMP" 3
  [ -n "$_hw" ] || die "DUMP" 3
  # 高级能力只能由状态文件声明，不能让硬件导出里的同名字段绕过白名单。
  case "$_hw" in
    *fas_tune_api*|*r4_scene*|*scene_category*|*scene_stage*|*scene_core*|*ta_rules_*|*ta_custom*|*ta_bind_api*|*ta_profile_api*|*rnd_*|*learn_*|*handoff_*)
      printf '%s\n' "$_hw" | sed -E '/^[[:space:]]*(fas_tune_api|r4_scene|scene_category|scene_stage|scene_core|ta_bind_api|ta_rules_api|ta_profile_api|ta_rules_count|ta_custom|rnd_ev|rnd_why|rnd_policy_[0-9]+|learn_origin|learn_sessions|learn_observations|handoff_(submitted|matched|external_overridden|released|stale_boot|unresolved))[[:space:]]*=/d' ;;
    *) printf '%s\n' "$_hw" ;;
  esac
  _disabled=$(module_disabled && echo 1 || echo 0)
  _safe=$([ -f "$SAFEMODE" ] && echo 1 || echo 0)
  printf 'disabled=%s\n' "$_disabled"
  # 状态文件在数据目录下（守护的 RUN_DIR/status）。
  # 兼容读一份 $ROOT/run/status：老装机残留仍在模块目录时，
  _st=""
  for _f in "$STATUS" "$ROOT/run/status"; do
    # export 已由核心查过锁与真实进程，旧 status 文件不能证明 daemon 仍在。
    if printf '%s\n' "$_hw" | grep -Fxq 'alive=0'; then break; fi
    [ -f "$_f" ] || continue
    _st=$(grep -E '^(sf_options|r4_(boost|offline|offline_state|min|min_state|kernel|cpuset|limiter|threads|fas)|kt_cpuset_active|kt_cpuset_state|cap_only|cpu_downonly|cpu_control|min_control|control_action|history_dropped|cpu_(plan|device|submitted|convergence)_[0-9]+|gpu_(plan|device|submitted|convergence)|cpu_goal_[0-9]+|cpu_result_[0-9]+|cap_events|cap_event_count|cap_event_lost|cap_event_errno|cap_event_wakes|cap_event_checks|cap_cpu_writes|cap_gpu_writes|walt_cap_active|walt_cap_pending|game_cap|state|screen|soff|soff_keep|soff_game|game_pkg|reason|fg|fgsrc|fgtype|alpha|acnf|abkt|app_mode|app_big|app_little|app_gpu|pid|capbe|dlt|batt|bcut|stall|psib|avg10|psiv|temp|skin|adpf|cur|pw|chg|psi|th|psifrz|strat|ntier|smart|fsm|prime|still|sup|cat|src|gsrc|fsmrs|fsmw|hr|hrv|hrs|hrh|catcpu|catgpu|lrn|lim|lmsrc|lmwhy|limt0|liml0|limt1|liml1|limt2|liml2|supup|supfall|supbusy|suprel|supstuck0|supstuck1|supstuck2|supstuck3|tick|fgprobe|gminw|cminw|cminf|cminpaused|cming|kt_active|kt_writes|lmwant|ta_(bind_api|enabled|tune_api|rules_api|profile_api|rules_count|custom|state|why|scene|active|pending|maint|io|render|work|candidates)|gbo|gbo_src|gbo_detail|handoff_pending|learn_gen|learn_note|learn_origin|learn_sessions|learn_observations|energy_mj|energy_seconds|stat_(power|meter|on_ms|off_ms|off_uah|idle_ms|idle_uah|trials|releases|sleep_caps|gpu_yields|cpu_ms)|telemetry_ms|relief|smart_cpu|smart_gpu|smart_temp|cpu_cap[0-9]+|gpu_cap|gpu_result|kin_protocol|kin_profile|kin_tune_axes|kin_fresh|kin_loaded|kin_overlay|smart_tuning_protocol|battery_bias|learn_progress|learn_rate|learning_weight|fsm_bounds|fsm_learn|fas_(api|tune_api|mode|state|reason|fps|frames|avg|low|policy|base|target|actual|effective|pending|exclusive|last_pkg|last_fps|last_avg|last_low|last_frames|last_reason|last_applied|at)|r4_scene|scene_category|scene_stage|scene_core|handoff_(submitted|matched|external_overridden|released|stale_boot|unresolved)|rnd_ev|rnd_why|rnd_policy_([0-9]|1[0-5])|health_(state|age_s|pid)|drift_cpu_([0-9]|1[0-5])|drift_gpu|cpu_gate_([0-9]|1[0-5])|snapshot_(seq|ms))=' "$_f" 2>/dev/null | tr '\000' '?')
    [ -n "$_st" ] && break
  done
  if [ -n "$_st" ]; then
    case "$_st" in
      *fas_*) fas_status || die DUMP 3 ;;
      *) printf '%s\n' "$_st" ;;
    esac
  else
    # 状态文件还没生成时也要给出可解析的字段。
    printf 'state=unknown\nscreen=on\nsoff=30\nsoff_keep=0\ngame_pkg=-\nreason=-\nfg=-\napp_mode=\napp_big=0\napp_little=0\napp_gpu=\npid=\ndlt=-1\nbatt=-1\nbcut=0\nstall=-1\npsib=-1\navg10=-1\ntemp=-1\nskin=-1\nadpf=-1\nchg=-1\npsi=-1\nth=-1\npsifrz=0\ncminw=0\ncminf=0\ncminpaused=0\nsmart=-1\nfsm=-1\nprime=-1\n'
  fi
  competitor=0
  if [ -z "${SOCFREQ_CONTEXT_ROOT:-}" ] && [ "$DATA" = /data/adb/soc_freqcap ];then
    for p in $(pidof powerd 2>/dev/null);do
      case "$(readlink /proc/$p/exe 2>/dev/null)" in /data/adb/modules/powerd_freqcap/bin/powerd) competitor=1;;esac
    done
  fi
  printf 'gpu_competitor=%s\nsafemode=%s\n' "$competitor" "$_safe"
}

st_log() {
  _n=${1:-80}
  is_uint "$_n" || _n=80
  [ "$_n" -gt 400 ] && _n=400
  [ -f "$LOG" ] || return 0
  tail -n "$_n" "$LOG" 2>/dev/null
  return 0
}

# 完整日志页：按来源读守护 / 深睡 / 启动看门狗 / 安装日志。
cmd_logs() {
  _src=${1:-all}
  _n=${2:-200}
  _full=0
  [ "$_src" = "export" ] && { _src=all; _full=1; }
  case "$_src" in
    all|daemon|sleep|service|install) ;;
    *) _src=all ;;
  esac
  is_uint "$_n" || _n=200
  [ "$_n" -gt 4000 ] && _n=4000
  # “全部”同时拼三份，单份上限收一收，避免一次吐出上万行。
  [ "$_src" = "all" ] && [ "$_n" -gt 1000 ] && [ "$_full" = "0" ] && _n=1000

  _emit() { # label file
    [ -f "$2" ] || return 0
    printf '===== %s =====\n' "$1"
    if [ "$_full" = "1" ]; then
      cat "$2" 2>/dev/null
    else
      tail -n "$_n" "$2" 2>/dev/null
    fi
    printf '\n'
  }

  case "$_src" in
    daemon)  _emit 守护 "$LOG" ;;
    sleep)   _emit 深睡 "$DATA/dsleep.log" ;;
    service) _emit 启动看门狗 "$DATA/service.log" ;;
    install) _emit 安装 "$DATA/install.log" ;;
    all)
      _emit 守护 "$LOG"
      _emit 深睡 "$DATA/dsleep.log"
      _emit 启动看门狗 "$DATA/service.log"
      _emit 安装 "$DATA/install.log"
      ;;
  esac
  return 0
}

# 日志导出：由后端落到 Download，回执给真实路径。
# 却照样弹"已导出"，导出必须真的落盘，前端只负责显示路径。
cmd_log_export() {
  mkdir -p "$PKG_DIR" 2>/dev/null
  [ -d "$PKG_DIR" ] || die "PKG_DIR" 7
  _b=$(getprop ro.product.brand 2>/dev/null)
  _m=$(getprop ro.product.model 2>/dev/null)
  _fn=$(printf '%s-%s' "$_b" "$_m" | tr -c 'A-Za-z0-9._-' '_')
  _t=$(date +%Y%m%d-%H%M%S 2>/dev/null || echo unknown)
  _f="$PKG_DIR/soclog-$_fn-$_t.txt"
  _tmp="$_f.$$"
  {
    printf '# Soc智能限频 日志导出 %s\n' "$(date '+%Y-%m-%d %H:%M:%S' 2>/dev/null)"
    cmd_logs export 0
  } > "$_tmp" 2>/dev/null || { rm -f "$_tmp" 2>/dev/null; die "WRITE" 5; }
  mv -f "$_tmp" "$_f" 2>/dev/null || { rm -f "$_tmp" 2>/dev/null; die "WRITE" 5; }
  chmod 0644 "$_f" 2>/dev/null
  printf 'OK %s\n' "$_f"
}

st_about() {
  printf 'MOD=%s\n' "$ROOT"
  printf 'BIN=%s\n' "$([ -f "$BIN" ] && echo 1 || echo 0)"
  printf 'CONF=%s\n' "$([ -f "$CONF" ] && echo 1 || echo 0)"
  printf 'LIST=%s\n' "$([ -f "$LIST" ] && echo 1 || echo 0)"
  printf 'COUNT=%s\n' "$(list_count)"
  # 分应用档位：关于页要能看出"文件在不在、里面几条"。
  printf 'MODES=%s\n' "$([ -f "$MODES" ] && echo 1 || echo 0)"
  # 计数用 awk，不用 `grep -cv ... || echo 0`：后者在计数为 0 时退出码是 1，
  printf 'NMODE=%s\n' "$([ -f "$MODES" ] && tr -d '\r' < "$MODES" \
      | awk '!/^[[:space:]]*$/ && !/^[[:space:]]*#/{n++} END{print n+0}' || echo 0)"
  printf 'ICON=%s\n' "$ICON_DIR"
  printf 'ICONLAST=%s\n' "$(icon_last)"
  # 分隔标记：前端据此切出后半段 prop；缺失时 indexOf 返回 -1，
  # 分隔标记：不要用 printf --，有的 ROM 的 sh 会把 -- 当格式串，
  printf '%s\n' '---PROP---'

  cat "$ROOT/module.prop" 2>/dev/null
  return 0
}

# 配置

cfg_get() {
  [ -f "$CONF" ] || die "NO_CONF" 4
  # 一次 awk 读完整份配置：逐键起 sed 会产生两百多次进程。
  # 安卓 awk 可能在 NUL 处截断，把残缺数字误读为合法值；先把 NUL 标成非法字符。
  _cfg_stream=$(LC_ALL=C tr '\000' '?' < "$CONF") || die "NO_CONF" 4
  printf '%s\n' "$_cfg_stream" | FORMAT="${1:-ui}" KEYS="$KEYS CPU_GOVERNOR$SCENE_KEYS" awk "$TUNE_AWK"'
    BEGIN {
      mode = ENVIRON["FORMAT"]
      n = split(ENVIRON["KEYS"], ks, " ")
      for (i = 1; i <= n; i++) want[ks[i]] = 1
    }
    {
      i = index($0, "=")
      if (i <= 1) next
      k = substr($0, 1, i - 1)
      # 与 cfg_get 一样只跳过行首空白，空赋值不占位，非空坏值不向后找替代值。
      t = k; sub(/^[[:space:]]+/, "", t)
      # 场景键不剥引号、注释或值首尾空白；空行赋值同样计入重复。
      if (t ~ /^(R4_OPT_)?SCENE_/) {
        raw = substr($0,i+1)
        if (sub(/[[:space:]]+$/, "", t)) raw = ""
        if (t ~ /^SCENE_/) {
          if (t in want && ++scene_count[t]==1) val[t]=raw
          next
        }
        if (++opt_count[t]==1) opt[t]=raw
        next
      }
      if (t ~ /^R4_OPT_/) { if (++opt_count[t]==1) opt[t]=substr($0,i+1); next }
      if (t ~ /^CPUMAX_RANDOM_EVIDENCE[[:space:]]*$/) {
        if (sub(/[[:space:]]+$/, "", t) || ++seen_switch[t]>1 || substr($0,i+1) !~ /^[01]$/) invalid_switch[t]=1
        val[t]=substr($0,i+1)
        next
      }
      if (t ~ /^FAS_OBSERVE[[:space:]]+$/) { invalid_switch["FAS_OBSERVE"]=1; next }
      if (t ~ /^(FAS_ENABLED|FAS_OBSERVE|THREAD_ALLOC|THREAD_ALLOC_GAME)$/) {
        val[t]=substr($0,i+1)
        if (++seen_switch[t]>1 || val[t] !~ /^[01]$/) invalid_switch[t]=1
        next
      }
      if (t in tune_default) {
        if (!(t in val) && length($0) > i) val[t] = substr($0, i + 1)
        next
      }
      if (t=="STRATEGY") {
        if (++strategies>1 || substr($0,i+1) !~ /^(cap|smart)$/) {
          invalid_switch["FAS_ENABLED"]=invalid_switch["THREAD_ALLOC"]=invalid_switch["THREAD_ALLOC_GAME"]=1
        }
        k=t
      }
      if (!(k in want) || (k in val)) next
      v = substr($0, i + 1)
      sub(/[[:space:]]*#.*$/, "", v)
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      if (v ~ /^"[^"]*"$/ || v ~ /^\047[^\047]*\047$/) v = substr(v, 2, length(v) - 2)
      val[k] = v
    }
    END {
      for (t in invalid_switch) val[t]=(t=="FAS_OBSERVE"?"1":"0")
      # Never serialize damaged gate settings as 0 (which permits timer-only drops).
      ev="CPUMAX_RANDOM_EVIDENCE"
      if (invalid_switch[ev]) delete val[ev]
      else if (mode=="ui" && !(ev in val)) val[ev]="0"
      if (mode=="ui" && !("CHG_UNCAP" in val)) val["CHG_UNCAP"]="1"
      if (invalid_switch["FAS_OBSERVE"]) val["FAS_ENABLED"]="0"
      for (t in tune_default) if (!tune_valid(t, val[t])) val[t] = tune_default[t]
      if (!strategies || val["FAS_ENABLED"] !~ /^1$/) val["FAS_ENABLED"] = "0"
      for (i = 1; i <= n; i++) {
        k = ks[i]
        if (k ~ /^SCENE_/) {
          # 缺省的键不进备份；备份也不携带授权字段。
          if (mode=="export" && !(k in val)) continue
          a="R4_OPT_" k
          if (scene_count[k]!=1 || opt_count[a]!=1 || opt[a] !~ /^1$/ ||
              (k ~ /_CORE$/ ? val[k] !~ /^[0-3]$/ : val[k] !~ /^(0|[1-9][0-9]?|100)$/)) val[k]="0"
        }
        # Legacy files contain enabled defaults, not consent to new hardware writes.
        if (mode == "ui" && k ~ /^(GPU_BOOST_OFF|BIG_OFFLINE|BIG_MIN|KERNEL_TUNE|KT_CPUSET|LIMITER|THREAD_ALLOC|THREAD_ALLOC_GAME|FAS_OBSERVE)$/ &&
            (opt_count["R4_OPT_" k]!=1 || opt["R4_OPT_" k] !~ /^1$/)) val[k]=(k=="FAS_OBSERVE"?"1":"0")
        if (mode == "export" && (!(k in val) ||
            (val[k] == "" && k !~ /^(CPU_GOVERNOR|SCREEN_STATE_PATH|BATT_CURRENT_PATH|CAMERA_HOLD_PKGS)$/))) continue
        print k "=" ((k in val) ? val[k] : "")
      }
    }
  ' || die "NO_CONF" 4
  [ "${1:-ui}" = "ui" ] || return 0
  # 荣耀 / 华为内核不切换调速器（守护侧同一判断，见 socfreqd.c 的
  case "$(getprop ro.product.brand 2>/dev/null | tr 'a-z' 'A-Z') $(getprop ro.product.manufacturer 2>/dev/null | tr 'a-z' 'A-Z')" in
    *HONOR*|*HUAWEI*|*SAMSUNG*) printf 'gov_locked=1\n' ;;
    *)                          printf 'gov_locked=0\n' ;;
  esac
}

cfg_set() {
  _k=${1:-}; _v=${2:-}
  [ -f "$CONF" ] || die "NO_CONF" 4

  if is_tune_key "$_k"; then
    # 不用 awk -v 传入待校验的值，避免反斜杠转义在校验前被展开。
    [ "${#_v}" -le 3 ] && LC_ALL=C TUNE_K="$_k" TUNE_V="$_v" awk "$TUNE_AWK"'
      BEGIN { exit !tune_valid(ENVIRON["TUNE_K"], ENVIRON["TUNE_V"]) }' || die RANGE
  elif [ "$_k" = CPU_GOVERNOR ]; then
    is_governor "$_v" || die "BAD_GOVERNOR"
  elif [ "$_k" = STRATEGY ]; then
    case "$_v" in cap|smart) ;; *) die "BAD_STRATEGY" ;; esac
  elif [ "$_k" = SCREEN_POLICY ]; then
    case "$_v" in uncap|keep|cap|cap_off) ;; *) die "BAD_POLICY" ;; esac
  elif [ "$_k" = CAP_BACKEND ]; then
    case "$_v" in auto|sysfs|ppm|msm) ;; *) die "BAD_MODE" ;; esac
  elif [ "$_k" = SCREEN_STATE_PATH ] || [ "$_k" = BATT_CURRENT_PATH ]; then
    case "$_v" in ''|/sys/*) ;; *) die "BAD_PATH" ;; esac
  elif [ "$_k" = CAMERA_HOLD_PKGS ]; then
    _camera_rest=$_v
    case "$_camera_rest" in ,*|*,|*,,*) die "BAD_PKG" ;; esac
    while [ -n "$_camera_rest" ]; do
      is_package "${_camera_rest%%,*}" || die "BAD_PKG"
      case "$_camera_rest" in *,*) _camera_rest=${_camera_rest#*,} ;; *) break ;; esac
    done
  elif [ "$_k" = BATT_CURRENT_UNIT ]; then
    case "$_v" in auto|ua|ma) ;; *) die "BAD_UNIT" ;; esac
  elif [ "$_k" = WIFI_PS ]; then
    case "$_v" in auto|on|off) ;; *) die "BAD_WIFIPS" ;; esac
  elif [ "$_k" = FSM_LEARN_PROGRESS ] && [ "$_v" = -1 ]; then
    : # 自动跟随真实置信度
  elif [ "$_k" = KT_HISPEED ] || case "$_k" in KT_UP[0-3]|KT_DN[0-3]) true ;; *) false ;; esac; then
    case "$_v" in -1) ;; *) is_uint "$_v" || die "NOT_NUM" ;; esac
    _max=20000
    [ "$_k" != KT_HISPEED ] || _max=100
    [ "$_v" -le "$_max" ] || die "RANGE"
  else
    is_key "$_k" || die "BAD_KEY"
    is_uint "$_v" || die "NOT_NUM"
    # 越界直接报错，不静默夹到边界：
    case "$_k" in
      INTERVAL)       [ "$_v" -ge 2 ] && [ "$_v" -le 60 ] || die "RANGE" ;;
      GAME_GRACE_SEC) [ "$_v" -ge 2 ] && [ "$_v" -le 300 ] || die "RANGE" ;;
      APP_SWITCH_TIER) [ "$_v" -ge 0 ] && [ "$_v" -le 3 ] || die "RANGE" ;;
      GPU_MIN_LOCK)   is_switch "$_v" || die "RANGE" ;;
      GPU_BOOST_OFF)  is_switch "$_v" || die "RANGE" ;;
      BG_LIGHT)       is_switch "$_v" || die "RANGE" ;;
      BIG_MIN)        is_switch "$_v" || die "RANGE" ;;
      BIG_OFFLINE)    is_switch "$_v" || die "RANGE" ;;
      CPU_MIN_LOCK)   is_switch "$_v" || die "RANGE" ;;
      CPU_FLOOR_M)    [ "$_v" -ge 0 ] && [ "$_v" -le 10000000 ] || die "RANGE" ;;
      THREAD_ALLOC_GAME|THREAD_ALLOC) is_switch "$_v" || die "RANGE" ;;
      FAS_ENABLED)    is_switch "$_v" || die "RANGE" ;;
      CPUMAX_RANDOM_EVIDENCE|LIMITER) is_switch "$_v" || die "RANGE" ;;
      LIMITER_APPS)   is_switch "$_v" || die "RANGE" ;;
      LIMITER_GAMES)  is_switch "$_v" || die "RANGE" ;;
      LIMITER_SAMPLE) [ "$_v" -ge 1 ] && [ "$_v" -le 3 ] || die "RANGE" ;;
      LIMITER_MARGIN) [ "$_v" -ge 100 ] && [ "$_v" -le 600 ] || die "RANGE" ;;
      LIMITER_SMOOTH) [ "$_v" -ge 1 ] && [ "$_v" -le 16 ] || die "RANGE" ;;
      LIMITER_PREFER) [ "$_v" -ge 1 ] && [ "$_v" -le 3 ] || die "RANGE" ;;
      MIN_WINDOW_STEPS) [ "$_v" -ge 0 ] && [ "$_v" -le 8 ] || die "RANGE" ;;
      SCREEN_UNCAP)   is_switch "$_v" || die "RANGE" ;;
      SOFF_INTERVAL)  [ "$_v" -ge 5 ] && [ "$_v" -le 300 ] || die "RANGE" ;;
      IDLE_CURRENT_MA) [ "$_v" -ge 20 ] && [ "$_v" -le 2000 ] || die "RANGE" ;;
      IDLE_HOLD_CYCLE) [ "$_v" -ge 1 ] && [ "$_v" -le 10 ] || die "RANGE" ;;
      IDLE_INTERVAL)  [ "$_v" -ge 10 ] && [ "$_v" -le 300 ] || die "RANGE" ;;
      WAKE_DELTA_MA)  [ "$_v" -ge 20 ] && [ "$_v" -le 2000 ] || die "RANGE" ;;
      # 开机满血窗口：0=关，上限 600s。再长就失去"开机提速"的意义，
      BOOT_FULL_S)    [ "$_v" -ge 0 ] && [ "$_v" -le 600 ] || die "RANGE" ;;
      GOV_UP_BIG|GOV_UP_MID|GOV_UP_LITTLE)
                      [ "$_v" -ge 100 ] && [ "$_v" -le 50000 ] || die "RANGE" ;;
      GOV_DOWN_BIG|GOV_DOWN_MID|GOV_DOWN_LITTLE)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 50000 ] || die "RANGE" ;;
      GOV_WALT_FOLLOW) is_switch "$_v" || die "RANGE" ;;
      FG_ACC) is_switch "$_v" || die "RANGE" ;;
      CPU_MIN_PCT_BIG|CPU_MIN_PCT_MID2|CPU_MIN_PCT_MID|CPU_MIN_PCT_LITTLE)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      # 实时偏移。区间一律和守护 load_cfg 里的 clampi 对齐 ，
      PSI_ADAPT|TH_CAP|CHG_UNCAP)  is_switch "$_v" || die "RANGE" ;;
      PSI_GAIN)       [ "$_v" -ge 0 ] && [ "$_v" -le 30 ] || die "RANGE" ;;
      PSI_STEP)       [ "$_v" -ge 1 ] && [ "$_v" -le 10 ] || die "RANGE" ;;
      PSI_HOLD)       [ "$_v" -ge 5 ] && [ "$_v" -le 600 ] || die "RANGE" ;;
      PSI_BACK)       [ "$_v" -ge 5 ] && [ "$_v" -le 600 ] || die "RANGE" ;;
      TH_HIGH)        [ "$_v" -ge 35 ] && [ "$_v" -le 110 ] || die "RANGE" ;;
      TH_LOW)         [ "$_v" -ge 30 ] && [ "$_v" -le 105 ] || die "RANGE" ;;
      TH_STEP)        [ "$_v" -ge 1 ] && [ "$_v" -le 10 ] || die "RANGE" ;;
      TH_MAX)         [ "$_v" -ge 0 ] && [ "$_v" -le 60 ] || die "RANGE" ;;
      TH_BACK)        [ "$_v" -ge 5 ] && [ "$_v" -le 600 ] || die "RANGE" ;;
      CHG_PCT)        [ "$_v" -ge 20 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      # 合计偏移的总闸。单个来源各自有上限，叠起来仍可能过狠；
      # 0 = 那一侧完全封死（仍保留另一侧）。
      ADAPT_UP_MAX|ADAPT_DOWN_MAX)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      FSM_TEMP_IN)    [ "$_v" -ge 45 ] && [ "$_v" -le 80 ] || die "RANGE" ;;
      FSM_TEMP_OUT)   [ "$_v" -ge 40 ] && [ "$_v" -le 70 ] || die "RANGE" ;;
      FSM_CPU_HI_IN|FSM_CPU_HI_OUT|FSM_CPU_MOD_IN|FSM_CPU_MOD_OUT|FSM_GPU_GAME_IN|FSM_GPU_GAME_OUT|FSM_GPU_HI_IN|FSM_GPU_HI_OUT)
                      [ "$_v" -ge 1 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      FSM_CPU_*|FSM_MIN_*|FSM_GPU_*)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      FSM_UP_S|FSM_DOWN_S|FSM_PAIR_S)
                      [ "$_v" -ge 2 ] && [ "$_v" -le 300 ] || die "RANGE" ;;
      FSM_WARMUP_S|FSM_DWELL_HEAVY_S|FSM_DWELL_GAME_S|FSM_DWELL_SUSTAIN_S|FSM_THERMAL_HOLD_S)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 1800 ] || die "RANGE" ;;
      FSM_PSI_MOD|FSM_PSI_HI|FSM_ADPF_HI)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      FSM_SKIN_HI|FSM_SKIN_LO)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 120 ] || die "RANGE" ;;
      FSM_GAME_HINT)  is_switch "$_v" || die "RANGE" ;;
      FSM_BOUNDS)     is_switch "$_v" || die "RANGE" ;;
      FSM_ALPHA)      [ "$_v" -ge 0 ] && [ "$_v" -le 1000 ] || die "RANGE" ;;
      FSM_CUR_HEAVY|FSM_CUR_MOD) [ "$_v" -ge 0 ] && [ "$_v" -le 3000 ] || die "RANGE" ;;
      FSM_LEARN)      is_switch "$_v" || die "RANGE" ;;
      PROBE_CADENCE|QUIET_NIGHT|APP_PROFILE|GAME_DND) is_switch "$_v" || die "RANGE" ;;
      WIFI_PS)        case "$_v" in auto|on|off) ;; *) die "BAD_WIFIPS" ;; esac ;;
      CAMERA_HOLD|FSM_JOINT|GAME_CPUSET_FIX) is_switch "$_v" || die "RANGE" ;;
      CAMERA_HOLD_PCT) [ "$_v" -ge 40 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      QUIET_NIGHT_S)  [ "$_v" -ge 60 ] && [ "$_v" -le 1800 ] || die "RANGE" ;;
      IDLE_UCLAMP)    [ "$_v" -ge 0 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      FSM_BATTERY_BIAS|FSM_LEARN_PROGRESS|FSM_LEARN_RATE) [ "$_v" -ge 0 ] && [ "$_v" -le 1000 ] || die "RANGE" ;;
      LOG_VERBOSE)    is_switch "$_v" || die "RANGE" ;;
      FSM_HR_SOFT|FSM_HR_HARD)
                      [ "$_v" -ge 1 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
      BATT_STEP)      is_switch "$_v" || die "RANGE" ;;
      BATT_LOW)       [ "$_v" -ge 5 ] && [ "$_v" -le 95 ] || die "RANGE" ;;
      BATT_LOW_CUT)   [ "$_v" -ge 0 ] && [ "$_v" -le 30 ] || die "RANGE" ;;
      BATT_CRIT)      [ "$_v" -ge 1 ] && [ "$_v" -le 95 ] || die "RANGE" ;;
      BATT_CRIT_CUT)  [ "$_v" -ge 0 ] && [ "$_v" -le 30 ] || die "RANGE" ;;
      # 下面这些键是开关或独立量纲，落到默认的 1-100 会被误判：
      # 开关的 0 被拒、夜间间隔 60-1800 被夹到 100、耗电阈值 5 以下被拒。
      AUTO_BATT|BG_TRIM|BOOT_TRIM|CHARGE_SAVER|COOL_PERF|SYS_TUNE)
                      is_switch "$_v" || die "RANGE" ;;
      QUIET_NIGHT_START|QUIET_NIGHT_END)
                      [ "$_v" -ge 0 ] && [ "$_v" -le 23 ] || die "RANGE" ;;
      BG_TRIM_INTERVAL) [ "$_v" -ge 30 ] && [ "$_v" -le 600 ] || die "RANGE" ;;
      DRAIN_HIGH)     [ "$_v" -ge 5 ] && [ "$_v" -le 40 ] || die "RANGE" ;;
      FSM_TICK_S)     [ "$_v" -ge 1 ] && [ "$_v" -le 60 ] || die "RANGE" ;;
      KERNEL_TUNE)    [ "$_v" -ge 0 ] && [ "$_v" -le 3 ] || die "RANGE" ;;
      KT_CPUSET)      is_switch "$_v" || die "RANGE" ;;
      PERF_STRENGTH)  [ "$_v" -eq 0 ] || { [ "$_v" -ge 30 ] && [ "$_v" -le 100 ]; } || die "RANGE" ;;
      *)              [ "$_v" -ge 1 ] && [ "$_v" -le 100 ] || die "RANGE" ;;
    esac
    # 温控的迟滞带：恢复线必须低于触发线，否则温度在阈值附近会逐档来回抖。
    if [ "$_k" = TH_LOW ]; then
      _hi=${TH_HIGH_FINAL:-$(conf_read TH_HIGH)}
      case "$_hi" in ''|*[!0-9]*) : ;; *) [ "$_v" -lt "$_hi" ] || die "TH_ORDER" ;; esac
    fi
    if [ "$_k" = TH_HIGH ]; then
      _lo=${TH_LOW_FINAL:-$(conf_read TH_LOW)}
      case "$_lo" in ''|*[!0-9]*) : ;; *) [ "$_v" -gt "$_lo" ] || die "TH_ORDER" ;; esac
    fi
    # 电量两档必须错开：CRIT 必须低于 LOW，否则两刀会在同一区间叠加。
    if [ "$_k" = BATT_LOW ]; then
      _cr=${BATT_CRIT_FINAL:-$(conf_read BATT_CRIT)}
      case "$_cr" in ''|*[!0-9]*) : ;; *) [ "$_v" -gt "$_cr" ] || die "BATT_ORDER" ;; esac
    fi
    # 0 = 关；非 0 时必须至少能凑出一整档，否则界面上填 5、实际一档 10。
    if [ "$_k" = PSI_GAIN ] && [ "$_v" -gt 0 ]; then
      _st=${PSI_STEP_FINAL:-$(conf_read PSI_STEP)}
      case "$_st" in ''|*[!0-9]*) _st=5 ;; esac
      [ "$_v" -ge "$_st" ] || die "PSI_ORDER"
    fi
    if [ "$_k" = PSI_STEP ]; then
      _g=${PSI_GAIN_FINAL:-$(conf_read PSI_GAIN)}
      case "$_g" in ''|*[!0-9]*) _g=10 ;; esac
      { [ "$_g" -eq 0 ] || [ "$_v" -le "$_g" ]; } || die "PSI_ORDER"
    fi
    if [ "$_k" = TH_MAX ] && [ "$_v" -gt 0 ]; then
      _ts=${TH_STEP_FINAL:-$(conf_read TH_STEP)}
      case "$_ts" in ''|*[!0-9]*) _ts=5 ;; esac
      [ "$_v" -ge "$_ts" ] || die "TH_ORDER"
    fi
    if [ "$_k" = TH_STEP ]; then
      _tm=${TH_MAX_FINAL:-$(conf_read TH_MAX)}
      case "$_tm" in ''|*[!0-9]*) _tm=25 ;; esac
      { [ "$_tm" -eq 0 ] || [ "$_v" -le "$_tm" ]; } || die "TH_ORDER"
    fi
    if [ "$_k" = BATT_CRIT ]; then
      _lo=${BATT_LOW_FINAL:-$(conf_read BATT_LOW)}
      case "$_lo" in ''|*[!0-9]*) : ;; *) [ "$_v" -lt "$_lo" ] || die "BATT_ORDER" ;; esac
    fi
  fi

  conf_put "$_k" "$_v" || die "WRITE" 5
  # 写完立刻读回核对。只信 mv 的返回码不够：
  [ "$(conf_read "$_k")" = "$_v" ] || die "VERIFY" 6
  # 全局百分比变了：记下方向，给建议做 7 天反向冷却。
  printf 'OK %s=%s\n' "$_k" "$_v"
}

# 一次保存所有键：逐键 conf_set 是三十多次 root IPC，要十几秒。
cmd_conf_set_many() {
  [ "$#" -gt 0 ] || die "BAD_ARGS"
  # 只有导入旧备份时能跳过旧键，普通保存必须明确拒绝。
  for _kv in "$@"; do
    case "$_kv" in FAS_MODE=*|FAS_MARGIN_X10=*|FAS_TRIM_PM=*|FAS_LOW_PCT=*|FAS_COOLDOWN_S=*) die BAD_KEY ;; esac
  done
  # 逐键写主文件会在中途失败时留下"半份新配置"：UI 报错回退，核心却已经读到
  # 新值。改成在临时副本上写完、全部校验通过后只 mv 一次（同 import_many）。
  _r4_explicit=1 cmd_conf_import_many "$@"
}

# 仅处理经 scene_validate 校验的键值。一次生成整批配置和逐项授权，
# 不逐键启动进程；验证暂存文件后，仍由原来的持锁事务统一发布。
scene_batch() {
  LC_ALL=C SCENE_ITEMS="$_scene_items" SCENE_OPT="$_r4_explicit" awk -v verify="$1" '
    BEGIN {
      n=split(ENVIRON["SCENE_ITEMS"],items," ")
      for (i=1; i<=n; i++) {
        split(items[i],pair,"="); key[i]=k=pair[1]
        value[k]=pair[2]; value["R4_OPT_" k]=ENVIRON["SCENE_OPT"]
      }
    }
    {
      p=index($0,"="); k=p ? substr($0,1,p-1) : ""
      gsub(/^[[:space:]]+|[[:space:]]+$/,"",k)
      if (k in value) {
        if (verify && (++seen[k]>1 || $0 != k "=" value[k])) bad=1
      } else if (!verify) print
    }
    END {
      if (verify) {
        for (k in value) if (seen[k]!=1) bad=1
        exit bad+0
      }
      for (i=1; i<=n; i++) {
        k=key[i]; print k "=" value[k]; print "R4_OPT_" k "=" value["R4_OPT_" k]
      }
    }' "$2"
}

# 导入/批量保存共用事务：在临时副本验证全部字段，只一次原子替换。
cmd_conf_import_many() {
  [ "$#" -gt 0 ] || die "BAD_ARGS"
  _strength=0 _caps=0
  _auth_keys=' '
  _scene_items=
  for _kv in "$@"; do
    case "$_kv" in
      SCENE_*=*)
        scene_validate "${_kv%%=*}" "${_kv#*=}"
        _scene_items="$_scene_items $_kv" ;;
      SCENE_*) die BAD_KV ;;
    esac
    case "${_kv%%=*}" in
      CPUMAX_RANDOM_EVIDENCE|SCENE_*|STRATEGY|THREAD_*|FAS_ENABLED|FAS_OBSERVE|GPU_BOOST_OFF|BIG_OFFLINE|BIG_MIN|KERNEL_TUNE|KT_CPUSET|LIMITER)
        case "$_auth_keys" in *" ${_kv%%=*} "*) die BAD_KV ;; esac
        _auth_keys="$_auth_keys${_kv%%=*} " ;;
    esac
    case "$_kv" in
      PERF_STRENGTH=*) _strength=1 ;;
      CPU_PCT_BIG=*|CPU_PCT_MID2=*|CPU_PCT_MID=*|CPU_PCT_LITTLE=*|GPU_PCT=*) _caps=1 ;;
    esac
  done
  # 分别调各簇或导入旧配置后，原强度不再对应新上限。
  _clear_strength=0
  if [ "$_caps:$_strength" = '1:0' ]; then
    case "$(conf_read PERF_STRENGTH)" in ''|0) ;; *) _clear_strength=1 ;; esac
  fi
  # 成对阈值按"本批最终值"校验：逐键看临时文件时，结果会随参数顺序变化
  # （preset_apply 先写 TH_HIGH，就会拿旧的 TH_LOW 比较，直接 E/TH_ORDER）。
  TH_HIGH_FINAL= TH_LOW_FINAL= BATT_CRIT_FINAL= BATT_LOW_FINAL=
  PSI_GAIN_FINAL= PSI_STEP_FINAL= TH_MAX_FINAL= TH_STEP_FINAL=
  for _kv in "$@"; do
    case "$_kv" in
      TH_HIGH=*)   TH_HIGH_FINAL=${_kv#*=} ;;
      TH_LOW=*)    TH_LOW_FINAL=${_kv#*=} ;;
      BATT_CRIT=*) BATT_CRIT_FINAL=${_kv#*=} ;;
      BATT_LOW=*)  BATT_LOW_FINAL=${_kv#*=} ;;
      PSI_GAIN=*)  PSI_GAIN_FINAL=${_kv#*=} ;;
      PSI_STEP=*)  PSI_STEP_FINAL=${_kv#*=} ;;
      TH_MAX=*)    TH_MAX_FINAL=${_kv#*=} ;;
      TH_STEP=*)   TH_STEP_FINAL=${_kv#*=} ;;
    esac
  done
  export TH_HIGH_FINAL TH_LOW_FINAL BATT_CRIT_FINAL BATT_LOW_FINAL PSI_GAIN_FINAL PSI_STEP_FINAL TH_MAX_FINAL TH_STEP_FINAL
  if [ -n "$_scene_items" ]; then
    # awk 可能将 NUL 后的整行截断；损坏的快照不重写。
    [ -f "$CONF" ] && [ ! -L "$CONF" ] || die WRITE 5
    LC_ALL=C tr -d '\000' < "$CONF" | cmp -s - "$CONF" || die WRITE 5
    _tmp=$(mktemp "$CONF.import.XXXXXX") || die WRITE 5
    scene_batch 0 "$CONF" > "$_tmp" && chmod 0644 "$_tmp" || { rm -f "$_tmp"; die WRITE 5; }
  else
    _tmp="$CONF.import.$$"
    cp -f "$CONF" "$_tmp" 2>/dev/null || die "WRITE" 5
  fi
  _orig="$CONF"
  CONF="$_tmp"
  _n=0
  for _kv in "$@"; do
    case "$_kv" in *=*) ;; *) CONF="$_orig"; rm -f "$_tmp"; die "BAD_KV" ;; esac
    _k=${_kv%%=*}; _v=${_kv#*=}
    [ -n "$_k" ] || { CONF="$_orig"; rm -f "$_tmp"; die "BAD_KV"; }
    case "$_k" in SCENE_*) _n=$((_n + 1)); continue ;; esac
    # 旧模式不能推断新开关，连原来的调频模式也不能自动授权。
    case "$_kv" in FAS_MODE=0|FAS_MODE=1|FAS_MODE=2) continue ;; esac
    # 老备份仍可导入，但这些已移除的选项不落盘也不重新启用。
    case "$_k" in
      FAS_MARGIN_X10|FAS_TRIM_PM|FAS_LOW_PCT|FAS_COOLDOWN_S) continue ;;
      GPU_MOD_PCT|GMU_MIN_PWRLVL|GMU_MAX_PWRLVL|KT_UM[0-2]) continue ;;
    esac
    if ! is_key "$_k" && [ "$_k" != CPU_GOVERNOR ]; then
      CONF="$_orig"; rm -f "$_tmp"; die "BAD_KEY"
    fi
    _err=$( ( cfg_set "$_k" "$_v" ) 2>&1 >/dev/null )
    _rc=$?
    if [ "$_rc" -ne 0 ]; then
      CONF="$_orig"; rm -f "$_tmp"
      if [ "${_single_cap:-0}" = 1 ]; then
        printf '%s\n' "${_err:-E/WRITE}" >&2
        return "$_rc"
      fi
      printf '%s %s\n' "${_err:-E/WRITE}" "$_k" >&2
      return 7
    fi
    case "$_k" in
      GPU_BOOST_OFF|BIG_OFFLINE|BIG_MIN|KERNEL_TUNE|KT_CPUSET|LIMITER|THREAD_ALLOC|THREAD_ALLOC_GAME|FAS_OBSERVE)
        # Imports cannot authorize a new control. Store consent in the same rename.
        conf_put "R4_OPT_$_k" "${_r4_explicit:-0}" || { CONF="$_orig"; rm -f "$_tmp"; die WRITE 5; } ;;
    esac
    _n=$((_n + 1))
  done
  if [ "$(conf_read BIG_OFFLINE)" = 1 ] && [ "$(conf_read BIG_MIN)" = 1 ] &&
     [ "$(conf_read R4_OPT_BIG_OFFLINE)" = 1 ] && [ "$(conf_read R4_OPT_BIG_MIN)" = 1 ]; then
    CONF="$_orig"; rm -f "$_tmp"; die BAD_KV
  fi
  if [ "$_clear_strength" = 1 ] && ! (cfg_set PERF_STRENGTH 0 >/dev/null); then
    CONF="$_orig"; rm -f "$_tmp"; die "WRITE" 5
  fi
  CONF="$_orig"
  if [ -n "$_scene_items" ] && ! scene_batch 1 "$_tmp"; then
    rm -f "$_tmp"; die VERIFY 6
  fi
  if [ "$_n" -eq 0 ]; then
    rm -f "$_tmp"
  else
    mv -f "$_tmp" "$CONF" 2>/dev/null || { rm -f "$_tmp"; die "WRITE" 5; }
  fi
  printf 'OK %s\n' "$_n"
}

# 芯片预设（省电 / 均衡）
_cpu_count() {
  _pc=$(cat /sys/devices/system/cpu/present 2>/dev/null)
  if [ -z "$_pc" ]; then
    ls -d /sys/devices/system/cpu/cpu[0-9]* 2>/dev/null | wc -l
    return
  fi
  _pn=0
  for _pseg in $(printf '%s' "$_pc" | tr ',' ' '); do
    case "$_pseg" in
      *-*)
        _pa=${_pseg%-*}; _pb=${_pseg#*-}
        case "$_pa$_pb" in ''|*[!0-9]*) continue ;; esac
        _pn=$((_pn + _pb - _pa + 1))
        ;;
      *)
        case "$_pseg" in ''|*[!0-9]*) continue ;; esac
        _pn=$((_pn + 1))
        ;;
    esac
  done
  [ "$_pn" -gt 0 ] && printf '%s' "$_pn" || \
    ls -d /sys/devices/system/cpu/cpu[0-9]* 2>/dev/null | wc -l
}

_preset_match() {
  PRESET_FILE=
  PRESET_SOC=
  PRESET_BODY=
  [ -r "$ROOT/scripts/soc_preset.sh" ] || return 2
  . "$ROOT/scripts/soc_preset.sh"
  PRESET_SOC=$(soc_detect)
  # 精简安装包按芯片、核数和机型在内置表中选择，不把表内容当作脚本执行。
  if [ -r "$ROOT/scripts/defaults.ini" ] && command -v soc_preset_key >/dev/null && command -v sf_section >/dev/null; then
    PRESET_FILE=$(soc_preset_key "$ROOT/scripts/defaults.ini" "$PRESET_SOC" "${SF_TEST_CORES:-$(_cpu_count)}") || return 2
    PRESET_BODY=$(sf_section "$ROOT/scripts/defaults.ini" "adapt/$PRESET_FILE") || return 2
    [ -n "$PRESET_BODY" ] || return 2
    return 0
  fi
  [ -d "$ROOT/adapt" ] || return 1
  PRESET_FILE=$(soc_preset_file "$ROOT/adapt" "$PRESET_SOC" "${SF_TEST_CORES:-$(_cpu_count)}")
  if [ -z "$PRESET_FILE" ] && [ -f "$ROOT/adapt/_generic.conf" ]; then
    PRESET_FILE="$ROOT/adapt/_generic.conf"
  fi
  [ -n "$PRESET_FILE" ]
}

_preset_source() {
  if [ -n "$PRESET_BODY" ]; then printf '%s\n' "$PRESET_BODY"; else cat "$PRESET_FILE"; fi
}

_preset_val() {
  _preset_source | sed -n "s/^$1=//p" | head -n 1 | tr -d ' \r\t'
}

# 某档（sav/bal）的 CPU/GPU 百分比；文件没写就回退到 default_*。
_preset_cap() {
  _v=$(_preset_val "preset_${1}_${2}")
  if [ -z "$_v" ]; then
    case "$2" in
      gpu) _v=$(_preset_val default_gpu_pct) ;;
      *)   _v=$(_preset_val "default_cpu_pct_$2") ;;
    esac
  fi
  printf '%s' "$_v"
}

preset_get() {
  if _preset_match; then :; else
    if [ "$?" -eq 2 ]; then printf 'unavailable=1\n';
    else printf 'none=1\nsoc=%s\n' "${PRESET_SOC:-未知}"; fi
    return 0
  fi
  _title=$(_preset_source | sed -n 's/^# *//p' | head -n 1)
  printf 'none=0\nsoc=%s\nname=%s\ntitle=%s\n' \
    "${PRESET_SOC:-未知}" "$(basename "$PRESET_FILE" .conf)" "$_title"
  # 两档分别输出：sav_* / bal_*。旧调用方读的 big/mid/… 仍保留，
  for _mode in sav bal; do
    for _pk in big mid2 mid little gpu; do
      _v=$(_preset_cap "$_mode" "$_pk")
      case "$_v" in ''|*[!0-9]*) continue ;; esac
      printf '%s_%s=%s\n' "$_mode" "$_pk" "$_v"
    done
  done
  for _pk in big mid2 mid little gpu; do
    _v=$(_preset_cap bal "$_pk")
    case "$_v" in ''|*[!0-9]*) continue ;; esac
    printf '%s=%s\n' "$_pk" "$_v"
  done
  for _pk in th_high th_low psi_gain floor_m; do
    case "$_pk" in
      th_high)  _v=$(_preset_val default_th_high) ;;
      th_low)   _v=$(_preset_val default_th_low) ;;
      psi_gain) _v=$(_preset_val default_psi_gain) ;;
      floor_m)  _v=$(_preset_val default_cpu_floor_m) ;;
    esac
    case "$_v" in ''|*[!0-9]*) continue ;; esac
    printf '%s=%s\n' "$_pk" "$_v"
  done
}

# preset_apply [sav|bal]：默认均衡；写 CPU/GPU + 四条策略。
preset_apply() {
  _mode=${1:-bal}
  case "$_mode" in sav|bal) ;; *) die "BAD_MODE" ;; esac
  _preset_match || die "NO_PRESET"
  _args=
  _add() { [ -n "$2" ] && _args="$_args $1=$2"; }
  _add CPU_PCT_BIG      "$(_preset_cap "$_mode" big)"
  _add CPU_PCT_MID2     "$(_preset_cap "$_mode" mid2)"
  _add CPU_PCT_MID      "$(_preset_cap "$_mode" mid)"
  _add CPU_PCT_LITTLE   "$(_preset_cap "$_mode" little)"
  _add GPU_PCT          "$(_preset_cap "$_mode" gpu)"
  _add TH_HIGH          "$(_preset_val default_th_high)"
  _add TH_LOW           "$(_preset_val default_th_low)"
  _add PSI_GAIN         "$(_preset_val default_psi_gain)"
  _add CPU_FLOOR_M      "$(_preset_val default_cpu_floor_m)"
  # 预设只写 CPU/GPU 上限与仍保留的策略键，不再打开动态封顶。
  _add TH_CAP           0
  _add PSI_ADAPT        0
  _add CHG_UNCAP        1
  _add CHG_PCT          100
  _add STRATEGY         cap
  if [ "$_mode" = sav ]; then _add PERF_STRENGTH 30; else _add PERF_STRENGTH 60; fi
  [ -n "$_args" ] || die "NO_VALUES"
  # shellcheck disable=SC2086
  cmd_conf_set_many $_args
}

# 名单

# 名单中已安装在设备上的项。
# 所以行尾必须在这里就干净：带 \r 的行 -x 永远判不相等。
_installed_set() {
  { pm list packages 2>/dev/null; pm list packages --user all 2>/dev/null; } | sed -n 's/^package://p' \
    | awk '{print $1}' | tr -d '\r' | grep -v '^$' | sort
}

# 候选：装了、包名里带发行商词典的段、但还没进名单的应用。
games_suggest() {
  [ -f "$VENDORS" ] || return 0
  # 只看第三方包：系统包里 game 段一堆（预装小游戏、厂商中心），
  _inst=$(pm list packages -3 2>/dev/null | sed -n 's/^package://p' \
          | awk '{print $1}' | tr -d '\r' | grep -v '^$' | sort)
  [ -n "$_inst" ] || return 0
  # 排除已在名单中的条目：只呈现未加入的候选。
  _set="$RUN/.vset.$$"
  tr -d '\r' < "$LIST" 2>/dev/null | grep -Ev '^[[:space:]]*(#|$)' > "$_set" || : > "$_set"
  printf '%s\n' "$_inst" | awk -v vf="$VENDORS" -v sf="$_set" '
    function lw(s) { return tolower(s) }
    # 词判据：带点的按前缀，不带点的按"某一段正好等于它"。
    function hit(w, p,   a, n, i) {
      if (w == "") return 0
      if (index(w, ".") > 0) return (substr(p, 1, length(w)) == w)
      n = split(p, a, ".")
      for (i = 1; i <= n; i++) if (a[i] == w) return 1
      return 0
    }
    BEGIN {
      ni = 0; ne = 0
      while ((getline ln < vf) > 0) {
        sub(/\r$/, "", ln)
        gsub(/^[ \t]+|[ \t]+$/, "", ln)
        if (ln == "" || ln ~ /^#/) continue
        c = substr(ln, 1, 1)
        if (c == "+" || c == "-") { t = c; w = substr(ln, 2) }
        else { t = "+"; w = ln }
        gsub(/^[ \t]+|[ \t]+$/, "", w)
        w = lw(w)
        if (w == "") continue
        if (t == "+") inc[++ni] = w; else exc[++ne] = w
      }
      close(vf)
      ns = 0
      while ((getline ln < sf) > 0) { sub(/\r$/, "", ln); if (ln != "") known[ln] = 1 }
      close(sf)
      shown = 0
    }
    {
      p = $1
      if (p == "") next
      lp = lw(p)
      if (known[p]) next
      m = ""
      for (i = 1; i <= ni; i++) if (hit(inc[i], lp)) { m = inc[i]; break }
      if (m == "") next
      bad = 0
      for (i = 1; i <= ne; i++) if (hit(exc[i], lp)) { bad = 1; break }
      if (bad) next
      # 上限：命中 game/games 这种通用段时可能一抓几十个，
      if (++shown > 80) exit
      printf "%s\t%s\n", p, m
    }'
  _rc=$?
  rm -f "$_set" 2>/dev/null
  [ "$_rc" -eq 0 ] || die "NO_RUNDIR" 8
}

# 列出已安装应用。默认第三方；all = 连系统包一起（含服务/组件）。
apps_list() {
  if [ "${1:-}" = "all" ]; then
    { pm list packages 2>/dev/null; pm list packages --user all 2>/dev/null; } \
      | sed -n 's/^package://p' | awk '{print $1}' | tr -d '\r' | grep -v '^$' | sort -u
  else
    { pm list packages -3 2>/dev/null; pm list packages -3 --user all 2>/dev/null; } \
      | sed -n 's/^package://p' | awk '{print $1}' | tr -d '\r' | grep -v '^$' | sort -u
  fi
  # pm 失败或无包：输出为空，这里不 die，
  return 0
}

# 「分应用档位」的选择器：第三方 + 系统应用。
# 默认只要系统里有 LAUNCHER 入口的（设置/相机/相册…），避免 400+ 服务撑爆列表；
# 但部分 ROM 的 `cmd package query-activities` 被裁掉/不给结果，这时回退到
mode_apps() {
  _want_all=0
  [ "${1:-}" = "all" ] && _want_all=1
  _sys=""
  if [ "$_want_all" = "0" ]; then
    _sys=$(cmd package query-activities --brief -a android.intent.action.MAIN \
      -c android.intent.category.LAUNCHER 2>/dev/null \
      | sed -n 's/^[[:space:]]*\([A-Za-z0-9_.]*\)\/.*/\1/p')
  fi
  if [ -z "$_sys" ]; then
    _sys=$(pm list packages -s 2>/dev/null | sed -n 's/^package://p' \
      | awk '{print $1}' | tr -d '\r')
  fi
  {
    pm list packages -3 2>/dev/null | sed -n 's/^package://p' | awk '{print $1}' | tr -d '\r'
    pm list packages -3 --user all 2>/dev/null | sed -n 's/^package://p' | awk '{print $1}' | tr -d '\r'
    printf '%s\n' "$_sys"
  } | grep -v '^$' | sort -u
  # 没有 cmd / 查询失败时至少还有第三方；不 die。
  return 0
}

# 内置深睡豁免清单的显示名：一行 "包名<TAB>中文名"。
builtin_white() {
  _f="$ROOT/scripts/builtin_white.txt"
  [ -f "$_f" ] || return 0
  awk '
    /^[[:space:]]*#/ { next }
    /^[[:space:]]*$/ { next }
    {
      h = index($0, "#")
      p = (h > 0) ? substr($0, 1, h - 1) : $0
      n = (h > 0) ? substr($0, h + 1) : ""
      gsub(/^[ \t]+|[ \t]+$/, "", p)
      sub(/[ \t].*$/, "", p)
      gsub(/^[ \t]+|[ \t]+$/, "", n)
      if (p != "" && n != "") printf "%s\t%s\n", p, n
    }' "$_f"
  return 0
}

# 系统应用显示名兜底（APK label 解析不出来时用）。格式同 builtin_white，
builtin_labels() {
  _f="$ROOT/scripts/builtin_labels.txt"
  [ -f "$_f" ] || return 0
  awk '
    /^[[:space:]]*#/ { next }
    /^[[:space:]]*$/ { next }
    {
      h = index($0, "#")
      p = (h > 0) ? substr($0, 1, h - 1) : $0
      n = (h > 0) ? substr($0, h + 1) : ""
      gsub(/^[ \t]+|[ \t]+$/, "", p)
      sub(/[ \t].*$/, "", p)
      gsub(/^[ \t]+|[ \t]+$/, "", n)
      if (p != "" && n != "") printf "%s\t%s\n", p, n
    }' "$_f"
  return 0
}
# 一行一个 "包名<TAB>应用名"，给前端画"第一行应用名、第二行包名"。
# 不用时间型 TTL，否则装新应用后要等缓存过期才显示名字。
label_map() {
  # `pm list packages -f` 一行给全 pkg→apk，比每包 fork 一次 pm path 便宜。
  pm list packages -f 2>/dev/null | tr -d '\r' | awk '
    { i = match($0, /=[^=]+$/)
      if (i > 9) {
        p = substr($0, i + 1)
        # "package:" 占 1..8，路径从**第 9 个字符**开始；少算一个会把冒号并进路径，
        a = substr($0, 9, i - 9)
        if (p != "" && a != "") print p "\t" a
      } }' | sort
  return 0
}

cmd_labels() {
  # 临时文件带 $$：同一页会同时点名几批（名单/候选/档位），
  _cur="$RUN/labels.cur.$$"; _need="$RUN/labels.need.$$"
  _cf="$RUN/labels.new.$$"; _out="$RUN/labels.out.$$"; _wantf="$RUN/labels.want.$$"
  # 缓存不存在时 awk 的第一个文件打不开会整个报错，先把它建出来
  mkdir -p "$RUN" 2>/dev/null
  [ -f "$LABEL_CACHE" ] || : > "$LABEL_CACHE" 2>/dev/null
  : > "$_cf" 2>/dev/null; : > "$_need" 2>/dev/null
  # 带参数时只解"页面此刻要的那几个"包。
  # root 调用的超时线；白名单 + 分应用档位合计通常也只有十几个包。
  _filt=0
  if [ "$#" -gt 0 ]; then
    : > "$_wantf" 2>/dev/null
    for _p in "$@"; do is_package "$_p" && printf '%s\n' "$_p" >> "$_wantf"; done
    if [ ! -s "$_wantf" ]; then
      rm -f "$_cur" "$_need" "$_cf" "$_out" "$_wantf" 2>/dev/null
      return 0                      # 一个合法包名都没给：空列表，不是错误
    fi
    _filt=1
  fi
  label_map > "$_cur" 2>/dev/null
  if [ ! -s "$_cur" ]; then
    # pm 没给东西：空列表、退出码 0（处理方式同 list_all），
    rm -f "$_cur" "$_need" "$_cf" "$_out" "$_wantf" 2>/dev/null
    return 0
  fi
  # 第一趟：缓存里 APK 路径没变的直接复用，其余进重读名单。
  # 注意：缓存为空时**不能**走两文件 awk，NR==FNR 惯用法在第一个文件
  if [ -s "$LABEL_CACHE" ]; then
    awk -F'\t' -v need="$_need" -v cf="$_cf" '
      NR == FNR {
        i = index($0, "\t")
        if (i < 2) next
        k = substr($0, 1, i - 1); rest = substr($0, i + 1)
        j = index(rest, "\t")
        if (j < 2 || k == "") next
        capk[k] = substr(rest, 1, j - 1); clab[k] = substr(rest, j + 1)
        next
      }
      {
        p = $1; a = $2
        if (p == "" || a == "") next
        if (capk[p] == a) printf "%s\t%s\t%s\n", p, a, clab[p] >> cf
        else printf "%s\t%s\n", p, a > need
      }' "$LABEL_CACHE" "$_cur" 2>/dev/null
  else
    cat "$_cur" > "$_need" 2>/dev/null
  fi
  # 第二趟前先看要不要缩小重读名单：缓存里已命中的（上面已进 _cf）不用管，
  if [ "$_filt" = 1 ] && [ -s "$_need" ]; then
    awk -F'\t' 'NR == FNR { w[$1] = 1; next } ($1 in w)' "$_wantf" "$_need" > "$_need.f" 2>/dev/null
    mv -f "$_need.f" "$_need" 2>/dev/null
  fi
  # 第二趟：重读那部分交给守护，一个进程循环读全部。
  if [ -s "$_need" ] && [ -f "$BIN" ]; then
    "$BIN" labels < "$_need" >> "$_cf" 2>/dev/null
  fi
  # 响应：只把有名字的送出去，前端自己按包名对上号；没对上的继续显示包名。
  if [ "$_filt" = 1 ]; then
    awk -F'\t' 'NR == FNR { w[$1] = 1; next } (($1 in w) && $3 != "") { printf "%s\t%s\n", $1, $3 }' \
      "$_wantf" "$_cf" > "$_out" 2>/dev/null
  else
    awk -F'\t' '$3 != "" { printf "%s\t%s\n", $1, $3 }' "$_cf" > "$_out" 2>/dev/null
  fi
  # 缓存整体替换：只保留当前仍在机上的包，卸载包不留残行，
  if [ -s "$_cf" ]; then
    mv -f "$_cf" "$LABEL_CACHE" 2>/dev/null
  else
    rm -f "$_cf" 2>/dev/null
  fi
  [ -s "$_out" ] && cat "$_out"
  rm -f "$_cur" "$_need" "$_need.f" "$_out" "$_wantf" 2>/dev/null
  return 0
}

list_all() {
  # 保持文件原样输出，不排序：顺序是用户自己排的。
  # 结尾必须 return 0：grep 无匹配时退出码为 1，而"名单全是注释"是合法的空名单、
  grep -v -e '^[[:space:]]*#' -e '^[[:space:]]*$' "$LIST" 2>/dev/null \
    | tr -d '\r'
  return 0
}

# 只列已安装的包。
list_installed() {
  # 临时文件放数据目录的 run/，不放 /tmp：Android root shell 通常没有 /tmp，
  # toybox mktemp 不带模板时默认落向那里，重定向会失败、返回"成功+空输出"，页面显示 0 个。
  _dir=$RUN
  mkdir -p "$_dir" 2>/dev/null || die "NO_RUNDIR" 8
  _set=$_dir/.set.$$
  _installed_set > "$_set" 2>/dev/null
  # 拿不到包列表必须报错。返回空输出的话，页面显示的是"本机已装 0 个"，
  if [ ! -s "$_set" ]; then rm -f "$_set"; die "NO_PM" 8; fi
  # 名单先规范化成 LF 再整行比对：CRLF 的行尾带 \r，
  tr -d '\r' < "$LIST" | grep -F -x -f "$_set"
  rm -f "$_set" 2>/dev/null
  return 0
}

# Count entries as read by the guard, not just installed apps or raw lines.
scene_fits() {
  LC_ALL=C awk -v kind="$1" -v add="${3:-}" '
    function item(v) {
      gsub(/^[[:space:]]+|[[:space:]]+$/,"",v)
      if (v!~/^#/ && index(v,".") && (kind=="categories" || !seen[v]++)) n++
    }
    kind=="games" { for(i=1;i<=length($0);i+=255)item(substr($0,i,255));next }
    { p=index($0,"=");if (!p) next; k=substr($0,1,p-1);gsub(/^[ \t]+|[ \t]+$/,"",k)
      if(kind=="modes") item(k)
      else if(tolower(k)~/^(video|social|reading|news|audio|tool)$/)item(substr($0,p+1)) }
    END { if(add!="")item(add);exit (n>512) }' "$2"
}

list_add() {
  _p=${1:-}
  is_package "$_p" || die "BAD_PKG"
  [ -f "$LIST" ] || : > "$LIST" || die "WRITE" 5
  # 判重前先规范化：CRLF 的行尾带 \r，-x 判不相等，
  if tr -d '\r' < "$LIST" | grep -q -F -x -- "$_p"; then
    printf 'DUP %s\n' "$_p"
  else
    scene_fits games "$LIST" "$_p" || die LIMIT 8
    # 名单末行没有换行时先补一个，否则新包名会和末行粘成 com.a.bcom.c.d：
    ensure_final_newline "$LIST"
    printf '%s\n' "$_p" >> "$LIST" || die "WRITE" 5
    printf 'OK %s\n' "$_p"
  fi
}

list_del() {
  _p=${1:-}
  is_package "$_p" || die "BAD_PKG"
  [ -f "$LIST" ] || die "NO_LIST" 4
  # grep -F -x 整行匹配：包名里的点是正则元字符，不加 -F
  # 先 tr 规范化行尾：CRLF 的行 -x 判不相等，删不掉。
  tr -d '\r' < "$LIST" | grep -v -F -x -- "$_p" | write_atomic "$LIST" || die "WRITE" 5
  printf 'OK %s\n' "$_p"
}

# 排除清单的每段都必须以字母开头；命令行和磁盘使用相同边界。
fas_pkg() {
  is_package "$1" && [ "${#1}" -le 160 ] || return 1
  case "$1" in [!A-Za-z]*|*.[!A-Za-z]*) return 1 ;; esac
}

fas_print() { if [ -n "$1" ]; then printf '%s\n' "$1"; fi; }

# 完整校验后才允许输出。重新拼回逐字节比较，拦截 NUL、缺末尾 LF 和半截读取。
fas_load() {
  _rows=
  ai_plain_path "$1" || return 1
  [ -f "$1" ] || return 0
  [ "$(stat -c %s -- "$1")" -le 82432 ] || return 1  # 512 × (160 + LF)
  _rows=$(awk '
    NR>512 || length($0)>160 || $0 !~ /^[A-Za-z][A-Za-z0-9_]*([.][A-Za-z][A-Za-z0-9_]*)+$/ || seen[$0]++ { exit 1 }
    { print }
  ' "$1") || return 1
  fas_print "$_rows" | cmp -s - "$1"
}

# 查询和写入共用同一次主用户筛选。只列启用包，不扫 APK，不回退到其他用户。
fas_games() {
  ai_plain_path "$LIST" && [ -f "$LIST" ] || die NO_LIST 4
  # 管道最后单独传入包管理器退出码，不能把失败或只有半份结果当成功。
  # 包管理器通过 Binder 传递文件描述符，不能继承调用方私有文件作为标准输入。
  _games=$({ pm list packages -e --user 0 </dev/null 2>&1; printf '\n%s\n' "$?"; } |
    FAS_EXCLUDED="$_rows" awk '
      BEGIN {
        n=split(ENVIRON["FAS_EXCLUDED"],a,"\n")
        for (i=1;i<=n;i++) excluded[a[i]]=1
      }
      FILENAME=="-" {
        sub(/\r$/,"")
        if ($0=="") next
        if ($0=="0") { ok=1; next }
        if ($0 !~ /^package:[^[:space:]]+$/) exit 1
        enabled[substr($0,9)]=1; next
      }
      # 先按守护 g_pkgs 的规则去重、占位，再筛选；未安装的包也占 512 个名额。
      function add(p,whole) {
        sub(/^[[:space:]]+/,"",p); sub(/[ \t\r]+$/,"",p)
        if (p ~ /^#/ || !index(p,".") || seen[p]++) return
        count++
        if (whole && (p in enabled) && length(p)<=160 && p ~ /^[A-Za-z][A-Za-z0-9_]*([.][A-Za-z][A-Za-z0-9_]*)+$/)
          print p "=" ((p in excluded) ? 0 : 1)
      }
      {
        if (!ok) exit 1
        # 守护的 fgets 每次至多读取 255 字节。超长行只计占位，不授权碎片。
        len=length($0)
        for (pos=1;pos<=len && count<512;pos+=255) add(substr($0,pos,255),len<=255)
        if (count>=512) exit
      }
      END { if (!ok) exit 1 }
    ' - "$LIST") || die NO_PM 8
}

# 只在副本写入；子 shell 的清理钩子不覆盖外层 API 写锁的释放钩子。
cmd_fas() (
  LC_ALL=C; export LC_ALL
  case "$1:$#" in
    fas_games:1) ;;
    fas_game:3) fas_pkg "$2" || die BAD_PKG; is_switch "$3" || die RANGE ;;
    *) die BAD_ARGS ;;
  esac
  fas_load "$FAS_FILE" || die BAD_EXCLUDED
  fas_games
  if [ "$1" = fas_games ]; then fas_print "$_games"; return; fi
  fas_print "$_games" | grep -Fxq -e "$2=0" -e "$2=1" || die NOT_GAME
  # 只增删当前包；保留未安装、已停用或后来移出游戏名单的其他排除项。
  _new=$(fas_print "$_rows" | awk -v pkg="$2" -v on="$3" '
    $0==pkg { found=1; if (on==1) next }
    { print }
    END { if (!found && on==0) print pkg }') || die WRITE 5
  if [ "$_rows" != "$_new" ]; then
    umask 077
    _tmp=$(mktemp "$DATA/.fas.XXXXXX") || die WRITE 5
    trap 'rm -f -- "$_tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    chmod 0600 "$_tmp" && fas_print "$_new" > "$_tmp" || die WRITE 5
    fas_load "$_tmp" && [ "$_rows" = "$_new" ] || die BAD_EXCLUDED
    ai_plain_path "$FAS_FILE" && mv -fT -- "$_tmp" "$FAS_FILE" || die WRITE 5
    [ -f "$FAS_FILE" ] && fas_load "$FAS_FILE" && [ "$_rows" = "$_new" ] || die VERIFY 6
  fi
  printf 'OK %s=%s\n' "$2" "$3"
)

# 分应用档位（app_modes.conf）
is_mode_val() {
  case "${1:-}" in
    full|FULL|keep|KEEP|soff|SOFF) return 0 ;;
    */*)
      # big/little[:gpu]：两段 CPU 都必须给，1~100；GPU 段可空。
      _mc=${1%%:*}
      _mg=${1#*:}
      [ "$_mg" = "$1" ] && _mg=""
      _n=0; _r=$_mc
      while [ -n "$_r" ]; do
        case "$_r" in
          */*) _s=${_r%%/*}; _r=${_r#*/} ;;
          *)   _s=$_r; _r="" ;;
        esac
        case "$_s" in ''|*[!0-9]*) return 1 ;; esac
        [ "$_s" -ge 1 ] && [ "$_s" -le 100 ] || return 1
        _n=$((_n + 1))
      done
      [ "$_n" -eq 2 ] || return 1
      if [ -n "$_mg" ]; then
        case "$_mg" in *[!0-9]*) return 1 ;; esac
        [ "$_mg" -ge 1 ] && [ "$_mg" -le 100 ] || return 1
      fi
      return 0
      ;;
    *:*)
      _mc=${1%%:*}
      _mg=${1#*:}
      [ -n "$_mc$_mg" ] || return 1
      if [ -n "$_mc" ]; then
        case "$_mc" in *[!0-9]*) return 1 ;; esac
        [ "$_mc" -ge 1 ] && [ "$_mc" -le 100 ] || return 1
      fi
      if [ -n "$_mg" ]; then
        case "$_mg" in *[!0-9]*) return 1 ;; esac
        [ "$_mg" -ge 1 ] && [ "$_mg" -le 100 ] || return 1
      fi
      return 0
      ;;
  esac
  case "$1" in
    ''|*[!0-9]*) return 1 ;;
  esac
  [ "$1" -ge 1 ] && [ "$1" -le 100 ]
}

# 输出成 "pkg=值" 的纯数据行，供前端渲染；
modes_list() {
  [ -f "$MODES" ] || return 0
  # 同 list_all：包里的 app_modes.conf 是"全是注释 + 例子"的模板，
  tr -d '\r' < "$MODES" | awk '
    /^[[:space:]]*(#|$)/ { next }
    {
      i = index($0, "=")
      if (i < 2) next
      pkg = substr($0, 1, i - 1)
      rest = substr($0, i + 1)
      sub(/#.*/, "", rest)
      gsub(/^[ \t]+|[ \t]+$/, "", pkg)
      gsub(/[ \t]+$/, "", rest)
      if (!pkg || rest == "") next
      print pkg "=" rest
    }'
  return 0
}

modes_set() {
  _p=${1:-}
  _v=${2:-}
  is_package "$_p" || die "BAD_PKG"
  is_mode_val "$_v" || die "BAD_MODE"
  _v=$(printf '%s' "$_v" | tr 'A-Z' 'a-z')
  [ -f "$MODES" ] || { mkdir -p "$DATA" 2>/dev/null; : > "$MODES" 2>/dev/null; } \
    || die "WRITE" 5
  # 同一应用重复设置要覆盖，不能追加第二行：
  if tr -d '\r' < "$MODES" | grep -q -F -x -- "$_p=$_v"; then
    printf 'DUP %s=%s\n' "$_p" "$_v"
    return 0
  fi
  # 判断"这个包已经有条目"用 awk 的 index() 前缀比较，不用 grep -E "^$_p="：
  if tr -d '\r' < "$MODES" | awk -v k="$_p" 'index($0, k "=") == 1 { f = 1 } END { exit !f }'; then
    tr -d '\r' < "$MODES" \
      | awk -v k="$_p" -v v="$_v" 'index($0, k "=") == 1 { print k "=" v; next } { print }' \
      | write_atomic "$MODES" || die "WRITE" 5
    printf 'OK %s=%s\n' "$_p" "$_v"
    return 0
  fi
  scene_fits modes "$MODES" "$_p" || die LIMIT 8
  ensure_final_newline "$MODES"
  printf '%s=%s\n' "$_p" "$_v" >> "$MODES" || die "WRITE" 5
  printf 'OK %s=%s\n' "$_p" "$_v"
}

modes_del() {
  _p=${1:-}
  is_package "$_p" || die "BAD_PKG"
  [ -f "$MODES" ] || die "NO_MODES" 4
  # 删的是 "pkg=" 前缀那一行（值可能是 full 也可能是 80，只给包名）。
  if ! tr -d '\r' < "$MODES" | awk -v k="$_p" 'index($0, k "=") == 1 { f = 1 } END { exit !f }'; then
    printf 'MISS %s\n' "$_p"
    return 0
  fi
  tr -d '\r' < "$MODES" \
    | awk -v k="$_p" 'index($0, k "=") == 1 { next } { print }' \
    | write_atomic "$MODES" || die "WRITE" 5
  printf 'OK %s\n' "$_p"
}

# 新基线只复制包名，避免恢复默认后把省电分类固化为用户覆盖。
cat_copy_user() {
  if [ -f "$DATA/defaults/app_categories_bal.conf" ]; then
    awk '!/^[ \t]*(video|social|reading|news|audio)_(cpu|cpu_mid2|cpu_mid|cpu_big|cpu_little|gpu)[ \t]*=/' "$1" > "$2"
  else
    cp -f "$1" "$2" 2>/dev/null
  fi
}

# 应用分类
_cat_init() {
  [ -f "$CAT" ] && return 0
  mkdir -p "$DATA" 2>/dev/null
  # 装机脚本按芯片省电预设生成的那份优先；没有才退回模块目录原文件。
  if [ -f "$DATA/defaults/app_categories.conf" ]; then
    cat_copy_user "$DATA/defaults/app_categories.conf" "$CAT" && return 0
  fi
  if [ -f "$CAT_DEFAULT" ]; then
    cp -f "$CAT_DEFAULT" "$CAT" 2>/dev/null && return 0
  fi
  {
    printf 'video_cpu=44\nvideo_gpu=0\nsocial_cpu=55\nsocial_gpu=0\n'
    printf 'reading_cpu=50\nreading_gpu=0\nnews_cpu=100\nnews_gpu=0\naudio_cpu=100\naudio_gpu=0\n'
  } > "$CAT"
}

cat_get() {
  _cat_init
  _def="$DATA/defaults/app_categories.conf"
  # 与守护保持一致：固定模式高于省电区时读取均衡分类基线，手动键永远优先。
  if [ -r "$DATA/defaults/app_categories_bal.conf" ] &&
     [ "$(conf_read STRATEGY)" != smart ] && [ "$(conf_read PERF_STRENGTH)" -gt 40 ] 2>/dev/null; then
    _def="$DATA/defaults/app_categories_bal.conf"
  fi
  [ -f "$_def" ] || _def=/dev/null
  awk -v usr="$CAT" '
    { sub(/\r$/, "", $0) }
    FILENAME == usr {
      if ($0 ~ /^[ \t]*(#|$)/) next
      i = index($0, "=")
      if (i < 2) next
      k = substr($0, 1, i - 1); v = substr($0, i + 1)
      gsub(/^[ \t]+|[ \t]+$/, "", k); gsub(/^[ \t]+|[ \t]+$/, "", v)
      if (k == "" || v == "") next
      print k "=" v
      seen[k] = 1
      if (k ~ /^(video|social|reading|news|audio)_cpu$/) {
        c = k; sub(/_cpu$/, "", c)
        seen[c "_cpu_big"] = 1; seen[c "_cpu_mid2"] = 1
        seen[c "_cpu_mid"] = 1; seen[c "_cpu_little"] = 1
      }
      next
    }
    {
      if ($0 ~ /^[ \t]*(#|$)/) next
      i = index($0, "=")
      if (i < 2) next
      k = substr($0, 1, i - 1); v = substr($0, i + 1)
      gsub(/^[ \t]+|[ \t]+$/, "", k); gsub(/^[ \t]+|[ \t]+$/, "", v)
      if (v == "") next
      if (k !~ /^(video|social|reading|news|audio)_(cpu|cpu_big|cpu_mid2|cpu_mid|cpu_little|gpu)$/) next
      if (!(k in seen)) print k "=" v
    }
  ' "$CAT" "$_def"
  # Defaults for an upgrade whose category file predates these two keys.
  for cls in news audio; do
    for field in cpu gpu;do
      v=0;[ "$field" != cpu ] || v=100
      if ! grep -Eq "^[[:space:]]*${cls}_${field}[[:space:]]*=" "$CAT" "$_def" 2>/dev/null;then
        printf '%s_%s=%s\n' "$cls" "$field" "$v"
      fi
    done
  done
  printf '%s\n' 'cat_extended=1'
}

cat_set() {
  _c=${1:-}
  _k=${2:-}
  _v=${3:-}
  case "$_c" in video|social|reading|news|audio) ;; *) die "BAD_CAT" ;; esac
  case "$_k" in cpu|cpu_big|cpu_mid2|cpu_mid|cpu_little|gpu) ;; *) die "BAD_CAT_KEY" ;; esac
  case "$_v" in ''|*[!0-9]*) die "RANGE" ;; esac
  [ "$_v" -ge 0 ] && [ "$_v" -le 100 ] || die "RANGE"
  cat_write "$_c" "$_k=$_v"
  printf 'OK %s_%s=%s\n' "$_c" "$_k" "$_v"
}

cat_set_many() {
  [ "$#" -eq 4 ] || die "BAD_ARGS"
  _c=$1; shift
  case "$_c" in video|social|reading|news|audio) ;; *) die "BAD_CAT" ;; esac
  for _v in "$@"; do
    is_uint "$_v" && [ "$_v" -le 100 ] || die "RANGE"
  done
  cat_write "$_c" "cpu_little=$1" "cpu_big=$2" "gpu=$3"
  printf 'OK\n'
}

cat_write() {
  _category=$1; shift
  _cat_init || die "WRITE" 5
  _tmpcat="$CAT.edit.$$"
  # 兼容键两侧有空格和 CRLF 的旧文件；补到最后，覆盖旧的通用 cpu 键。
  _cat_updates="$*" _cat_name="$_category" awk '
    BEGIN {
      n = split(ENVIRON["_cat_updates"], updates, " ")
      for (i = 1; i <= n; i++) {
        split(updates[i], pair, "=")
        keys[ENVIRON["_cat_name"] "_" pair[1]] = 1
      }
    }
    {
      sub(/\r$/, "", $0)
      eq = index($0, "=")
      if (eq > 1) {
        k = substr($0, 1, eq - 1); gsub(/^[ \t]+|[ \t]+$/, "", k)
        if (k in keys) next
      }
      print
    }
    END { for (i = 1; i <= n; i++) print ENVIRON["_cat_name"] "_" updates[i] }
  ' "$CAT" > "$_tmpcat" && chmod 0644 "$_tmpcat" && mv -f "$_tmpcat" "$CAT" || {
    rm -f "$_tmpcat"; die "WRITE" 5
  }
}

cat_move() {
  _p=${1:-}
  _c=${2:-}
  is_package "$_p" || die "BAD_PKG"
  case "$_c" in video|social|reading|news|audio|none) ;; *) die "BAD_CAT" ;; esac
  _cat_init
  (
    tmp=$(mktemp "$DATA/.cat.XXXXXX") || die WRITE 5
    trap 'rm -f "$tmp"' EXIT
    awk -v p="$_p" -v cat="$_c" '
      {sub(/\r$/,"");split($0,v,"="); if(v[1]~/^(video|social|reading|news|audio)$/ && v[2]==p)next;print}
      END{if(cat!="none")print cat "=" p}' "$CAT" > "$tmp" || die WRITE 5
    [ "$_c" = none ] || scene_fits categories "$tmp" || die LIMIT 8
    chmod 0644 "$tmp" && mv -f "$tmp" "$CAT" || die WRITE 5
    printf 'OK %s=%s\n' "$_p" "$_c"
  )
}

# A published journal is an incomplete transaction. Keep original copies
# until either the whole update or the whole rollback is confirmed.
SCENE_TX="$DATA/.scene.pending"
scene_restore() {
  local k dst tx=$SCENE_TX
  [ "$_API_LOCK_HELD" = 1 ] && [ -d "$tx" ] && [ ! -L "$tx" ] || return 1
  for k in modes categories games; do
    case "$k" in modes) dst=$MODES ;; categories) dst=$CAT ;; games) dst=$LIST ;; esac
    [ ! -L "$dst" ] && [ ! -L "$tx/$k.old" ] || return 1
    if [ -f "$tx/$k.old" ]; then
      cmp -s "$tx/$k.old" "$dst" && continue
      cp -p "$tx/$k.old" "$tx/$k.back" && mv -f "$tx/$k.back" "$dst" &&
        cmp -s "$tx/$k.old" "$dst" || return 1
    elif [ -f "$tx/$k.absent" ]; then
      rm -f "$dst" || return 1
    else return 1; fi
  done
  scene_retire
}
scene_retire() {
  local trash
  trash=$(mktemp -d "$DATA/.retired.XXXXXX") || return 1
  mv "$SCENE_TX" "$trash/done" && [ ! -e "$SCENE_TX" ] || return 1
  rm -rf "$trash";return 0
}
scene_backup() {
  local k=$1 dst=$2
  [ ! -L "$dst" ] || return 1
  if [ -e "$dst" ];then
    [ -f "$dst" ] && cp -p "$dst" "$_stage/$k.old" && cmp -s "$dst" "$_stage/$k.old"
  else : > "$_stage/$k.absent"; fi
}
scene_publish() {
  local k=$1 dst=$2
  mv -f "$SCENE_TX/$k" "$dst" && [ ! -e "$SCENE_TX/$k" ] && [ -f "$dst" ]
}

# 应用场景由模块保存。分批 UI 请求也只改一次每份名单，避免逐包抢锁。
app_scene_set() {
  _scene=${1:-}; shift
  case "$_scene" in none|game|video|social|reading|news|audio) ;; *) die "BAD_CAT" ;; esac
  [ "$#" -ge 1 ] && [ "$#" -le 300 ] || die "BAD_ARGS"
  for _pkg in "$@"; do is_package "$_pkg" || die "BAD_PKG"; done
  _cat_in=$CAT
  if [ ! -e "$CAT" ]; then
    _cat_in=$DATA/defaults/app_categories.conf
    [ -f "$_cat_in" ] || _cat_in=$CAT_DEFAULT
    [ -f "$_cat_in" ] || _cat_in=/dev/null
  fi
  _pkgs="$*"
  _list_in=/dev/null; _modes_in=/dev/null
  [ ! -f "$LIST" ] || _list_in=$LIST
  [ ! -f "$MODES" ] || _modes_in=$MODES
  _stage=$(mktemp -d "$DATA/.scene.XXXXXX") || die "WRITE" 5
  # 先生成所有副本再提交；移动分类会清掉优先于分类的游戏/自定义档位。
  if awk -v pkgs="$_pkgs" -v scene="$_scene" '
       BEGIN { n=split(pkgs,a," "); for(i=1;i<=n;i++) chosen[a[i]]=1 }
       {
         sub(/\r$/, ""); pkg=$0; gsub(/^[ \t]+|[ \t]+$/, "", pkg)
         if (!(pkg in chosen)) print
       }
       END { if (scene=="game") for(i=1;i<=n;i++) if (!seen[a[i]]++) print a[i] }
     ' "$_list_in" > "$_stage/games" &&
     awk -v pkgs="$_pkgs" '
       BEGIN { n=split(pkgs,a," "); for(i=1;i<=n;i++) chosen[a[i]]=1 }
       {
         sub(/\r$/, ""); p=index($0,"="); k=substr($0,1,p-1)
         gsub(/^[ \t]+|[ \t]+$/, "", k); if (!p || !(k in chosen)) print
       }
     ' "$_modes_in" > "$_stage/modes" &&
     awk -v pkgs="$_pkgs" -v scene="$_scene" '
       BEGIN { n=split(pkgs,a," "); for(i=1;i<=n;i++) chosen[a[i]]=1 }
       {
         sub(/\r$/, ""); p=index($0,"="); k=substr($0,1,p-1); v=substr($0,p+1)
         gsub(/^[ \t]+|[ \t]+$/, "", k); gsub(/^[ \t]+|[ \t]+$/, "", v)
         if (tolower(k) !~ /^(video|social|reading|news|audio|tool)$/ || !(v in chosen)) print
       }
       END { if (scene ~ /^(video|social|reading|news|audio)$/) for(i=1;i<=n;i++) if (!seen[a[i]]++) print scene "=" a[i] }
     ' "$_cat_in" > "$_stage/categories" &&
     chmod 0644 "$_stage/games" "$_stage/modes" "$_stage/categories"; then
    case "$_scene" in
      game) scene_fits games "$_stage/games" || { rm -rf "$_stage";die LIMIT 8; } ;;
      none) ;;
      *) scene_fits categories "$_stage/categories" || { rm -rf "$_stage";die LIMIT 8; } ;;
    esac
    scene_backup modes "$MODES" && scene_backup categories "$CAT" && scene_backup games "$LIST" &&
      [ ! -e "$SCENE_TX" ] && mv "$_stage" "$SCENE_TX" && [ -d "$SCENE_TX" ] || {
        rm -rf "$_stage";die WRITE 5;
      }
    if ! { scene_publish modes "$MODES" && scene_publish categories "$CAT" &&
           scene_publish games "$LIST" && scene_retire; }; then
      scene_restore || die RECOVERY 5
      die WRITE 5
    fi
  else
    rm -rf "$_stage";die WRITE 5
  fi
  printf 'OK %s\n' "$#"
}

# 图标
# 不依赖外部 unzip：Android 的 toybox 通常不带该命令，且各家实现输出格式不一。

icon_trim() {
  # 先清孤儿 .via。这一步必须放在"要不要淘汰"的早退之前：
  ls -1 "$ICON_DIR" 2>/dev/null | grep '\.b64\.via$' \
    | while read -r v; do
        [ -f "$ICON_DIR/${v%.via}" ] || rm -f "$ICON_DIR/$v" 2>/dev/null
      done
  # 缓存条目超过上限就删最旧的。不设上限的话，
  _n=$(ls -1 "$ICON_DIR" 2>/dev/null | grep -c '\.b64$')
  [ "${_n:-0}" -le "$ICON_MAX" ] && return 0
  ls -1t "$ICON_DIR" 2>/dev/null | grep '\.b64$' | tail -n +$((ICON_MAX + 1)) \
    | while read -r f; do
        rm -f "$ICON_DIR/$f" "$ICON_DIR/$f.via" 2>/dev/null
      done
  # 淘汰 .b64 时连带删除其 .via，否则每删一张图留下一个孤儿文件。
  return 0
}

# 记下最后一次取图的结果，供关于页回显。
icon_fail() {
  mkdir -p "$ICON_DIR" 2>/dev/null || return 0
  printf '%s\n' "${1:-NOICON}" > "$ICON_DIR/.last" 2>/dev/null
  return 0
}

icon_last() {
  _l=$(cat "$ICON_DIR/.last" 2>/dev/null | head -n 1)
  # 白名单必须容下 '='：兜底成功记的是 OK=UNZIP；
  case "$_l" in
    ''|*[!A-Z=]*) _l=UNKNOWN ;;
  esac
  printf '%s\n' "$_l"
}

# unzip 兜底
# 部分 ROM 自带 unzip，但各家列格式与版本有差异，不能作为主路依赖，只作兜底。
# 能力边界：兜底只有"按名字挑"这一档。守护还有第二轮，不读名字、直接读图片头
# $1 = apk 路径。成功打 data URI，失败什么都不打并返回非零。
_icon_via_unzip() {
  command -v unzip >/dev/null 2>&1 || return 1
  # sed 剥掉 `unzip -l` 的日期/时间两列，但**保留第一列 Length**，
  # 各家列格式不一样，所以下面还要用内容前缀校验兜底。
  _e=$(unzip -l "$1" 2>/dev/null | grep -iE '\.(png|webp)$' \
        | sed -E 's/^ *([0-9]+) +[^ ]+ +[^ ]+ +/\1\t/' \
       | "$BIN" score 2>/dev/null | sort -k1,1nr -k2,2n | head -n 1 | cut -f3-)
  [ -n "$_e" ] || return 1
  _b=$(unzip -p "$1" "$_e" 2>/dev/null | base64 2>/dev/null | tr -d '\n')
  [ -n "$_b" ] || return 1
  # **必须验内容前缀**：名字剥错（列格式对不上）时 unzip -p 可能输出空或错误文本，
  case "$_b" in
    iVBOR*) printf 'data:image/png;base64,%s'  "$_b"; return 0 ;;
    UklGR*) printf 'data:image/webp;base64,%s' "$_b"; return 0 ;;
    /9j/*)  printf 'data:image/jpeg;base64,%s' "$_b"; return 0 ;;
  esac
  return 1
}

cmd_icon() {
  _pkg=${1:-}
  is_package "$_pkg" || die "BAD_PKG"
  [ -f "$BIN" ] || { echo; return 0; }

  _apk=$(pm path "$_pkg" 2>/dev/null | sed -n 's/^package://p' | head -n 1)
  # 没装这个应用。返回空行：名单里大部分包在手机上根本没装，这是常态，
  if [ -z "$_apk" ] || [ ! -r "$_apk" ]; then icon_fail NOTINST; echo; return 0; fi

  # 缓存键带上 APK 的 mtime：应用换了图标会自动失效重取，
  # 还要带上取图算法的版本：算法改了（比如声明图标不再受体积预算限制），
  _mt=$(stat -c %Y "$_apk" 2>/dev/null || echo 0)
  _out=$ICON_DIR/$_pkg.$_mt.$ICON_ALGO.b64
  if [ -s "$_out" ]; then
    # 缓存命中也要报来源：否则关于页只显示"图标正常"，
    _v=$(head -n 1 "$_out.via" 2>/dev/null)
    case "$_v" in
      DAEMON|UNZIP) icon_fail "OK=$_v" ;;
      *)            icon_fail OK ;;
    esac
    cat "$_out"; echo; return 0
  fi

  mkdir -p "$ICON_DIR" 2>/dev/null || { icon_fail NODIR; echo; return 0; }
  icon_trim
  # 解两次：第一次只为判断有没有拿到图，拿到才落缓存；
  # 守护的失败原因走 stderr（stdout 必须干净，不能污染 data URI），
  _err=$ICON_DIR/.last.$$
  # 先问"这个包自己声明的桌面图标是哪一条"。声明过就照着取，
  _want=$("$BIN" iconpath "$_apk" 2>/dev/null | head -n 1)
  case "$_want" in
    # 不能要求 res/ 前缀：AGP 资源路径缩短后会变成 r/xxx.webp。
    ''|/*|*..*|*[[:space:]]*) _want= ;;
  esac
  if [ -n "$_want" ]; then
    _u=$("$BIN" icon "$_apk" "$_want" 2>"$_err" | head -n 1)
  else
    _u=$("$BIN" icon "$_apk" 2>"$_err" | head -n 1)
  fi
  case "$_u" in
    data:image/*\;base64,*)
      printf '%s\n' "$_u" > "$_out.tmp$$" 2>/dev/null \
        && mv -f "$_out.tmp$$" "$_out" 2>/dev/null
      # 成功也要记来源；不记则关于页长期显示"还没取过图标"，
      printf 'DAEMON\n' > "$_out.via" 2>/dev/null
      icon_fail OK=DAEMON
      cat "$_out"
      ;;
    *)
      _code=$(sed -n 's|^E/||p' "$_err" 2>/dev/null | head -n 1)
      # 主路失败先走兜底，兜不住才落回主路的原始错误码。
      # 顺序不能反：兜底成功也要记 OK=UNZIP 而不是 OK，
      if _u=$(_icon_via_unzip "$_apk"); then
        printf '%s\n' "$_u" > "$_out.tmp$$" 2>/dev/null \
          && mv -f "$_out.tmp$$" "$_out" 2>/dev/null
        printf 'UNZIP\n' > "$_out.via" 2>/dev/null
        icon_fail OK=UNZIP
        printf '%s\n' "$_u"
      else
        case "$_code" in
          NOENTRY) icon_fail NOSQUARE ;;   # 一张候选都没挑中：多半是资源名被 AGP 缩短了
          EMIT)    icon_fail BADIMAGE ;;   # 挑中了，但一张都解不出来
          OPEN)    icon_fail OPENFAIL ;;
          TOOBIG)  icon_fail TOOBIG ;;     # >4GB，中央目录偏移会超出 uint32
          *)       icon_fail NOICON ;;
        esac
      fi
      ;;
  esac
  rm -f "$_err" "$_out.tmp$$" 2>/dev/null
  echo
  return 0
}

# 批量取图标：一行 "包名<TAB>data URI"，没图的包只给一行 "包名<TAB>"。
cmd_icons() {
  [ "$#" -gt 0 ] || return 0
  for _pkg in "$@"; do
    is_package "$_pkg" || continue
    # cmd_icon 末尾固定多打一个空行；这里只取第一行，避免输出里夹空行。
    _u=$(cmd_icon "$_pkg" | head -n 1)
    printf '%s\t%s\n' "$_pkg" "$_u"
  done
}

# 机型适配包
# 有些机器的节点名、目录结构和常规不一样，自动探测一个都读不到，
#   导出：把现场（能读到的节点、频率表、探测结论）打成一个 txt 发过来。
# 改好的节点表由作者写进下一个模块版本，装机时放进数据目录当 override.conf，
# 把机器钉死在别人节点表上的开关。改好的表由作者随下一个版本发。
PKG_DIR="${SOCFREQ_PKG_DIR:-/storage/emulated/0/Download/Soc智能限频}"
OVR="$DATA/override.conf"

# 机读头一行：值里的换行压成空格，保证"一行一键"，导入端才切得开
pkg_kv() { printf '#%s=%s\n' "$1" "$(printf '%s' "$2" | tr '\n\r' '  ')"; }
pkg_sec() { printf '\n===== %s =====\n' "$1"; }

# 现在这台机上"能用的节点表"，逐条写成 #ovr 行。
gpu_node_ok() {
  case "$1" in *mali*|*kgsl*|*gpufreq*|*gpu*|*3d0*) ;; *) return 1 ;; esac
  case "$1" in *ufshci*|*dvfsrc*|*busmon*|*bwmon*|*memlat*) return 1 ;; esac
  return 0
}

pkg_ovr() {
  for d in /sys/devices/system/cpu/cpufreq/policy*; do
    [ -d "$d" ] || continue
    _h=$(cat "$d/cpuinfo_max_freq" 2>/dev/null)
    [ -n "$_h" ] && printf '#ovr cpu-dir %s %s\n' "$d" "$_h"
  done
  # 常规路径都没命中时才有的备用形态：逐核目录里也有 cpuinfo_max_freq
  if ! ls -d /sys/devices/system/cpu/cpufreq/policy* >/dev/null 2>&1; then
    for d in /sys/devices/system/cpu/cpu*/cpufreq; do
      [ -d "$d" ] || continue
      _h=$(cat "$d/cpuinfo_max_freq" 2>/dev/null)
      [ -n "$_h" ] && printf '#ovr cpu-dir %s %s\n' "$d" "$_h"
    done
  fi
  # devfreq 下面不止 GPU 一个设备：总线带宽监控（busmon/bwmon/memlat）也有
  # max_freq 和 available_frequencies。通配列到它的话，导出的 #ovr 会把带宽节点
  # 当成 GPU 上限节点，导入后限的是带宽、核心频率一个字不动，页面还显示"GPU 已接上"。
  # 现在反过来：先按名字白名单只认 GPU 类节点，再用黑名单排掉已知非 GPU。
  for f in /sys/class/devfreq/*/max_freq /sys/class/kgsl/kgsl-3d0/max_gpuclk \
           /sys/class/misc/mali0/device/devfreq/max_freq /sys/kernel/gpu/gpu_max_clock; do
    [ -f "$f" ] || continue
    gpu_node_ok "$f" || continue
    printf '#ovr gpu-max %s\n' "$f"
    _m=$(printf '%s' "$f" | sed 's/max_freq$/min_freq/;s/max_gpuclk$/min_gpuclk/;s/gpu_max_clock$/gpu_min_clock/')
    [ -f "$_m" ] && printf '#ovr gpu-min %s\n' "$_m"
    break
  done
  for f in /sys/class/kgsl/kgsl-3d0/gpu_available_frequencies \
           /sys/class/devfreq/*/available_frequencies \
           /sys/class/misc/mali0/device/devfreq/available_frequencies; do
    [ -f "$f" ] || continue
    gpu_node_ok "$f" || continue
    printf '#ovr gpu-freqs %s\n' "$(cat "$f" 2>/dev/null)"
    break
  done
}

cmd_pkg() {
  mkdir -p "$PKG_DIR" 2>/dev/null
  [ -d "$PKG_DIR" ] || die "PKG_DIR" 7
  _b=$(getprop ro.product.brand 2>/dev/null)
  _m=$(getprop ro.product.model 2>/dev/null)
  _s=$(getprop ro.soc.model 2>/dev/null | tr 'a-z' 'A-Z')
  [ -n "$_s" ] || _s=$(getprop ro.board.platform 2>/dev/null | tr 'a-z' 'A-Z')
  # 文件名里的空格、斜杠一律换成下划线：这种路径经 QQ 传一轮最容易坏
  _fn=$(printf '%s-%s-%s' "$_b" "$_m" "$_s" | tr -c 'A-Za-z0-9._-' '_')
  _t=$(date +%Y%m%d-%H%M 2>/dev/null || echo unknown)
  _f="$PKG_DIR/socpkg-$_fn-$_t.txt"
  {
    printf '#SOCPKG 1\n'
    pkg_kv soc "$_s"
    pkg_kv model "$_m"
    pkg_kv brand "$_b"
    pkg_kv platform "$(getprop ro.board.platform 2>/dev/null)"
    pkg_kv android "$(getprop ro.build.version.release 2>/dev/null) sdk$(getprop ro.build.version.sdk 2>/dev/null)"
    pkg_kv kernel "$(uname -r 2>/dev/null)"
    pkg_kv build "$(getprop ro.build.display.id 2>/dev/null)"
    pkg_kv root "$(for d in /data/adb/ksu /data/adb/ap /data/adb/magisk; do [ -d "$d" ] && printf '%s ' "$d"; done)"
    pkg_ovr

    pkg_sec '守护探测 probe 原样（它自己怎么看这台机）'
    if [ -f "$BIN" ]; then "$BIN" probe 2>&1; else echo '（二进制不在，这份包是装机前导的）'; fi

    pkg_sec '守护 export 原样'
    if [ -f "$BIN" ]; then "$BIN" export 2>&1; else echo '（同上）'; fi

    # 偏移、温度、PSI、亮屏/充电这些"为什么不采样 / 为什么封顶偏低"的证据
    pkg_sec '守护运行状态（run/status）'
    if [ -f "$STATUS" ]; then cat "$STATUS" 2>/dev/null; else echo '（没有状态文件：守护没在跑或还没写出）'; fi

    pkg_sec 'cpufreq 现场逐个 policy'
    for d in /sys/devices/system/cpu/cpufreq/policy*; do
      [ -d "$d" ] || continue
      printf '%s 硬件=%s 当前上限=%s 调速器=%s\n' "${d##*/}" \
        "$(cat "$d/cpuinfo_max_freq" 2>/dev/null)" "$(cat "$d/scaling_max_freq" 2>/dev/null)" \
        "$(cat "$d/scaling_governor" 2>/dev/null)"
      printf '  可用频点=%s\n' "$(cat "$d/scaling_available_frequencies" 2>/dev/null)"
      printf '  可选调速器=%s\n' "$(cat "$d/scaling_available_governors" 2>/dev/null)"
      printf '  核=%s 驻留表=%s\n' "$(cat "$d/related_cpus" 2>/dev/null)" \
        "$([ -f "$d/stats/time_in_state" ] && echo 有 || echo 无)"
    done
    ls -d /sys/devices/system/cpu/cpufreq/policy* >/dev/null 2>&1 || \
      echo '（一个 policy 目录都没有：看看下面这份逐核目录的清单）'
    for d in /sys/devices/system/cpu/cpu0/cpufreq; do
      [ -d "$d" ] && printf '逐核节点 %s 硬件=%s\n' "$d" "$(cat "$d/cpuinfo_max_freq" 2>/dev/null)"
    done

    pkg_sec 'GPU 节点普查'
    ls -1 /sys/class/devfreq/ 2>/dev/null | sed 's/^/  devfreq 下有: /'
    for f in /sys/class/kgsl/kgsl-3d0/max_gpuclk /sys/class/kgsl/kgsl-3d0/min_gpuclk \
             /sys/class/kgsl/kgsl-3d0/gpu_available_frequencies \
             /sys/class/kgsl/kgsl-3d0/gpu_clock_stats /sys/class/kgsl/kgsl-3d0/clock_mhz \
             /sys/kernel/gpu/gpu_max_clock /sys/class/devfreq/*kgsl*/max_freq \
             /sys/class/devfreq/*mali*/max_freq /sys/class/devfreq/*mali*/available_frequencies; do
      [ -e "$f" ] && printf '  在 %s = %s\n' "$f" "$(cat "$f" 2>/dev/null | head -c 100)"
    done
    # devfreq 的设备名可能是 UFS/带宽，光看 max_freq 分不出是不是 GPU；
    for d in /sys/class/devfreq/*; do
      [ -e "$d" ] && printf '  → %s\n' "$(readlink -f "$d")"
    done
    # MTK 不走 devfreq：频率表和上限在 procfs。这里只读，不写。
    for f in /proc/gpufreq/gpufreq_opp_dump /proc/gpufreq/gpufreq_var_dump \
             /proc/gpufreqv2/stack_working_opp_table /proc/gpufreqv2/gpufreq_status \
             /proc/gpufreqv2/limit_table /proc/gpufreqv2/fix_target_opp_index; do
      [ -e "$f" ] || continue
      printf '  在 %s（%s）:\n' "$f" "$(ls -l "$f" 2>/dev/null | awk '{print $1}')"
      head -20 "$f" 2>/dev/null | sed 's/^/    /'
    done
    for d in /sys/module/ged/parameters /sys/kernel/ged/hal; do
      [ -d "$d" ] || continue
      printf '  目录 %s:\n' "$d"
      ls -1 "$d" 2>/dev/null | head -30 | sed 's/^/    /'
    done
    # GED 的自定义上限/下限是数值节点，单位可能是 kHz（MTK gpufreq 用 kHz）。
    # 把当前值打出来，作者才能判断能不能直接当 max_freq 用。
    for f in /sys/module/ged/parameters/gpu_cust_upbound_freq \
             /sys/module/ged/parameters/gpu_bottom_freq \
             /sys/module/ged/parameters/gpu_cust_boost_freq \
             /sys/kernel/ged/hal/custom_upbound_gpu_freq \
             /sys/kernel/ged/hal/current_freqency; do
      [ -e "$f" ] && printf '  %s = %s\n' "$f" "$(cat "$f" 2>/dev/null)"
    done

    pkg_sec '守护要用的那几个接口读不读得到'
    printf '  dumpsys power 里的 mWakefulness 行数: %s\n' "$(dumpsys power 2>/dev/null | grep -c mWakefulness)"
    printf '  dumpsys window 里的 mCurrentFocus 行数: %s\n' "$(dumpsys window 2>/dev/null | grep -c mCurrentFocus)"
    printf '  dumpsys activity 里的 ResumedActivity 行数: %s\n' "$(dumpsys activity activities 2>/dev/null | grep -c ResumedActivity)"
    printf '  ps -A 行数: %s\n' "$(ps -A 2>/dev/null | wc -l)"
    printf '  /data/system/packages.list: %s\n' "$([ -r /data/system/packages.list ] && echo 可读 || echo 不可读)"

    pkg_sec '当前配置全文'
    cat "$CONF" 2>/dev/null

    # 待机耗电的现场：深睡有没有在跑、名单有多大、系统空闲状态是什么。
    pkg_sec '深度睡眠现场'
    printf '  dsleep.conf:\n'
    sed 's/^/    /' "$DS_CONF" 2>/dev/null
    printf '  ds_state:\n'
    sed 's/^/    /' "$DS_STATE" 2>/dev/null
    printf '  ds_snap（上次未正常退出才有）: %s\n' \
      "$([ -f "$DATA/ds_snap.conf" ] && echo 有 || echo 无)"
    printf '  freeze.saved（冻结账本）: %s\n' \
      "$([ -f "$DATA/run/freeze.saved" ] && echo 有 || echo 无)"
    printf '  freezer 挂载: %s\n' \
      "$(awk '$3=="cgroup" && $4 ~ /(^|,)freezer(,|$)/ {print $2; exit}' /proc/mounts 2>/dev/null)"
    printf '  cgroup.freeze: %s\n' \
      "$([ -r /sys/fs/cgroup/cgroup.controllers ] && grep -qw freezer /sys/fs/cgroup/cgroup.controllers 2>/dev/null && echo 可用 || echo 无)"
    printf '  dsleep.log 最近 40 行:\n'
    tail -n 40 "$DATA/dsleep.log" 2>/dev/null | sed 's/^/    /'
    printf '  dumpsys deviceidle 关键行:\n'
    dumpsys deviceidle 2>/dev/null | grep -E 'mState=|mForceIdle=|mLightState=' \
      | head -6 | sed 's/^/    /'
    printf '  deviceidle whitelist 行数: %s\n' \
      "$(dumpsys deviceidle whitelist 2>/dev/null | grep -c .)"
    printf '  dumpsys power: %s\n' \
      "$(dumpsys power 2>/dev/null | grep -m1 -o 'mWakefulness=[A-Za-z]*')"

    pkg_sec '最近 40 行日志'
    st_log 40

    pkg_sec '这份包缺什么（自动结论，作者先看这段）'
    _np=$(ls -1d /sys/devices/system/cpu/cpufreq/policy* 2>/dev/null | wc -l)
    printf '  policy 目录数 = %s\n' "$_np"
    [ "$_np" = 0 ] && echo '  → CPU 探测只能靠逐核目录或人工给路径（#ovr cpu-dir）'
    _no=0
    for d in /sys/devices/system/cpu/cpufreq/policy*; do
      [ -d "$d" ] || continue
      [ -f "$d/stats/time_in_state" ] || _no=$((_no + 1))
    done
    [ "$_no" -gt 0 ] && printf '  → 有 %s 个 policy 没有 stats/time_in_state：采样只能走粗略档\n' "$_no"
    # 判"有没有可写上限节点"要逐个试，不能把三个候选塞进一条 ls：
    _g=0
    for f in /sys/class/devfreq/*/max_freq /sys/class/kgsl/kgsl-3d0/max_gpuclk \
             /sys/class/misc/mali0/device/devfreq/max_freq /sys/kernel/gpu/gpu_max_clock; do
      [ -f "$f" ] || continue
      gpu_node_ok "$f" || continue
      _g=1; break
    done
    [ "$_g" = 0 ] && echo '  → 没找到可写的 GPU 上限节点：GPU 限频在这台机上不会生效'
    [ -d /proc/gpufreqv2 ] && echo '  → 检测到 MTK gpufreqv2：看上面的 limit_table / stack_working_opp_table'
  } > "$_f" 2>/dev/null
  [ -s "$_f" ] || { rm -f "$_f" 2>/dev/null; die "PKG_WRITE" 7; }
  chmod 0644 "$_f" 2>/dev/null
  printf 'OK %s\n' "$_f"
}

# 一行覆盖项在这台机上到底存不存在，导入回执要说清：
cmd_pkg_dir() { printf '%s\n' "$PKG_DIR"; }

cmd_ovr_clear() {
  if [ -e "$OVR" ] || [ -L "$OVR" ]; then
    rm -f "$OVR" && [ ! -e "$OVR" ] && [ ! -L "$OVR" ] || die WRITE 5
    if [ -x "$BIN" ] && [ ! -e "$PAUSE" ] && [ ! -L "$PAUSE" ] &&
       [ ! -e "$SAFEMODE" ] && ! module_disabled && daemon_is 1; then
      start_daemon || die START 7
    fi
  fi
  printf 'OK ovr_clear\n'
}

cmd_ovr_show() {
  printf 'ovr=%s\n' "$([ -f "$OVR" ] && echo 1 || echo 0)"
  [ -f "$OVR" ] && cat "$OVR"
  return 0
}

# 深度睡眠

_ds_conf_init() {
  mkdir -p "$DATA" "$RUN" 2>/dev/null
  [ -f "$DS_CONF" ] && return 0
  {
    printf '%s\n' '# 深度睡眠配置'
    printf '%s\n' '# enable=1 打开；0 关闭。新装默认开，升级保留原值。'
    printf '%s\n' 'enable=1'
    printf '%s\n' '# 每行一条 white=包名，名单里的应用深睡时也允许被唤醒（等同系统电量设置里的「无限制」）。'
    printf '%s\n' '# white=com.tencent.mm'
  } | write_atomic "$DS_CONF"
}

_ds_enable() {
  [ -f "$DS_CONF" ] || { echo 0; return 0; }
  awk '
    /^[[:space:]]*enable[[:space:]]*=/ {
      v = $0
      sub(/^[^=]*=/, "", v)
      sub(/#.*/, "", v)
      gsub(/[[:space:]]/, "", v)
      print v
      exit
    }' "$DS_CONF" 2>/dev/null | awk '{print ($1 == "1") ? 1 : 0; f = 1} END {if (!f) print 0}'
}

# 读一个 0/1 的开关键（enable / freeze / appops），缺省用给的默认值。
_ds_switch() {
  _k=${1:-}; _d=${2:-1}
  [ -f "$DS_CONF" ] || { echo "$_d"; return 0; }
  _v=$(awk -v k="$_k" '
    $0 ~ "^[[:space:]]*" k "[[:space:]]*=" {
      v = $0
      sub(/^[^=]*=/, "", v)
      sub(/#.*/, "", v)
      gsub(/[[:space:]]/, "", v)
      print v
      exit
    }' "$DS_CONF" 2>/dev/null)
  case "$_v" in 0|1) echo "$_v" ;; *) echo "$_d" ;; esac
}

# 当前会选哪个冻结后端：v2（原地）/ v1（独立层级）/ sigstop / off。

# pid 文件只能当线索：kill -9 后文件会残留，真正判据是 /proc 里的 cmdline。
_ds_alive() {
  _p=$(cat "$DS_PID" 2>/dev/null)
  case "$_p" in ''|*[!0-9]*) echo 0; return 0 ;; esac
  if [ -d "/proc/$_p" ] && tr '\0' ' ' < "/proc/$_p/cmdline" 2>/dev/null \
       | grep -q 'deep_sleep\.sh'; then
    echo 1
  else
    echo 0
  fi
}

_ds_state_val() {
  [ -f "$DS_STATE" ] || { echo ""; return 0; }
  awk -v k="$1" '
    index($0, k "=") == 1 { print substr($0, length(k) + 2); exit }' "$DS_STATE" 2>/dev/null
}

_ds_start() {
  [ ! -f "$PAUSE" ] && [ ! -f "$SAFEMODE" ] && ! module_disabled || return 0
  [ -f "$DS_SH" ] || return 0
  # 外部墓碑接管时不再拉起深睡进程。
  if [ -d "/data/adb/modules/NoActive" ] || [ -d "/data/adb/modules/noactive" ]; then
    return 0
  fi
  # 关着就不常驻：打开开关时 cmd_ds_set 会立刻拉起。
  [ "$(_ds_enable)" = "1" ] || return 0
  [ "$(_ds_alive)" = "1" ] && return 0
  mkdir -p "$RUN" 2>/dev/null
  rm -f "$DS_PID" 2>/dev/null
  if command -v setsid >/dev/null 2>&1; then
    setsid sh "$DS_SH" 8<&- >/dev/null 2>&1 < /dev/null &
  else
    nohup sh "$DS_SH" 8<&- >/dev/null 2>&1 < /dev/null &
  fi
  # 等它写出 pid：页面紧接着就会读 alive，差这一下会显示成"守护没在跑"。
  _i=0
  while [ "$_i" -lt 10 ] && [ "$(_ds_alive)" != "1" ]; do sleep 0.2; _i=$((_i + 1)); done
  return 0
}

# TERM 正常退出会写 state；被 kill -9 时不会。这里兜底把 dsactive 改成 0，
_ds_state_active_off() {
  rm -f "$DATA/run/ds_idle"
  [ -f "$DS_STATE" ] || return 0
  awk '/^dsphase=/{print "dsphase=waiting"; next} /^dsidle=/{print "dsidle=0"; next} /^dsalarm=/{print "dsalarm=unknown"; next} index($0, "dsactive=") == 1 { print "dsactive=0"; next } { print }' "$DS_STATE" \
    | write_atomic "$DS_STATE"
  return 0
}

# 先发 TERM 让守护自己解冻 + unforce + 撤临时白名单；没来得及退出的按账本/快照兜底。
_ds_stop() {
  _p=$(cat "$DS_PID" 2>/dev/null)
  case "$_p" in
    ''|*[!0-9]*) ;;
    *)
      # 只判数字不够：pid 文件残留几天后这个号可能已经被别的进程回收，
      if [ -d "/proc/$_p" ] \
         && tr '\0' ' ' < "/proc/$_p/cmdline" 2>/dev/null | grep -q 'deep_sleep\.sh'; then
        kill "$_p" 2>/dev/null
        # 同样按 200ms 探：TERM 后的 unforce 通常几百毫秒内就退完，
        _i=0
        while [ "$_i" -lt 25 ] && [ -d "/proc/$_p" ]; do sleep 0.2; _i=$((_i + 1)); done
        [ -d "/proc/$_p" ] && kill -9 "$_p" 2>/dev/null
      fi
      ;;
  esac
  rm -f "$DS_PID" 2>/dev/null
  [ -f "$DS_SH" ] && ( . "$DS_SH" >/dev/null 2>&1; ds_conf_load; ds_snap_restore_if_any; ds_freeze_restore_if_any; ds_ops_restore_if_any; ds_appops_restore_if_any )
  _ds_state_active_off
  return 0
}

# full=带白名单（页面首次加载）；不带参数只给状态与榜单（2 秒轮询用）。
_ds_dump() {
  _ds_conf_init
  local en alive paused external
  en=$(_ds_enable); alive=$(_ds_alive)
  paused=0; [ -f "$PAUSE" ] && paused=1
  external=0; if [ -d /data/adb/modules/NoActive ] || [ -d /data/adb/modules/noactive ]; then external=1; fi
  printf 'enable=%s\nalive=%s\npaused=%s\nnoactive=%s\n' "$en" "$alive" "$paused" "$external"
  # 配置和活进程才是开关依据；守护被杀后可保留榜单，不能展示过期的深睡状态。
  if [ "$en:$alive:$paused:$external" = 1:1:0:0 ] && [ -f "$DS_STATE" ]; then
    grep -E '^(dsactive|dsidle|dsphase|dsalarm)=' "$DS_STATE" 2>/dev/null
    grep -q '^dsactive=' "$DS_STATE" 2>/dev/null || printf 'dsactive=0\n'
  else
    printf 'dsactive=0\ndsidle=0\ndsphase=waiting\ndsalarm=unknown\n'
  fi
  grep -E '^(wcsince|dsw|dswc)=' "$DS_STATE" 2>/dev/null || printf 'wcsince=0\ndsw=\ndswc=\n'
  [ "${1:-}" = "full" ] || return 0
  awk '
    /^[[:space:]]*white[[:space:]]*=/ {
      v = $0
      sub(/^[^=]*=/, "", v)
      sub(/#.*/, "", v)
      gsub(/[[:space:]\r]/, "", v)
      if (v != "") printf "white=%s\n", v
    }' "$DS_CONF" 2>/dev/null
  return 0
}

cmd_ds_get() { _ds_dump full; }

cmd_ds_state() { _ds_dump; }

# 退出安全模式：删标记 + 清短启动计数，再把守护拉起来。
cmd_safemode_off() {
  module_disabled && die "DISABLED" 8
  rm -f "$SAFEMODE" "$BOOT_GUARD" 2>/dev/null || die "WRITE" 5
  if [ ! -f "$PAUSE" ]; then cmd_start; else printf 'OK paused\n'; fi
}

cmd_ds_set() {
  _k=${1:-}; _v=${2:-}
  case "$_k" in
    enable) ;;
    *) die "BAD_KEY" ;;
  esac
  is_switch "$_v" || die "RANGE"
  _ds_conf_init || die "WRITE" 5
  # 三个开关键走同一套写入；只有 enable 需要拉起/停掉守护。
  if grep -q "^[[:space:]]*$_k[[:space:]]*=" "$DS_CONF" 2>/dev/null; then
    awk -v k="$_k" -v v="$_v" '
      $0 ~ "^[[:space:]]*" k "[[:space:]]*=" { print k "=" v; next } { print }' \
      "$DS_CONF" | write_atomic "$DS_CONF" || die "WRITE" 5
  else
    ensure_final_newline "$DS_CONF"
    { cat "$DS_CONF"; printf '%s=%s\n' "$_k" "$_v"; } | write_atomic "$DS_CONF" \
      || die "WRITE" 5
  fi
  [ "$(_ds_switch "$_k")" = "$_v" ] || die "VERIFY" 6
  if [ "$_k" = "enable" ]; then
    # 打开时立即拉起；关闭时直接停掉，避免"刚关又开"时旧的空转进程和新进程抢 pid。
    if [ "$_v" = "1" ]; then
      _ds_start
    else
      _ds_stop
      # 关深睡后把永久豁免/push/IM 补进系统 Doze 白名单，
      if [ -f "$DS_SH" ]; then
        if command -v setsid >/dev/null 2>&1; then
          setsid sh "$DS_SH" 8<&- --keep >/dev/null 2>&1 < /dev/null &
        else
          nohup sh "$DS_SH" 8<&- --keep >/dev/null 2>&1 < /dev/null &
        fi
      fi
    fi
  fi
  printf 'OK %s=%s\n' "$_k" "$_v"
}

# 一键恢复内置深睡白名单：把 builtin_white.txt 里"本机装了、但还没在名单里"的包补上。
# 装机时只补当时已装的包，用户后来装的视频/社交/小说应用不会自动进来。
cmd_ds_seed_builtin() {
  _f="$ROOT/scripts/builtin_white.txt"
  [ -f "$_f" ] || die "NO_LIST" 1
  _ds_conf_init || die "WRITE" 5
  _inst="$RUN/.inst.$$"
  pm list packages 2>/dev/null | sed -n 's/^package://p' | tr -d '\r' | sort -u > "$_inst" || : > "$_inst"
  _add=0
  while IFS= read -r _line; do
    case "$_line" in ''|'#'*) continue ;; esac
    _p=${_line%%#*}
    _p=$(printf '%s' "$_p" | tr -d ' \t\r')
    [ -n "$_p" ] || continue
    grep -qxF -- "$_p" "$_inst" || continue
    tr -d '\r' < "$DS_CONF" | grep -qxF -- "white=$_p" && continue
    ensure_final_newline "$DS_CONF"
    if printf 'white=%s\n' "$_p" >> "$DS_CONF"; then
      timeout 2 dumpsys deviceidle whitelist "+$_p" >/dev/null 2>&1
      _add=$((_add + 1))
    fi
  done < "$_f"
  # 视频 / 社交 / 阅读 / 新闻 / 音频一起放行：这类应用在前台时本来就要保持联网、
  # 解码或及时刷新，深睡压住它们会表现为锁屏后媒体中断或消息延迟。
  _cat="$DATA/defaults/app_categories.conf"
  [ -f "$_cat" ] || _cat="$ROOT/app_categories.conf"
  if [ -f "$_cat" ]; then
    while IFS= read -r _line; do
      case "$_line" in
        video=*|social=*|reading=*|news=*|audio=*) ;;
        *) continue ;;
      esac
      _p=${_line#*=}
      _p=$(printf '%s' "$_p" | tr -d ' \t\r')
      [ -n "$_p" ] || continue
      grep -qxF -- "$_p" "$_inst" || continue
      tr -d '\r' < "$DS_CONF" | grep -qxF -- "white=$_p" && continue
      ensure_final_newline "$DS_CONF"
      if printf 'white=%s\n' "$_p" >> "$DS_CONF"; then
        timeout 2 dumpsys deviceidle whitelist "+$_p" >/dev/null 2>&1
        _add=$((_add + 1))
      fi
    done < "$_cat"
  fi
  rm -f "$_inst"
  printf 'OK %s\n' "$_add"
}

cmd_ds_white_add() {
  _p=${1:-}
  is_package "$_p" || die "BAD_PKG"
  _ds_conf_init || die "WRITE" 5
  if tr -d '\r' < "$DS_CONF" | grep -q -F -x -- "white=$_p"; then
    printf 'DUP %s\n' "$_p"
    return 0
  fi
  ensure_final_newline "$DS_CONF"
  printf 'white=%s\n' "$_p" >> "$DS_CONF" || die "WRITE" 5
  # "永久豁免"要立刻落到系统 Doze 白名单；不能等 ds_enter，
  # 否则深睡关闭时名单只写模块配置，系统照样压通知。
  timeout 2 dumpsys deviceidle whitelist "+$_p" >/dev/null 2>&1
  timeout 2 cmd deviceidle whitelist "+$_p" >/dev/null 2>&1
  printf 'OK %s\n' "$_p"
}

cmd_ds_white_del() {
  _p=${1:-}
  is_package "$_p" || die "BAD_PKG"
  _ds_conf_init || die "WRITE" 5
  if ! tr -d '\r' < "$DS_CONF" | grep -q -F -x -- "white=$_p"; then
    printf 'MISS %s\n' "$_p"
    return 0
  fi
  tr -d '\r' < "$DS_CONF" | grep -v -F -x -- "white=$_p" \
    | write_atomic "$DS_CONF" || die "WRITE" 5
  # 配置删除必须同步到系统：active 时脚本只补新增、不撤永久项；
  # ds_state 在进程崩溃后也可能残留，所以这里无条件撤掉模块登记的这项。
  timeout 2 dumpsys deviceidle whitelist "-$_p" >/dev/null 2>&1
  timeout 2 cmd deviceidle whitelist "-$_p" >/dev/null 2>&1
  printf 'OK %s\n' "$_p"
}

# 守护控制

module_disabled() { [ -f "$ROOT/disable" ] || [ -f "$ROOT/remove" ]; }
require_startable() {
  module_disabled && die "DISABLED" 8
  [ ! -f "$SAFEMODE" ] || die "SAFE_MODE" 8
  [ -x "$BIN" ] || die "NO_BIN" 3
}

# 只查核心确认的存活值，不信残留的 status PID。
daemon_is() {
  case "$("$BIN" version 2>/dev/null)" in
    'socfreqd 2.6 R4 '*) _live=$("$BIN" owner-status 2>/dev/null) || _live=$("$BIN" export 2>/dev/null) || return 1 ;;
    *) _live=$("$BIN" export 2>/dev/null) || return 1 ;;
  esac
  printf '%s\n' "$_live" | grep -Fxq "alive=$1"
}
wait_for_daemon() {
  _try=0
  while [ "$_try" -lt 12 ]; do
    daemon_is "$1" && return 0
    sleep 0.2
    _try=$((_try + 1))
  done
  return 1
}
watchdog_start() {
  [ "$DATA" = /data/adb/soc_freqcap ] && [ -f "$ROOT/service.sh" ] || return 0
  [ ! -e "$PAUSE" ] && [ ! -e "$SAFEMODE" ] && ! module_disabled || return 0
  sh "$ROOT/service.sh" --monitor 8<&- </dev/null >/dev/null 2>&1
}
cmd_recover_stalled() {
  local old=$1 beat now
  case "$old" in ''|0*|1|*[!0-9]*) die BAD_ARGS ;; esac
  [ "$_API_LOCK_HELD" = 1 ] && [ "$DATA" = /data/adb/soc_freqcap ] &&
    [ "$ROOT" = /data/adb/modules/soc_freqcap ] && [ -z "$AI_ROOT" ] &&
    [ ! -e "$PAUSE" ] && [ ! -L "$PAUSE" ] || die PAUSED 8
  require_startable
  [ "$(cat "$DATA/socfreqd.lock")" = "$old" ] && [ "$(pidof socfreqd)" = "$old" ] &&
    [ "$(cat /proc/"$old"/comm)" = socfreqd ] && [ "$BIN" -ef "/proc/$old/exe" ] &&
    grep -Fxq "pid=$old" /dev/soc_freqcap/status && daemon_is 1 || die OWNER_CHANGED 8
  if [ -f "$RUN/heartbeat" ]; then
    beat=$(cat "$RUN/heartbeat"); now=$("$BIN" monotonic) || die OWNER_CHANGED 8
    case "$now:$beat" in :*|*:|*[!0-9:]*) die OWNER_CHANGED 8 ;; esac
    [ $((now-beat)) -gt 90 ] || return 0
  fi
  [ "$(cat "$DATA/socfreqd.lock")" = "$old" ] || die OWNER_CHANGED 8
  require_startable
  [ ! -e "$PAUSE" ] && start_daemon || die START 7
}
start_daemon() {
  if [ "$ROOT" = /data/adb/ap/modules/soc_freqcap ] && [ ! -x /data/adb/modules/soc_freqcap/socfreqd ]; then
    # 部分 APatch 布局没有 modules 别名，旧核心 restart 会 exec 到编译时路径。
    touch "$PAUSE" 2>/dev/null || return 1
    "$BIN" stop >/dev/null 2>&1 && daemon_is 0 || return 1
    rm -f "$PAUSE" 2>/dev/null || return 1
    (exec nohup "$BIN" start 8<&- >/dev/null 2>&1 </dev/null) &
  else
    "$BIN" restart 8<&- >/dev/null 2>&1 || return 1
  fi
  wait_for_daemon 1
}
cmd_start() {
  require_startable
  [ ! -f "$PAUSE" ] || die "PAUSED" 8
  start_daemon || die "START" 7
  _ds_start 8<&-
  watchdog_start || die MONITOR 7
  printf 'OK started\n'
}
cmd_stop() {
  touch "$PAUSE" 2>/dev/null || die "WRITE" 5
  _ds_stop
  [ -x "$BIN" ] || die "NO_BIN" 3
  "$BIN" stop >/dev/null 2>&1 && daemon_is 0 || die "STOP" 7
  printf 'OK paused\n'
}
cmd_restart() { cmd_start; }

# Only the active module can request an upgrade handoff. A soft reboot may
# leave the old process alive with a fresh heartbeat and an unlinked ELF.
# Never signal by name, clear someone else's pause, or replace a busy lock.
cmd_reconcile_owner() {
  local old disk proc prev current after stamp
  [ "$#" -eq 1 ] && [ "$_API_LOCK_HELD" = 1 ] || die BAD_ARGS
  old=$1
  case "$old" in ''|0*|1|*[!0-9]*) die BAD_ARGS ;; esac
  [ "$ROOT" = /data/adb/modules/soc_freqcap ] && [ "$DATA" = /data/adb/soc_freqcap ] &&
    [ -z "$AI_ROOT" ] && [ -f "$CONF" ] && [ ! -L "$DATA" ] && [ ! -L "$BIN" ] || die MODDIR 8
  require_startable
  [ ! -e "$PAUSE" ] && [ ! -L "$PAUSE" ] || die PAUSED 8
  proc=/proc/$old/exe
  [ "$(cat "$DATA/socfreqd.lock" 2>/dev/null)" = "$old" ] &&
    [ "$(cat "/proc/$old/comm" 2>/dev/null)" = socfreqd ] || die OWNER_CHANGED 8
  disk=$(stat -Lc '%d:%i' "$BIN") || die NO_BIN 3
  prev=$(stat -Lc '%d:%i' "$proc") || die OWNER_CHANGED 8
  [ -n "$prev" ] && [ -n "$disk" ] || die OWNER_CHANGED 8
  if [ "$prev" = "$disk" ]; then printf 'OK current\n'; return 0; fi
  [ "$(readlink "$proc")" = "$BIN (deleted)" ] &&
    [ "$(pidof socfreqd)" = "$old" ] && ! pidof powerd >/dev/null 2>&1 &&
    grep -Fxq "pid=$old" /dev/soc_freqcap/status &&
    grep -q '^ver=2[.]6 R4 ' /dev/soc_freqcap/status && daemon_is 0 || die OWNER_CHANGED 8
  stamp=$("$BIN" version) || die NO_BIN 3
  case "$stamp" in 'socfreqd 2.6 R4 '*) ;; *) die NO_BIN 3 ;; esac
  [ "$(stat -Lc '%d:%i' "$BIN")" = "$disk" ] &&
    [ "$(stat -Lc '%d:%i' "$proc")" = "$prev" ] &&
    [ "$(cat "$DATA/socfreqd.lock")" = "$old" ] || die OWNER_CHANGED 8
  require_startable
  [ ! -e "$PAUSE" ] && [ ! -L "$PAUSE" ] || die PAUSED 8
  # restart uses the cooperative pause + flock path for another inode.
  # A failed handoff stays paused for inspection; never force a second writer.
  start_daemon || die START 7
  current=$(cat "$DATA/socfreqd.lock") || die OWNER_CHANGED 8
  case "$current" in ''|0*|1|*[!0-9]*) die OWNER_CHANGED 8 ;; esac
  after=$(stat -Lc '%d:%i' "/proc/$current/exe") || die OWNER_CHANGED 8
  [ "$old" != "$current" ] && [ "$after" = "$disk" ] &&
    [ "$(stat -Lc '%d:%i' "$BIN")" = "$disk" ] &&
    [ "$(pidof socfreqd)" = "$current" ] && [ ! -e "$PAUSE" ] &&
    grep -Fxq "pid=$current" /dev/soc_freqcap/status &&
    grep -Fxq "ver=${stamp#socfreqd }" /dev/soc_freqcap/status && daemon_is 1 || die OWNER_CHANGED 8
  printf 'OK owner %s -> %s\n' "$old" "$current"
}
cmd_pause() { cmd_stop; }
cmd_resume() {
  require_startable
  _was_paused=0
  [ ! -f "$PAUSE" ] || _was_paused=1
  rm -f "$PAUSE" 2>/dev/null || die "WRITE" 5
  if ! start_daemon; then
    [ "$_was_paused" = 0 ] || touch "$PAUSE" 2>/dev/null
    die "START" 7
  fi
  _ds_start 8<&-
  watchdog_start || die MONITOR 7
  printf 'OK started\n'
}
cmd_ping()    { printf 'PONG\n'; }

cmd_reset_all() {
  # 当前版本推荐配置：装机/升级脚本会在 $DATA/defaults 更新基线；
  _def_conf="$DATA/defaults/socfreq.conf"
  [ -f "$_def_conf" ] || _def_conf="$ROOT/socfreq.conf"
  [ -f "$_def_conf" ] || die "NO_DEFAULT" 6
  _def_modes="$DATA/defaults/app_modes.conf"
  [ -f "$_def_modes" ] || _def_modes="$ROOT/app_modes.conf"
  _def_cat="$DATA/defaults/app_categories.conf"
  [ -f "$_def_cat" ] || _def_cat="$ROOT/app_categories.conf"
  _ds_stop

  # 先写临时文件再 mv：守护每 5 秒按 mtime 重读，直接覆盖可能读到半截配置。
  cp -f "$_def_conf" "$CONF.tmp" 2>/dev/null \
    && mv -f "$CONF.tmp" "$CONF" 2>/dev/null || die "WRITE" 5
  if [ -f "$_def_modes" ]; then
    cp -f "$_def_modes" "$MODES.tmp" 2>/dev/null \
      && mv -f "$MODES.tmp" "$MODES" 2>/dev/null || die "WRITE" 5
  else
    : > "$MODES" 2>/dev/null
  fi
  if [ -f "$_def_cat" ]; then
    cat_copy_user "$_def_cat" "$CAT.tmp" \
      && mv -f "$CAT.tmp" "$CAT" 2>/dev/null || die "WRITE" 5
  else
    : > "$CAT" 2>/dev/null
  fi

  # 深睡回到当前默认模板（新装默认 enable=1），再按本机已安装的包补回内置豁免。
  if [ -f "$DS_SH" ]; then
    ( SOCFREQ_DATA_DIR="$DATA"; export SOCFREQ_DATA_DIR
      . "$DS_SH" >/dev/null 2>&1
      ds_conf_write )
  else
    printf 'enable=0\n' > "$DS_CONF.tmp" 2>/dev/null \
      && mv -f "$DS_CONF.tmp" "$DS_CONF" 2>/dev/null
  fi
  if [ -f "$DS_CONF" ] && [ -f "$ROOT/scripts/builtin_white.txt" ]; then
    pm list packages 2>/dev/null | sed 's/^package://' | tr -d '\r' | sort -u \
      > "$DATA/.rwinst" 2>/dev/null
    sed -n 's/^[[:space:]]*\([A-Za-z0-9_][A-Za-z0-9_.]*\).*/\1/p' \
      "$ROOT/scripts/builtin_white.txt" | sort -u > "$DATA/.rwnew" 2>/dev/null
    while IFS= read -r _p; do
      case "$_p" in ''|*[!A-Za-z0-9._]*) continue ;; esac
      grep -Fqx -- "$_p" "$DATA/.rwinst" 2>/dev/null || continue
      printf 'white=%s\n' "$_p" >> "$DS_CONF" 2>/dev/null
    done < "$DATA/.rwnew"
    rm -f "$DATA/.rwinst" "$DATA/.rwnew" 2>/dev/null
  fi

  rm -f "$OVR" "$DATA/ai_app_caps.conf" "$DATA/ai_app_caps_cap.conf" 2>/dev/null
  # 旧版本留下的学习样本；学习模式已移除，恢复默认时一并清掉。
  rm -f "$DATA/learn.tsv" "$DATA/learn_app.tsv" "$DATA/learn.tsv.since" \
        "$DATA/learn_meta.tsv" 2>/dev/null

  # 守护会热读配置；恢复默认不改用户的暂停/安全模式状态。
  if [ -x "$BIN" ] && daemon_is 1; then _ds_start; fi
  printf 'OK reset_all\n'
}

# 按需采样，不读取前台包名或应用清单；GPU 只认已明确为百分比的节点。
cmd_ai_snapshot() {
  [ "$#" -eq 0 ] || die "BAD_ARGS"
  printf 'telemetry_version=1\n'
  _cpu_first=$(head -n 1 /proc/stat 2>/dev/null)
  sleep 0.3
  _cpu_last=$(head -n 1 /proc/stat 2>/dev/null)
  printf '%s\n%s\n' "$_cpu_first" "$_cpu_last" | awk '
    $1 == "cpu" && NF >= 9 {
      total = 0
      for (i = 2; i <= 9; i++) { if ($i !~ /^[0-9]+$/) exit; total += $i }
      idle = $5 + $6
      if (!seen++) { a = total; b = idle; next }
      if (total > a && idle >= b && idle - b <= total - a)
        printf "cpuLoadPct=%d\n", 100 * (1 - (idle - b) / (total - a)) + 0.5
    }'
  for _node in /sys/class/kgsl/kgsl-3d0/gpu_busy_percentage /sys/kernel/ged/hal/gpu_utilization; do
    [ -r "$_node" ] || continue
    _v=$(head -n 1 "$_node" 2>/dev/null | awk '$0 ~ /^[[:space:]]*[0-9][0-9]?[0-9]?([[:space:]]*%)?[[:space:]]*$/ {print int($1)}')
    is_uint "$_v" && [ "$_v" -le 100 ] || continue
    printf 'gpuLoadPct=%s\n' "$_v"
    break
  done
  if [ -r /sys/class/power_supply/battery/capacity ]; then
    _v=$(cat /sys/class/power_supply/battery/capacity 2>/dev/null)
    is_uint "$_v" && [ "$_v" -le 100 ] && printf 'batteryPct=%s\n' "$_v"
  fi
  # 与实时指标一致的 SoC 热读数。-1 / 停止的守护不构成样本。
  _v=$(st_status 2>/dev/null | awk -F= '$1 == "temp" && $2 ~ /^[0-9]+$/ {v=$2} END { if (v != "" && v <= 125) print int(v) }')
  is_uint "$_v" && [ "$_v" -le 125 ] && printf 'temperatureC=%s\n' "$_v"
  return 0
}

# 配置指纹仅在本机比对，不上传。状态来自正在运行的守护，不用配置文件冒充。
ai_smart_token() {
  _sum=$(sha256sum "$CONF" 2>/dev/null) || return 1
  printf '%s\n' "${_sum%% *}"
}

ai_smart_status() (
  [ -s "$STATUS" ] || exit 1
  awk -F= '
    $1 ~ /^(smart_tuning_protocol|battery_bias|learn_progress|learn_rate|learning_weight|fsm_bounds|fsm_learn|strat|screen|state|handoff_pending|pid)$/ { s[$1]=$2 }
    END {
      if (s["smart_tuning_protocol"]!="2" || s["strat"]!="1" || s["screen"]!="on" ||
          s["state"]!="normal" || s["handoff_pending"]!="0" || s["pid"]!~/^[1-9][0-9]*$/) exit 1
      print "smart_tuning_protocol=2"
      print "battery_bias=" s["battery_bias"]
      print "learn_progress=" s["learn_progress"]
      print "learn_rate=" s["learn_rate"]
      print "learning_weight=" s["learning_weight"]
      print "fsm_bounds=" s["fsm_bounds"]
      print "fsm_learn=" s["fsm_learn"]
    }' "$STATUS"
)

# Legacy wire formats do not grant write permission. Pin an authorized Kin
# snapshot before staging, then revalidate it under the same lock before mv.
ai_authorize() {
  [ "$_API_LOCK_HELD" = 1 ] || die BUSY 8
  kin_capture
  [ "$kmode" = "$ai_active" ] || die AI_MODE 8
  [ "$(kin_get write_capable)" = 1 ] || die AI_INACTIVE 8
  if [ "$1" = learning ]; then
    [ "$kmode" = smart ] && [ "$(ai_smart_token)" = "$_token" ] || die AI_STALE 8
    for _entry in battery_bias:FSM_BATTERY_BIAS learn_progress:FSM_LEARN_PROGRESS learn_rate:FSM_LEARN_RATE; do
      _saved=$(conf_read "${_entry#*:}") || die AI_STALE 8
      case "$_entry:$_saved" in learn_progress:*:-1) ;; *)
        case "$_saved" in ''|*[!0-9]*|0[0-9]*) die AI_STALE 8 ;; esac
        [ "${#_saved}" -le 4 ] && [ "$_saved" -le 1000 ] || die AI_STALE 8 ;;
      esac
      printf '%s\n' "$kframe" | grep -Fxq "${_entry%%:*}=$_saved" || die AI_STALE 8
    done
  else
    [ "$(kin_get gpu_readback_fresh)" = 1 ] || die AI_GPU 8
  fi
  [ "$#" -eq 1 ] || [ "$kstamp" = "$2" ] || die AI_STALE 8
}

cmd_ai_apply() {
  [ "$#" -ge 2 ] && [ "$#" -le 4 ] || die "BAD_ARGS"
  ai_active=$(ai_live_strategy) || return $?
  [ "$ai_active" = smart ] || die "AI_MODE" 8
  _token=$(ai_smart_token) || die AI_STALE 8
  [ "${#_token}" -eq 64 ] && [ "$1" = "$_token" ] || die AI_STALE 8
  shift
  _pairs= _seen=' '
  for _item in "$@"; do
    case "$_item" in *=*:*) ;; *) die "BAD_ARGS" ;; esac
    _key=${_item%%=*}; _pair=${_item#*=}; _expected=${_pair%%:*}; _new=${_pair#*:}
    case "$_key" in
      FSM_BATTERY_BIAS|FSM_LEARN_RATE) _lo=0; _hi=1000 ;;
      FSM_LEARN_PROGRESS) _lo=-1; _hi=1000 ;;
      *) die "BAD_KEY" ;;
    esac
    case "$_seen" in *" $_key "*) die "BAD_ARGS" ;; esac
    _seen="$_seen$_key "
    for _num in "$_expected" "$_new"; do
      case "$_num" in 0[0-9]*) die RANGE ;; esac
      if [ "$_num" != -1 ]; then is_uint "$_num" || die RANGE; fi
      [ "$_num" -ge "$_lo" ] && [ "$_num" -le "$_hi" ] || die RANGE
    done
    [ "$(conf_read "$_key")" = "$_expected" ] || die "AI_STALE" 8
    if [ "$_key" = FSM_BATTERY_BIAS ]; then
      _delta=$((_new - _expected)); [ "$_delta" -ge -500 ] && [ "$_delta" -le 500 ] || die RANGE
    fi
    _pairs="$_pairs $_key=$_new"
  done
  ai_authorize learning
  # Word splitting here is restricted to fixed identifiers and validated decimal integers.
  # shellcheck disable=SC2086
  ai_commit_fixed learning $_pairs || return $?
  for _item in $_pairs; do
    [ "$(conf_read "${_item%%=*}")" = "${_item#*=}" ] || die "VERIFY" 6
  done
  printf 'OK %s\n' "$#"
}

# AI context is a bounded allowlist, not the adaptation/device dump. The root
# prefix is a trusted host fixture (like SOCFREQ_DATA_DIR), never an API argument.
AI_ROOT=${SOCFREQ_CONTEXT_ROOT:-}

ai_read_node() {
  [ -f "$1" ] && head -c 16384 "$1" 2>/dev/null
}

ai_label() {
  # Reject whole malformed labels instead of joining or leaking extra lines.
  LC_ALL=C awk 'NR == 1 { s=$0 } END {
    if (NR == 1 && length(s) <= 96 && s ~ /^[A-Za-z0-9][A-Za-z0-9 ._(),+\/-]*$/) print s
  }'
}

ai_num() {
  LC_ALL=C awk -v max="$1" 'NR == 1 && NF == 1 && $1 ~ /^[0-9]+$/ &&
    length($1) <= 10 && $1 > 0 && $1 <= max { value=$1+0 }
    END { if (NR == 1 && value) printf "%.0f\n", value }'
}

ai_policy_paths() {
  for ai_pdir in "$AI_ROOT"/sys/devices/system/cpu/cpufreq/policy*; do
    [ -d "$ai_pdir" ] || continue
    ai_id=${ai_pdir##*policy}
    case "$ai_id" in ''|*[!0-9]*|0[0-9]*) continue ;; esac
    [ "${#ai_id}" -le 3 ] && printf '%s\n' "$ai_id"
  done | LC_ALL=C sort -n
}

ai_core_count() {
  LC_ALL=C awk '
    { gsub(/,/, " "); for (i=1; i<=NF; i++) {
        if ($i !~ /^[0-9]+(-[0-9]+)?$/ || length($i) > 7) { bad=1; continue }
        n=split($i,r,"-"); first=r[1]+0; last=(n == 2 ? r[2]+0 : first)
        if (first > last || last > 511) { bad=1; continue }
        for (c=first; c<=last; c++) if (!seen[c]++) count++
    }} END { if (!bad && count) print count }'
}

# Input is the actual kernel frequency table, never scaling limits or generated
# steps. Sort and deduplicate, then take evenly spaced indices including both ends.
ai_opps() {
  LC_ALL=C awk -v div="$1" -v lo="$2" -v hi="$3" '
    { for (i=1; i<=NF; i++) {
        if ($i !~ /^[0-9]+$/ || length($i) > 10) continue
        v=int($i/div); if (v >= lo && v <= hi) print v
    }}' | LC_ALL=C sort -nu | LC_ALL=C awk '
    { a[++n]=$1 } END {
      size=(n > 12 ? 12 : n)
      for (i=0; i<size; i++) {
        j=(size == 1 ? 1 : 1+int(i*(n-1)/(size-1)))
        printf "%s%s", (i ? ":" : ""), a[j]
      }
      if (size) print ""
    }'
}

ai_cpu_context() (
  ai_n=0
  for ai_id in $(ai_policy_paths); do
    ai_dir="$AI_ROOT/sys/devices/system/cpu/cpufreq/policy$ai_id"
    ai_lo=$(ai_read_node "$ai_dir/cpuinfo_min_freq" | ai_num 20000000)
    ai_hi=$(ai_read_node "$ai_dir/cpuinfo_max_freq" | ai_num 20000000)
    [ -n "$ai_lo" ] && [ -n "$ai_hi" ] && [ "$ai_lo" -le "$ai_hi" ] || continue
    ai_cores=$(ai_read_node "$ai_dir/related_cpus" | ai_core_count)
    [ -n "$ai_cores" ] || ai_cores=$(ai_read_node "$ai_dir/affected_cpus" | ai_core_count)
    [ -n "$ai_cores" ] || continue
    ai_cap=$(ai_read_node "$ai_dir/scaling_max_freq" | ai_num 20000000)
    ai_list=$(ai_read_node "$ai_dir/scaling_available_frequencies" | ai_opps 1 "$ai_lo" "$ai_hi")
    printf 'cpu_%s=%s,%s,%s,%s,%s\n' "$ai_id" "$ai_cores" "$ai_lo" "$ai_hi" "${ai_cap:-0}" "$ai_list"
    ai_n=$((ai_n+1)); [ "$ai_n" -lt 8 ] || break
  done
  return 0
)

ai_gpu_mtk_rows() {
  # gpufreqv2 and legacy gpufreq have different separators but both give kHz.
  ai_read_node "$1" | LC_ALL=C awk '
    /^[ \t]*\[[0-9]+\][ \t]*freq[ \t]*[:=][ \t]*[0-9]+([, \t]|$)/ {
      i=$0; sub(/^.*\[/,"",i); sub(/\].*$/,"",i)
      v=$0; sub(/^[^:=]*[:=][ \t]*/,"",v); sub(/[^0-9].*$/,"",v)
      if (length(i)<=4 && length(v)<=8 && v+0>=1000 && v+0<=10000000) printf "%d %d\n", i, v
    }'
}

ai_gpu_hz_to_mhz() {
  ai_num 10000000000 | LC_ALL=C awk '$1>=1000000 { print int($1/1000000) }'
}

ai_gpu_probe() {
  ai_gpu_kind= ai_gpu_model= ai_gpu_opps= ai_gpu_max= ai_gpu_cap= ai_gpu_control=0 ai_proc_backend=0
  ai_kgsl="$AI_ROOT/sys/class/kgsl/kgsl-3d0"
  ai_limit="$AI_ROOT/proc/gpufreqv2/limit_table"
  ai_rows=$(ai_gpu_mtk_rows "$AI_ROOT/proc/gpufreqv2/stack_working_opp_table")
  if [ -f "$ai_limit" ] && [ -n "$ai_rows" ]; then
    ai_gpu_kind=mtk
    ai_gpu_control=1; ai_proc_backend=1
    # Individual DEBUG/thermal/PPM rows are not the effective limit. Only use
    # an explicitly identified current ceiling; otherwise leave cap unknown.
    ai_idx=$(ai_read_node "$ai_limit" | LC_ALL=C awk '
      tolower($0) ~ /^[ \t]*current[ _]+ceiling[ \t]*[:=][ \t]*[0-9]+[ \t]*$/ {
        sub(/^[^:=]*[:=][ \t]*/, ""); print $1+0; exit
      }')
  elif [ -d "$ai_kgsl" ]; then
    ai_gpu_kind=kgsl
    ai_gpu_model=$(ai_read_node "$ai_kgsl/gpu_model" | ai_label)
    # The KGSL hw table can contain entries missing from the devfreq table.
    ai_gpu_opps=$(ai_read_node "$ai_kgsl/gpu_available_frequencies" | ai_opps 1000000 1 10000)
    ai_dev="$ai_kgsl/devfreq"
    if [ ! -d "$ai_dev" ]; then
      for ai_d in "$AI_ROOT"/sys/class/devfreq/*kgsl-3d0; do
        [ -d "$ai_d" ] || continue
        # Trust a class alias only if it resolves under this KGSL instance.
        ai_resolved=$(readlink -f "$ai_d" 2>/dev/null)
        ai_parent=$(readlink -f "$ai_kgsl" 2>/dev/null)
        case "$ai_resolved" in "$ai_parent"/*) ai_dev=$ai_d; break ;; esac
      done
    fi
    [ -n "$ai_gpu_opps" ] || ai_gpu_opps=$(ai_read_node "$ai_dev/available_frequencies" | ai_opps 1000000 1 10000)
    [ -n "$ai_gpu_opps" ] || ai_gpu_opps=$(ai_read_node "$ai_kgsl/freq_table_mhz" | ai_opps 1 1 10000)
    ai_gpu_cap=$(ai_read_node "$ai_dev/max_freq" | ai_gpu_hz_to_mhz)
    [ -n "$ai_gpu_cap" ] || ai_gpu_cap=$(ai_read_node "$ai_kgsl/max_gpuclk" | ai_gpu_hz_to_mhz)
    [ -n "$ai_gpu_cap" ] || ai_gpu_cap=$(ai_read_node "$ai_kgsl/max_clock_mhz" | ai_num 10000)
    [ -z "$ai_gpu_cap" ] || ai_gpu_control=1
  else
    ai_ged="$AI_ROOT/sys/kernel/ged/hal/custom_upbound_gpu_freq"
    ai_rows=$(ai_gpu_mtk_rows "$AI_ROOT/proc/gpufreq/gpufreq_opp_dump")
    ai_idx=
    for ai_d in "$AI_ROOT"/sys/class/misc/mali0/device/devfreq \
        "$AI_ROOT"/sys/class/misc/mali0/device/devfreq/* \
        "$AI_ROOT"/sys/class/devfreq/*mali* "$AI_ROOT"/sys/class/devfreq/gpufreq; do
      [ -d "$ai_d" ] || continue
      ai_table=$(ai_read_node "$ai_d/available_frequencies" | ai_opps 1000000 1 10000)
      ai_freq=$(ai_read_node "$ai_d/max_freq" | ai_gpu_hz_to_mhz)
      [ -n "$ai_table$ai_freq" ] || continue
      ai_gpu_kind=mali
      case "${ai_d##*/}" in gpufreq|mtk-mali*) ai_gpu_kind=mtk ;; esac
      ai_gpu_opps=$ai_table; ai_gpu_cap=$ai_freq
      [ -z "$ai_gpu_cap" ] || ai_gpu_control=1
      break
    done
    if [ -z "$ai_gpu_kind" ] && [ -n "$ai_rows" ] && [ -f "$ai_ged" ]; then
      ai_gpu_kind=mtk
      ai_gpu_control=1; ai_proc_backend=1
      # Legacy GED is an index, not MHz; use only the table belonging to it.
      ai_idx=$(ai_read_node "$ai_ged" | LC_ALL=C awk '
        NR == 1 && NF == 1 && $1 ~ /^[0-9]+$/ && length($1) <= 4 { i=$1+0; ok=1 }
        END { if (NR == 1 && ok) print i }')
    fi
  fi
  if [ "$ai_proc_backend" -eq 1 ]; then
    ai_gpu_opps=$(printf '%s\n' "$ai_rows" | LC_ALL=C awk '{print $2}' | ai_opps 1000 1 10000)
    if [ -n "$ai_idx" ]; then
      ai_gpu_cap=$(printf '%s\n' "$ai_rows" | LC_ALL=C awk -v idx="$ai_idx" '$1 == idx {print int($2/1000); exit}')
    fi
  fi
  ai_gpu_max=${ai_gpu_opps##*:}
  # A cap without the same device's hardware table does not establish support.
  [ -n "$ai_gpu_max" ] || ai_gpu_control=0
}

ai_pct() {
  case "$1" in ''|*[!0-9]*|0[0-9]*) return 1 ;; esac
  [ "${#1}" -le 3 ] && [ "$1" -ge "$2" ] && [ "$1" -le 100 ]
}

ai_caps_valid() (
  case "$1" in *:*:*) ;; *) return 1 ;; esac
  ai_big=${1%%:*}; ai_tail=${1#*:}; ai_other=${ai_tail%%:*}; ai_gpu=${ai_tail#*:}
  { [ "$ai_big" = 0 ] || ai_pct "$ai_big" 35; } &&
  { [ "$ai_other" = 0 ] || ai_pct "$ai_other" 35; } &&
  { [ "$ai_gpu" = 0 ] || ai_pct "$ai_gpu" 30; }
)

ai_token_valid() {
  case "$1" in *[!0-9a-f]*) return 1 ;; esac
  [ "${#1}" -eq 64 ]
}

ai_strategy() {
  case "$(conf_read STRATEGY)" in
    smart) printf 'smart\n' ;;
    cap) printf 'cap\n' ;;
    *) return 1 ;;
  esac
}

ai_package_installed() (
  LC_ALL=C; export LC_ALL
  [ "${#1}" -le 255 ] && is_package "$1" || die BAD_PKG
  ai_user=$(am get-current-user 2>/dev/null) || ai_user=
  case "$ai_user" in
    ''|*[!0-9]*)
      # Older hosts only need a pm fixture; on Android never fall back to user 0.
      if [ -n "$AI_ROOT" ]; then set -- "$1"; else set -- --user current "$1"; fi ;;
    *) set -- --user "$ai_user" "$1" ;;
  esac
  ai_pm=$(pm path "$@" 2>/dev/null) || die NOT_INSTALLED 4
  printf '%s\n' "$ai_pm" | awk '/^package:\/[^[:cntrl:]]+/ {found=1} END {exit !found}' || die NOT_INSTALLED 4
)

ai_plain_path() {
  [ ! -L "$1" ] && { [ ! -e "$1" ] || [ -f "$1" ]; }
}

ai_caps_read() {
  ai_plain_path "$1" || return 1
  [ -f "$1" ] || { printf '0:0:0\n'; return; }
  LC_ALL=C awk -v p="$2=" 'index($0,p)==1 { sub(/\r$/, ""); v=substr($0,length(p)+1); n++ }
    END { if (n > 1 || (n && !length(v))) exit 1; print (n ? v : "0:0:0") }' "$1"
}

ai_app_state() {
  ai_pkg=$1
  ai_state_strategy=$2
  case "$2" in cap) ai_file="$DATA/ai_app_caps_cap.conf" ;; *) ai_file=$AI_CAPS_FILE ;; esac
  ai_category=other
  if [ -f "$LIST" ] && LC_ALL=C awk -v p="$ai_pkg" '
      { gsub(/^[[:space:]]+|[[:space:]]+$/, ""); if ($0 == p) found=1 }
      END {exit !found}' "$LIST"; then
    ai_category=game
  else
    ai_cat=$CAT
    [ -f "$ai_cat" ] || ai_cat=$CAT_DEFAULT
    if [ -f "$ai_cat" ]; then
      ai_category=$(LC_ALL=C awk -v p="$ai_pkg" '
        function clean(s) {gsub(/^[[:space:]]+|[[:space:]]+$/, "", s); return s}
        {i=index($0,"="); k=tolower(clean(substr($0,1,i-1)))
          if (i && k ~ /^(video|social|reading|news|audio|tool)$/ && clean(substr($0,i+1)) == p) {
            # v2 app context deliberately exposes only its historical vocabulary;
            # news/audio remain "other" until a future protocol owns new keys.
            if (k == "news" || k == "audio") print "other"; else print k
            exit}}' "$ai_cat")
      ai_category=${ai_category:-other}
    fi
  fi
  ai_manual=
  if [ -f "$MODES" ]; then
    ai_manual=$(LC_ALL=C awk -v p="$ai_pkg" '
      function clean(s) {gsub(/^[[:space:]]+|[[:space:]]+$/, "", s); return s}
      function pct(s) {return s ~ /^[0-9]+$/ && s+0 >= 1 && s+0 <= 100}
      function valid(s, a,b,n) {
        n=split(s,a,":"); if (n>2 || (n==2 && a[2]!="" && !pct(a[2]))) return 0
        if (index(a[1],"/")) return split(a[1],b,"/")==2 && pct(b[1]) && pct(b[2])
        if (a[1]=="") return n==2 && a[2]!=""
        return pct(a[1])
      }
      {i=index($0,"="); if (!i || clean(substr($0,1,i-1)) != p) next
       v=substr($0,i+1); sub(/#.*/, "",v); v=clean(v)
       gsub(/[ \t]*\/[ \t]*/, "/", v); gsub(/[ \t]*:[ \t]*/, ":", v)
       if (v=="") next
       raw=v
       if (tolower(v) ~ /^(full|keep|soff)$/) mode=tolower(v)
       else if (valid(v)) mode=v
      }
      END { print (mode != "" ? mode : raw) }' "$MODES") || die READ 4
  fi
  case "$ai_manual" in
    '') ai_mode=default ;;
    full|keep|soff) ai_mode=$ai_manual ;;
    *) ai_mode=custom ;;
  esac
  ai_caps=$(ai_caps_read "$ai_file" "$ai_pkg") && ai_caps_valid "$ai_caps" || die AI_CAPS 5
  # Only the hash leaves this function. Length-tag the opaque manual value so
  # even hand-edited input never changes the interpretation of adjacent fields.
  ai_digest=$(printf '%s\n' "$ai_state_strategy" "$ai_pkg" "$ai_category" "${#ai_manual}:$ai_manual" "$ai_caps" | sha256sum 2>/dev/null) || ai_digest=
  ai_token=${ai_digest%% *}
  ai_token_valid "$ai_token" || ai_token=
}

# A fixture must never vouch for the installed data, even through a path alias.
ai_fixture_ok() (
  [ -n "$AI_ROOT" ] && [ -d "$AI_ROOT" ] && [ -d "$DATA" ] || exit 1
  real=$(readlink -f "$DATA") || exit 1
  case "$real" in ''|/data/adb/soc_freqcap|/data/adb/soc_freqcap/*) exit 1 ;; esac
  [ ! "$DATA" -ef /data/adb/soc_freqcap ]
)

# Check the actual running executable and status, not just the file shown in the UI.
ai_live_strategy() {
  ai_live_conf=$(ai_strategy) || die AI_MODE 8
  if [ -n "$AI_ROOT" ]; then
    ai_fixture_ok || die AI_INACTIVE 8
    ai_live_mode=${SOCFREQ_CONTEXT_FIXTURE_MODE:-$ai_live_conf}
  else
    [ ! -e "$PAUSE" ] && [ ! -e "$SAFEMODE" ] && ! module_disabled || die AI_INACTIVE 8
    [ "$("$BIN" ai-context-version 2>/dev/null)" = 2 ] || die AI_UPGRADE 8
    ai_live_mode=$("$BIN" ai-active-mode 2>/dev/null) || die AI_INACTIVE 8
  fi
  [ "$ai_live_mode" = "$ai_live_conf" ] || die AI_MODE 8
  printf '%s\n' "$ai_live_mode"
}

# Core indexes the first existing assignment; trust only canonical manual integers.
# Legacy defaults apply when the key was not set. Inactive AI values are never returned as current.
ai_cap_values() (
  ai_manual_v=$(LC_ALL=C awk -v wanted="$1" '
    {l=$0; sub(/^[[:space:]]+/,"",l); i=index(l,"="); if(i && substr(l,1,i-1)==wanted) {print substr(l,i+1); exit} }' "$CONF")
  if [ -z "$ai_manual_v" ]; then
    case "$1" in CPU_PCT_BIG) ai_manual_v=45 ;; GPU_PCT) ai_manual_v=36 ;; *) ai_manual_v=51 ;; esac
  fi
  ai_manual_v=$(printf '%s\n' "$ai_manual_v" | LC_ALL=C awk '$0 ~ /^[ \t]*[0-9]+([ \t]*#.*)?[ \t]*$/ { print int($1) }')
  ai_pct "$ai_manual_v" 1 || return 1
  ai_value_scoped=$(conf_read "AI_CAP_$1")
  ai_effective=$ai_manual_v
  if [ "${ai_value_scoped%%:*}" = "$ai_manual_v" ] && ai_pct "${ai_value_scoped#*:}" "$2"; then ai_effective=${ai_value_scoped#*:}; fi
  printf '%s:%s\n' "$ai_manual_v" "$ai_effective"
)

cmd_ai_context() (
  LC_ALL=C; export LC_ALL
  [ "$#" -le 1 ] || die BAD_ARGS
  ai_active=$(ai_live_strategy) || exit $?
  if [ "$#" -eq 1 ]; then
    ai_package_installed "$1" || exit $?
    ai_app_state "$1" "$ai_active"
  fi
  printf 'context_version=2\nstrategy=%s\n' "$ai_active"
  if [ "$ai_active" = smart ] && [ "$#" -eq 0 ]; then
    ai_smart_status || :
    printf 'smart_token=%s\n' "$(ai_smart_token)"
  fi
  if [ "$ai_active" = cap ]; then
    for ai_k in CPU_PCT_BIG CPU_PCT_MID2 CPU_PCT_MID CPU_PCT_LITTLE GPU_PCT; do
      ai_range=35; [ "$ai_k" != GPU_PCT ] || ai_range=30
      ai_v=$(ai_cap_values "$ai_k" "$ai_range") || continue
      printf 'active_%s=%s\n' "$ai_k" "${ai_v#*:}"
    done
  fi
  ai_model=$(getprop ro.product.model 2>/dev/null | ai_label)
  ai_soc=$(getprop ro.soc.model 2>/dev/null | ai_label)
  [ -n "$ai_soc" ] || ai_soc=$(getprop ro.board.platform 2>/dev/null | ai_label)
  ai_sdk=$(getprop ro.build.version.sdk 2>/dev/null | ai_num 1000)
  ai_ram=$(ai_read_node "$AI_ROOT/proc/meminfo" | awk '
    $1=="MemTotal:" && $2 ~ /^[0-9]+$/ && $3=="kB" && NF==3 && $2>=1024 && $2<=1073741824 {printf "%d\n",int($2/1024); exit}')
  [ -z "$ai_model" ] || printf 'device_model=%s\n' "$ai_model"
  [ -z "$ai_soc" ] || printf 'device_soc=%s\n' "$ai_soc"
  [ -z "$ai_sdk" ] || printf 'android_sdk=%s\n' "$ai_sdk"
  [ -z "$ai_ram" ] || printf 'ram_mib=%s\n' "$ai_ram"
  ai_cpu_context
  ai_gpu_probe
  [ -z "$ai_gpu_kind" ] || printf 'gpu_kind=%s\n' "$ai_gpu_kind"
  [ "$ai_gpu_control" -ne 1 ] || printf 'gpu_tunable=1\n'
  [ -z "$ai_gpu_model" ] || printf 'gpu_model=%s\n' "$ai_gpu_model"
  [ -z "$ai_gpu_max" ] || printf 'gpu_max_mhz=%s\n' "$ai_gpu_max"
  [ -z "$ai_gpu_cap" ] || printf 'gpu_cap_mhz=%s\n' "$ai_gpu_cap"
  [ -z "$ai_gpu_opps" ] || printf 'gpu_opps_mhz=%s\n' "$ai_gpu_opps"
  if [ "$#" -eq 1 ]; then
    printf 'app_package=%s\napp_category=%s\napp_mode=%s\napp_caps=%s\n' "$ai_pkg" "$ai_category" "$ai_mode" "$ai_caps"
    [ -z "$ai_token" ] || printf 'app_state_token=%s\n' "$ai_token"
  fi
)

# Use a unique private sibling and never open the destination for writing.
# Retain blank lines, CRLF and an unterminated unrelated final line where possible.
ai_caps_commit() (
  ai_dst=$1; ai_key=$2; ai_new=$3
  [ ! -L "$DATA" ] && ai_plain_path "$ai_dst" || die WRITE 5
  ai_src=/dev/null; ai_lf=1
  if [ -f "$ai_dst" ]; then
    ai_src=$ai_dst
    ai_lf=$(tail -c 1 "$ai_src" | od -An -tu1 | tr -d '[:space:]')
    if [ -z "$ai_lf" ] || [ "$ai_lf" = 10 ]; then ai_lf=1; else ai_lf=0; fi
  elif [ "$ai_new" = 0:0:0 ]; then
    return 0
  fi
  umask 077
  ai_tmp=$(mktemp "$DATA/.ai-app-caps.XXXXXX") || die WRITE 5
  trap 'rm -f -- "$ai_tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  LC_ALL=C awk -v prefix="$ai_key=" -v cap="$ai_new" -v lf="$ai_lf" '
    function keep(s) { if (kept) print prev; prev=s; pos=NR; kept=1 }
    index($0,prefix)==1 { found=1; if (cap != "0:0:0") keep(prefix cap ($0 ~ /\r$/ ? "\r" : "")); next }
    { keep($0) }
    END {
      append=(!found && cap != "0:0:0")
      if (kept) printf "%s%s",prev,(pos < NR || lf || append ? "\n" : "")
      if (append) print prefix cap
    }' "$ai_src" > "$ai_tmp" || die WRITE 5
  if [ "$ai_src" = "$ai_dst" ] && cmp -s "$ai_src" "$ai_tmp"; then return 0; fi
  [ "$(wc -c < "$ai_tmp")" -le 262144 ] || die WRITE 5
  ai_authorize gpu "$kstamp"
  ai_plain_path "$ai_dst" && mv -fT -- "$ai_tmp" "$ai_dst" || die WRITE 5
)

cmd_ai_app_apply() {
  [ "$#" -eq 4 ] || die BAD_ARGS
  case "$2" in smart|cap) ;; *) die BAD_ARGS ;; esac
  ai_active=$(ai_live_strategy) || return $?
  [ "$ai_active" = "$2" ] || die AI_MODE 8
  ai_token_valid "$3" || die BAD_ARGS
  ai_caps_valid "$4" || die RANGE
  ai_package_installed "$1" || return $?
  ai_app_state "$1" "$2"
  [ "$ai_token" = "$3" ] || die AI_STALE 8
  case "$ai_category:$ai_mode" in game:*|*:full|*:keep|*:soff) die AI_POLICY 8 ;; esac
  # The legacy triple carries the two CPU fields only as CAS witnesses.
  [ "${4%:*}" = "${ai_caps%:*}" ] || die AI_CPU 8
  ai_authorize gpu
  ai_app_state "$1" "$2"
  [ "$ai_token" = "$3" ] || die AI_STALE 8
  ai_caps_commit "$ai_file" "$ai_pkg" "$4" || return $?
  [ "$(ai_caps_read "$ai_file" "$ai_pkg")" = "$4" ] || die VERIFY 6
  printf 'OK %s=%s\n' "$ai_pkg" "$4"
}

# Internal keys are deliberately absent from the general conf_set allowlist.
# Write the mode-scoped plan in one same-directory rename; cfg stamp observes it.
ai_commit_fixed() (
  operation=$1; shift
  umask 077
  tmp=$(mktemp "$DATA/.ai-fixed.XXXXXX") || die WRITE 5
  trap 'rm -f -- "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  LC_ALL=C awk -v pairs="$*" '
    BEGIN { n=split(pairs,a," "); for(i=1;i<=n;i++){ q=index(a[i],"="); k[i]=substr(a[i],1,q-1); if(q) val[k[i]]=a[i] } }
    {line=$0; sub(/^[ \t]+/,"",line); j=index(line,"="); field=substr(line,1,j-1)
      if(j && field in val){if(!seen[field]++) print val[field]; next} print }
    END {for(i=1;i<=n;i++) if((k[i] in val)&&!seen[k[i]]) print val[k[i]]}' "$CONF" > "$tmp" || die WRITE 5
  [ "$(wc -c < "$tmp")" -le 262144 ] || die WRITE 5
  ai_authorize "$operation" "$kstamp"
  ai_plain_path "$CONF" && mv -fT -- "$tmp" "$CONF" || die WRITE 5
)

cmd_ai_cap_apply() {
  [ "$#" -ge 1 ] && [ "$#" -le 5 ] || die BAD_ARGS
  ai_active=$(ai_live_strategy) || return $?
  [ "$ai_active" = cap ] || die AI_MODE 8
  [ ! -L "$DATA" ] && ai_plain_path "$CONF" || die WRITE 5
  for ai_item in "$@"; do
    case "$ai_item" in
      GPU_PCT=*:*) ;;
      CPU_PCT_BIG=*|CPU_PCT_MID2=*|CPU_PCT_MID=*|CPU_PCT_LITTLE=*) die AI_CPU 8 ;;
      *=*:*) die BAD_KEY ;;
      *) die BAD_ARGS ;;
    esac
  done
  [ "$#" -eq 1 ] || die BAD_ARGS
  ai_pair=${1#*=}; ai_expected=${ai_pair%%:*}; ai_new=${ai_pair#*:}
  ai_pct "$ai_new" 30 && ai_pct "$ai_expected" 1 || die RANGE
  ai_authorize gpu
  ai_old=$(ai_cap_values GPU_PCT 30) || die AI_STALE 8
  [ "${ai_old#*:}" = "$ai_expected" ] || die AI_STALE 8
  ai_value=${ai_old%%:*}:$ai_new
  ai_commit_fixed gpu "AI_CAP_GPU_PCT=$ai_value" || return $?
  [ "$(conf_read AI_CAP_GPU_PCT)" = "$ai_value" ] || die VERIFY 6
  printf 'OK %s\n' "$#"
}

# 线程规则独立保存，不随普通配置导入或自动启用。解析、核号检查和分区共用守护实现。
thread_rules() {
  local dest="$DATA/thread_rules.conf" src=/dev/null hash tmp item
  [ -d "$DATA" ] && [ ! -L "$DATA" ] && [ ! -L "$dest" ] && [ -x "$BIN" ] || die RULES 4
  if [ -e "$dest" ]; then
    [ -f "$dest" ] && [ "$(stat -c %h "$dest")" = 1 ] && [ "$(stat -c %s "$dest")" -le 98304 ] || die RULES 4
    src=$dest
  fi
  hash=$(sha256sum <"$src") || die READ 4
  hash=${hash%% *}
  [ "${#hash}" = 64 ] || die READ 4
  if [ "$1" = thread_rules_get ]; then
    [ "$#" = 1 ] || die BAD_ARGS
    "$BIN" thread-rules-check <"$src" || die RULES 4
    printf 'stamp=%s\n' "$hash"
    return
  fi
  [ "$#" -ge 2 ] && [ "$#" -le 130 ] || die BAD_ARGS
  [ "$2" = "$hash" ] || die STALE 8
  shift 2
  for item in "$@"; do
    case "$item" in ''|*[!a-zA-Z0-9_.,:\|\-]*) die BAD_ARGS ;; esac
  done
  umask 077
  tmp=$(mktemp "$DATA/.thread_rules.XXXXXX") || die WRITE 5
  if { for item in "$@"; do printf '%s\n' "$item" || break; done; } >"$tmp" &&
     [ "$(wc -l <"$tmp")" = "$#" ] && chmod 0600 "$tmp" &&
     "$BIN" thread-rules-check <"$tmp" >/dev/null &&
     [ ! -L "$dest" ] && mv -fT -- "$tmp" "$dest"; then
    printf 'OK %s\n' "$#"
  else
    rm -f "$tmp"; die RULES 5
  fi
}

# 内置线程方案配置文件：独立于自定义应用规则，按真实簇分区保存并热加载。
thread_profile() {
  local dest="$DATA/thread_profile.conf" default="$ROOT/scripts/thread_profile.conf"
  local src hash tmp data builtin
  [ -d "$DATA" ] && [ ! -L "$DATA" ] && [ ! -L "$dest" ] && [ -x "$BIN" ] || die PROFILE 4
  builtin=1
  if [ -e "$dest" ]; then
    [ -f "$dest" ] && [ "$(stat -c %h "$dest")" = 1 ] && [ "$(stat -c %s "$dest")" -le 32768 ] || die PROFILE 4
    src=$dest; builtin=0
  else
    src=$default
    [ -f "$src" ] && [ ! -L "$src" ] || die PROFILE 4
  fi
  hash=$(sha256sum <"$src") || die READ 4
  hash=${hash%% *}
  [ "${#hash}" = 64 ] || die READ 4
  if [ "$1" = thread_profile_get ]; then
    [ "$#" = 1 ] || die BAD_ARGS
    "$BIN" thread-profile-check <"$src" >/dev/null || die PROFILE 4
    printf 'stamp=%s\nbuiltin=%s\ntext64=' "$hash" "$builtin"
    base64 "$src" | tr -d '\n'
    printf '\n'
    return
  fi
  if [ "$1" = thread_profile_reset ]; then
    [ "$#" = 2 ] && [ "$2" = "$hash" ] || die STALE 8
    [ ! -e "$dest" ] || rm -f "$dest" || die WRITE 5
    printf 'OK\n'
    return
  fi
  [ "$#" -ge 3 ] && [ "$2" = "$hash" ] || die STALE 8
  shift 2
  for data in "$@"; do
    case "$data" in ''|*[!A-Za-z0-9+/=]*) die BAD_ARGS ;; esac
  done
  umask 077
  tmp=$(mktemp "$DATA/.thread_profile.XXXXXX") || die WRITE 5
  if { for data in "$@"; do printf '%s' "$data" || break; done; } | base64 -d >"$tmp" &&
     [ -f "$tmp" ] && [ "$(stat -c %s "$tmp")" -le 32768 ] && chmod 0600 "$tmp" &&
     "$BIN" thread-profile-check <"$tmp" >/dev/null &&
     [ ! -L "$dest" ] && mv -fT -- "$tmp" "$dest"; then
    printf 'OK\n'
  else
    rm -f "$tmp"; die PROFILE 5
  fi
}

# Kin and all AI mutations share the same authorization and lock checks.
case "${1:-}" in
  kin_context|kin_prepare|kin_apply|ai_apply|ai_app_apply|ai_cap_apply)
    [ -f "$CONF" ] || die NO_CONF 4
    [ ! -L "$DATA" ] && ai_plain_path "$CONF" && [ ! -L "$WRITE_LOCK" ] &&
      [ ! -L "$WRITE_LOCK/pid" ] || die WRITE 5
    [ -z "$AI_ROOT" ] || ai_fixture_ok || die AI_INACTIVE 8
    . "$ROOT/scripts/kin_strategy.sh" || die KIN_UNAVAILABLE 4 ;;
  ai_domain_get|ai_domain_apply)
    [ -f "$CONF" ] || die NO_CONF 4
    [ ! -L "$DATA" ] && ai_plain_path "$CONF" && [ ! -L "$WRITE_LOCK" ] &&
      [ ! -L "$WRITE_LOCK/pid" ] || die WRITE 5
    [ -z "$AI_ROOT" ] || ai_fixture_ok || die AI_INACTIVE 8
    . "$ROOT/scripts/ai_domain.sh" || die DOMAIN_UNAVAILABLE 4 ;;
  fas_games) [ ! -L "$DATA" ] || die BAD_EXCLUDED ;;
  fas_game)
    [ -d "$DATA" ] && [ ! -L "$DATA" ] && [ ! -L "$WRITE_LOCK" ] &&
      [ ! -L "$WRITE_LOCK/pid" ] || die WRITE 5 ;;
esac
# 所有会改配置/名单/系统状态的入口共用一把锁，覆盖整个读改写过程。
case "${1:-}" in
  thread_profile_get|thread_profile_set|thread_profile_reset|thread_rules_get|thread_rules_set|conf_sync|conf_set|conf_set_many|conf_import_many|ai_apply|ai_app_apply|ai_cap_apply|ai_domain_apply|kin_apply|preset_apply|games_add|games_del|fas_game|\
  modes_set|modes_del|cat_set|cat_set_many|cat_move|app_scene_set|reset_all|pkg|ovr_clear|ds_set|\
  ds_white_add|ds_white_del|ds_seed_builtin|start|stop|restart|pause|resume|safemode_off|reconcile_owner|recover_stalled|scene_recover)
    api_write_lock ;;
esac

if [ -e "$SCENE_TX" ] || [ -L "$SCENE_TX" ]; then
  case "${1:-}" in
    stop|pause) ;;
    *) [ "$_API_LOCK_HELD" = 1 ] || api_write_lock
       if [ -e "$SCENE_TX" ]; then scene_restore || die RECOVERY 5; fi ;;
  esac
fi
_r4_explicit=0
case "${1:-}" in
  thread_profile_get|thread_profile_set|thread_profile_reset) thread_profile "$@" ;;
  thread_rules_get|thread_rules_set) thread_rules "$@" ;;
  ping)       cmd_ping ;;
  status)     st_status ;;
  log)        st_log "${2:-}" ;;
  logs)       shift; cmd_logs "$@" ;;
  log_export) cmd_log_export ;;
  about)      st_about ;;
  conf_get|conf_sync) cfg_get ;;
  conf_export) cfg_get export ;;
  conf_keys)
    for _k in $KEYS $SCENE_KEYS; do printf '%s\n' "$_k"; done ;;
  conf_set)
    case "${2:-}" in
      CPUMAX_RANDOM_EVIDENCE|SCENE_*|GPU_BOOST_OFF|BIG_OFFLINE|BIG_MIN|KERNEL_TUNE|KT_CPUSET|LIMITER|THREAD_ALLOC|THREAD_ALLOC_GAME|FAS_OBSERVE)
        [ "$#" -eq 3 ] || die BAD_ARGS
        cmd_conf_set_many "$2=$3" >/dev/null && printf 'OK %s=%s\n' "$2" "$3" ;;
      FAS_*|THREAD_*) [ "$#" -eq 3 ] || die BAD_ARGS; cfg_set "$2" "$3" ;;
      CPU_PCT_BIG|CPU_PCT_MID2|CPU_PCT_MID|CPU_PCT_LITTLE|GPU_PCT)
        _single_cap=1 cmd_conf_set_many "$2=${3:-}" >/dev/null && printf 'OK %s=%s\n' "$2" "${3:-}" ;;
      *) cfg_set "${2:-}" "${3:-}" ;;
    esac ;;
  conf_set_many) shift; cmd_conf_set_many "$@" ;;
  kin_context) shift; cmd_kin_context "$@" ;;
  kin_prepare) shift; cmd_kin_prepare "$@" ;;
  kin_apply) shift; cmd_kin_apply "$@" ;;
  ai_snapshot) shift; cmd_ai_snapshot "$@" ;;
  ai_apply) shift; cmd_ai_apply "$@" ;;
  ai_context) shift; cmd_ai_context "$@" ;;
  ai_mode) [ "$#" -eq 1 ] || die BAD_ARGS; ai_live_strategy ;;
  ai_app_apply) shift; cmd_ai_app_apply "$@" ;;
  ai_cap_apply) shift; cmd_ai_cap_apply "$@" ;;
  ai_domain_get) shift; cmd_ai_domain_get "$@" ;;
  ai_domain_apply) shift; cmd_ai_domain_apply "$@" ;;
  conf_import_many) shift; cmd_conf_import_many "$@" ;;
  fas_games|fas_game) cmd_fas "$@" ;;
  # 默认只列"这台机上真装了的"。要用全量预设名单时传 all。
  games_list) [ "${2:-}" = all ] && list_all || list_installed ;;
  games_suggest) games_suggest ;;
  games_add)  list_add "${2:-}" ;;
  games_del)  list_del "${2:-}" ;;
  modes_list) modes_list ;;
  apps_list)  apps_list "${2:-}" ;;
  mode_apps)  mode_apps "${2:-}" ;;
  builtin_white) builtin_white ;;
  builtin_labels) builtin_labels ;;
  labels)     shift; cmd_labels "$@" ;;
  modes_set)  modes_set "${2:-}" "${3:-}" ;;
  modes_del)  modes_del "${2:-}" ;;
  cat_get)    cat_get ;;
  cat_set)    cat_set "${2:-}" "${3:-}" "${4:-}" ;;
  cat_set_many) shift; cat_set_many "$@" ;;
  cat_move)   cat_move "${2:-}" "${3:-}" ;;
  app_scene_set) shift; app_scene_set "$@" ;;
  cores)      [ -f "$BIN" ] && "$BIN" cores ;;
  icon)       cmd_icon "${2:-}" ;;
  icons)      shift; cmd_icons "$@" ;;
  reset_all)  cmd_reset_all ;;
  pkg)        cmd_pkg ;;
  pkg_dir)    cmd_pkg_dir ;;
  ovr_show)   cmd_ovr_show ;;
  ovr_clear)  cmd_ovr_clear ;;
  preset_get)   preset_get ;;
  preset_apply) preset_apply "${2:-}" ;;
  ds_get)     cmd_ds_get ;;
  safemode_off) cmd_safemode_off ;;
  ds_state)   cmd_ds_state ;;
  ds_set)     cmd_ds_set "${2:-}" "${3:-}" ;;
  ds_white_add) cmd_ds_white_add "${2:-}" ;;
  ds_seed_builtin) cmd_ds_seed_builtin ;;
  ds_white_del) cmd_ds_white_del "${2:-}" ;;
  start)      cmd_start ;;
  stop)       cmd_stop ;;
  scene_recover) printf 'OK recovered\n' ;;
  recover_stalled) cmd_recover_stalled "${2:-}" ;;
  reconcile_owner) cmd_reconcile_owner "${2:-}" ;;
  restart)    cmd_restart ;;
  pause)      cmd_pause ;;
  resume)     cmd_resume ;;
  *)          echo "E/UNKNOWN" >&2; exit 9 ;;
esac
_api_rc=$?
if [ "$_API_LOCK_HELD" = "1" ]; then api_write_unlock; fi
exit "$_api_rc"
