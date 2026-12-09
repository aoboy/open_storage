#!/usr/bin/env python3
"""Summarize paired C/Rust ARC samples and gate a named-runner comparison.

Input is one or more `arc_paired.txt` files written by
`scripts/bench_arc_paired.sh` (`PAIRED iteration=... workload=... variant=...
ns_per_block=...`). The tool groups samples by workload, requires both arms,
and applies the W6.12/W6.13 retention rule: at least seven paired samples on a
runner that is not the placeholder `local` label.

Usage:
    bench_arc_paired_history.py --history out/bench/arc_paired.txt \
        [--runner NAME] [--min-samples 7] [--json out.json]
    bench_arc_paired_history.py --selftest

Exit 0 when the named-runner sample requirement is met, 1 otherwise. A report
is still printed for local samples; they are not performance evidence.
"""

from __future__ import annotations

import argparse
import json
import statistics
import sys
from pathlib import Path

PLACEHOLDER_RUNNER = "local"


def parse(paths: list[Path]) -> list[dict[str, str]]:
    rows: list[dict[str, str]] = []
    for path in paths:
        with path.open(encoding="utf-8") as handle:
            for line in handle:
                if not line.startswith("PAIRED "):
                    continue
                fields = dict(part.split("=", 1) for part in line.split()[1:])
                if {
                    "iteration",
                    "workload",
                    "variant",
                    "ns_per_block",
                } <= fields.keys():
                    rows.append(fields)
    return rows


def summarize(rows: list[dict[str, str]], runner: str | None, minimum: int) -> dict:
    workloads: dict[str, dict[str, list[float]]] = {}
    for row in rows:
        workloads.setdefault(row["workload"], {}).setdefault(row["variant"], []).append(
            float(row["ns_per_block"])
        )
    report: dict = {
        "runner": runner,
        "min_samples": minimum,
        "workloads": {},
        "errors": [],
    }
    if runner is None:
        report["errors"].append(
            "no named runner (--runner); local samples are not evidence"
        )
    elif runner == PLACEHOLDER_RUNNER:
        report["errors"].append("runner=local is a placeholder, not a named runner")
    for workload, arms in sorted(workloads.items()):
        c = arms.get("c", [])
        rust = arms.get("rust", [])
        entry = {
            "c_samples": len(c),
            "rust_samples": len(rust),
        }
        if c:
            entry["c_median_ns"] = statistics.median(c)
        if rust:
            entry["rust_median_ns"] = statistics.median(rust)
        if c and rust:
            entry["ratio"] = entry["rust_median_ns"] / entry["c_median_ns"]
        report["workloads"][workload] = entry
        if len(c) < minimum or len(rust) < minimum:
            report["errors"].append(
                f"{workload}: {len(c)} C / {len(rust)} Rust samples, need {minimum} each"
            )
    if not workloads:
        report["errors"].append("no PAIRED samples found")
    return report


def selftest() -> int:
    rows = []
    for iteration in range(1, 8):
        for workload in ("immediate", "qg"):
            rows.append(
                {
                    "iteration": str(iteration),
                    "workload": workload,
                    "variant": "c",
                    "ns_per_block": "100",
                }
            )
            rows.append(
                {
                    "iteration": str(iteration),
                    "workload": workload,
                    "variant": "rust",
                    "ns_per_block": "125",
                }
            )
    ok = summarize(rows, "runner-a", 7)
    if ok["errors"] or ok["workloads"]["qg"]["ratio"] != 1.25:
        print(f"selftest FAIL: named runner report {ok}", file=sys.stderr)
        return 1
    too_few = summarize(rows[:6], "runner-a", 7)
    if not too_few["errors"]:
        print("selftest FAIL: short sample set accepted", file=sys.stderr)
        return 1
    placeholder = summarize(rows, "local", 7)
    if not placeholder["errors"]:
        print("selftest FAIL: placeholder runner accepted", file=sys.stderr)
        return 1
    print(
        "bench_arc_paired_history: selftest ok (named runner, 7 samples, local rejected)"
    )
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--history", type=Path, action="append", default=[])
    ap.add_argument("--runner")
    ap.add_argument("--min-samples", type=int, default=7)
    ap.add_argument("--json", type=Path)
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv[1:])

    if args.selftest:
        return selftest()
    if not args.history:
        ap.error("--history is required")
    rows = parse(args.history)
    report = summarize(rows, args.runner, args.min_samples)
    if args.json is not None:
        args.json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    for workload, entry in report["workloads"].items():
        c = entry.get("c_median_ns")
        rust = entry.get("rust_median_ns")
        ratio = entry.get("ratio")
        print(
            f"{workload}: C={c if c is None else round(c, 2)} "
            f"Rust={rust if rust is None else round(rust, 2)} "
            f"ratio={ratio if ratio is None else round(ratio, 3)} "
            f"samples={entry['c_samples']}/{entry['rust_samples']}"
        )
    if report["errors"]:
        for error in report["errors"]:
            print(f"NOT EVIDENCE: {error}", file=sys.stderr)
        print("bench_arc_paired_history: retention conditions not met", file=sys.stderr)
        return 1
    print(
        f"bench_arc_paired_history: OK (runner={args.runner}, "
        f">= {args.min_samples} paired samples per workload)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
