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
# Use the R3 post-parity program; never run a new command against old Beta4.
bash r4/oracle/validate.sh
cp build/cli.jsonl "$out/inputs.jsonl"
python3 - "$out/inputs.jsonl" <<'PY'
import json,sys
with open(sys.argv[1],'a') as f:
 for i,(args,data) in enumerate([(['probe_min'],''),(['score'],'120\tres/mipmap-hdpi/ic_launcher.png\n32\tres/drawable/logo.png\n'),(['score'],'图标\n'+'a'*300+'\nres/mipmap-mdpi/icon.webp\n'),(['labels'],'bad\napp.t\t/no.apk\n'),(['iconpath'],''),(['icon','/nonexistent.apk'],''),(['cap-probe','bad','1'],''),(['cap-probe','poll','0'],''),(['cap-probe','ebpf','31'],'')]):
  f.write(json.dumps(dict(name=f'r3-cli-{i}',args=args,stdin=data))+'\n')
PY
ra=rust-anything
$ra --version | tee "$out/tool.txt"
$ra app front-door --help >"$out/front-help.txt"
$ra app wire --help >"$out/wire-help.txt"
$ra obligations --help >"$out/obligations-help.txt"
$ra app lift --help >"$out/lift-help.txt"
$ra rules "$root" >"$out/rules.txt"
$ra analyze "$root" --lang c --whole-app --json >"$out/plan.json"
cat r4/appcases.jsonl >>"$out/inputs.jsonl"
python3 -B r4/oracle/metadata/fixtures.py
# The only varying values here are elapsed seconds and process accounting.
# Check actual times separately in cli_diff.py; do not normalize goals or event counts.
$ra app record "$root" --name socfreqd --inputs "$out/inputs.jsonl" --no-traps --timeout 8 \
  --normalize 'uptime=(?m)^[0-9]{3,12}$' --normalize 'duration=ms=[0-9]+' \
  --normalize 'cpu_time=task_us=[0-9]+' --normalize 'switches=vcsw=[0-9]+' \
  -- ./original | tee "$out/record.txt"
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
# The C harness compiles every translation unit in its source root. Its
# Linux setup needs the same Android properties adapter as the legacy job.
# Keep the original files intact for obligations, including their exports.
# The input has a conditional `main`; only rename that symbol in the
# shared-library build. No change to either CLI used for recording/replay.
cp tools/props_fallback.c "$root/props_fallback.c"
mkdir -p build/r4-cc
cat >build/r4-cc/cc <<'CC'
#!/usr/bin/env bash
set -euo pipefail
# rust-anything's C harness also builds a benchmark driver with its own main.
# Compile the project main as its own .o, leave the driver unchanged.
args=()
for item; do
  case "$item" in
    */build/whole/src/socfreqd.c) args+=("$R4_REF_OBJ");;
    *) args+=("$item");;
  esac
done
exec /usr/bin/cc "${args[@]}" -lz
CC
chmod +x build/r4-cc/cc
export R4_REF_OBJ="$PWD/build/r4-cc/main.o"
export CFLAGS="-I$PWD/tools/include -include limits.h -D_GNU_SOURCE"
/usr/bin/cc -fPIC -O1 -w $CFLAGS -Dmain=sf_reference_entry -c "$root/src/socfreqd.c" -o "$R4_REF_OBJ"
export PATH="$PWD/build/r4-cc:$PATH"
python3 r4/oracle/wire.py project
unit="$root/rust/core-load-rs"
$ra bridge "$root" observed-load.c --end-state scaffold --name core-load-rs | tee "$out/bridge-load.txt"
$ra record "$unit" --inputs "$out/load-inputs.jsonl" | tee "$out/record-load.txt"
$ra contract "$unit" >"$out/contract-load.txt"
cp r4/runtime/src/load.rs "$unit/src/port.rs"
cargo fmt --manifest-path "$unit/Cargo.toml"
$ra build "$unit"
$ra diff "$unit" | tee "$out/diff-load.txt"
$ra bench "$unit" | tee "$out/bench-load.txt"
$ra gate "$unit" --json | tee "$out/gate-load.json"
bash r4/oracle/thermal.sh
bash r4/oracle/battery.sh
bash r4/oracle/metadata/check.sh
python3 r4/oracle/wire.py wire | tee "$out/front.txt"
$ra app replay "$root" --build "$PWD/r4/runtime/target/release/socfreqd-runtime" | tee "$out/all-host.txt"
$ra app replay "$root" --build "qemu-aarch64 $out/socfreqd-preview" | tee "$out/all-arm.txt"
$ra app replay "$root" --build "$PWD/$root/rust/app/target/debug/socfreqd" --json >"$out/wired.json"
cp -r "$root/rust/app/src" "$out/front-src"
cp "$root/rust/app/Cargo.toml" "$out/door-manifest.txt"
cp "$root/rust/app-cases/replay-report.md" "$out/door-replay.md"

