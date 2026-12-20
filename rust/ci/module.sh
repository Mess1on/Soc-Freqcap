#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
mkdir -p out build
# The candidate is built outside this checkout; reference compilers never run here.
bash r4/package/toolchain.sh
python3 -B r4/package/cleanroom.py
python3 src/test_module_detection.py | tee out/detection.txt
bash src/test_install_merge.sh >out/migration.txt || { tail -30 out/migration.txt;exit 1; }
tail -3 out/migration.txt
bash src/test_watchdog.sh >out/watchdog.txt || { cat out/watchdog.txt;exit 1; }
tail -3 out/watchdog.txt
if ! command -v rg >/dev/null; then sudo apt-get update -qq; sudo apt-get install -y -qq ripgrep; fi
bash src/test_kin_protocol.sh | tee out/kin-protocol.txt
bash src/test_ai_apply.sh | tee out/ai-apply.txt
bash src/test_ai_context.sh | tee out/ai-context.txt
node src/test_ui_parity.js | tee out/ui-parity.txt
(cd server && python3 -B -m unittest -q) 2>&1 | tee out/backend.txt
npm install --no-fund --no-audit --ignore-scripts --prefix "$RUNNER_TEMP/soc-web" jsdom@26.1.0
export NODE_PATH="$RUNNER_TEMP/soc-web/node_modules"
node src/test_cloud_ui.js | tee out/cloud-ui.txt
