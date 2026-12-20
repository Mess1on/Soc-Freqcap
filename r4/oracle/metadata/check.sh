#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Execute the two production exports on real, bounded synthetic ZIPs. No device paths.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
root=build/whole
out="$PWD/out/r4"
u="$root/rust/app-metadata-rs"
ra=rust-anything
cmp src/appinfo.c "$root/src/appinfo.c"
$ra bridge "$root" src/appinfo.c --name app-metadata-rs --end-state scaffold | tee "$out/metadata-bridge.txt"
cp "$u/rust-anything.json" "$out/metadata-manifest.json"
cp "$u/src/port.rs" "$out/metadata-template.rs"
python3 - "$u" "$out" <<'PY'
import json,sys,shutil
from pathlib import Path as P
u,out=map(P,sys.argv[1:]); manifest=json.loads((out/'metadata-manifest.json').read_text())
assert {f['name'] for f in manifest['exports']}=={'appinfo_label','appinfo_iconpath'}
for f in manifest['exports']:
    assert f['file']=='src/appinfo.c' and [x['ts_type'] for x in f['params']]==['string','buffer','len:1'],f
# Share the production crate with the standalone command. Do not duplicate a decoder.
shutil.copytree('r4/resources',u.parent/'resources',ignore=shutil.ignore_patterns('target','.git'))
p=u/'Cargo.toml';t=p.read_text();assert t.count('[dependencies]')==1
p.write_text(t.replace('[dependencies]', '[dependencies]\nsf-resources = { path = "../resources" }'))
PY
# The unmodified original writes out[0] unconditionally on iconpath. Never give
# it a null or zero-sized buffer. Use only these 858 prevalidated inputs.
$ra record "$u" --count 0 --inputs "$out/metadata-inputs.jsonl" | tee "$out/metadata-record.txt"
cp "$u/cases.jsonl" "$out/metadata-cases.jsonl"
python3 - "$out" <<'PY'
import hashlib,json,sys
from pathlib import Path as P
out=P(sys.argv[1]);files=json.loads((out/'metadata-files.json').read_text())
for name,digest in files.items():
    p=out/'metadata-fixtures'/name
    assert (not p.exists()) if digest is None else hashlib.sha256(p.read_bytes()).hexdigest()==digest
rows=[json.loads(x) for x in (out/'metadata-cases.jsonl').read_text().splitlines()]
assert len(rows)==858
for f in ('appinfo_label','appinfo_iconpath'):
    part=[r for r in rows if r['fn']==f];assert len(part)==(390 if f=='appinfo_label' else 468)
    assert all('ok' in r and 'error' not in r and 'out' in r['ok'] for r in part)
    assert {r['ok']['return'] for r in part}=={0,1}
    assert any(r['ok']['return']==1 and not r['ok']['out'].startswith('00') for r in part)
PY
$ra contract "$u" >"$out/metadata-contract.txt"
cp r4/oracle/metadata/port.rs "$u/src/port.rs"
cargo fmt --manifest-path "$u/Cargo.toml"
$ra build "$u"
$ra diff "$u" | tee "$out/metadata-diff.txt"
$ra bench "$u" | tee "$out/metadata-bench.txt"
$ra gate "$u" --json | tee "$out/metadata-gate.json"
python3 - "$out" <<'PY'
import json,sys,pathlib
x=json.loads((pathlib.Path(sys.argv[1])/'metadata-gate.json').read_text())
assert x['passed'] and not x['failed'] and x['behavior']==dict(matched=858,total=858)
assert not x['comparison']['dropped'] and not x['comparison']['known_diffs']
PY
