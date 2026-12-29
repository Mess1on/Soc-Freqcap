#!/system/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Only the daemon owns cap recovery. Never chmod a hardware node, guess a
# frequency or remove a pre-existing official/preview app on uninstall.
MODDIR=${0%/*}
DATA=/data/adb/soc_freqcap
[ -d "$MODDIR" ] && touch "$MODDIR/remove" 2>/dev/null
for _pidfile in "$DATA/run/dsleep.pid" "$DATA/run/dsleep.lock.d/pid"; do
  [ -r "$_pidfile" ] || continue
  _pid=$(cat "$_pidfile" 2>/dev/null)
  case $_pid in ''|0|1|*[!0-9]*) continue;; esac
  if tr '\000' '\n' < "/proc/$_pid/cmdline" 2>/dev/null | grep -Fxq "$MODDIR/scripts/deep_sleep.sh"; then
    kill -TERM "$_pid" 2>/dev/null
    for _i in 1 2 3 4 5; do [ -d "/proc/$_pid" ] || break; sleep 1; done
  fi
done
if [ -f "$MODDIR/scripts/deep_sleep.sh" ]; then
  ( . "$MODDIR/scripts/deep_sleep.sh" >/dev/null 2>&1; ds_conf_load; ds_snap_restore_if_any; ds_ops_restore_if_any; ds_appops_restore_if_any; ds_freeze_restore_if_any )
fi
sleep_restored() {
  for file in "$DATA/ds_snap.conf" "$DATA/run/ops.saved" "$DATA/run/ds_appops.saved" "$DATA/run/freeze.saved"; do
    [ ! -e "$file" ] && [ ! -L "$file" ] || return 1
  done
  return 0
}
# Still ask the sole cap owner to hand back even when Doze recovery is pending.
if [ -x "$MODDIR/socfreqd" ] && "$MODDIR/socfreqd" uninstall &&
   [ ! -s /dev/soc_freqcap/caps.saved ] && [ ! -s /dev/soc_freqcap/soc-walt.saved ] &&
   [ ! -s "$DATA/run/gpu_mtk.saved" ] && sleep_restored; then
  echo 'Soc智能限频：停止请求完成，保留独立 App、配置与名单。'
else
  echo 'Soc智能限频：有未确认的恢复项，未强写或删除账本。请重启后核对。' >&2
  exit 1
fi
