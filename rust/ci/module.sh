#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Mainline build: the production graph is R4 Rust only.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
mkdir -p out candidate build
bash r4/package/toolchain.sh
python3 -B r4/package/cleanroom.py --check | tee out/cleanroom.txt
bash rust/ci/test_sleep.sh
bash r4/package/preview.sh
