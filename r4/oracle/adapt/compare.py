#!/usr/bin/env python3
"""Exact line-by-line C/Rust comparison with source-derived export coverage."""
from __future__ import annotations

import difflib
import json
import re
import sys
from collections import Counter
from pathlib import Path

EXPORT_RE = re.compile(r"^\s*(?:int|void)\s+(adapt_[A-Za-z0-9_]+|batt_cut_pct|thermal_type_ok)\s*\(")


def exports(header: Path) -> list[str]:
    names: list[str] = []
    for line in header.read_text(encoding="utf-8").splitlines():
        match = EXPORT_RE.match(line)
        if match and match.group(1) not in names:
            names.append(match.group(1))
    return names


def parse(path: Path) -> list[str]:
    return path.read_text(encoding="utf-8").splitlines()


def case_api(row: str) -> str:
    fields = row.split("|")
    return fields[2] if len(fields) >= 3 else "<malformed>"


def output_api(row: str) -> str:
    # Runner output is id|api|return|payload; Rust and C use this same wire.
    fields = row.split("|")
    return fields[1] if len(fields) >= 2 else "<malformed>"


def main() -> int:
    if len(sys.argv) not in (9, 11):
        raise SystemExit("usage: compare.py --cases FILE --c FILE --rust FILE --out FILE [--header FILE]")
    opts = {}
    i = 1
    while i < len(sys.argv):
        if sys.argv[i] not in ("--cases", "--c", "--rust", "--out", "--header") or i + 1 >= len(sys.argv):
            raise SystemExit("bad compare.py arguments")
        opts[sys.argv[i]] = sys.argv[i + 1]
        i += 2
    args = type("Args", (), {})()
    args.cases = Path(opts["--cases"])
    args.c = Path(opts["--c"])
    args.rust = Path(opts["--rust"])
    args.out = Path(opts["--out"])
    args.header = Path(opts.get("--header", str(Path(__file__).resolve().parents[3] / "src" / "adapt.h")))
    cases = parse(args.cases)
    c = parse(args.c)
    rust = parse(args.rust)
    source_exports = exports(args.header)
    expected = [case_api(row) for row in cases]
    observed = [output_api(row) for row in c]
    counts = Counter(expected)
    covered = sorted(set(observed) & set(source_exports))
    missing = [name for name in source_exports if name not in set(observed)]
    malformed = [i + 1 for i, row in enumerate(c) if len(row.split("|")) < 4]
    rust_malformed = [i + 1 for i, row in enumerate(rust) if len(row.split("|")) < 4]
    mismatches: list[str] = []
    keys = []
    for row in cases:
        parts = row.split('|')
        if len(parts)<3 or parts[2] not in source_exports:
            raise ValueError('invalid or undeclared API in case')
        keys.append(parts[1:3])
    if len(set(k[0] for k in keys)) != len(keys) or not keys:
        raise ValueError('empty or repeated sample id')
    for name, rows in [('C', c), ('Rust', rust)]:
        if [line.split('|', 2)[:2] for line in rows] != keys:
            mismatches.append(name + ' sample ID, order or API differs from the input')
    if len(c) != len(rust):
        mismatches.append(f"line-count: C={len(c)} Rust={len(rust)}")
    if len(c) != len(cases):
        mismatches.append(f"case-count: cases={len(cases)} C={len(c)}")
    for i, (left, right) in enumerate(zip(c, rust), 1):
        if left != right:
            mismatches.extend([
                f"case-line {i}: {cases[i-1] if i <= len(cases) else '<missing case>'}",
                f"  C    {left}",
                f"  Rust {right}",
            ])
            if len(mismatches) >= 30:
                mismatches.append("... further differences omitted after first 10 mismatching rows")
                break
    if missing:
        mismatches.append("uncovered exports: " + ", ".join(missing))
    if malformed:
        mismatches.append("malformed C output lines: " + ", ".join(map(str, malformed)))
    if rust_malformed:
        mismatches.append("malformed Rust output lines: " + ", ".join(map(str, rust_malformed)))

    report = {
        "source_header": str(args.header),
        "exports_from_header": source_exports,
        "cases": len(cases),
        "c_rows": len(c),
        "rust_rows": len(rust),
        "covered_exports": len(covered),
        "export_coverage": f"{len(covered)}/{len(source_exports)}" if source_exports else "0/0",
        "per_export_cases": {name: counts.get(name, 0) for name in source_exports},
        "mismatching_rows": sum(1 for left, right in zip(c, rust) if left != right),
        "malformed_c_rows": malformed,
        "malformed_rust_rows": rust_malformed,
        "status": "PASS" if not mismatches else "FAIL",
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    if mismatches:
        print("ADAPT DIFFERENTIAL FAIL", file=sys.stderr)
        for item in mismatches:
            print(item, file=sys.stderr)
        diff = difflib.unified_diff(c, rust, fromfile="C frozen src/adapt.c", tofile="Rust independent model", lineterm="")
        print("--- unified diff (first 200 lines) ---", file=sys.stderr)
        for i, line in enumerate(diff):
            if i >= 200:
                print("... unified diff truncated after 200 lines", file=sys.stderr)
                break
            print(line, file=sys.stderr)
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 1
    print(f"ADAPT DIFFERENTIAL PASS: {len(cases)} exact cases; export coverage {len(covered)}/{len(source_exports)}")
    print("per-export cases: " + ", ".join(f"{name}={counts.get(name, 0)}" for name in source_exports))
    print(json.dumps(report, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
