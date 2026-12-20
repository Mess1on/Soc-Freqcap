#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# The C ABI cannot safely record an arbitrary struct pointer. Use a bounded
# scalar projection, invoke the original symbol, never hand-close its row.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
root=build/whole
u="$root/rust/battery-step-rs"
out="$PWD/out/r4"
cmp src/adapt.c "$root/src/adapt.c"
cmp src/adapt.h "$root/src/adapt.h"
cat >"$root/battery-view.c" <<'C'
#include "src/adapt.h"
int sf_battery_step(int capacity, int charging, int enabled, int low, int low_cut, int critical, int critical_cut) {
    struct adapt_cfg cfg = {0};
    cfg.batt=enabled; cfg.batt_low=low; cfg.batt_low_cut=low_cut;
    cfg.batt_crit=critical; cfg.batt_crit_cut=critical_cut;
    return batt_cut_pct(capacity, charging, &cfg);
}
C
cp "$root/battery-view.c" "$out/"
python3 - "$out" <<'PY'
from pathlib import Path
import json, sys, itertools
with (Path(sys.argv[1])/'battery-inputs.jsonl').open('w') as f:
    for cap,plug,on,profile in itertools.product(range(-1,102),[0,1],[0,1],[(20,5,10,10),(40,10,30,3),(1,0,0,0),(70,4,70,6),(10,8,25,1)]):
        print(json.dumps({'fn':'sf_battery_step','args':[cap,plug,on,*profile]}),file=f)
PY
rust-anything bridge "$root" battery-view.c --name battery-step-rs --end-state scaffold
# No randomized C signed overflow: use only the enumerated field ranges.
rust-anything record "$u" --count 0 --inputs "$out/battery-inputs.jsonl" | tee "$out/battery-record.txt"
rust-anything contract "$u" > "$out/battery-contract.txt"
cp r4/sensors/src/battery.rs "$u/src/port.rs"
cargo fmt --manifest-path "$u/Cargo.toml"
rust-anything build "$u"
rust-anything diff "$u" | tee "$out/battery-diff.txt"
rust-anything bench "$u" | tee "$out/battery-bench.txt"
rust-anything gate "$u" --json | tee "$out/battery-gate.json"
cp "$u/cases.jsonl" "$out/battery-cases.jsonl"
python3 - "$out" <<'PY'
import json,sys,pathlib
p=pathlib.Path(sys.argv[1]);g=json.loads((p/'battery-gate.json').read_text())
assert g['passed'] and not g['failed'] and g['behavior']==dict(matched=2060,total=2060)
assert not g['comparison']['dropped'] and not g['comparison']['known_diffs']
assert len((p/'battery-cases.jsonl').read_text().splitlines())==2060
PY
