#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Runs only inside an ephemeral Linux runner. No root daemon or sysfs mounts.
set -euo pipefail
[[ $RUNNER_OS == Linux && $GITHUB_ACTIONS == true && $EUID != 0 ]]
if [[ ! -d /data/local/tmp ]]; then sudo install -d -m 0700 -o "$USER" /data/local/tmp; fi
base=$(mktemp -d /data/local/tmp/rust-soc.XXXXXXXX)
flags=(-D_GNU_SOURCE -include limits.h -O2 -ffp-contract=off -Itools/include -ffunction-sections -fdata-sections -Wl,--gc-sections)
libs=(-lz -ldl -lpthread -lm)
for variant in ref new; do
  dir=src; link=()
  if [[ $variant == new ]]; then dir=build/wired;link=(build/libpolicy.a);fi
  root="$base/$variant"; mkdir -p "$root/mod" "$root/data/run"
  macro=("-DSF_MODDIR=\"$root/mod\"" "-DSF_DATADIR=\"$root/data\"" "-DTMP_RUN=\"$root/tmp\"")
  src=("$dir"/{adapt,appinfo,icon}.c tools/props_fallback.c)
  cc "${flags[@]}" "${macro[@]}" -DSF_TEST -DSF_ALGO_ONLY "$dir/socfreqd.c" "${src[@]}" "${link[@]}" "${libs[@]}" -o build/check-"$variant"
  cc "${flags[@]}" "${macro[@]}" -DSF_TEST "$dir/test_kin_native.c" "${src[@]}" "${link[@]}" "${libs[@]}" -o build/kin-"$variant"
  timeout 30 build/kin-"$variant" | tee out/kin-"$variant".txt
  for suite in algo fas threads ktune v25; do
    # Each run sees a fresh scratch namespace; retain earlier ledgers for inspection.
    mv "$root" "$base/$variant-before-$suite"
    mkdir -p "$root/tmp" "$root/mod" "$root/data/run"
    args=("$suite"); if [[ $suite == ktune || $suite == v25 ]]; then args+=("$root/tmp");fi
    rc=0; timeout 40 build/check-"$variant" "${args[@]}" >out/"$suite-$variant.txt" 2>&1 || rc=$?
    echo "$suite $variant: rc=$rc"; tail -3 out/"$suite-$variant.txt"
    echo "$rc" >out/"$suite-$variant.rc"
  done
  if test -f rust/ci/opp.c; then
    cc "${flags[@]}" "${macro[@]}" -I"$dir" -DSF_TEST rust/ci/opp.c "${src[@]}" "${link[@]}" "${libs[@]}" -o build/opp-"$variant"
    timeout 30 build/opp-"$variant" >build/opp-"$variant".txt
  fi
done
for suite in algo fas threads ktune v25; do
  test "$(cat out/"$suite-ref.rc")" = 0 && test "$(cat out/"$suite-new.rc")" = 0 || { grep -E 'FAIL|失败|✗' out/"$suite-new.txt" | head -20;exit 1; }
done
cmp out/kin-{ref,new}.txt
if test -f rust/ci/opp.c; then
  cmp build/opp-{ref,new}.txt
  wc -l build/opp-new.txt | tee out/opp.txt
  sha256sum build/opp-*.txt | tee -a out/opp.txt
fi
