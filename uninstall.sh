#!/system/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Only the daemon owns cap recovery. Never chmod a hardware node, guess a
# frequency or remove a pre-existing official/preview app on uninstall.
MODDIR=${0%/*}
DATA=/data/adb/soc_freqcap
[ -d "$MODDIR" ] && touch "$MODDIR/remove" 2>/dev/null
_sleep_ok=0
if [ -x "$MODDIR/socfreqd" ] && "$MODDIR/socfreqd" sleep-stop; then _sleep_ok=1; fi
if [ -f "$MODDIR/scripts/deep_sleep.sh" ]; then
  ( . "$MODDIR/scripts/deep_sleep.sh" >/dev/null 2>&1; ds_legacy ) || _sleep_ok=0
fi
sleep_restored() {
  [ "$_sleep_ok" = 1 ] || return 1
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
