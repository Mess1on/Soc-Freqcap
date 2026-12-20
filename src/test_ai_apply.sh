#!/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
seed=$(mktemp "${TMPDIR:-/tmp}/ai-seed.XXXXXX")
sed '/^config cap; frame 0/,$d' "$ROOT/src/test_kin_protocol.sh" > "$seed"
. "$seed"; rm -f "$seed"
TMP=$T; CONF=$C
cp "$ROOT/socfreq.conf" "$CONF"
expect_fail_unchanged() {
  expected=$1; shift
  before=$(sha256sum "$CONF")
  if out=$(A "$@" 2>&1); then printf 'unexpected success: %s\n' "$*" >&2; exit 1; fi
  printf '%s\n' "$out" | rg -q -F "E/$expected"
  [ "$(sha256sum "$CONF")" = "$before" ]
}
expect_fail_unchanged AI_MODE ai_apply invalid FSM_BATTERY_BIAS=0:500
A conf_set STRATEGY smart >/dev/null
mkdir -p "$SOCFREQ_DATA_DIR/run"
learning_frame() {
  token=$(sha256sum "$CONF" | cut -d ' ' -f1)
  frame 1
  printf 'battery_bias=%s\nlearn_progress=%s\nlearn_rate=%s\nlearning_weight=250\n' "$@" >> "$S"
}
learning_frame 1 -1 80
expect_fail_unchanged AI_STALE ai_apply "$token" FSM_BATTERY_BIAS=0:300
learning_frame 0 -1 80
sed -i '/^kin_tune_axes=/d' "$S"
expect_fail_unchanged AI_INACTIVE ai_apply "$token" FSM_BATTERY_BIAS=0:300
learning_frame 0 -1 80
echo 'battery_bias=0' >> "$S"
expect_fail_unchanged AI_INACTIVE ai_apply "$token" FSM_BATTERY_BIAS=0:300
learning_frame 0 -1 80
expect_fail_unchanged BAD_KEY ai_apply "$token" FSM_ALPHA=0:300
expect_fail_unchanged BAD_KEY ai_apply "$token" FSM_TICK_S=2:3
expect_fail_unchanged RANGE ai_apply "$token" FSM_BATTERY_BIAS=0:501
expect_fail_unchanged BAD_ARGS ai_apply "$token" FSM_BATTERY_BIAS=0:100 FSM_BATTERY_BIAS=0:300
expect_fail_unchanged AI_STALE ai_apply "$token" FSM_BATTERY_BIAS=0:300 FSM_LEARN_RATE=50:200
expect_fail_unchanged RANGE ai_apply "$token" FSM_LEARN_PROGRESS=-1:-2
expect_fail_unchanged RANGE ai_apply "$token" FSM_LEARN_RATE=80:1001
A ai_apply "$token" FSM_BATTERY_BIAS=0:350 FSM_LEARN_PROGRESS=-1:200 FSM_LEARN_RATE=80:0 | rg -x 'OK 3'
for v in FSM_BATTERY_BIAS=350 FSM_LEARN_PROGRESS=200 FSM_LEARN_RATE=0; do rg -qxF "$v" "$CONF"; done
expect_fail_unchanged AI_STALE ai_apply "$token" FSM_LEARN_PROGRESS=200:-1
learning_frame 350 200 0
A ai_apply "$token" FSM_LEARN_PROGRESS=200:-1 | rg -x 'OK 1'
learning_frame 350 -1 0
(A ai_apply "$token" FSM_BATTERY_BIAS=350:700 >"$TMP/a" 2>&1; echo ok >>"$TMP/a") & p1=$!
(A ai_apply "$token" FSM_BATTERY_BIAS=350:800 >"$TMP/b" 2>&1; echo ok >>"$TMP/b") & p2=$!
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
