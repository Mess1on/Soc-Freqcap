#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
ra=rust-anything
crate=build/oracle/rust/decision-rs
cp rust/decision/port.rs "$crate/src/port.rs"
cargo fmt --manifest-path "$crate/Cargo.toml"
cp "$crate/src/port.rs" out/formatted.rs
$ra build "$crate"
$ra diff "$crate" | tee out/diff.txt
$ra bench "$crate" | tee out/bench.txt
$ra gate "$crate" --json | tee out/gate.json
$ra map build/oracle --write
cp build/oracle/rust/PORT_MAP.md out/
if test -e rust/ci/link.sh; then bash rust/ci/link.sh; fi
