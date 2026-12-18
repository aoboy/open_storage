#!/usr/bin/env python3
"""Nightly bench regression report/gate (plan W6.5/W6.12).

Compares the current control-plane p99 against the median of the last N days
of history samples with the same measurement version. The 5% rule is below
shared-runner noise, so on an unnamed runner the delta is recorded and
reported but not enforced; passing --reference-runner NAME (or setting
SDF_BENCH_REFERENCE_RUNNER) activates the failure gate on a named quiet
runner, matching the bench_arc_gate.py convention.

Usage:
    bench_regression.py --history bench-history \
        --current out/bench/wm_control_microbench.json \
        [--reference-runner NAME]

    bench_regression.py --selftest
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import sys
from pathlib import Path


def metric(doc: dict, path: str) -> float:
    cur = doc
    for part in path.split("."):
        cur = cur[part]
    return float(cur)


def load_history(
    directory: Path, path: str, measurement_version: int | None = None
) -> list[float]:
    values: list[float] = []
    for file in sorted(directory.glob("*.json")):
        try:
            doc = json.loads(file.read_text(encoding="utf-8"))
            if (
                measurement_version is not None
                and doc.get("measurement_version") != measurement_version
            ):
                continue
            values.append(metric(doc, path))
        except (OSError, ValueError, KeyError, TypeError):
            print(f"bench_regression: ignoring unreadable {file}", file=sys.stderr)
    return values


def gate(
    history: list[float],
    current: float,
    threshold: float,
    min_samples: int,
) -> tuple[bool, str]:
    if len(history) < min_samples:
        return (
            True,
            f"skip: {len(history)} history sample(s), need >= {min_samples}",
        )
    baseline = statistics.median(history)
    if baseline <= 0 or current <= 0:
        return False, f"invalid metric (current={current}, median={baseline})"
    delta = (current - baseline) / baseline
    verdict = "PASS" if delta <= threshold else "FAIL"
    message = (
        f"{verdict}: current={current:.0f} ns median={baseline:.0f} ns "
        f"delta={delta:+.2%} threshold=+{threshold:.1%} "
        f"(n={len(history)})"
    )
    return delta <= threshold, message


def decide(
    history: list[float],
    current: float,
    threshold: float,
    min_samples: int,
    reference_runner: str | None,
) -> tuple[bool, str]:
    """Return (ok_to_continue, message) with runner-aware enforcement."""
    ok, message = gate(history, current, threshold, min_samples)
    if ok:
        return True, message
    if message.startswith("invalid metric"):
        return False, message
    if reference_runner is None:
        return (
            True,
            f"RECORDED (not enforced; no named reference runner): {message}",
        )
    return False, f"ENFORCED runner={reference_runner}: {message}"


def selftest() -> int:
    history = [100.0, 102.0, 98.0, 101.0]
    ok, msg = gate(history, 104.0, 0.05, 3)
    if not ok:
        print(f"selftest FAIL: +3.5% should pass ({msg})", file=sys.stderr)
        return 1
    ok, msg = gate(history, 106.0, 0.05, 3)
    if ok:
        print(f"selftest FAIL: +5.5% should fail ({msg})", file=sys.stderr)
        return 1
    ok, msg = gate([100.0, 101.0], 200.0, 0.05, 3)
    if not ok or "skip" not in msg:
        print(f"selftest FAIL: short history should skip ({msg})", file=sys.stderr)
        return 1
    ok, msg = gate([0.0, 0.0, 0.0], 100.0, 0.05, 3)
    if ok:
        print(f"selftest FAIL: zero baseline should fail ({msg})", file=sys.stderr)
        return 1
    ok, msg = decide(history, 106.0, 0.05, 3, "reference-linux")
    if ok or "ENFORCED" not in msg:
        print(
            f"selftest FAIL: named runner regression must fail ({msg})", file=sys.stderr
        )
        return 1
    ok, msg = decide(history, 106.0, 0.05, 3, None)
    if not ok or "RECORDED" not in msg:
        print(
            f"selftest FAIL: unnamed runner must record only ({msg})", file=sys.stderr
        )
        return 1
    ok, msg = decide([0.0, 0.0, 0.0], 100.0, 0.05, 3, None)
    if ok:
        print(
            f"selftest FAIL: invalid metric must fail without runner ({msg})",
            file=sys.stderr,
        )
        return 1
    print(
        "bench_regression: selftest ok "
        "(pass/fail/skip/zero-baseline/enforce/record-only)"
    )
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--history", type=Path, default=Path("bench-history"))
    ap.add_argument(
        "--current", type=Path, default=Path("out/bench/wm_control_microbench.json")
    )
    ap.add_argument("--metric", default="step_ns.p99")
    ap.add_argument("--threshold", type=float, default=0.05)
    ap.add_argument("--min-samples", type=int, default=3)
    ap.add_argument(
        "--reference-runner",
        default=os.environ.get("SDF_BENCH_REFERENCE_RUNNER") or None,
        help="named quiet runner that activates the 5%% failure gate",
    )
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv[1:])

    if args.selftest:
        return selftest()

    try:
        current_doc = json.loads(args.current.read_text(encoding="utf-8"))
        current = metric(current_doc, args.metric)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"bench_regression: cannot read current bench: {exc}", file=sys.stderr)
        return 1

    version = current_doc.get("measurement_version")
    history = load_history(
        args.history,
        args.metric,
        version if isinstance(version, int) else None,
    )
    ok, message = decide(
        history,
        current,
        args.threshold,
        args.min_samples,
        args.reference_runner,
    )
    print(f"bench_regression: {message}", file=sys.stdout if ok else sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
