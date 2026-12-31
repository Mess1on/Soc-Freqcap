#!/system/bin/sh
# Soc智能限频 · 安装脚本

SKIPUNZIP=0

# ui_print 由管理器提供；缺失时退化为 echo，避免调用报错淹没安装输出。
command -v ui_print >/dev/null 2>&1 || ui_print() { echo "$@"; }

conflict_found() {
  local name="$1"
  if [ -d "/data/adb/modules/$name" ] || [ -d "/data/adb/modules_update/$name" ]; then
    # 输出不带前缀标记，标记由管理器统一添加。
    ui_print "  检测到 $name"
    return 0
  fi
  return 1
}

ui_print " "
ui_print "━━━━━━━━━━━━━━━━━━━━"
ui_print "  冲突检测"
ui_print "━━━━━━━━━━━━━━━━━━━━"
CONFLICT=0
for M in Scene_Config_replace Scene5 modules_thermal scene; do
  conflict_found "$M" && {
    ui_print "  请核对其他调度模块是否也在控制 GPU 上限，避免冲突"
    CONFLICT=1
  }
done

# 第三方调度框架的总开关记录在应用私有配置里，模块目录改名也查不到，需单独检测
SCENE_PREFS="/data/data/com.omarea.vtools/shared_prefs/global.xml"
if [ -f "$SCENE_PREFS" ] && grep -q '"dynamic_control" value="true"' "$SCENE_PREFS" 2>/dev/null; then
  ui_print "  第三方调度总开关处于开启状态"
  CONFLICT=1
fi

[ "$CONFLICT" = "0" ] && ui_print "  未检测到冲突"
ui_print " "

# 环境自检
if [ ! -d /sys/devices/system/cpu/cpufreq ]; then
  ui_print "  未找到 cpufreq 目录，本机内核不支持 CPU 限频"
  abort
fi
if ! ls /sys/devices/system/cpu/cpufreq/policy*/cpuinfo_max_freq >/dev/null 2>&1; then
  ui_print "  未找到任何 policy，本机内核不支持 CPU 限频"
  abort
fi

# Validate the payload before touching configuration or installing the APK.
for _journal in /data/adb/soc_freqcap/.reset.pending /data/adb/soc_freqcap/.scene.pending; do
  [ ! -e "$_journal" ] && [ ! -L "$_journal" ] || abort '有待恢复的配置事务，请先用原版本完成恢复'
done
[ -s "$MODPATH/soc_freqcap.apk" ] && [ -s "$MODPATH/scripts/install_app.sh" ] && [ -s "$MODPATH/socfreqd" ] || abort '缺少配套 App 或守护，请重新下载完整 ZIP'
[ -s "$MODPATH/payload.sha256" ] && (cd "$MODPATH" && sha256sum -c payload.sha256 >/dev/null 2>&1) || abort '模块文件校验失败，请勿解压或用源码 ZIP 刷入'
case "$(getprop ro.build.version.sdk 2>/dev/null)" in
  ''|*[!0-9]*) ;;
  *) [ "$(getprop ro.build.version.sdk)" -ge 29 ] || abort '需要 Android 10 或更新系统' ;;
esac
set_perm "$MODPATH/socfreqd" 0 0 0755
[ "$("$MODPATH/socfreqd" version 2>/dev/null)" = 'socfreqd R1.0.1 Next' ] || abort 'ARM64 守护无法启动；原有配置未变更'
for _root in /data/adb/modules /data/adb/ap/modules /data/adb/ksu/modules /data/adb/modules_update /data/adb/ap/modules_update; do
  _ktu=$_root/powerd_freqcap
  if [ -d "$_ktu" ] && [ ! -f "$_ktu/disable" ] && [ ! -f "$_ktu/remove" ]; then
    abort '请先在管理器停用 KTU 动态智能限频，再安装本模块，避免两套守护同时写频率'
  fi
done
ui_print '  配套 App R1.0.1 Next · CPU/GPU 超限下压 · 受控热更新可用，管理器刷入按提示重启'
# 提示
MODEL="$(getprop ro.product.model 2>/dev/null)"
. "$MODPATH/scripts/soc_preset.sh"
# Old live owners retain their journals. Require a different kernel boot
# before the new service may take ownership, including a paused upgrade.
_sf_defer=0
for _dir in /data/adb/soc_freqcap /data/adb/soc_freqcap/run /dev/soc_freqcap; do
  [ ! -L "$_dir" ] || abort '运行目录为异常链接，未变更原有配置'
done
for _dir in /data/adb/soc_freqcap/run /dev/soc_freqcap; do
  for _name in $sfc_legacy_names; do
    _item="$_dir/$_name"
    if [ -e "$_item" ] || [ -L "$_item" ]; then
      [ -f "$_item" ] && [ ! -L "$_item" ] || abort '旧版记录类型异常，未变更原有配置'
      _sf_defer=1
    fi
  done
