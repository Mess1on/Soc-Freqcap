#!/usr/bin/env bash
# Offline exact differential for the five frozen resources SF_TEST exports.
set -euo pipefail
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd)
HERE="$ROOT/r4/oracle/resources"
BUILD="$ROOT/build/r4-resources"
OUT="$ROOT/out/r4"

# This checker is intended for the requested Linux CI invocation.  It never
# mutates src/, the Rust crate, Git metadata, a device, or a network resource.
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
[[ ! -e "$BUILD" && ! -L "$BUILD" ]]
mkdir -p "$BUILD" "$OUT"

for tool in python3 rustc; do
  command -v "$tool" >/dev/null || { echo "missing required tool: $tool" >&2; exit 2; }
done
CC=${CC:-gcc}
command -v "$CC" >/dev/null || { echo "missing C compiler: $CC" >&2; exit 2; }
command -v cargo >/dev/null || { echo "missing required tool: cargo" >&2; exit 2; }

python3 "$HERE/generate.py" --root "$ROOT" --build "$BUILD"

# Compile the two frozen translation units independently: their static helper
# names remain private to each object and can never collide in this harness.
# SF_TEST only exposes the five requested wrappers.
"$CC" -std=c11 -O0 -g -fno-strict-aliasing -DSF_TEST -I"$ROOT/src" \
  -c "$ROOT/src/icon.c" -o "$BUILD/icon.o"
"$CC" -std=c11 -O0 -g -fno-strict-aliasing -DSF_TEST -I"$ROOT/src" \
  -c "$ROOT/src/appinfo.c" -o "$BUILD/appinfo.o"
"$CC" -std=c11 -O0 -g -fno-strict-aliasing -DSF_TEST -I"$ROOT/src" \
  "$BUILD/c_runner.c" "$BUILD/icon.o" "$BUILD/appinfo.o" -lz -o "$BUILD/c_runner"

# Compile against the real sf-resources crate, not a copied model.  Cargo's
# target directory is redirected under build/ so this checker leaves no other
# tree and does not require a network fetch when CI already has dependencies.
# cargo build resolves the actual crate and writes all intermediates below the
# disposable build directory; no test or production source is changed.
CARGO_TARGET_DIR="$BUILD/cargo-target" cargo build --manifest-path "$ROOT/r4/resources/Cargo.toml" --offline
RLIB=$(find "$BUILD/cargo-target" -type f -name 'libsf_resources*.rlib' | sort | head -n 1)
[[ -n "$RLIB" ]] || { echo "sf-resources rlib not found" >&2; exit 2; }
rustc --edition=2021 -C debuginfo=1 "$BUILD/rust_runner.rs" \
  --extern "sf_resources=$RLIB" -L dependency="$(dirname "$RLIB")" -o "$BUILD/rust_runner"

"$BUILD/c_runner" < "$BUILD/cases.tsv" > "$BUILD/c.tsv"
"$BUILD/rust_runner" < "$BUILD/cases.tsv" > "$BUILD/rust.tsv"
cp "$BUILD/cases.tsv" "$OUT/resources-cases.tsv"
cp "$BUILD/c.tsv" "$OUT/resources-c.tsv"
cp "$BUILD/rust.tsv" "$OUT/resources-rust.tsv"
python3 "$HERE/compare.py" --cases "$BUILD/cases.tsv" --c "$BUILD/c.tsv" \
  --rust "$BUILD/rust.tsv" --out "$OUT/resources-coverage.json" \
  | tee "$OUT/resources-diff.txt"
echo "resources differential: PASS (artifacts in build/r4-resources and out/r4)"
