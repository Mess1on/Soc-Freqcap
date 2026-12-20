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

# Cargo resolves the actual production crate and all of its dependencies.
# Never guess a deps directory by taking the first matching rlib.
cat > "$BUILD/Cargo.toml" <<'TOML'
[package]
name = "r4-resource-diff"
version = "0.0.0"
edition = "2021"
publish = false
[workspace]
[[bin]]
name = "rust_runner"
path = "rust_runner.rs"
[dependencies]
sf-resources = { path = "../../r4/resources" }
TOML
export CARGO_TARGET_DIR="$BUILD/cargo-target"
cargo build --manifest-path "$BUILD/Cargo.toml" --offline
cp "$CARGO_TARGET_DIR/debug/rust_runner" "$BUILD/rust_runner"
cp "$BUILD/manifest.json" "$OUT/resources-inputs.json"

"$BUILD/c_runner" < "$BUILD/cases.tsv" > "$BUILD/c.tsv"
"$BUILD/rust_runner" < "$BUILD/cases.tsv" > "$BUILD/rust.tsv"
cp "$BUILD/cases.tsv" "$OUT/resources-cases.tsv"
cp "$BUILD/c.tsv" "$OUT/resources-c.tsv"
cp "$BUILD/rust.tsv" "$OUT/resources-rust.tsv"
python3 "$HERE/compare.py" --cases "$BUILD/cases.tsv" --c "$BUILD/c.tsv" \
  --rust "$BUILD/rust.tsv" --out "$OUT/resources-coverage.json" \
  | tee "$OUT/resources-diff.txt"
echo "resources differential: PASS (artifacts in build/r4-resources and out/r4)"
