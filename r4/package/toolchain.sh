#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
mkdir -p build out
ndk="$ANDROID_HOME/ndk/27.2.12479018"
if [[ ! -d $ndk/toolchains ]]; then
  manager=$(find "$ANDROID_HOME/cmdline-tools" -name sdkmanager -type f | sort -V | tail -1)
  test -x "$manager"
  "$manager" --install 'ndk;27.2.12479018' >build/ndk-install.txt || { tail -20 build/ndk-install.txt; exit 1; }
fi
head -2 "$ndk/source.properties" | tee out/ndk.txt
rustup target add aarch64-linux-android
if ! command -v qemu-aarch64 >/dev/null; then
  sudo apt-get update -qq
  sudo apt-get install -y -qq --no-install-recommends qemu-user
fi
qemu-aarch64 --version | head -1 | tee out/qemu.txt