done
if [ "$_sf_defer" = 1 ]; then
  _bid=$(sfc_boot_uuid) || abort '无法识别本次系统启动，未变更原有配置'
  _ticket=$(mktemp "$MODPATH/.upgrade.XXXXXX") || abort '不能暂存升级标记'
  [ ! -L "$MODPATH/.sfc-upgrade-boot" ] && [ ! -d "$MODPATH/.sfc-upgrade-boot" ] &&
    printf '%s\n' "$_bid" >"$_ticket" && mv -f "$_ticket" "$MODPATH/.sfc-upgrade-boot" || abort '无法保存升级标记'
  unset MODULE_HOT_INSTALL_REQUEST MODULE_HOT_RUN_SCRIPT
  ui_print '  检测到旧版运行记录，允许覆盖。刷完请正常重启手机，新版将在重启后接管。'
fi
SOC="$(soc_detect)"
SOC="${SOC:-$(getprop ro.board.platform 2>/dev/null)}"

ui_print "━━━━━━━━━━━━━━━━━━━━"
ui_print "  Soc智能限频"
ui_print "  $MODEL · $SOC"
ui_print "━━━━━━━━━━━━━━━━━━━━"
ui_print ""
ui_print "  日用：CPU/GPU 超限才下压；低于目标不抬高，CPU Min、WALT 由系统管理"
ui_print "  游戏：检测到前台游戏自动放开并交还系统调度"
ui_print ""
ui_print "  配置：/data/adb/soc_freqcap/socfreq.conf"
ui_print "  名单：/data/adb/soc_freqcap/games.txt"
ui_print "  日志：/data/adb/soc_freqcap/socfreqd.log"
ui_print "  应用 → 休眠：深睡开关统一管理 Doze 与频率上限。新装自动选档，升级保留原选择。"
ui_print "  （都在模块目录之外，升级模块不会覆盖你的改动）"
ui_print ""
ui_print "  请在模块管理器中安装并重启，勿与其他限频守护同时运行"
ui_print "━━━━━━━━━━━━━━━━━━━━"
ui_print " "

# 权限
set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/socfreqd"       0 0 0755
[ ! -f "$MODPATH/scripts/ai_workload.sh" ] || set_perm "$MODPATH/scripts/ai_workload.sh" 0 0 0755
set_perm "$MODPATH/service.sh"     0 0 0755
set_perm "$MODPATH/action.sh"      0 0 0755
set_perm "$MODPATH/post-fs-data.sh" 0 0 0755
set_perm "$MODPATH/uninstall.sh"   0 0 0755
set_perm "$MODPATH/scripts/deep_sleep.sh" 0 0 0755
set_perm "$MODPATH/scripts/hotinstall.sh" 0 0 0755
set_perm "$MODPATH/tools/fix_metamodule.sh" 0 0 0755
set_perm "$MODPATH/tools/safemode.sh"       0 0 0755
set_perm "$MODPATH/tools/collect_crash.sh"  0 0 0755

# 配置文件用户可写，方便自己改
set_perm "$MODPATH/socfreq.conf" 0 0 0644
set_perm "$MODPATH/games.txt"    0 0 0644

# 后端 api.sh 放在模块根目录，供原生 App 和管理器菜单调用。
set_perm "$MODPATH/api.sh" 0 0 0755
# 升级时清理旧 WebUI，避免管理器显示失效的页面入口。
rm -rf "$MODPATH/webroot" 2>/dev/null

# 名单统一成 LF：CRLF 行尾的 \r 会让 api.sh 的 grep -x 整行比对全部失配且不报错。
if [ -f "$MODPATH/games.txt" ]; then
  if tr -d '\r' < "$MODPATH/games.txt" > "$MODPATH/games.txt.lf" 2>/dev/null; then
    mv -f "$MODPATH/games.txt.lf" "$MODPATH/games.txt"
    chmod 0644 "$MODPATH/games.txt"
  else
    rm -f "$MODPATH/games.txt.lf"
  fi
fi

# 可变状态搬到模块目录之外
# 配置和名单留在模块目录里会在每次升级时被包内默认值覆盖。
# /data/adb/soc_freqcap 与之同级但在升级范围之外，是 root 私有的普通目录。
DATA=/data/adb/soc_freqcap
# 同名文件 / 悬空软链会让 mkdir 静默失败，直到写标记文件时才报
if [ -L "$DATA" ] || { [ -e "$DATA" ] && [ ! -d "$DATA" ]; }; then
  mv -f "$DATA" "$DATA.bad.$$" 2>/dev/null \
    && ui_print "  数据目录位置被占用，已移到 $DATA.bad.$$"
fi
if [ -e "$DATA/run" ] && [ ! -d "$DATA/run" ]; then
  mv -f "$DATA/run" "$DATA/run.bad.$$" 2>/dev/null
