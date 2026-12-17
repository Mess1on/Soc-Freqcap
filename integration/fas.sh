FAS_FILE="$DATA/fas_excluded.txt"
FAS_TUNE_KEYS='FAS_MARGIN_60_X10 FAS_TARGET_PM FAS_CORRECT FAS_LOW_FPS FAS_OBSERVE FAS_TARGET_FPS'
TUNE_AWK='
  function tune_rule(k,a,b,d) { tune_min[k]=a; tune_max[k]=b; tune_default[k]=d }
  BEGIN {
    tune_rule("FAS_MARGIN_60_X10", 0, 30, 10)
    tune_rule("FAS_TARGET_PM", -50, 10, 0)
    tune_rule("FAS_CORRECT", 0, 1, 1)
    tune_rule("FAS_LOW_FPS", 0, 240, 0)
    tune_rule("FAS_TARGET_FPS", 0, 240, 0)
    tune_rule("FAS_OBSERVE", 0, 1, 0)
  }
  function tune_valid(k,v) {
    return (k in tune_default) && v ~ /^(0|-?[1-9][0-9]?[0-9]?)$/ && v+0 >= tune_min[k] && v+0 <= tune_max[k] && (k!="FAS_LOW_FPS" || v==0 || v+0>=5) && (k!="FAS_TARGET_FPS" || v==0 || v+0>=24)
  }'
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
      if (k=="fas_tune_api") { tune_count++; tune_v2=($0 ~ /^fas_tune_api=[23]$/); next }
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
