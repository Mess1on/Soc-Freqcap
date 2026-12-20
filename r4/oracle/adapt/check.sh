#!/usr/bin/env bash
# Offline golden differential for the frozen src/adapt.c API.
set -euo pipefail
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)
HERE="$ROOT/r4/oracle/adapt"
BUILD="$ROOT/build/r4-adapt"
OUT="$ROOT/out/r4"
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
[[ ! -e $BUILD && ! -L $BUILD ]]
mkdir -p "$BUILD/c-fixture" "$BUILD/rust-fixture" "$OUT"

for tool in python3 rustc; do
  command -v "$tool" >/dev/null || { echo "missing required tool: $tool" >&2; exit 2; }
done
CC=${CC:-cc}
if ! command -v "$CC" >/dev/null; then
  echo "missing C compiler: $CC (required by remote CI; no local build was attempted here)" >&2
  exit 2
fi

python3 "$HERE/generate.py" --root "$ROOT" --build "$BUILD" 
"$CC" -std=c11 -O0 -g -fno-strict-aliasing \
  -I"$ROOT/src" "$BUILD/c_runner.c" -o "$BUILD/c_runner"
rustc --edition=2021 -C debuginfo=1 "$HERE/rust_model.rs" -o "$BUILD/rust_runner"

"$BUILD/c_runner" "$BUILD/c-fixture" < "$BUILD/cases.tsv" > "$BUILD/c.tsv"
ADAPT_FIXTURE_ROOT="$BUILD/rust-fixture" "$BUILD/rust_runner" < "$BUILD/cases.tsv" > "$BUILD/rust.tsv"
cp "$BUILD/cases.tsv" "$OUT/adapt-cases.tsv"
cp "$BUILD/c.tsv" "$OUT/adapt-c.tsv"
cp "$BUILD/rust.tsv" "$OUT/adapt-rust.tsv"
python3 "$HERE/compare.py" --cases "$BUILD/cases.tsv" \
  --c "$BUILD/c.tsv" --rust "$BUILD/rust.tsv" --out "$OUT/adapt-coverage.json" \
  | tee "$OUT/adapt-diff.txt"
echo "adapt differential: PASS (artifacts in build/r4-adapt and out/r4)"