fi
mkdir -p "$DATA/run" 2>/dev/null
if [ ! -d "$DATA/run" ]; then
  /system/bin/mkdir -p "$DATA/run" 2>/dev/null
fi
if [ ! -d "$DATA/run" ]; then
  ui_print "  !! 无法创建 $DATA（检查 /data 空间、同名文件或 SELinux 权限）"
  abort
fi
ui_print "  配置目录：$DATA"

# A - B。BusyBox/toybox 的 `grep -f 空文件` 返回 1 且不输出任何行，
# 首次装机（升级基准为空）会把所有内置项静默丢掉；这里显式处理空集合。
_file_diff() {
  if [ -s "$2" ]; then
    grep -Fxv -f "$2" "$1" > "$3" 2>/dev/null || : > "$3"
  else
    cat "$1" > "$3" 2>/dev/null || : > "$3"
  fi
}

# 按芯片套预设档位（单一来源：adapt/*.conf 的 default_*）
# 芯片默认值和节点适配表放在同一份 adapt/<soc>.conf 里，装机脚本不再写死第二套。
# 只对全新安装生效；升级一律不碰用户配置（用户值可能刚好等于默认值，
# 不能用"值等于默认"的启发式去覆盖）。
# 内核 present 是 0-7 / 0-5,7 这类串；按它数“可能存在的核”，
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

_adapt_match() {
  . "$MODPATH/scripts/soc_preset.sh"
  ADAPT_SOC=$(soc_detect)
  ADAPT_FILE=$(soc_preset_file "$MODPATH/adapt" "$ADAPT_SOC" "${SF_TEST_CORES:-$(_cpu_count)}")
  if [ -z "$ADAPT_FILE" ] && [ -f "$MODPATH/adapt/_generic.conf" ]; then
    ADAPT_FILE="$MODPATH/adapt/_generic.conf"
  fi
}

# 全新安装时把命中文件里的 default_* 套进用户配置。只认白名单键，
# 数字/范围都校验；文件里打错一个字符最多是"这条不套"，不会写坏配置。
_soc_defaults() {
  [ -n "$ADAPT_FILE" ] && [ -f "$ADAPT_FILE" ] || return 0
  [ -f "$1" ] || return 0
  _sed=""; _n=0; _msg=""
  while IFS='=' read -r _k _v; do
    case "$_k" in default_*) ;; *) continue ;; esac
    case "$_v" in ''|*[!0-9]*) continue ;; esac
    case "$_k" in
      default_cpu_pct_big)    _key=CPU_PCT_BIG;    _lo=1;  _hi=100 ;;
      default_cpu_pct_mid2)   _key=CPU_PCT_MID2;   _lo=1;  _hi=100 ;;
      default_cpu_pct_mid)    _key=CPU_PCT_MID;    _lo=1;  _hi=100 ;;
      default_cpu_pct_little) _key=CPU_PCT_LITTLE; _lo=1;  _hi=100 ;;
      default_gpu_pct)        _key=GPU_PCT;        _lo=1;  _hi=100 ;;
      default_th_high)        _key=TH_HIGH;        _lo=35; _hi=110 ;;
      default_th_low)         _key=TH_LOW;         _lo=30; _hi=105 ;;
      default_psi_gain)       _key=PSI_GAIN;       _lo=0;  _hi=30 ;;
      default_cpu_floor_m)    _key=CPU_FLOOR_M;    _lo=0;  _hi=10000000 ;;
      *) continue ;;
    esac
    [ "$_v" -ge "$_lo" ] && [ "$_v" -le "$_hi" ] || continue
    grep -q "^$_key=" "$1" 2>/dev/null || continue
    _sed="$_sed -e s/^$_key=.*/$_key=$_v/"
    _n=$((_n + 1))
    _msg="$_msg $_key=$_v"
  done < "$ADAPT_FILE"
  [ "$_n" -gt 0 ] || return 0
  if eval "sed $_sed \"\$1\"" > "$1.pz" 2>/dev/null; then
    mv -f "$1.pz" "$1" 2>/dev/null && chmod 0644 "$1" 2>/dev/null
    ui_print "  芯片默认（${ADAPT_FILE##*/}）：$_msg"
  else
    rm -f "$1.pz" 2>/dev/null
  fi
}

