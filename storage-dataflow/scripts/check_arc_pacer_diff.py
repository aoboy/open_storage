#!/usr/bin/env python3
"""Compare the C and Rust traces from tests/c/abi/arc_pacer_diff.c.

Operation results and apply events must match exactly. Integer statistics
must match exactly; double statistics (D, E, percentiles) allow a small
floating-point tolerance. Exit 0 on match, 1 with the first mismatch.
"""

from __future__ import annotations

import sys
from pathlib import Path

FLOAT_KEYS = {"D", "E", "ap50", "ap95", "ap99"}


def load(path: Path) -> tuple[list[str], dict[int, dict[str, str]]]:
    events: list[str] = []
    stats: dict[int, dict[str, str]] = {}
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.startswith("stats "):
            fields = dict(part.split("=", 1) for part in line.split()[1:])
            stats[int(fields["scenario"])] = fields
        else:
            events.append(line)
    return events, stats


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    c_events, c_stats = load(Path(argv[1]))
    r_events, r_stats = load(Path(argv[2]))
    if len(c_events) != len(r_events):
        print(
            f"event count differs: C={len(c_events)} Rust={len(r_events)}",
            file=sys.stderr,
        )
        return 1
    for index, (c, r) in enumerate(zip(c_events, r_events)):
        if c != r:
            print(f"event {index} differs:\n  C:    {c}\n  Rust: {r}", file=sys.stderr)
            return 1
    if set(c_stats) != set(r_stats):
        print(
            f"scenario sets differ: {sorted(c_stats)} != {sorted(r_stats)}",
            file=sys.stderr,
        )
        return 1
    for scenario in sorted(c_stats):
        c, r = c_stats[scenario], r_stats[scenario]
        if set(c) != set(r):
            print(f"scenario {scenario}: stats keys differ", file=sys.stderr)
            return 1
        for key in c:
            if key == "scenario":
                continue
            if key in FLOAT_KEYS:
                lc, lr = float(c[key]), float(r[key])
                tolerance = max(1.0, 1e-6 * max(abs(lc), abs(lr)))
                if abs(lc - lr) > tolerance:
                    print(
                        f"scenario {scenario} {key}: C={lc} Rust={lr} tol={tolerance}",
                        file=sys.stderr,
                    )
                    return 1
            elif c[key] != r[key]:
                print(
                    f"scenario {scenario} {key}: C={c[key]} Rust={r[key]}",
                    file=sys.stderr,
                )
                return 1
    print(
        f"check_arc_pacer_diff: OK ({len(c_events)} events, {len(c_stats)} scenarios identical)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
