#!/usr/bin/env python3
"""Compare a built ARC archive with the public header (plan W6.18).

The declaration seam gate (`check_rust_seam.py`) compares two headers. This
gate compares the header with what the archive actually defines, so a missing
translation unit, a dropped export, or a stray `arc_*` symbol cannot pass
silently while the declaration surfaces still match.

Checks:

  * every function declared in the header is defined in the archive;
  * no declared function is only referenced (a split-archive definition);
  * every exported `arc_*` symbol is either declared or a documented internal.

Usage:
    check_arc_symbols.py --header include/sdf/arc.h --archive build/libsdf_arc.a
    check_arc_symbols.py --selftest

Exit 0 on parity, 1 on drift, 2 on a missing tool or unreadable input.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))

from check_rust_seam import parse  # noqa: E402

# `arc_*` symbols a variant archives beyond the public header. They are
# internal halves of the pacer/sidecar, not ABI; listing them explicitly is
# what lets the gate treat every other `arc_*` export as drift.
INTERNAL_SYMBOLS = {
    "arc_arrival": "src/c/arc/arc_offset.c, arrival path",
    "arc_submit_at": "src/c/arc/arc_pacer.c, poll-clock submit",
    "arc_discard_all": "src/c/arc/arc_heap.c, kill-drain bulk discard",
    "arc_drain": "src/c/arc/arc_heap.c, deadline-bounded drain",
    "arc_flush_ready": "src/c/arc/arc_heap.c, immediate release",
    "arc_heap_pop": "src/c/arc/arc_heap.c, heap pop",
    "arc_heap_push": "src/c/arc/arc_heap.c, heap push",
    "arc_note_release": "src/c/arc/arc_heap.c, release statistics",
    "arc_res_pctl": "src/c/arc/arc_heap.c, added-delay percentile",
    "arc_debug_params": "src/c/arc/arc_offset.c, test-only auto-parameter seam",
    "arc_sidecar_set_clock": "src/c/arc/arc_sidecar_main.c, test-only clock seam",
    "arc_sidecar_set_apply_observer": (
        "src/c/arc/arc_sidecar_main.c, test-only apply observer seam"
    ),
}


def parse_nm(text: str) -> tuple[dict[str, str], set[str], dict[str, list[str]]]:
    """Return (defined name -> member, undefined names, member -> exports)."""
    defined: dict[str, str] = {}
    undefined: set[str] = set()
    members: dict[str, list[str]] = {}
    member = ""
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.endswith("]:") and "[" in line:
            member = line.rstrip(":")
            members.setdefault(member, [])
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        name, kind = parts[0], parts[1]
        if kind == "U":
            undefined.add(name)
            continue
        defined[name] = member
        if member:
            members[member].append(name)
    return defined, undefined, members


def compare(
    declared: set[str],
    defined: dict[str, str],
    undefined: set[str],
    internal: dict[str, str] | None = None,
) -> tuple[list[str], list[str], list[str], list[str]]:
    """Return (missing, unresolved, unexpected, stale_internal).

    `unresolved` covers any `arc_*` reference no member defines, including an
    internal half whose translation unit was dropped. A symbol defined by one
    member and referenced by another is normal and is not reported.
    """
    internal = INTERNAL_SYMBOLS if internal is None else internal
    exported = {name for name in defined if name.startswith("arc_")}
    missing = sorted(declared - set(defined))
    unresolved = sorted(
        name for name in undefined if name.startswith("arc_") and name not in defined
    )
    extras = exported - declared
    unexpected = sorted(extras - set(internal))
    stale = sorted(name for name in internal if name not in extras)
    return missing, unresolved, unexpected, stale


def selftest() -> int:
    declared = {"arc_a", "arc_b"}
    internal = {"arc_helper": "internal"}
    ok = compare(
        declared, {"arc_a": "m", "arc_b": "m", "arc_helper": "m"}, set(), internal
    )
    if any(ok):
        print(f"selftest FAIL: clean archive {ok}", file=sys.stderr)
        return 1

    missing = compare(declared, {"arc_a": "m"}, set(), internal)
    if missing != (["arc_b"], [], [], ["arc_helper"]):
        print(f"selftest FAIL: missing export {missing}", file=sys.stderr)
        return 1

    extra = compare(
        declared, {"arc_a": "m", "arc_b": "m", "arc_typo": "m"}, set(), internal
    )
    if extra != ([], [], ["arc_typo"], ["arc_helper"]):
        print(f"selftest FAIL: stray export {extra}", file=sys.stderr)
        return 1

    split = compare(declared, {"arc_a": "m"}, {"arc_b"}, internal)
    if split != (["arc_b"], ["arc_b"], [], ["arc_helper"]):
        print(f"selftest FAIL: split archive {split}", file=sys.stderr)
        return 1

    defined, undefined, members = parse_nm(
        "lib.a[arc_a.c.o]:\narc_a T 0 4\narc_helper T 4 2\nlib.a[arc_b.c.o]:\narc_b U\n"
    )
    if defined != {"arc_a": "lib.a[arc_a.c.o]", "arc_helper": "lib.a[arc_a.c.o]"}:
        print(f"selftest FAIL: nm defined {defined}", file=sys.stderr)
        return 1
    if undefined != {"arc_b"} or len(members) != 2:
        print(
            f"selftest FAIL: nm undefined/members {undefined} {members}",
            file=sys.stderr,
        )
        return 1

    print("check_arc_symbols: selftest ok (missing/stray/split/nm parse)")
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--header", type=Path, help="public ARC header")
    ap.add_argument("--archive", type=Path, help="built libsdf_arc.a")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args(argv[1:])

    if args.selftest:
        return selftest()
    if not args.header or not args.archive:
        ap.error("--header and --archive are required")

    try:
        declared = set(parse(args.header.read_text(encoding="utf-8")).functions)
    except OSError as exc:
        print(f"check_arc_symbols: {exc}", file=sys.stderr)
        return 2
    if not args.archive.is_file():
        print(f"check_arc_symbols: archive not found: {args.archive}", file=sys.stderr)
        return 2
    try:
        output = subprocess.run(
            ["nm", "-g", "--format=posix", str(args.archive)],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    except FileNotFoundError:
        print("check_arc_symbols: nm not found", file=sys.stderr)
        return 2
    except subprocess.CalledProcessError as exc:
        print(f"check_arc_symbols: nm failed: {exc.stderr.strip()}", file=sys.stderr)
        return 2

    defined, undefined, _members = parse_nm(output)
    missing, unresolved, unexpected, stale = compare(declared, defined, undefined)
    referenced = [name for name in unresolved if name not in missing]

    if missing or referenced or unexpected:
        for name in missing:
            print(f"missing definition: {name}", file=sys.stderr)
        for name in referenced:
            print(f"referenced but not defined in the archive: {name}", file=sys.stderr)
        for name in unexpected:
            print(f"unexpected arc_* export: {name}", file=sys.stderr)
        print("check_arc_symbols: FAIL", file=sys.stderr)
        return 1

    for name in stale:
        print(
            f"check_arc_symbols: note: allowlisted internal {name} is not "
            "exported; update INTERNAL_SYMBOLS",
            file=sys.stderr,
        )
    print(
        f"check_arc_symbols: OK ({len(declared)} public functions defined; "
        f"{len(INTERNAL_SYMBOLS) - len(stale)} documented internal exports)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