# 数值基线与用户覆盖分离。只迁移和上次安装基线完全相同的字段，
# 不改包名、显式零值和旧统一 cpu 键；完成迁移后同值手动覆盖也保留。
_cat_soc_defaults() {
  local src="$DATA/app_categories.conf" def="$DATA/defaults/app_categories.conf"
  local bal="$DATA/defaults/app_categories_bal.conf" old="$DATA/.cat_prev.$$"
  [ -f "$src" ] && [ -f "$def" ] && [ -f "$ADAPT_FILE" ] || return 0
  local mode dst
  for mode in sav bal; do
    dst="$def"; [ "$mode" = bal ] && dst="$bal"
    awk -F= -v mode="$mode" '
      FNR==NR {
        if ($1 !~ /^cat_(bal_)?(video|social|reading)_(big|mid2|mid|little|gpu)$/ || $2 !~ /^[0-9]+$/ || $2>100) next
        k=$1; sub(/^cat_/,"",k); isbal=sub(/^bal_/,"",k)
        if (isbal && mode!="bal") next
        split(k,a,"_"); key=a[1] "_" (a[2]=="gpu" ? "gpu" : "cpu_" a[2])
        if (!(key in val)) order[++n]=key
        if (isbal || !(key in val)) val[key]=$2
        next
      }
      FNR==1 { if (!n) exit 1; for(i=1;i<=n;i++) print order[i] "=" val[order[i]] }
      !/^[ \t]*(video|social|reading)_(cpu|cpu_big|cpu_mid2|cpu_mid|cpu_little|gpu)[ \t]*=/ {print}
    ' "$ADAPT_FILE" "$def" > "$dst.tmp.$$" && [ -s "$dst.tmp.$$" ] || {
      rm -f "$dst.tmp.$$" "$def.tmp.$$"; return 0
    }
  done
  if [ "$_FRESH_CAT" = 1 ] || { [ ! -f "$bal" ] && [ -s "$old" ]; }; then
    # 从旧版“包名与默认值混存”迁移。缺少旧基线时不推测哪些是手改。
    awk -F= -v fresh="$_FRESH_CAT" -v prev="$old" '
      FILENAME==prev {base[$1]=$2; next}
      /^[ \t]*(video|social|reading)_(cpu_big|cpu_mid2|cpu_mid|cpu_little|gpu)[ \t]*=/ {
        k=$1; v=$2; gsub(/[ \t\r]/,"",k); gsub(/[ \t\r]/,"",v)
        if (fresh || (v+0>0 && (k in base) && base[k]==v)) next
      }
      {print}
    ' "$old" "$src" > "$src.tmp.$$" && mv -f "$src.tmp.$$" "$src" || abort "分类迁移失败"
  fi
  mv -f "$def.tmp.$$" "$def" && mv -f "$bal.tmp.$$" "$bal" || abort "分类基线更新失败"
}

# 当前版本推荐默认留一份：模块目录里的 socfreq.conf 随后会被搬到数据目录/删掉，
# 页面上的「恢复全部默认」使用这份版本化基线。
mkdir -p "$DATA/defaults" 2>/dev/null
_FRESH_CAT=0
[ -f "$DATA/app_categories.conf" ] || _FRESH_CAT=1
if [ -f "$DATA/defaults/app_categories.conf" ]; then
  cp -f "$DATA/defaults/app_categories.conf" "$DATA/.cat_prev.$$" || abort "无法读取旧分类基线"
else
  : > "$DATA/.cat_prev.$$"
fi
for _f in socfreq.conf app_modes.conf app_categories.conf; do
  [ -f "$MODPATH/$_f" ] && cp -f "$MODPATH/$_f" "$DATA/defaults/$_f" 2>/dev/null
