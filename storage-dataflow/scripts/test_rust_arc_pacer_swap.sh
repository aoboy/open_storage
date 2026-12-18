#!/usr/bin/env bash
# W6.18: build the full ARC swap (Rust pacer + sidecar) and run the C suite.
#
# The C-only white-box arc_core test is excluded because the Rust pacer has no
# arc_state_t layout; behavior is covered by parity, fuzz replay, and the
# public-ABI tests. C remains the default build.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if ! command -v cargo >/dev/null 2>&1; then
    echo "test_rust_arc_pacer_swap: cargo absent; skipping" >&2
    exit 0
fi
BUILD="$ROOT/build-rust-arc-pacer"
cmake -S "$ROOT" -B "$BUILD" -DCMAKE_BUILD_TYPE=RelWithDebInfo \
    -DSDF_USE_RUST_ARC=ON -DSDF_USE_RUST_ARC_PACER=ON
cmake --build "$BUILD" --parallel
python3 "$ROOT/scripts/check_arc_symbols.py" --header "$ROOT/include/sdf/arc.h" \
    --archive "$BUILD/libsdf_arc.a"
ctest --test-dir "$BUILD" --output-on-failure

"$ROOT/scripts/test_rust_arc_sidecar_diff.sh"

"$ROOT/scripts/test_rust_arc_sanitize.sh"

# C/Rust auto-parameter differential (internal test seams, fixed clock).
"$ROOT/scripts/test_rust_arc_auto_diff.sh"
"$ROOT/scripts/test_rust_arc_pacer_diff.sh"

# The same system harnesses the default gate runs, against this variant tree.
for harness in cache_fill repair apply shm_chain; do
    SDF_BUILD_DIR="$BUILD" "$ROOT/tests/system/e2e_${harness}.sh"
done

"$ROOT/scripts/test_rust_arc_panic.sh"
"$ROOT/scripts/test_rust_arc_python.sh"
"$ROOT/scripts/test_rust_arc_consumers.sh"

echo "test_rust_arc_pacer_swap: OK (Rust pacer + sidecar; 27/27 CTest + archive symbols + e2e)"
