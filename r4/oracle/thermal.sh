#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# A real source export, not a second projection with the same spelling.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
root=build/whole
out="$PWD/out/r4"
u="$root/rust/thermal-type-rs"
ra=rust-anything
cmp src/adapt.c "$root/src/adapt.c"
cmp src/adapt.h "$root/src/adapt.h"
# The three getters read global state. Independent calls after fork only
# observe reset values, so explicitly leave them open for sequence tests.
$ra bridge "$root" src/adapt.c --name thermal-type-rs --end-state scaffold \
  --keep 'adapt_active: stateful; needs a sequence' \
  --keep 'adapt_batt_cut: stateful; needs a sequence' \
  --keep 'adapt_delta: stateful; needs a sequence' | tee "$out/thermal-bridge.txt"
cp "$u/rust-anything.json" "$out/thermal-manifest.json"
python3 - "$out" <<'PY'
from pathlib import Path
import json,sys
p=Path(sys.argv[1]); manifest=json.loads((p/'thermal-manifest.json').read_text())
assert [(x['file'],x['name']) for x in manifest['exports']]==[('src/adapt.c','thermal_type_ok')]
with (p/'thermal-inputs.jsonl').open('w') as f:
    for prefix in ['', 'gpu-', '温度', '已达到', 'CPU-hw-', 'soc_sensor-', 'bat_']:
        for suffix in ['TRIP','cpu','SoC','GPU','Thermal','triP0','', 'trip-CPU']:
            for pad in [0, 49, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64]:
                print(json.dumps({'fn':'thermal_type_ok','args':[prefix+'x'*pad+suffix]}),file=f)
PY
$ra record "$u" --inputs "$out/thermal-inputs.jsonl" | tee "$out/thermal-record.txt"
$ra contract "$u" >"$out/thermal-contract.txt"
cp r4/sensors/src/thermal_type.rs "$u/src/port.rs"
cargo fmt --manifest-path "$u/Cargo.toml"
$ra build "$u"
$ra diff "$u" | tee "$out/thermal-diff.txt"
$ra bench "$u" | tee "$out/thermal-bench.txt"
$ra gate "$u" --json | tee "$out/thermal-gate.json"
cp "$u/cases.jsonl" "$out/thermal-cases.jsonl"
python3 - "$out" <<'PY'
from pathlib import Path
import json,sys
p=Path(sys.argv[1]); gate=json.loads((p/'thermal-gate.json').read_text())
rows=[json.loads(x) for x in (p/'thermal-cases.jsonl').read_text().splitlines()]
assert gate['passed'] and not gate['failed'] and gate['behavior']['matched']==len(rows)>=500
assert all(r['fn']=='thermal_type_ok' and 'error' not in r and 'panic' not in r for r in rows)
PY
