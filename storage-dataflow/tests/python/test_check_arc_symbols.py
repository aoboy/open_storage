"""ARC archive-symbol gate tests (plan W6.18)."""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import check_arc_symbols as symbols  # noqa: E402

INTERNAL = {"arc_helper": "internal"}


def test_selftest() -> None:
    assert symbols.selftest() == 0


def test_detects_missing_definition() -> None:
    missing, unresolved, unexpected, stale = symbols.compare(
        {"arc_a", "arc_b"}, {"arc_a": "m"}, set(), INTERNAL
    )
    assert missing == ["arc_b"]
    assert unresolved == []
    assert unexpected == []
    assert stale == ["arc_helper"]


def test_detects_stray_export() -> None:
    missing, unresolved, unexpected, _ = symbols.compare(
        {"arc_a"}, {"arc_a": "m", "arc_typo": "m"}, set(), INTERNAL
    )
    assert (missing, unresolved, unexpected) == ([], [], ["arc_typo"])


def test_detects_dropped_internal_translation_unit() -> None:
    missing, unresolved, unexpected, _ = symbols.compare(
        {"arc_a"}, {"arc_a": "m"}, {"arc_arrival"}, INTERNAL
    )
    assert (missing, unresolved, unexpected) == ([], ["arc_arrival"], [])


def test_defined_elsewhere_is_not_unresolved() -> None:
    """A member's undefined reference is fine when another member defines it."""
    output = (
        "lib.a[arc_pacer.c.o]:\n"
        "arc_a T 0 4\n"
        "arc_b U\n"
        "lib.a[arc_sidecar.c.o]:\n"
        "arc_b T 0 4\n"
        "arc_arrival U\n"
    )
    defined, undefined, members = symbols.parse_nm(output)
    assert defined == {
        "arc_a": "lib.a[arc_pacer.c.o]",
        "arc_b": "lib.a[arc_sidecar.c.o]",
    }
    assert undefined == {"arc_b", "arc_arrival"}
    assert len(members) == 2
    assert symbols.compare({"arc_a", "arc_b"}, defined, undefined, INTERNAL)[:3] == (
        [],
        ["arc_arrival"],
        [],
    )
