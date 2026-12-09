#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
TMP=$(mktemp -d)
trap 'rm -rf -- "$TMP"' EXIT
export SOCFREQ_DATA_DIR="$TMP/data" SOCFREQ_CONTEXT_ROOT="$TMP/hw"
mkdir -p "$SOCFREQ_DATA_DIR"
CONF="$SOCFREQ_DATA_DIR/socfreq.conf"
cp "$ROOT/socfreq.conf" "$CONF"
A() { sh "$ROOT/api.sh" "$@"; }
expect_fail_unchanged() {
  expected=$1; shift
  before=$(sha256sum "$CONF")
  if out=$(A "$@" 2>&1); then printf 'unexpected success: %s\n' "$*" >&2; exit 1; fi
  printf '%s\n' "$out" | rg -q -F "E/$expected"
  [ "$(sha256sum "$CONF")" = "$before" ]
}
expect_fail_unchanged AI_MODE ai_apply FSM_ALPHA=0:500
A conf_set STRATEGY smart >/dev/null
expect_fail_unchanged BAD_KEY ai_apply FSM_TEMP_IN=75:80
expect_fail_unchanged RANGE ai_apply FSM_ALPHA=0:1001
expect_fail_unchanged RANGE ai_apply FSM_TICK_S=2:001
expect_fail_unchanged BAD_ARGS ai_apply FSM_ALPHA=0:100 FSM_ALPHA=0:300
expect_fail_unchanged AI_STALE ai_apply FSM_ALPHA=0:300 FSM_LEARN_RATE=50:200
expect_fail_unchanged RANGE ai_apply FSM_ALPHA=0:300 FSM_LEARN_RATE=100:501
A ai_apply FSM_ALPHA=0:350 FSM_LEARN_RATE=100:180 FSM_TICK_S=2:4 | rg -x 'OK 3'
for v in FSM_ALPHA=350 FSM_LEARN_RATE=180 FSM_TICK_S=4; do rg -qxF "$v" "$CONF"; done
expect_fail_unchanged AI_STALE ai_apply FSM_ALPHA=0:300
# Normal writes and AI apply serialize on the same lock.
(A ai_apply FSM_ALPHA=350:700 >"$TMP/a" 2>&1; echo ok >>"$TMP/a") & p1=$!
(A ai_apply FSM_ALPHA=350:800 >"$TMP/b" 2>&1; echo ok >>"$TMP/b") & p2=$!
wait "$p1" || :; wait "$p2" || :
[ "$(rg -l -x 'ok' "$TMP/a" "$TMP/b" | wc -l)" -eq 1 ]
[ "$(rg -l -x 'E/AI_STALE' "$TMP/a" "$TMP/b" | wc -l)" -eq 1 ]
[ ! -d "$SOCFREQ_DATA_DIR/.api-write.lock" ]
before=$(sha256sum "$CONF")
A ai_snapshot >"$TMP/stats"
rg -qx 'telemetry_version=1' "$TMP/stats"
if rg -v '^(telemetry_version=1|(cpuLoadPct|gpuLoadPct|temperatureC|batteryPct)=[0-9]+)$' "$TMP/stats"; then exit 1; fi
[ "$(sha256sum "$CONF")" = "$before" ]
export SOCFREQ_DATA_DIR="$TMP/no-install"
if out=$(A ai_snapshot 2>&1); then exit 1; fi
[ "$out" = E/NO_CONF ] && [ ! -e "$SOCFREQ_DATA_DIR" ]
printf '%s\n' 'PASS: strategy, allowlist, range, atomic commit, stale/race, telemetry and no migration'
