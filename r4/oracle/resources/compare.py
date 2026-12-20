#!/usr/bin/env python3
"""Require exact, ordered, one-row-per-case C/Rust agreement."""
from __future__ import annotations

import difflib
import json
import sys
from collections import Counter
from pathlib import Path

EXPORTS = [
    "sf_test_score_name",
    "sf_test_score_pixels",
    "sf_test_png_dim",
    "sf_test_webp_dim",
    "sf_test_pool_str",
]


def rows(path: Path) -> list[str]:
    raw = path.read_bytes()
    if b"\0" in raw:
        raise SystemExit(f"NUL byte in output: {path}")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise SystemExit(f"non-UTF-8 output {path}: {exc}") from exc
    if text and not text.endswith("\n"):
        raise SystemExit(f"unterminated output row: {path}")
    return text.splitlines()


def shape(row: str) -> tuple[str, str] | None:
    parts = row.split("|")
    if len(parts) != 4:
        return None
    return parts[0], parts[1]


def case_shape(row: str) -> tuple[str, str] | None:
    parts = row.split("\t")
    if len(parts) < 2:
        return None
    return parts[0], parts[1]


def main() -> int:
    if len(sys.argv) != 9 or sys.argv[1] != "--cases" or sys.argv[3] != "--c" \
            or sys.argv[5] != "--rust" or sys.argv[7] != "--out":
        raise SystemExit("usage: compare.py --cases FILE --c FILE --rust FILE --out FILE")
    cases_path, c_path, rust_path, report_path = map(Path, (sys.argv[2], sys.argv[4], sys.argv[6], sys.argv[8]))
    cases = rows(cases_path)
    c = rows(c_path)
    rust = rows(rust_path)

    expected = [case_shape(row) for row in cases]
    if any(item is None for item in expected):
        raise SystemExit("malformed generated case row")
    expected2 = [item for item in expected if item is not None]
    expected_ids = [item[0] for item in expected2]
    expected_apis = [item[1] for item in expected2]
    if len(expected_ids) != len(set(expected_ids)) or not expected_ids:
        raise SystemExit("case IDs are empty or repeated")
    if any(api not in EXPORTS for api in expected_apis):
        raise SystemExit("case uses an undeclared SF_TEST export")

    c_shapes = [shape(row) for row in c]
    rust_shapes = [shape(row) for row in rust]
    malformed_c = [i + 1 for i, item in enumerate(c_shapes) if item is None]
    malformed_rust = [i + 1 for i, item in enumerate(rust_shapes) if item is None]
    c_shape2 = [item for item in c_shapes if item is not None]
    rust_shape2 = [item for item in rust_shapes if item is not None]
    mismatches: list[str] = []
    if c_shape2 != expected2:
        mismatches.append("C sample ID/API/order differs from generated cases")
    if rust_shape2 != expected2:
        mismatches.append("Rust sample ID/API/order differs from generated cases")
    if len(c) != len(cases):
        mismatches.append(f"C row count differs: cases={len(cases)} C={len(c)}")
    if len(rust) != len(cases):
        mismatches.append(f"Rust row count differs: cases={len(cases)} Rust={len(rust)}")
    if len(cases) < 184 or set(expected_apis) != set(EXPORTS):
        mismatches.append('frozen five-export suite shrank or lost coverage')
    if malformed_c or malformed_rust:
        mismatches.append('malformed return record')
    if c_path.read_bytes() != rust_path.read_bytes():
        mismatches.append("C and Rust output bytes differ")
        for index, (left, right) in enumerate(zip(c, rust), 1):
            if left != right:
                mismatches.append(f"first differing row {index}: case={cases[index - 1] if index <= len(cases) else '<missing>'}")
                mismatches.append(f"  C    {left!r}")
                mismatches.append(f"  Rust {right!r}")
                break

    counts = Counter(expected_apis)
    covered = [name for name in EXPORTS if name in expected_apis]
    report = {
        "cases": len(cases),
        "c_rows": len(c),
        "rust_rows": len(rust),
        "exports": EXPORTS,
        "covered_exports": len(covered),
        "export_coverage": f"{len(covered)}/{len(EXPORTS)}",
        "per_export_cases": {name: counts.get(name, 0) for name in EXPORTS},
        "malformed_c_rows": malformed_c,
        "malformed_rust_rows": malformed_rust,
        "exact_output_bytes": not mismatches,
        "status": "PASS" if not mismatches else "FAIL",
    }
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    if mismatches:
        print("RESOURCES DIFFERENTIAL FAIL", file=sys.stderr)
        for item in mismatches:
            print(item, file=sys.stderr)
        diff = difflib.unified_diff(c, rust, fromfile="C frozen SF_TEST", tofile="Rust sf-resources", lineterm="")
        for index, line in enumerate(diff):
            if index >= 200:
                print("... unified diff truncated after 200 lines", file=sys.stderr)
                break
            print(line, file=sys.stderr)
        print(json.dumps(report, ensure_ascii=False))
        return 1
    print(f"RESOURCES DIFFERENTIAL PASS: {len(cases)} exact samples; export coverage {len(covered)}/{len(EXPORTS)}")
    print("per-export cases: " + ", ".join(f"{name}={counts[name]}" for name in EXPORTS))
    print(json.dumps(report, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
