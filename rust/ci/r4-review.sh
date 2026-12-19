#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# This is a migration checkpoint. A blocked obligations check does not make
# a passing unit gate a release gate. Report it separately and never attest.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
out="$PWD/out/r4"; mkdir -p "$out"
root=build/whole
mkdir -p "$root/rust"
cp -r src "$root/src"
cp rust/obligations-source.toml "$root/rust/"
# Read-only commands only. This snapshot uses the already-built baseline;
# a distinct post-parity replay is required before any Android cutover.
cp build/ref "$root/original"
cp build/cli.jsonl "$out/inputs.jsonl"
ra=rust-anything
$ra --version | tee "$out/tool.txt"
$ra app front-door --help >"$out/front-help.txt"
$ra app wire --help >"$out/wire-help.txt"
$ra obligations --help >"$out/obligations-help.txt"
$ra app lift --help >"$out/lift-help.txt"
$ra rules "$root" >"$out/rules.txt"
$ra analyze "$root" --lang c --whole-app --json >"$out/plan.json"
$ra app record "$root" --name socfreqd --inputs "$out/inputs.jsonl" --no-traps --timeout 5 -- ./original | tee "$out/record.txt"
$ra app replay "$root" | tee "$out/original.txt"
$ra obligations "$root" --evidence --json >"$out/obligations.json"
rc=0; $ra obligations "$root" --check --json >"$out/check.json" 2>"$out/check.err" || rc=$?
printf '%s\n' "$rc" >"$out/check.rc"
python3 - "$out" "$rc" <<'PY'
import json,sys,pathlib
p=pathlib.Path(sys.argv[1]); d=json.loads((p/'check.json').read_text())
print('Whole-app obligations check rc='+sys.argv[2],d.keys())
print('Whole-app gate pending; do not cut over')
PY
cp -r "$root/rust/app-cases" "$out/cases"
$ra app front-door "$root" | tee "$out/front.txt"
cp -r "$root/rust/app/src" "$out/front-src"
cp "$root/rust/app/Cargo.toml" "$out/door-manifest.txt"
cp "$root/rust/app-cases/replay-report.md" "$out/door-replay.md"
