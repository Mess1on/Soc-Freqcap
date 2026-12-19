#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
ra=rust-anything
$ra --version
$ra analyze src --lang c --whole-app --json >out/plan.json
$ra analyze src --lang c -o out/plan.md
$ra rules src | tee out/rules.txt
$ra explain status c | tee out/c-support.txt
$ra app record --help >out/cli.txt
$ra bridge --help >>out/cli.txt
$ra gate --help >>out/cli.txt
$ra app replay --help >>out/cli.txt
$ra obligations src --json >out/obligations.json
head -c 2000 out/plan.md
mkdir -p build
cc -D_GNU_SOURCE '-DSF_VERSION="2.6 KTU Cap-only Rust"' -include limits.h -O2 -ffp-contract=off -Itools/include src/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c -o build/ref -lz -lm
for arg in version ai-context-version ai-active-mode status; do
  rc=0; timeout 5 build/ref "$arg" >out/"$arg.txt" || rc=$?
  echo "$arg: $rc $(head -c 120 out/"$arg.txt")"
  [[ $rc == 0 || ( $arg == ai-active-mode && $rc == 1 ) ]]
done
cc -D_GNU_SOURCE -include limits.h -O2 -ffp-contract=off -DSF_TEST -Itools/include src/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c -o build/ref-test -lz -lm
mkdir -p build/oracle build/cli
python3 rust/ci/decisions.py
python3 rust/ci/cases.py
cp build/oracle/decision.c out/
cc -O2 -Wall -Werror -c build/oracle/decision.c -o build/decision.o
cp build/ref build/cli/original
# Unknown arguments start the real daemon: only exercise the explicit read-only corpus.
$ra app record build/cli --inputs "$PWD/build/cli.jsonl" --no-traps --timeout 5 -- ./original | tee out/cli-record.txt
$ra app replay build/cli | tee out/cli-reference.txt
cp -r build/cli/rust/app-cases out/
$ra analyze build/oracle --lang c -o out/functions.md
$ra rules build/oracle
$ra bridge build/oracle decision.c --end-state scaffold --name decision-rs
crate=build/oracle/rust/decision-rs
cp "$crate/src/port.rs" out/template.rs
cp "$crate/src/lib.rs" out/bridge.rs
cp "$crate/Cargo.toml" out/manifest.txt
$ra record "$crate" --inputs "$PWD/build/inputs.jsonl" | tee out/record.txt
$ra cases "$crate" >out/cases.txt
$ra brief "$crate" >out/brief.txt
$ra contract "$crate" | tee out/contract.txt
cp "$crate/cases.jsonl" out/
