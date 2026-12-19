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
cc -O2 -Itools/include src/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c -o build/ref -lz -lm
for arg in version ai-context-version ai-active-mode status; do
  rc=0; timeout 5 build/ref "$arg" >out/"$arg.txt" || rc=$?
  echo "$arg: $rc $(head -c 120 out/"$arg.txt")"
  [[ $rc == 0 || ( $arg == ai-active-mode && $rc == 1 ) ]]
done
cc -O2 -DSF_TEST -Itools/include src/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c -o build/ref-test -lz -lm
