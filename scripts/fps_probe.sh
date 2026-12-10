#!/system/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Usage: /system/bin/sh <module>/scripts/fps_probe.sh <canonical decimal PID>
# One bounded, opt-in measurement. stdout is a single versioned key=value record.
case "${1-}" in
  ''|0*|*[!0-9]*) valid=0 ;;
  *) valid=1 ;;
esac
if [ "$#" -ne 1 ] || [ "$valid" -ne 1 ] || [ "${#1}" -gt 10 ]; then
  printf '%s\n' 'Usage: fps_probe.sh <positive decimal PID>' >&2
  exit 2
fi
case "$0" in */*) script_dir=${0%/*} ;; *) script_dir=. ;; esac
module_dir=$(CDPATH= cd -- "$script_dir/.." && pwd -P) || exit 1
probe=$module_dir/ktufps
if [ ! -f "$probe" ] || [ ! -x "$probe" ]; then
  printf '%s\n' 'fps_probe.sh: module ktufps is missing or not executable' >&2
  exit 1
fi
exec "$probe" "$1" 3 --auto --result
