#!/system/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# 仅保留装机模板、旧权限/解冻清理及关闭时的永久豁免。没有第二套 Doze 循环。
CONF_DIR=${SOCFREQ_DATA_DIR:-/data/adb/soc_freqcap}
DSLEEP_CONF=$CONF_DIR/dsleep.conf
DS_OPS_LEDGER=$CONF_DIR/run/ops.saved
DS_APP_OPS_LEDGER=$CONF_DIR/run/ds_appops.saved
DS_FREEZE_LEDGER=$CONF_DIR/run/freeze.saved

ds_conf_write() {
    [ ! -e "$DSLEEP_CONF" ] && [ ! -L "$DSLEEP_CONF" ] || return 1
    [ ! -e "$CONF_DIR/.reset.pending" ] && [ ! -L "$CONF_DIR/.reset.pending" ] || return 1
    local tmp
    tmp=$(mktemp "$CONF_DIR/.ds-install.XXXXXX") || return 1
    cat >"$tmp" <<'EOF'
# 深度睡眠配置：熄屏放电满 20 秒准备，满 60 秒才尝试请求深度空闲。
# 仅供新装。升级保留原值，不能给旧配置补写额外的限频许可。
enable=1
sleep_caps=auto
# white=包名：永久豁免；push=包名[:进程]：临时加白；nice=包名：保留项。
EOF
    if [ "$?" = 0 ] && chmod 0644 "$tmp" && ln "$tmp" "$DSLEEP_CONF"; then rm -f "$tmp"; return 0;fi
    rm -f "$tmp";return 1
}

ds_restore_ops() {
    local ledger=$1 pkg op old now line temp
    [ -f "$ledger" ] && [ ! -L "$ledger" ] || return 0
    temp=$(mktemp "$CONF_DIR/run/.ds-ops.XXXXXX") || return 1
    while IFS= read -r line || [ -n "$line" ]; do
        IFS='|' read -r pkg op old <<EOF
$line
EOF
        if [ "$ledger" = "$DS_OPS_LEDGER" ]; then old=$op;op=WAKE_LOCK;fi
        case "$pkg" in ''|*[!A-Za-z0-9._]*) rm -f "$temp";return 1;; esac
        case "$op" in ''|*[!A-Z0-9_]*) rm -f "$temp";return 1;; esac
        case "$old" in allow|deny|ignore|default) ;; *) rm -f "$temp";return 1;; esac
        cmd appops set "$pkg" "$op" "$old" </dev/null >/dev/null 2>&1
        for i in 1 2 3; do
            now=$(cmd appops get "$pkg" "$op" </dev/null 2>/dev/null | awk -v o="$op" '$1==o":" {sub(/;.*/,"",$2);print $2;exit}')
            [ "$now" != "$old" ] || break
            sleep 0.2
        done
        [ "$now" = "$old" ] || printf '%s\n' "$line" >>"$temp" || { rm -f "$temp";return 1; }
    done <"$ledger" || { rm -f "$temp";return 1; }
    if [ -s "$temp" ]; then mv -f "$temp" "$ledger";return 1;fi
    rm -f "$temp" "$ledger"
}
ds_ops_restore_if_any() { ds_restore_ops "$DS_OPS_LEDGER"; }
ds_appops_restore_if_any() { ds_restore_ops "$DS_APP_OPS_LEDGER"; }

ds_freeze_restore_if_any() {
    local g root p pid born pkg cg stat actual backend
    # 只撤销旧版自有组。不能把账本里的路径直接当作任意节点写入。
    for root in /dev/freezer /sys/fs/cgroup/apps; do
        g=$root/socfreq_ds
        [ -d "$g" ] && [ ! -L "$g" ] || continue
        if [ "$root" = /dev/freezer ];then echo THAWED >"$g/freezer.state" || return 1
        else echo 0 >"$g/cgroup.freeze" || return 1;fi
        for p in $(cat "$g/cgroup.procs" 2>/dev/null);do
            case "$p" in ''|*[!0-9]*) return 1;;esac
            grep -Fxq "$p" "$g/cgroup.procs" && echo "$p" >"$root/cgroup.procs"
        done
        rmdir "$g" || return 1
    done
    [ -f "$DS_FREEZE_LEDGER" ] && [ ! -L "$DS_FREEZE_LEDGER" ] || return 0
    backend=$(sed -n 's/^backend=//p' "$DS_FREEZE_LEDGER")
    case "$backend" in v1|v2|sigstop) ;; *) return 1;; esac
    if [ "$backend" = v1 ];then grep -Fxq group=/dev/freezer/socfreq_ds "$DS_FREEZE_LEDGER" || return 1;fi
    while IFS='|' read -r pid born pkg cg; do
        case "$pid" in backend=*|group=*|root=*|'') continue;; 0|1|*[!0-9]*) return 1;;esac
        [ "$backend" != v1 ] && [ -d "/proc/$pid" ] || continue
        stat=$(cat "/proc/$pid/stat") || return 1
        actual=$(printf '%s\n' "${stat##*) }" |awk '{print $20}')
        [ -n "$born" ] && [ -n "$actual" ] || return 1
        [ "$actual" = "$born" ] || continue
        if [ "$backend" = sigstop ];then kill -CONT "$pid" || return 1;continue;fi
        case "$cg" in ''|/|*..*|*[!a-zA-Z0-9_./-]*) return 1;; /*) ;; *) return 1;;esac
        grep -Fxq "0::$cg" "/proc/$pid/cgroup" || continue
        echo 0 >"/sys/fs/cgroup$cg/cgroup.freeze" || return 1
    done <"$DS_FREEZE_LEDGER" || return 1
    rm -f "$DS_FREEZE_LEDGER" "$CONF_DIR/run/freeze.queue"
}
ds_legacy() {
    ds_freeze_restore_if_any
    ds_ops_restore_if_any
    ds_appops_restore_if_any
    for file in "$DS_FREEZE_LEDGER" "$DS_OPS_LEDGER" "$DS_APP_OPS_LEDGER"; do
        [ ! -e "$file" ] && [ ! -L "$file" ] || return 1
    done
}
ds_keep_doze() {
    local list installed p
    [ -f "$DSLEEP_CONF" ] && [ ! -L "$DSLEEP_CONF" ] || return 1
    [ ! -d /data/adb/modules/NoActive ] && [ ! -d /data/adb/modules/noactive ] || return 0
    installed=$(timeout 5 pm list packages </dev/null 2>/dev/null) || return 1
    list=$(awk -F= '{sub(/#.*/,"");gsub(/[ \t\r]/,"")} $1=="white" || $1=="push" {print $2}' "$DSLEEP_CONF" |tr ',' '\n' |cut -d: -f1 |sort -u)
    for p in $list com.tencent.mm com.tencent.mobileqq com.tencent.tim com.tencent.wework com.alibaba.android.rimet; do
        case "$p" in ''|*[!A-Za-z0-9._]*) continue;;esac
        printf '%s\n' "$installed" | grep -Fxq "package:$p" || continue
        timeout 2 dumpsys deviceidle whitelist "+$p" >/dev/null 2>&1
        timeout 2 cmd deviceidle whitelist "+$p" >/dev/null 2>&1
    done
}

case "${0##*/}" in
    deep_sleep.sh)
        root=${0%/*};root=${root%/*}
        case "${1:-}" in
            --keep) ds_keep_doze ;;
            --legacy) ds_legacy ;;
            '') ds_legacy || exit 1; exec "$root/socfreqd" sleep-worker ;;
            *) exit 2 ;;
        esac ;;
esac
