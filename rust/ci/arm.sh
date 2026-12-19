#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Execute the exact stripped ELF under qemu-user. No daemon start or device writes.
set -euo pipefail
[[ $GITHUB_ACTIONS == true && $RUNNER_OS == Linux && $EUID != 0 ]]
if ! command -v qemu-aarch64 >/dev/null; then
  sudo apt-get update -qq
  sudo apt-get install -y -qq --no-install-recommends qemu-user
fi
qemu-aarch64 --version | head -1 | tee out/arm-smoke.txt
for arg in version ai-context-version status ai-active-mode; do
  rc=0;timeout 15 qemu-aarch64 candidate/socfreqd "$arg" >build/"$arg.arm" || rc=$?
  cmp build/"$arg.arm" out/"$arg.txt"
  [[ $rc == 0 && $arg != ai-active-mode || $rc == 1 && $arg == ai-active-mode ]]
  echo "$arg match rc=$rc" | tee -a out/arm-smoke.txt
done