done
chmod 0644 "$DATA/defaults"/*.conf 2>/dev/null

# 数据目录已有配置视为升级
_FRESH_CONF=0
[ -f "$DATA/socfreq.conf" ] || _FRESH_CONF=1

for _f in socfreq.conf app_modes.conf app_categories.conf vendors.txt socfreqd.log; do
  if [ -f "$MODPATH/$_f" ] && [ ! -f "$DATA/$_f" ]; then
    mv -f "$MODPATH/$_f" "$DATA/$_f" 2>/dev/null
  fi
done
_adapt_match
_cat_soc_defaults
rm -f "$DATA/.cat_prev.$$"
if [ "$_FRESH_CONF" = 1 ]; then
  _soc_defaults "$DATA/socfreq.conf"
fi

# 首装与恢复默认使用同一套预设；缺档沿用模板，不碰升级用户的现有上限。
_install_soc_preset() {
  local dst="$1"
  [ -s "$ADAPT_FILE" ] && [ -s "$dst" ] || return 0
  awk -F= '
    FNR==NR {
      if ($1 ~ /^preset_sav_(big|mid2|mid|little|gpu)$/ && $2 ~ /^[0-9]+$/ && $2>=1 && $2<=100) {
        tier=substr($1,12); val[tier=="gpu" ? "GPU_PCT" : "CPU_PCT_" toupper(tier)]=$2
      }
      next
    }
    $1 in val {print $1 "=" val[$1]; seen[$1]=1; next}
    $1=="PERF_STRENGTH" && ("CPU_PCT_BIG" in val) {print "PERF_STRENGTH=30"; next}
    {print}
    END {for (k in val) if (!(k in seen)) print k "=" val[k]}
  ' "$ADAPT_FILE" "$dst" > "$dst.tmp.$$" && mv -f "$dst.tmp.$$" "$dst" || abort "芯片默认值写入失败"
}
_soc_defaults "$DATA/defaults/socfreq.conf"
_install_soc_preset "$DATA/defaults/socfreq.conf"
[ "$_FRESH_CONF" = 1 ] && _install_soc_preset "$DATA/socfreq.conf"

# 机型适配表（adapt/）
# 有些机器的节点长得不在预期路径上：一个 policy* 目录都读不到、
# 或找不到可写的 GPU 上限节点。这种机器由作者照着用户发来的适配包改好一张表，
_soc_adapt() {
  [ -d "$MODPATH/adapt" ] || return 0
  if [ -n "$ADAPT_FILE" ] && [ -f "$ADAPT_FILE" ]; then
    # 守护运行时要按 #match（brand/model/soc/cores）选中的那份读 cpuset/gov，
    # 不能只按 SoC 文件名猜；把命中文件整份落到数据目录，守护优先读它。
    { printf '#from adapt/%s\n' "${ADAPT_FILE##*/}"; cat "$ADAPT_FILE"; } \
      > "$DATA/adapt.conf" 2>/dev/null
    chmod 0644 "$DATA/adapt.conf" 2>/dev/null
    _body=$(grep -E '^(cpu-dir|gpu-max|gpu-min|gpu-freqs) ' "$ADAPT_FILE" 2>/dev/null)
    if [ -n "$_body" ]; then
      _n=$(printf '%s\n' "$_body" | grep -c .)
      { printf '#from adapt/%s\n' "${ADAPT_FILE##*/}"; printf '%s\n' "$_body"; } \
        > "$DATA/override.conf" 2>/dev/null
      chmod 0644 "$DATA/override.conf" 2>/dev/null
      ui_print "  命中适配表 ${ADAPT_FILE##*/}：$_n 条节点已装进数据目录（重启或热安装后生效）"
      return 0
    fi
    ui_print "  命中 ${ADAPT_FILE##*/}：只有芯片默认/运行参数，没有节点表"
  else
    # 没命中：只撤 adapt 自己装过的那份运行时表，别动用户手工文件
    if head -n 1 "$DATA/adapt.conf" 2>/dev/null | grep -q '^#from adapt/'; then
      rm -f "$DATA/adapt.conf" 2>/dev/null
    fi
  fi
  # 没命中 / 命中文件没有节点表：只撤 adapt 自己装过的那份
  if head -n 1 "$DATA/override.conf" 2>/dev/null | grep -q '^#from adapt/'; then
    rm -f "$DATA/override.conf" 2>/dev/null
    ui_print "  本次包里没有匹配这台机的节点表，已撤掉上一版装进去的那份（回到自动探测）"
  fi
}
_soc_adapt

# 追加写入前保证目标文件以换行结尾：末行无换行时 >> 会把新行与末行粘成一行
ensure_final_newline() {
  [ -s "$1" ] || return 0
  if [ -n "$(tail -c 1 "$1" 2>/dev/null | tr -d '\n')" ]; then
    printf '\n' >> "$1" 2>/dev/null
  fi
}

# 数据目录已有 conf 时不整体覆盖，避免用户改过的参数被打回默认。
if [ -f "$DATA/socfreq.conf" ] && [ -f "$MODPATH/socfreq.conf" ]; then
  _added=0
  ensure_final_newline "$DATA/socfreq.conf"
  # 分簇限速：旧版只有三簇统一的 GOV_UP_US / GOV_DOWN_US。升级时先把
  # 旧值摊到三个新键，再走通用补键循环，免得用户调过的值被打回默认。
  for _gk in UP DOWN; do
    _old=$(sed -n "s/^[[:space:]]*GOV_${_gk}_US[[:space:]]*=//p" "$DATA/socfreq.conf" 2>/dev/null \
      | head -n 1 | sed 's/#.*//' | tr -d ' \r\t')
    case "$_old" in ''|*[!0-9]*) continue ;; esac
    [ "${#_old}" -gt 5 ] && continue
    [ "$_old" -lt 100 ] || [ "$_old" -gt 50000 ] && continue
    # 旧默认就是 1000；没动过的话让它落新默认（超大核 3000 / 主簇 1000），
    [ "$_old" = "1000" ] && continue
    grep -q "^GOV_${_gk}_BIG=" "$DATA/socfreq.conf" 2>/dev/null && continue
    printf 'GOV_%s_BIG=%s\nGOV_%s_MID=%s\nGOV_%s_LITTLE=%s\n' \
      "$_gk" "$_old" "$_gk" "$_old" "$_gk" "$_old" >> "$DATA/socfreq.conf" 2>/dev/null \
      && _added=$((_added + 1))
  done
  ensure_final_newline "$DATA/socfreq.conf"
  while read -r _line; do
    case "$_line" in ''|\#*) continue ;; esac
    case "$_line" in *=*) ;; *) continue ;; esac
    _k=${_line%%=*}
    # 熄屏策略是行为开关：通用补键循环不碰它，下面按旧值单独迁移。
    [ "$_k" = SCREEN_POLICY ] && continue
    grep -q "^[[:space:]]*${_k}=" "$DATA/socfreq.conf" 2>/dev/null && continue
    printf '%s\n' "$_line" >> "$DATA/socfreq.conf" 2>/dev/null && _added=$((_added + 1))
  done < "$MODPATH/socfreq.conf"
  # Preserve the chosen screen policy, including legacy keep/uncap and warm-up settings.
  if ! grep -qE '^[[:space:]]*SCREEN_POLICY[[:space:]]*=' "$DATA/socfreq.conf"; then
    _screen=cap
    if grep -qE '^[[:space:]]*SCREEN_UNCAP[[:space:]]*=[[:space:]]*1([[:space:]]|#|$)' "$DATA/socfreq.conf"; then _screen=uncap; fi
    printf 'SCREEN_POLICY=%s\n' "$_screen" >> "$DATA/socfreq.conf" || abort '无法补齐熄屏策略'
    _added=$((_added + 1))
  fi
  [ "$_added" -gt 0 ] && ui_print "  配置补齐新增项：$_added 条"
  # 删掉模块目录内原件：并存两份配置时改模块目录那份不会有任何效果
  rm -f "$MODPATH/socfreq.conf" 2>/dev/null
