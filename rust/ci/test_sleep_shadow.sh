#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Run from the module source root. Never execute the worker's entrypoint.
# Only this harness may run shell functions; the Rust model is data-only.
set -uo pipefail
umask 077
lab=$(mktemp -d "${TMPDIR:-/tmp}/sf-shadow.XXXXXXXX") || exit 1
[[ $lab == /*/sf-shadow.???????? && -d $lab && ! -L $lab ]] || exit 1
trap 'rm -rf -- "$lab"' EXIT
mkdir "$lab/run" "$lab/modules" || exit 1
export SOCFREQ_DATA_DIR=$lab DS_STATUS=$lab/run/status
# Redirect all absolute device reads, including the inline uptime and NoActive
# guards; strip the entrypoint. Keep the actual timing/guard functions intact.
python3 -B - "$lab" <<'PY' || exit 1
from pathlib import Path
import sys
lab=Path(sys.argv[1])
src=Path('rust/ci/sleep_reference.sh').read_text()
assert src.count('\ncase "${0##*/}" in')==1
src=src.split('\ncase "${0##*/}" in')[0]
src=src.replace('/data/adb/modules/', '"$CONF_DIR"/modules/')
src=src.replace('/proc/', '"$CONF_DIR"/proc/').replace('/sys/class/', '"$CONF_DIR"/sys/class/')
src=src.replace('/sys/fs/', '"$CONF_DIR"/sys/fs/')
(lab/'worker.sh').write_text(src)
(lab/'proc/sys/kernel/random').mkdir(parents=True)
(lab/'proc/sys/kernel/random/boot_id').write_text('11111111-2222-3333-4444-555555555555\n')
(lab/'proc/uptime').write_text('12345.00 0.00\n')
PY
# No shell Android service may ever fall through to PATH.
unsafe() { printf 'unexpected call: %s\n' "$*" >> "$lab/unsafe"; return 127; }
cmd() { unsafe cmd "$@"; }; dumpsys() { unsafe dumpsys "$@"; }
pm() { unsafe pm "$@"; }; settings() { unsafe settings "$@"; }
source "$lab/worker.sh" || exit 1
now() { echo "$wall"; }
ds_boot_id() { echo 11111111-2222-3333-4444-555555555555; }
ds_proc_start() { echo 123; }
log_ds() { :; }
mark() { printf '%s,' "$1" >> "$lab/actions"; }
ds_events_begin() { mark begin; }
ds_events_end() { mark end; }
ds_screen_on() { [[ $kind == lit ]]; }
ds_charging() { case "$kind" in plug) return 0;; power) return 2;; *) return 1;; esac; }
ds_game_active() { [[ $kind == game ]]; }
ds_media_playing() { [[ $kind != media ]]; }
ds_sharing_clear() { [[ $kind != sharing ]]; }
ds_sms_pkg() { :; }; ds_wakes_collect() { :; }
ds_ops_restore_all() { mark ops; }; ds_freeze_thaw_all() { mark thaw; }; ds_appops_restore_if_any() { mark appops; }
# Keep the production scan for the parser comparison before injecting classes.
timeout() { printf '%b\n' "$reply"; }
: > "$lab/trace"
while IFS= read -r reply; do
    printf 'alarm|%s|%s\n' "$reply" "$(ds_alarm_scan 1800000000)" >> "$lab/trace"
