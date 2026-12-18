#!/usr/bin/env bash
# W6.18: build and test the opt-in Rust ARC sidecar swap.
#
# The C pacer/heap/offset stay C; this leg replaces only arc_sidecar_main.c
# with the Rust staticlib and runs the same C suite plus the archive-symbol
# gate. The default build remains C until the pacer exports land.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_swap: cargo absent; skipping the Rust sidecar swap leg" >&2
    exit 0
fi

BUILD="$ROOT/build-rust-arc"
cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo -DSDF_USE_RUST_ARC=ON
cmake --build "$BUILD" --parallel

python3 "$ROOT/scripts/check_arc_symbols.py" --header "$ROOT/include/sdf/arc.h" \
    --archive "$BUILD/libsdf_arc.a"

ctest --test-dir "$BUILD" --output-on-failure

"$ROOT/scripts/test_rust_arc_sidecar_diff.sh"

echo "test_rust_arc_swap: OK (SDF_USE_RUST_ARC=ON; Rust sidecar + C pacer; C suite + archive symbols)"