fi

# 荣耀 / 华为 / 三星：清掉旧默认写入的 conservative
# 内核切到通用 conservative 后直接 kernel panic：装完约一分钟（开机满血
# 新版默认已改成"不干预"；这里把存量机器上由旧默认写进去的那一行
_GOV_MARK="$DATA/.gov_default_fix"
if [ ! -f "$_GOV_MARK" ]; then
  _br=$(getprop ro.product.brand 2>/dev/null | tr 'a-z' 'A-Z')
  _mf=$(getprop ro.product.manufacturer 2>/dev/null | tr 'a-z' 'A-Z')
  case "$_br $_mf" in
    *HONOR*|*HUAWEI*|*SAMSUNG*)
      if [ -f "$DATA/socfreq.conf" ]; then
        awk -F= '
          $1 == "CPU_GOVERNOR" {
            v = $2
            sub(/[[:space:]]*#.*/, "", v)
            gsub(/[[:space:]]/, "", v)
            if (v == "conservative") { print "CPU_GOVERNOR="; next }
          }
          { print }' "$DATA/socfreq.conf" > "$DATA/socfreq.conf.gov" 2>/dev/null \
          && mv -f "$DATA/socfreq.conf.gov" "$DATA/socfreq.conf" 2>/dev/null \
          && chmod 0644 "$DATA/socfreq.conf" 2>/dev/null \
          && ui_print "  荣耀/华为机型：调速器改回「不干预」（旧默认会触发内核硬重启）"
      fi
      ;;
  esac
  : > "$_GOV_MARK" 2>/dev/null
fi

# 名单：升级时把精选名单的新条目合进来
G_NEW="$MODPATH/games.txt"
G_USER="$DATA/games.txt"
G_BASE="$DATA/games.base.txt"
if [ -f "$G_NEW" ]; then
  if [ ! -f "$G_USER" ]; then
    mv -f "$G_NEW" "$G_USER" 2>/dev/null
    cp -f "$G_USER" "$G_BASE" 2>/dev/null
  else
    # 注释行和空行不参与比对：它们不是包名，进差集只会把整段注释重复追加。
    _pk() { grep -Ev '^[[:space:]]*(#|$)' "$1" 2>/dev/null; }
    _add="$DATA/.gadd" _del="$DATA/.gdel" _tmp="$DATA/.gtmp"
    if [ -f "$G_BASE" ]; then
      _pk "$G_BASE" > "$DATA/.gb"
      _pk "$G_NEW"  > "$DATA/.gn"
      _file_diff "$DATA/.gn" "$DATA/.gb" "$_add"
      _file_diff "$DATA/.gb" "$DATA/.gn" "$_del"
    else
      _pk "$G_USER" > "$DATA/.gu"
      _pk "$G_NEW"  > "$DATA/.gn"
      _file_diff "$DATA/.gn" "$DATA/.gu" "$_add"
      : > "$_del"
      ui_print "  名单没有升级基准，本次只补新增、不删条目"
    fi
    _na=0 _nd=0
    ensure_final_newline "$G_USER"
    while read -r _p; do
      case "$_p" in ''|*[!-a-zA-Z0-9._]*) continue ;; esac
      grep -Fxq -- "$_p" "$G_USER" 2>/dev/null && continue
      printf '%s\n' "$_p" >> "$G_USER" 2>/dev/null && _na=$((_na + 1))
    done < "$_add"
    while read -r _p; do
      case "$_p" in ''|*[!-a-zA-Z0-9._]*) continue ;; esac
      grep -Fxv -- "$_p" "$G_USER" > "$_tmp" 2>/dev/null && mv -f "$_tmp" "$G_USER" 2>/dev/null
      _nd=$((_nd + 1))
    done < "$_del"
    # 基准更新为本轮包内名单，下次升级按它做差。
    cp -f "$G_NEW" "$G_BASE" 2>/dev/null
    rm -f "$G_NEW" "$_add" "$_del" "$DATA/.gb" "$DATA/.gn" "$DATA/.gu" 2>/dev/null
    [ "$_na" -gt 0 ] || [ "$_nd" -gt 0 ] \
      && ui_print "  名单已合并：补入 $_na 条、移除 $_nd 条"
    chmod 0644 "$G_USER" "$G_BASE" 2>/dev/null
  fi
