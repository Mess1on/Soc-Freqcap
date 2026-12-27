#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Exercise the actual sleep loop with a synthetic clock and no Android RPCs.
# No set -e: several device probes encode their results in non-zero statuses.
lab=$(mktemp -d "${TMPDIR:-/tmp}/sf-sleep.XXXXXX") || exit 1
trap 'rm -rf "$lab"' EXIT
mkdir -p "$lab/run" || exit 1
SOCFREQ_DATA_DIR=$lab
. ./scripts/deep_sleep.sh || exit 1
printf 'enable=1\nwhite=dev.keep\n' > "$DSLEEP_CONF"
wall=1800000000; screen=off; power=1; alarm=clear; busy=0; game=0; stuck=0; behave=ok
now() { echo "$wall"; }
# Git Bash has neither a Linux boot ID nor the Android boot identity.
ds_boot_id() { echo 11111111-2222-3333-4444-555555555555; }
ds_screen_on() { [ "$screen" = on ]; }
ds_charging() { return "$power"; }
ds_game_active() { [ "$game" = 1 ]; }
ds_alarm_scan() { echo "$alarm"; }
ds_media_playing() { return "$busy"; }
ds_wakes_collect() { :; }
ds_sms_pkg() { :; }
ds_ops_restore_all() { :; }
ds_freeze_thaw_all() { :; }
ds_appops_restore_if_any() { :; }
# State is shared even when the caller captures command output in a subshell.
timeout() {
    shift
    printf '%s\n' "$*" >> "$lab/calls"
    case "$*" in
        *'deviceidle get deep') cat "$lab/deep" ;;
        *'deviceidle get force') cat "$lab/force" ;;
        *'deviceidle enabled deep') echo 1 ;;
        *'deviceidle whitelist') echo user,dev.keep,10001 ;;
        *'deviceidle force-idle deep')
            grep -qx dozed=1 "$DS_SNAP" && grep -q '^boot=.' "$DS_SNAP" || { touch "$lab/unsafe"; return 1; }
            case "$behave:$1" in
                reject:*) return 1 ;;
                unsupported:cmd) echo 'Unknown command'; return 1 ;;
                noop:*) return 0 ;;
            esac
            echo true > "$lab/force"; echo IDLE > "$lab/deep"
            [ "$behave" != timeout ] || return 124 ;;
        *'deviceidle unforce')
            [ "$stuck" = 0 ] || return 1
            echo false > "$lab/force"; echo INACTIVE > "$lab/deep" ;;
        *) touch "$lab/unsafe"; return 1 ;;
    esac
}
fail() { echo "FAIL $*" >&2; exit 1; }
check() { [ "$1" = "$2" ] || fail "$3: expected $2, got $1"; }
state() { echo "$ds_active:$ds_doze_sent:$ds_idle:$(cat "$lab/force")"; }
advance() { wall=$((wall + $1)); ds_tick; }
enter() {
    ds_screen_off_ts=0; ds_alarm_wait=0; screen=off; power=1; alarm=clear; busy=0; game=0
    echo false > "$lab/force"; echo INACTIVE > "$lab/deep"
    advance 1; advance 19; check "$(state)" 0:0:0:false before-20
    advance 1; check "$(state)" 1:0:0:false at-20
    advance 39; check "$(state)" 1:0:0:false before-60
}
enter; advance 1; check "$(state)" 1:1:1:true at-60
for wait in 60 300 1800 3600 3600; do
    check "$((ds_doze_next-wall))" "$wait" retry-ladder
    advance "$wait"; check "$(state)" 1:1:1:true idle-maintained
done
check "$(grep -c 'deviceidle force-idle' "$lab/calls")" 1 no-repeat
# Lost force and IDLE at a due check: renew only after fresh guards.
echo false > "$lab/force"; echo INACTIVE > "$lab/deep"; advance 3600
check "$(state)" 1:1:1:true renewed
check "$(grep -c 'deviceidle force-idle' "$lab/calls")" 2 renew-count
alarm=soon; advance 1; check "$(state)" 0:0:0:false alarm-yield
[ ! -e "$DS_SNAP" ] || fail stale-snapshot
enter; echo IDLE > "$lab/deep"; advance 1; check "$(state)" 1:0:1:false natural
screen=on; advance 1; check "$(state)" 0:0:0:false natural-exit
enter; echo true > "$lab/force"; echo IDLE > "$lab/deep"; advance 1
check "$ds_phase" external external-owner; screen=on; advance 1
check "$(state)" 0:0:0:true external-unchanged
for condition in maintenance media game unknown reminder ordinary plugged unknown-power screen pause; do
    enter
    case "$condition" in
        maintenance) echo IDLE_MAINTENANCE > "$lab/deep" ;;
        media) busy=1 ;; game) game=1 ;; plugged) power=0 ;; unknown-power) power=2 ;;
        screen) screen=on ;; pause) touch "$lab/pause" ;; *) alarm=$condition ;;
    esac
    advance 1; check "$ds_doze_sent:$ds_idle:$(cat "$lab/force")" 0:0:false "$condition"
    rm -f "$lab/pause"; ds_quit=0; screen=on; advance 1
done
for behave in reject noop timeout; do
    enter; advance 1; check "$(state)" 1:0:0:false "$behave"
    screen=on; advance 1
done
behave=unsupported; enter; advance 1; check "$(state)" 1:1:1:true compat
power=0; advance 1; check "$(state)" 0:0:0:false plug-release
behave=ok; enter; advance 1; stuck=1; screen=on; advance 1
check "$ds_unforce_pending" 1 pending; grep -qx dozed=1 "$DS_SNAP" || fail lost-recovery
stuck=0; advance 1; check "$(state)" 0:0:0:false retry-release
enter; advance 1; ds_doze_sent=0; ds_force_boot=''; ds_snap_restore_if_any
check "$(cat "$lab/force")" false crash-recovery
printf 'dozed=1\nboot=other-boot\n' > "$DS_SNAP"; echo true > "$lab/force"
ds_snap_restore_if_any; check "$(cat "$lab/force")" true stale-boot
screen=on; advance 1; enter; advance 1
printf 'enable=0\n' > "$DSLEEP_CONF"; advance 1; check "$(state)" 0:0:0:false disabled
[ ! -e "$lab/unsafe" ] || fail unexpected-command-or-missing-journal
[ ! -e "$DS_EVENT_FIFO" ] && [ ! -e "$DS_IDLE_FILE" ] || fail stale-events
echo 'PASS: Beta6 timing, consent, guards, verification, release and crash recovery'
