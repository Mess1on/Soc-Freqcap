#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
# Keep the GPL diagnostic as a separate executable. Never attach a probe here.
ndkbin="$ANDROID_HOME/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin"
"$ndkbin/aarch64-linux-android29-clang" -O2 -static -s -Wl,-z,max-page-size=16384 native/ktufps/{ktufps,fps_proc,fps_symbols,fps_trace,fps_bpf,fps_sample}.c -o candidate/ktufps
node tools/fix_tls_align.js candidate/ktufps
qemu-aarch64 candidate/ktufps --version | tee out/probe.txt
cc -O2 native/ktufps/tests/test_ktufps.c native/ktufps/{fps_proc,fps_symbols,fps_sample}.c -o build/test-probe
build/test-probe | tee -a out/probe.txt
python3 src/test_module_detection.py | tee out/detection.txt
bash src/test_install_merge.sh >out/migration.txt || { grep -F 'FAIL' out/migration.txt;exit 1; }
tail -3 out/migration.txt
bash src/test_watchdog.sh >out/watchdog.txt || { cat out/watchdog.txt;exit 1; }
tail -3 out/watchdog.txt
python3 rust/ci/bundle.py stage | tee out/stage.txt
python3 rust/ci/installer.py | tee out/installer.txt
sha256sum candidate/* | tee out/stage-sha256.txt
python3 rust/ci/installer.py --r4 | tee out/r4/installer.txt
sha256sum -c out/stage-sha256.txt | tee out/r4/unchanged-payload.txt
# Isolated, explicitly labelled preview. Never overwrite the oracle or the lift report.
bash r4/package/preview.sh
sha256sum -c out/stage-sha256.txt | tee out/r4/unchanged-after-preview.txt

