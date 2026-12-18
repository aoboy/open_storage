"""Nightly bench regression policy and history tests."""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import bench_regression as regression


def test_history_filters_measurement_version(tmp_path: Path) -> None:
    (tmp_path / "old.json").write_text(
        json.dumps({"step_ns": {"p99": 100}}), encoding="utf-8"
    )
    (tmp_path / "new.json").write_text(
        json.dumps({"measurement_version": 2, "step_ns": {"p99": 200}}),
        encoding="utf-8",
    )
    assert regression.load_history(tmp_path, "step_ns.p99", 2) == [200.0]
    assert sorted(regression.load_history(tmp_path, "step_ns.p99", None)) == [
        100.0,
        200.0,
    ]


def test_named_runner_is_required_to_enforce() -> None:
    history = [100.0, 101.0, 102.0]
    ok, message = regression.decide(history, 140.0, 0.05, 3, None)
    assert ok
    assert "RECORDED" in message
    ok, message = regression.decide(history, 140.0, 0.05, 3, "runner-a")
    assert not ok
    assert "ENFORCED" in message


def test_named_runner_passes_small_delta() -> None:
    history = [100.0, 101.0, 102.0]
    ok, message = regression.decide(history, 103.0, 0.05, 3, "runner-a")
    assert ok
    assert "PASS" in message