# The independent deliverable gate is never inferred from the lab workflow.
$ra obligations "$root" --evidence --json >"$out/wired-obligations.json"
check=0; $ra obligations "$root" --check --json >"$out/wired-check.json" || check=$?
lift=0; $ra app lift "$root" --json >"$out/lift.json" 2>"$out/lift.err" || lift=$?
python3 - "$out" "$check" "$lift" <<'PY'
import json,sys,pathlib
p=pathlib.Path(sys.argv[1]); d=json.loads((p/'wired-check.json').read_text());r=json.loads((p/'wired.json').read_text());x=json.loads((p/'lift.json').read_text())
evidence=json.loads((p/'wired-obligations.json').read_text())
assert not d['waived'] and not d['attested']
assert all(item['state']!='declared' for item in evidence['entries'])
assert all(item['declared']==0 for item in evidence['families'])
assert r['passed']==r['total']==evidence['sources']['cli_cases'] and r['total']>=59 and r['skipped']==0
import base64,zipfile
cases=p/'cases'
with zipfile.ZipFile(p/'metadata-fixtures/icon-batch.apk') as fixture:
    icon=fixture.read('res/mipmap-xxhdpi/ic_launcher.png')
for name in ('asset-icon-declared','asset-icon-detect'):
    output=(cases/(name+'.stdout')).read_bytes().strip()
    assert output.startswith(b'data:image/png;base64,') and base64.b64decode(output.split(b',',1)[1],validate=True)==icon
assert b'E/OPEN' in (cases/'asset-icon-open-error.stderr').read_bytes()
assert b'Hello' in (cases/'asset-labels.stdout').read_bytes() and b'Sample' in (cases/'asset-labels.stdout').read_bytes()
assert b'ic_launcher.png' in (cases/'asset-score.stdout').read_bytes()
for key,n in [('appinfo_label',390),('appinfo_iconpath',468)]:
    assert any(item['id']=='export:src/appinfo.c#'+key and item['state']=='matched' and item['rule']=='unit-fn' and item['case_count']==n for item in evidence['entries'])
assert any(item['id']=='export:src/adapt.c#thermal_type_ok' and item['state']=='matched' and item['rule']=='unit-fn' and item['case_count']>=500 for item in evidence['entries'])
assert r['fallback']['cases']==0 and r['fallback']['total']==r['total']
n={k:len(v) for k,v in d['blocking'].items()};clear=not any(n.values())
assert (int(sys.argv[2])==0)==clear
assert bool(x['lifted'])==(int(sys.argv[3])==0)
summary=dict(checked=n,cmd_replay=r['total'],fallback_count=r['fallback']['cases'],obligations_clear=clear,lifted=x['lifted'],deliverable=clear and x['lifted'])
print(summary);(p/'whole-summary.json').write_text(json.dumps(summary,indent=2))
if not summary['deliverable']:print('::warning::Whole-app delivery blocked; see out/r4/wired-check.json and lift.json. No production cutover.')
PY
# This is a supplementary state-machine check, not a closure of the official
# registry or proof that production sf-sensors implements every legacy API.
CC=/usr/bin/cc bash r4/oracle/adapt/check.sh
# ABI results below include output buffers. This supplements but never
# overwrites the official export ledger produced by rust-anything.
CC=/usr/bin/cc bash r4/oracle/resources/check.sh