fi

# 内置满血清单：相机类
B_NEW="$MODPATH/scripts/builtin_modes.txt"
B_BASE="$DATA/builtin_modes.base.txt"
if [ -f "$B_NEW" ] && [ -f "$DATA/app_modes.conf" ]; then
  # pm 拿不到已安装列表时整段跳过，并且**不推进基准**：
  pm list packages 2>/dev/null | sed 's/^package://' | tr -d '\r' \
    | grep -v '^$' | sort -u > "$DATA/.binst" 2>/dev/null
  if [ -s "$DATA/.binst" ]; then
    sed -n 's/^[[:space:]]*\([A-Za-z0-9_.]*\)[[:space:]]*=.*/\1/p' "$B_NEW" \
      | grep -v '^$' | sort -u > "$DATA/.bnew" 2>/dev/null
    if [ -f "$B_BASE" ]; then
      sed -n 's/^[[:space:]]*\([A-Za-z0-9_.]*\)[[:space:]]*=.*/\1/p' "$B_BASE" \
        | grep -v '^$' | sort -u > "$DATA/.bold" 2>/dev/null
    else
      : > "$DATA/.bold"
    fi
    _file_diff "$DATA/.bnew" "$DATA/.bold" "$DATA/.badd"
    _nb=0
    ensure_final_newline "$DATA/app_modes.conf"
    while read -r _p; do
      case "$_p" in ''|*[!A-Za-z0-9._]*) continue ;; esac
      grep -Fxq -- "$_p" "$DATA/.binst" 2>/dev/null || continue
      # 用户已经给这个包设过任何值（甚至手写过 80）就不要动
      awk -v k="$_p" 'index($0, k "=") == 1 { f = 1 } END { exit !f }' \
        "$DATA/app_modes.conf" && continue
      printf '%s=full  #builtin\n' "$_p" >> "$DATA/app_modes.conf" 2>/dev/null \
        && _nb=$((_nb + 1))
    done < "$DATA/.badd"
    # 基准 = 本轮整份清单；下次升级按它算"新增了哪些相机包"。
    cp -f "$B_NEW" "$B_BASE" 2>/dev/null
    [ "$_nb" -gt 0 ] && ui_print "  相机类应用已设为满血：$_nb 个（页面里可改/删）"
  fi
  rm -f "$DATA/.binst" "$DATA/.bnew" "$DATA/.bold" "$DATA/.badd" 2>/dev/null
fi

