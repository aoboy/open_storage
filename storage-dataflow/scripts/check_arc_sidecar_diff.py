#!/usr/bin/env python3
"""Compare C and Rust traces from tests/c/abi/arc_sidecar_diff.c.

Event lines must match exactly. Statistics and renderer values that come from
doubles allow a 1 ns / relative tolerance; counts, records, and text must
match exactly.
"""

from __future__ import annotations

import sys
from pathlib import Path

FLOAT_KEYS = {"D", "E", "ap50", "ap95", "ap99", "p50", "p95", "p99"}
RENDER_FLOAT_SERIES = {
    "sdf_arc_D_ns",
    "sdf_arc_E_ns",
    "sdf_arc_added_latency_p99_ns",
    "sdf_arc_shadow_added_latency_p50_ns",
    "sdf_arc_shadow_added_latency_p95_ns",
    "sdf_arc_shadow_added_latency_p99_ns",
}


def close(a: float, b: float) -> bool:
    return abs(a - b) <= max(1.0, 1e-6 * max(abs(a), abs(b)))


def compare_line(c: str, r: str) -> str | None:
    if c == r:
        return None
    if c.startswith(("stats ", "shadow ")) and r.startswith(c.split()[0]):
        cf = dict(part.split("=", 1) for part in c.split()[1:])
        rf = dict(part.split("=", 1) for part in r.split()[1:])
        if set(cf) != set(rf):
            return f"keys differ\n  C:    {c}\n  Rust: {r}"
        for key in cf:
            if key in FLOAT_KEYS:
                if not close(float(cf[key]), float(rf[key])):
                    return f"{key} differs: C={cf[key]} Rust={rf[key]}"
            elif cf[key] != rf[key]:
                return f"{key} differs: C={cf[key]} Rust={rf[key]}"
        return None
    if c.startswith("render ") and r.startswith("render "):
        c_body = c.split(" ", 2)[2]
        r_body = r.split(" ", 2)[2]
        if c_body.startswith("#") or r_body.startswith("#"):
            return f"render differs\n  C:    {c}\n  Rust: {r}"
        c_parts, r_parts = c_body.rsplit(" ", 1), r_body.rsplit(" ", 1)
        if len(c_parts) != 2 or len(r_parts) != 2 or c_parts[0] != r_parts[0]:
            return f"render differs\n  C:    {c}\n  Rust: {r}"
        series = c_parts[0].split("{")[0]
        if series in RENDER_FLOAT_SERIES or series.endswith("_sum"):
            if not close(float(c_parts[1]), float(r_parts[1])):
                return f"render {series} differs: C={c_parts[1]} Rust={r_parts[1]}"
            return None
        return f"render differs\n  C:    {c}\n  Rust: {r}"
    return f"line differs\n  C:    {c}\n  Rust: {r}"


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    c_lines = Path(argv[1]).read_text(encoding="utf-8").splitlines()
    r_lines = Path(argv[2]).read_text(encoding="utf-8").splitlines()
    if len(c_lines) != len(r_lines):
        print(
            f"line count differs: C={len(c_lines)} Rust={len(r_lines)}", file=sys.stderr
        )
        return 1
    for index, (c, r) in enumerate(zip(c_lines, r_lines)):
        error = compare_line(c, r)
        if error is not None:
            print(f"line {index + 1}: {error}", file=sys.stderr)
            return 1
    print(
        f"check_arc_sidecar_diff: OK ({len(c_lines)} lines identical within tolerance)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