done <<'CASES'
Next alarm clock information:\n user:0 pendingSend:false time:1800000060000
mNextAlarmClockForUser={0=AlarmClockInfo{triggerTime=1800003600000}}
Next alarm clock information:\n user:0 pendingSend:true time:1800003600000
Next alarm clock information: none\nScheduled user wakeups:\n 1 user wakeups scheduled:\n userId: 10, userStartTime: +15m0s0ms
Next alarm clock information: none\nScheduled user wakeups:\n 1 user wakeups scheduled:
Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 dev.sync} flags 0x8
Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 com.bbk.clock} flags 0x8
Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 com.miui.alarm} flags 0x8
Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 com.android.deskclock} flags 0x8
Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 com.coloros.alarmclock} flags 0x8
Next alarm clock information: none\nPermission Denial: alarm
Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800003600000 whenElapsed 123 dev.reminder} flags 0x0
Next alarm clock information: 1800001800001
nowRTC=1800000000000 nowELAPSED=100\nNext alarm clock information:\n1 pending alarm:\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 dev.sync}\ntype=RTC_WAKEUP origWhen=1800000060000 flags=0x8\nLazyAlarmStore stats:\nPending user blocked background alarms:\nnone\nPending alarms per uid: []\nApp Alarm History:\nAlarm Stats:
CASES
ds_alarm_scan() { case "$kind" in soon|unknown|ordinary|reminder|future) echo "$kind";; *) echo clear;; esac; }
# Instrument successful writes at the private boundary (including the intent
# *before* each command). Stable worker fields are fixed, never globally ignored.
atomic_write() {
    local dest=$1
    cat > "$dest" || exit 1
    case "$dest" in
        "$DS_SNAP") if grep -qx 'dozed=1' "$dest"; then mark snap1; else mark snap0; fi;;
        "$DS_IDLE_FILE") mark publish;; "$STATE_FILE") mark state;; "$DS_WAKES") mark wakes;;
        *) unsafe write "$dest";;
    esac
}
timeout() {
    shift
    case "$*" in
        *'deviceidle get force') cat "$lab/force";;
        *'deviceidle get deep') cat "$lab/deep";;
        *'deviceidle enabled deep') if [[ $kind == disabled ]]; then echo 0; else echo 1; fi;;
        *'deviceidle whitelist') echo user,dev.keep,10001;;
        *'deviceidle force-idle deep')
            mark "$1-force"
            grep -qx dozed=1 "$DS_SNAP" && grep -qx "boot=$(ds_boot_id)" "$DS_SNAP" || unsafe missing-intent
            case "$kind:$1" in unsupported:cmd) echo 'Unknown command'; return 1;; reject:*) return 1;; noop:*) return 0;; esac
            echo true > "$lab/force"; echo IDLE > "$lab/deep"; [[ $kind != timeout ]] || return 124;;
        *'deviceidle unforce') mark "$1-unforce"; [[ $kind != stuck ]] || return 1
            echo false > "$lab/force"; echo INACTIVE > "$lab/deep";;
        *) unsafe "$@";;
    esac
}
# Extract the wait computed by ds_active_wait without waiting or executing a
# second tick. An isolated subshell prevents the mock from changing the trace.
wait_for_tick() (
    if [[ $ds_quit == 1 ]]; then echo 0; elif [[ $ds_active == 0 ]]; then echo "$POLL_INTERVAL";
    else ds_screen_event() { echo "$ds_wait_sec"; exit 0; }; ds_active_wait; fi
)
flat() { if [[ -f $1 ]]; then tr '\n' ';' < "$1"; fi; }
run_case() (
    local item t kind wall force deep
    printf 'enable=1\nwhite=dev.keep\n' > "$DSLEEP_CONF"
    echo false > "$lab/force"; echo INACTIVE > "$lab/deep"
    printf 'boot=%s\nsince=0\n' "$(ds_boot_id)" > "$DS_WAKES"
    rm -f -- "$DS_SNAP" "$DS_IDLE_FILE" "$STATE_FILE"
    printf 'reset\n' >> "$lab/trace"
    for item in 0:ok 19:ok 20:ok 59:ok "$@"; do
        t=${item%:*}; kind=${item#*:}; wall=$((1800000000+t)); : > "$lab/actions"
        case "$kind" in
            external) echo true > "$lab/force"; echo IDLE > "$lab/deep";; natural) echo IDLE > "$lab/deep";;
            maintenance) echo IDLE_MAINTENANCE > "$lab/deep";; lost) echo false > "$lab/force"; echo INACTIVE > "$lab/deep";;
            off) echo enable=0 > "$DSLEEP_CONF";;
        esac
        force=$(<"$lab/force"); deep=$(<"$lab/deep")
        if [[ $kind == stuck ]]; then ds_screen_on() { return 0; }; fi
        ds_tick
        printf 'tick|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\n' "$t" "$kind" "$force" "$deep" \
          "$(flat "$STATE_FILE")" "$(flat "$DS_SNAP")" "$ds_doze_step" "$ds_doze_next" "$ds_unforce_pending" \
          "$(wait_for_tick)" "$(flat "$lab/actions")" "$(flat "$DS_IDLE_FILE" | sed "s/^idle-v1 $$ /idle-v1 1234 /")" "$(flat "$DS_WAKES")" >> "$lab/trace"
    done
)
run_case 60:ok 120:ok 420:ok 720:ok 2220:ok 5820:ok 9420:lost 9421:soon 9480:ok 9481:ok
for condition in natural external maintenance media game unknown reminder ordinary plug power lit sharing disabled reject noop timeout unsupported future; do
    run_case "60:$condition" 61:lit
done
run_case 60:ok 61:stuck 62:lit
run_case 60:ok 61:off
[[ ! -s $lab/unsafe ]] || { cat "$lab/unsafe" >&2; exit 1; }
SFC_SLEEP_SHADOW_TRACE="$lab/trace" cargo test --locked --manifest-path r4/runtime/Cargo.toml --features preview --lib sleep::replay::shell_trace -- --exact --nocapture
