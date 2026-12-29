#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Exercise the frozen compatibility reference; runtime tests check Rust parity.
# No set -e: several device probes encode their results in non-zero statuses.
lab=$(mktemp -d "${TMPDIR:-/tmp}/sf-sleep.XXXXXX") || exit 1
trap 'rm -rf "$lab"' EXIT
mkdir -p "$lab/run" || exit 1
SOCFREQ_DATA_DIR=$lab
. ./rust/ci/sleep_reference.sh || exit 1
# Replay the real parsers before replacing Android services with state machines.
(
    fail() { echo "FAIL $*" >&2; exit 1; }
    timeout() { cat "$lab/reply"; }
    scan() {
        printf '%b\n' "$2" > "$lab/reply"
        got=$(ds_alarm_scan 1800000000)
        [ "$got" = "$1" ] || fail "alarm: expected $1, got $got"
    }
    scan soon 'Next alarm clock information:\n user:0 pendingSend:false time:1800000060000'
    scan future 'mNextAlarmClockForUser={0=AlarmClockInfo{triggerTime=1800003600000}}'
    scan unknown 'Next alarm clock information:\n user:0 pendingSend:true time:1800003600000'
    scan soon 'Next alarm clock information: none\nScheduled user wakeups:\n 1 user wakeups scheduled:\n userId: 10, userStartTime: +15m0s0ms'
    scan unknown 'Next alarm clock information: none\nScheduled user wakeups:\n 1 user wakeups scheduled:'
    scan clear 'Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 dev.sync} flags 0x8'
    for clock in com.bbk.clock com.miui.alarm com.android.deskclock com.coloros.alarmclock; do
        scan soon "Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 $clock} flags 0x8"
    done
    scan unknown 'Next alarm clock information: none\nPermission Denial: alarm'
    timeout() {
        case "$3" in
            power) printf 'mWakefulness=Dozing\n%s\n' "$lock" ;;
            media_session) echo 'Sessions Stack - have 0 sessions:' ;;
            audio) printf '  players:\n  ducked players piids:\n- Actual mode = %s\n' "$mode" ;;
            tethering) printf ' Tether state:\n wlan0 - %s - lastError = 0\n Upstream wanted: false\n' "$tether" ;;
            media_projection) printf 'Media Projection:\n%s\n' "$cast" ;;
            deviceidle) [ "$3" = deviceidle ] || return 1; echo "mDeepState=$deep mLightState=IDLE mForceIdle=false" ;;
            cmd) case "$4" in deep) echo "$deep" ;; force) echo false ;; enabled) echo 1 ;; *) return 1 ;; esac ;;
            *) return 1 ;;
        esac
    }
    deep=INACTIVE; [ "$(ds_idle_get deep)" = INACTIVE ] || fail light-is-not-deep
    deep=IDLE; [ "$(ds_idle_get deep)" = IDLE ] || fail dumpsys-deep
    for lock in 'PARTIAL_WAKE_LOCK GPSProvider' 'PARTIAL_WAKE_LOCK Navigation' 'PROXIMITY_SCREEN_OFF_WAKE_LOCK'; do
        ds_dumpsys_awake; [ "$ds_scene_busy" = 1 ] || fail "$lock"
    done
    mode=MODE_NORMAL; ds_media_playing || fail audio-normal
    mode=MODE_IN_COMMUNICATION; ds_media_playing && fail audio-call
    tether=AvailableState; cast=null; ds_sharing_clear || fail sharing-off
    tether=TetheredState; ds_sharing_clear && fail hotspot
    tether=AvailableState; cast=active; ds_sharing_clear && fail projection
    exit 0
) || exit 1
printf 'enable=1\nwhite=dev.keep\n' > "$DSLEEP_CONF"
wall=1800000000; screen=off; power=1; alarm=clear; busy=0; game=0; stuck=0; behave=ok
now() { echo "$wall"; }
# Git Bash has neither a Linux boot ID nor the Android boot identity.
ds_boot_id() { echo 11111111-2222-3333-4444-555555555555; }
ds_proc_start() { echo 123; }
ds_sharing_clear() { return 0; }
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
grep -Eq "^idle-v1 $$ 123 [0-9a-f-]+ [0-9]+ 1 clear$" "$DS_IDLE_FILE" || fail idle-lease
# A failed permission change must not replace the last valid lease.
if (chmod() { return 1; }; printf 'bad\n' | atomic_write "$DS_IDLE_FILE" 0600); then fail idle-chmod; fi
grep -q '^idle-v1 ' "$DS_IDLE_FILE" && [ ! -e "$DS_IDLE_FILE.tmp" ] || fail idle-atomic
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
