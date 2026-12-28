#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Build only a preview. Whole-app reports are immutable inputs, not approvals.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
version=$(python3 -B -c 'from rust.ci.bundle import VERSION; print(VERSION)')
ndkbin="$ANDROID_HOME/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin"
M=r4/runtime/Cargo.toml
out=out/r4/flash
mkdir -p "$out" candidate build
cargo fetch --locked --manifest-path "$M" --target aarch64-linux-android --target x86_64-unknown-linux-gnu
cargo test --manifest-path "$M" --locked --offline --features preview | tee "$out/runtime-tests.txt"
cargo clippy --manifest-path "$M" --locked --offline --features preview --all-targets -- -D warnings
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndkbin/aarch64-linux-android29-clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS='-C target-feature=+crt-static -C relocation-model=static -C link-arg=-static -C link-arg=-Wl,-z,max-page-size=16384'
cargo tree --manifest-path "$M" --target aarch64-linux-android --features preview --locked --offline -e normal,build >"$out/dependencies.txt"
cp r4/runtime/Cargo.lock "$out/runtime-Cargo.lock"
cargo rustc --manifest-path "$M" --target aarch64-linux-android --features preview --locked --offline --release --bin socfreqd-runtime -- -C "link-arg=-Wl,-Map=$PWD/build/preview.map"
arm=r4/runtime/target/aarch64-linux-android/release/socfreqd-runtime
"$ndkbin/llvm-nm" "$arm" >build/preview-symbols.txt
python3 r4/oracle/link_audit.py --preview
"$ndkbin/llvm-strip" "$arm" -o "$out/socfreqd"
node tools/fix_tls_align.js "$out/socfreqd"
PATH="$ndkbin:$PATH" pwsh -File tools/check_loadable.ps1 "$out/socfreqd" static | tee "$out/loader.txt"
sha256sum "$out/socfreqd" >"$out/preview.sha256"
[[ $(timeout 15 qemu-aarch64 "$out/socfreqd" version) == "$version" ]]
[[ $(timeout 15 qemu-aarch64 "$out/socfreqd" probe_min) == 'min=system' ]]
[[ $(timeout 15 qemu-aarch64 "$out/socfreqd" ai-context-version) == 2 ]]
timeout 15 qemu-aarch64 "$out/socfreqd" export >"$out/export.txt"
grep -Fxq "ver=${version#socfreqd }" "$out/export.txt"
grep -Fxq 'cpu_downonly=1' "$out/export.txt"
grep -Fxq 'cpu_min_lock=0' "$out/export.txt"
printf '%s\n' "$version" >"$out/version.txt"
cp "$out/socfreqd" candidate/socfreqd
python3 r4/package/preview.py
python3 rust/ci/installer.py --preview | tee "$out/installer.txt"
sha256sum -c "$out/preview.sha256"
cmp candidate/socfreqd "$out/socfreqd"
sha256sum candidate/* > "$out/artifacts.sha256"
