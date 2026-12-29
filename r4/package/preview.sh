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
# Reject missing/legacy CLI implementations before sealing the paired API.
# No module path is supplied; the read-only command must reject it before I/O.
rc=0
timeout 15 qemu-aarch64 "$out/socfreqd" api-status >"$out/api-status-args.txt" || rc=$?
[[ $rc == 2 && ! -s "$out/api-status-args.txt" ]]
# Verify that both transaction commands are present in the shipped ELF.
# No lock or write arguments are supplied. Never target a real installation.
rc=0
timeout 15 qemu-aarch64 "$out/socfreqd" file-tx 8<&- >"$out/file-tx.txt" 2>"$out/file-tx.err" || rc=$?
[[ $rc == 8 && ! -s "$out/file-tx.txt" ]] && grep -Fxq 'E/BUSY' "$out/file-tx.err" || exit 1
rc=0
timeout 15 qemu-aarch64 "$out/socfreqd" scene-tx 8<&- >"$out/scene-tx.txt" 2>"$out/scene-tx.err" || rc=$?
[[ $rc == 1 && ! -s "$out/scene-tx.txt" ]] && grep -Fxq 'E/BAD_ARGS' "$out/scene-tx.err" || exit 1
printf '%s\n' "$version" >"$out/version.txt"
cp "$out/socfreqd" candidate/socfreqd
python3 r4/package/preview.py
python3 rust/ci/installer.py --preview | tee "$out/installer.txt"
sha256sum -c "$out/preview.sha256"
cmp candidate/socfreqd "$out/socfreqd"
sha256sum candidate/* > "$out/artifacts.sha256"
