#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
[[ $GITHUB_ACTIONS = true && $RUNNER_OS = Linux && $EUID != 0 ]]
mkdir -p out/r4
# Independently lint/test each crate, collecting all failures in one run.
err=0
for module in resources device events diagnostics foreground sensors fas runtime; do
 m="r4/$module/Cargo.toml"
 cargo test --manifest-path "$m" 2>&1 | tee "out/r4/$module-tests.txt" || err=1
 cargo clippy --manifest-path "$m" --all-targets -- -D warnings 2>&1 | tee "out/r4/$module-clippy.txt" || err=1
 cargo check --manifest-path "$m" --target aarch64-linux-android 2>&1 | tee "out/r4/$module-android.txt" || err=1
done
[[ $err = 0 ]]
python3 r4/oracle/freeze.py
(
 cd build/r3-ref
 python3 rust/ci/wire.py
 python3 rust/ci/fast.py
 cargo build --manifest-path rust/app/Cargo.toml --release --features daemon
 # Use explicit non-privileged device fixture paths. Never start the original
 # on an untrusted command or use /data/adb as the original's data directory.
 mkdir -p ../whole/fixture/{data,mod,run}
 gcc -D_GNU_SOURCE -include limits.h -Itools/include -O2 -ffp-contract=off -ffunction-sections -fdata-sections -Wl,--gc-sections \
   '-DSF_DATADIR="fixture/data"' '-DSF_MODDIR="fixture/mod"' '-DTMP_RUN="fixture/run"' \
   build/cap/{socfreqd,adapt,icon,appinfo}.c tools/props_fallback.c \
   rust/app/target/release/libpolicy.a -lz -ldl -lpthread -lm -o ../whole/original
)
cargo build --manifest-path r4/runtime/Cargo.toml --release
bin=r4/runtime/target/release/socfreqd-runtime
rust-anything app replay build/cli --build "$PWD/$bin" | tee out/r4/direct-cli.txt
grep -F '12/12 cases passed' out/r4/direct-cli.txt
python3 r4/oracle/cli_diff.py "$bin" | tee out/r4/cli-diff.txt
SF_RESOURCES_ORACLE="$PWD/build/whole/original" SF_RESOURCES_CANDIDATE="$PWD/$bin" \
  cargo test --manifest-path r4/resources/Cargo.toml --test cli -- --test-threads=1 | tee out/r4/resources-ab.txt
ndkbin="$ANDROID_HOME/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndkbin/aarch64-linux-android29-clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS='-C target-feature=+crt-static -C relocation-model=static -C link-arg=-static -C link-arg=-Wl,-z,max-page-size=16384'
cargo tree --manifest-path r4/runtime/Cargo.toml --target aarch64-linux-android --locked -e normal,build | tee out/r4/dependencies.txt
cp r4/runtime/Cargo.lock out/r4/runtime-Cargo.lock
# A fresh preview target cannot reuse the mixed R3 object files.
cargo rustc --manifest-path r4/runtime/Cargo.toml --target aarch64-linux-android --locked --release --bin socfreqd-runtime -- -C "link-arg=-Wl,-Map=$PWD/build/r4-link.map"
arm=r4/runtime/target/aarch64-linux-android/release/socfreqd-runtime
"$ndkbin/llvm-nm" "$arm" >build/r4-symbols.txt
python3 r4/oracle/link_audit.py
if grep -E ' [TtU] (sf_(boot|begin|daily|cli|finish|screen|sample|game)|appinfo_label|icon_from_apk)$' build/r4-symbols.txt;then exit 1;fi
"$ndkbin/llvm-strip" "$arm" -o out/r4/socfreqd-preview
node tools/fix_tls_align.js out/r4/socfreqd-preview
PATH="$ndkbin:$PATH" pwsh -File tools/check_loadable.ps1 out/r4/socfreqd-preview static | tee out/r4/loader.txt
sha256sum out/r4/socfreqd-preview | tee out/r4/preview.sha256
rust-anything app replay build/cli --build "qemu-aarch64 $PWD/out/r4/socfreqd-preview" | tee out/r4/arm-cli.txt
grep -F '12/12 cases passed' out/r4/arm-cli.txt
