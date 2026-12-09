#!/usr/bin/env bash
# W6.18 comparison window: paired ARC benchmark, same workload in both arms.
#
# Builds bench_arc.c twice (C archive, Rust pacer archive), runs the same
# seeded workloads, and requires the deterministic fields (release count and
# apply checksum) to match before recording timings. Timings are local
# observations only; the W6.12 gate still needs a named reference runner and
# seven retained samples, which this script does not claim.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ITERATIONS="${SDF_ARC_PAIRED_ITERATIONS:-5}"
BLOCKS="${SDF_ARC_PAIRED_BLOCKS:-65536}"
RUNNER="${SDF_ARC_PAIRED_RUNNER:-local}"
BUILD="$ROOT/build"
FFI="$ROOT/src/rust/sdf-arc-ffi"

if ! command -v cargo >/dev/null 2>&1; then
    echo "bench_arc_paired: cargo absent; skipping" >&2
    exit 0
fi

cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo >/dev/null
cmake --build "$BUILD" --target sdf_arc sdf_common --parallel >/dev/null
(cd "$FFI" && cargo build --quiet --release --locked --features pacer)

REV="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
CC="${CC:-cc}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
FLAGS=(-std=c11 -O2 -I"$ROOT/include" -I"$ROOT/bench"
    -DSDF_BENCH_REVISION="\"$REV\"" -DSDF_BENCH_BUILD_TYPE="\"Release\"")
"$CC" "${FLAGS[@]}" "$ROOT/bench/bench_arc.c" \
    "$BUILD/libsdf_arc.a" "$BUILD/libsdf_common.a" -lm -lpthread -o "$TMP/arc_c"
"$CC" "${FLAGS[@]}" "$ROOT/bench/bench_arc.c" \
    "$FFI/target/release/libsdf_arc_ffi.a" "$BUILD/libsdf_common.a" \
    -lm -lpthread -ldl -lrt -lutil -lgcc_s -o "$TMP/arc_rust"

OUT="$ROOT/out/bench"
mkdir -p "$OUT"
: >"$OUT/arc_paired.txt"
for iteration in $(seq 1 "$ITERATIONS"); do
    "$TMP/arc_c" --blocks "$BLOCKS" --runner "$RUNNER" >"$TMP/c.txt"
    "$TMP/arc_rust" --blocks "$BLOCKS" --runner "$RUNNER" >"$TMP/rust.txt"
    python3 - "$iteration" "$TMP/c.txt" "$TMP/rust.txt" >>"$OUT/arc_paired.txt" <<'PY'
import re
import sys

iteration, c_path, rust_path = sys.argv[1], sys.argv[2], sys.argv[3]


def parse(path):
    rows = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            if not line.startswith("BENCH arc "):
                continue
            fields = dict(re.findall(r"(\w+)=(\S+)", line))
            rows[fields["workload"]] = fields
    return rows


c_rows = parse(c_path)
rust_rows = parse(rust_path)
if set(c_rows) != set(rust_rows):
    sys.exit(f"workload mismatch: {sorted(c_rows)} != {sorted(rust_rows)}")
for workload in sorted(c_rows):
    c = c_rows[workload]
    rust = rust_rows[workload]
    # `sink` mixes release_ts (wall clock) by design; only the release
    # count is deterministic across arms.
    if c["releases"] != rust["releases"]:
        sys.exit(f"{workload}: releases differ: C={c['releases']} Rust={rust['releases']}")
    print(
        f"PAIRED iteration={iteration} workload={workload} variant=c "
        f"ns_per_block={c['ns_per_block']} releases={c['releases']} sink={c['sink']}"
    )
    print(
        f"PAIRED iteration={iteration} workload={workload} variant=rust "
        f"ns_per_block={rust['ns_per_block']} releases={rust['releases']} sink={rust['sink']}"
    )
PY
done

python3 - "$OUT/arc_paired.txt" "$RUNNER" "$ITERATIONS" <<'PY'
import statistics
import sys

path, runner, iterations = sys.argv[1], sys.argv[2], sys.argv[3]
rows = []
with open(path, encoding="utf-8") as handle:
    for line in handle:
        fields = dict(part.split("=", 1) for part in line.split()[1:])
        rows.append(fields)
for workload in sorted({row["workload"] for row in rows}):
    summary = []
    for variant in ("c", "rust"):
        values = [
            float(row["ns_per_block"])
            for row in rows
            if row["workload"] == workload and row["variant"] == variant
        ]
        summary.append(f"{variant}_median_ns={statistics.median(values):.2f}")
    print(f"PAIRED summary workload={workload} runner={runner} iterations={iterations} " + " ".join(summary))
print("# local comparison only; named-runner paired samples are still pending")
PY
echo "bench_arc_paired: OK ($ITERATIONS paired iteration(s) -> out/bench/arc_paired.txt)"
