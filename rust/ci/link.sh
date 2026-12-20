#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
core=r4/core-crate/Cargo.toml
cargo test --manifest-path "$core" --offline | tee out/r4-core.txt
cargo clippy --manifest-path "$core" --all-targets --offline -- -D warnings
python3 rust/ci/wire.py
M=rust/app/Cargo.toml
mkdir -p build/tmp
# Keep formatted copies for review. Do not edit the Git checkout or recording.
cp -r rust build/review
for f in build/review/{app/opp,app/runtime,smart/mod,adaptive/mod,frames/mod}.rs; do rustfmt --edition 2021 "$f"; done
(cd build/review; tar czf ../../out/review.tgz */*.rs)
cargo test --manifest-path "$M" | tee out/test.txt
cargo clippy --manifest-path "$M" --all-targets --features daemon -- -D warnings
cargo build --manifest-path "$M" --release
cp rust/app/target/release/libpolicy.a build/libpolicy.a
flags=(-D_GNU_SOURCE -include limits.h -O2 -ffp-contract=off -Itools/include -ffunction-sections -fdata-sections -Wl,--gc-sections)
libs=(-lz -ldl -lpthread -lm)
for unit in adaptive frames smart ledger config; do
  extra=()
  if [[ $unit == smart || $unit == ledger || $unit == config ]]; then extra=(src/{adapt,icon,appinfo}.c tools/props_fallback.c); fi
  cc "${flags[@]}" -Isrc rust/"$unit"/compare.c "${extra[@]}" build/libpolicy.a "${libs[@]}" -o build/"$unit"
  timeout 30 build/"$unit" | tee out/"$unit.txt"
done
cargo build --manifest-path "$M" --release --features daemon
cc "${flags[@]}" rust/ci/cycle.c rust/app/target/release/libpolicy.a "${libs[@]}" -o build/cycle
timeout 5 build/cycle | tee out/cycle.txt
grep -Fxq 'OB|W|W|R|P|YS|CSFG|CSFG|CSFH|CSFHD|CSFD|E' out/cycle.txt
host=(build/wired/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c)
cc "${flags[@]}" '-DSF_VERSION="2.6 R3 Down Only"' "${host[@]}" rust/app/target/release/libpolicy.a "${libs[@]}" -o build/cli/socfreqd
rust-anything app replay build/cli --build ./socfreqd | tee out/cli-candidate.txt
cp build/cli/rust/app-cases/replay-report.md out/replay.md
if test -f rust/ci/parity.sh; then bash rust/ci/parity.sh; fi
# Explicit post-parity cap-only contract. Old tests exercise the unchanged port;
# the final candidate below is checked against the new game-exempt contract.
python3 rust/ci/fast.py
cc "${flags[@]}" build/cap/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c rust/app/target/release/libpolicy.a "${libs[@]}" -o build/cli/fast
rust-anything app replay build/cli --build ./fast | tee out/cli-fast.txt
if test -f rust/ci/fast.c;then
  cc "${flags[@]}" -DSF_TEST -Ibuild/cap '-DTMP_RUN="/data/local/tmp/sf-cap-test"' '-DSF_DATADIR="/data/local/tmp/sf-cap-data"' '-DSF_MODDIR="/data/local/tmp/sf-cap-mod"' rust/ci/fast.c build/cap/{adapt,icon,appinfo}.c tools/props_fallback.c build/libpolicy.a "${libs[@]}" -o build/cap-test
  timeout 20 build/cap-test | tee out/fast.txt
fi
mkdir -p /data/local/tmp/sf-lookup
cp games.txt /data/local/tmp/sf-lookup/games.txt
cc "${flags[@]}" -DSF_TEST -Ibuild/cap '-DSF_DATADIR="/data/local/tmp/sf-lookup"' rust/ci/game_bench.c build/cap/{adapt,icon,appinfo}.c tools/props_fallback.c build/libpolicy.a "${libs[@]}" -o build/game_bench
timeout 35 build/game_bench | tee out/game-bench.txt
# NDK 30's static libc.a embeds another Rust std (duplicate rust_eh_personality).
# Match the existing standalone toolchain instead of accepting duplicate symbols.
ndk="$ANDROID_HOME/ndk/27.2.12479018"
if [[ ! -d $ndk/toolchains ]]; then
  manager=$(find "$ANDROID_HOME/cmdline-tools" -name sdkmanager -type f | sort -V | tail -1)
  test -x "$manager"
  "$manager" --install 'ndk;27.2.12479018' >build/ndk-install.txt || { tail -20 build/ndk-install.txt; exit 1; }
fi
head -2 "$ndk/source.properties" | tee out/ndk.txt
ndkbin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
cc="$ndkbin/aarch64-linux-android29-clang"
rustup target add aarch64-linux-android
cargo build --manifest-path "$M" --release --features daemon --target aarch64-linux-android
mkdir candidate
"$cc" -O2 -ffp-contract=off -static -D_GNU_SOURCE -include limits.h -fdata-sections -ffunction-sections -Wl,--gc-sections,-z,max-page-size=16384 build/cap/{socfreqd,adapt,icon,appinfo}.c rust/app/target/aarch64-linux-android/release/libpolicy.a -lz -lm -ldl -o build/socfreqd
"$ndkbin/llvm-nm" build/socfreqd | grep -E ' [Tt] (main|sf_|rs_)' | tee out/linked-symbols.txt
"$ndkbin/llvm-strip" build/socfreqd -o candidate/socfreqd
node tools/fix_tls_align.js candidate/socfreqd
export PATH="$ndkbin:$PATH"
pwsh -File tools/check_loadable.ps1 candidate/socfreqd static | tee out/loader.txt
sha256sum candidate/socfreqd | tee out/arm64.sha256
if test -f rust/ci/arm.sh; then bash rust/ci/arm.sh; fi
bash r4/oracle/isolated.sh