# 内置深睡永久豁免：常用通讯 / 运动健康
W_NEW="$MODPATH/scripts/builtin_white.txt"
W_BASE="$DATA/builtin_white.base.txt"
W_CONF="$DATA/dsleep.conf"
if [ -f "$W_NEW" ]; then
  # 没有 dsleep.conf 时先按深睡脚本自己的模板建一份，别在装机脚本里另抄格式。
  if [ ! -f "$W_CONF" ] && [ -f "$MODPATH/scripts/deep_sleep.sh" ]; then
    ( SOCFREQ_DATA_DIR="$DATA"; export SOCFREQ_DATA_DIR
      . "$MODPATH/scripts/deep_sleep.sh"
      ds_conf_write ) >/dev/null 2>&1 || abort '无法安全初始化深睡配置'
  fi
  if [ -f "$W_CONF" ]; then
    pm list packages 2>/dev/null | sed 's/^package://' | tr -d '\r' \
      | grep -v '^$' | sort -u > "$DATA/.winst" 2>/dev/null
    if [ -s "$DATA/.winst" ]; then
      sed -n 's/^[[:space:]]*\([A-Za-z0-9_][A-Za-z0-9_.]*\).*/\1/p' "$W_NEW" \
        | grep -v '^$' | sort -u > "$DATA/.wnew" 2>/dev/null
      if [ -f "$W_BASE" ]; then
        sed -n 's/^[[:space:]]*\([A-Za-z0-9_][A-Za-z0-9_.]*\).*/\1/p' "$W_BASE" \
          | grep -v '^$' | sort -u > "$DATA/.wold" 2>/dev/null
      else
        : > "$DATA/.wold"
      fi
      _file_diff "$DATA/.wnew" "$DATA/.wold" "$DATA/.wadd"
      # 上游清单删掉的包：只撤 white= 整行（用户自己填的其它值不碰）。
      _file_diff "$DATA/.wold" "$DATA/.wnew" "$DATA/.wdel"
      _nr=0
      while read -r _p; do
        case "$_p" in ''|*[!A-Za-z0-9._]*) continue ;; esac
        grep -Fxq -- "white=$_p" "$W_CONF" 2>/dev/null || continue
        grep -Fxv -- "white=$_p" "$W_CONF" > "$W_CONF.rm" 2>/dev/null \
          && mv -f "$W_CONF.rm" "$W_CONF" 2>/dev/null && _nr=$((_nr + 1))
      done < "$DATA/.wdel"
      [ "$_nr" -gt 0 ] && ui_print "  深睡豁免已撤下：$_nr 个（新版清单移除）"
      _nw=0
      ensure_final_newline "$W_CONF"
      while read -r _p; do
        case "$_p" in ''|*[!A-Za-z0-9._]*) continue ;; esac
        grep -Fxq -- "$_p" "$DATA/.winst" 2>/dev/null || continue
        awk -v k="white=$_p" 'index($0, k) == 1 { f = 1 } END { exit !f }' \
          "$W_CONF" && continue
        printf 'white=%s\n' "$_p" >> "$W_CONF" 2>/dev/null && _nw=$((_nw + 1))
      done < "$DATA/.wadd"
      cp -f "$W_NEW" "$W_BASE" 2>/dev/null
      [ "$_nw" -gt 0 ] && ui_print "  深睡永久豁免已加入：$_nw 个（通讯/健康，可删）"
    fi
    rm -f "$DATA/.winst" "$DATA/.wnew" "$DATA/.wold" "$DATA/.wadd" "$DATA/.wdel" "$W_CONF.rm" 2>/dev/null
  fi
fi

chmod 0700 "$DATA" "$DATA/run" 2>/dev/null
chmod 0644 "$DATA/socfreq.conf" "$DATA/games.txt" 2>/dev/null
# 不往模块目录回填：并存两份配置时改模块目录那份无效，且比没有配置更难排查。

# 安装期自检：确认守护可以执行
# 权限设完后试一次 exec。loader 的拒绝发生在 exec 之前（PT_TLS 对齐、
CHK=$("$MODPATH/socfreqd" version 2>&1)
RC=$?
# 成败要按退出码判，不能按"输出为空"判：loader 的拒绝信息（CANNOT LINK
if [ "$RC" != 0 ] || [ -z "$CHK" ]; then
  ui_print "!  守护无法执行（退出码 $RC），loader 原话："
  ui_print "   $CHK"
  ui_print "!  常见原因是 ELF 头部对齐不满足本机要求（TLS / 页对齐）。"
  ui_print "!  请把这段报错反馈给作者。"
else
  ui_print "  自检通过：守护 $CHK"
fi

# ── 内置 App 安装 ──
# 安装期 pm 不一定可用（recovery 环境）；失败就排队，开机后由 service.sh 重试。
# ── 清理历史形态残留 ──
# 从 V2.4 / 单 App 版本升上来的机器，会留着两样东西：
#   1) /data/adb/soc_freqcap/app/modules —— App 自己部署的那份 payload，自带 service.sh，会开机自启
#   2) /data/adb/service.d/socfreqcap_app.sh —— 单 App 时代写的开机脚本
# 它们会和新模块抢同一个单实例锁，表现就是"模块 WebUI 显示在跑、App 显示未运行、
# 两边 PID 还不一样"。装模块时直接清掉，用户不用手动删任何东西。
cleanup_legacy() {
  # 不在解包阶段停止正在运行的模块，也不删除 flock 的锁文件。
  rm -rf /data/adb/soc_freqcap/app/modules 2>/dev/null
  rm -f /data/adb/service.d/socfreqcap_app.sh 2>/dev/null
}
cleanup_legacy

ui_print "  正在自动安装配套 App…"
install_msg=$(sh "$MODPATH/scripts/install_app.sh" "$MODPATH" 2>&1)
ui_print "  $install_msg"

# A disable marker does not stop a legacy KTU process until reboot.
unset MODULE_HOT_INSTALL_REQUEST MODULE_HOT_RUN_SCRIPT
if [ "$_sf_defer" = 1 ]; then
  ui_print '  覆盖安装完成，请重启手机一次。无需卸载、清数据或手动删除记录。'
else
  ui_print '  安装完成：请按管理器提示重启。'
fi